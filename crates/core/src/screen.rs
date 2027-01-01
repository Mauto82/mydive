//! Screenshots in *model space*.
//!
//! Three coordinate spaces exist:
//!   physical pixels (Retina, e.g. 3456x2234) -> what the platform captures
//!   logical points  (e.g. 1728x1117)         -> what the platform clicks
//!   model space     (e.g. 1280x827)          -> what the model sees and answers in
//! Everything outside this module and the platform talks in model space.
//!
//! With several displays (DisplayMode::All) the screenshot is the whole desktop, every display
//! where it really is and black where there is none, so one model-space point still names one
//! place: logical = origin + model * scale, the origin being the desktop's top-left corner,
//! negative when a display sits above or left of the main one.

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageEncoder, RgbImage};

use crate::action::Point;
use crate::os::Os;
use crate::platform::{Area, Display, Platform, Spot, TypingTarget};
use crate::scripts::script_app;

/// Which displays the model sees: all of them as arranged, or only the main one (the one with
/// the menu bar, the only one before). The same with a single display.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    #[default]
    All,
    Main,
}

impl std::str::FromStr for DisplayMode {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "main" => Ok(Self::Main),
            other => Err(format!("unknown displays {other:?}: use all or main")),
        }
    }
}

/// How screenshots are encoded for the model. Vision models bill an image by its pixels, so the
/// format does not change the tokens; JPEG makes the request about a third of the PNG's size,
/// which matters when the model is in the cloud. Close-ups (`zoom`) stay PNG: they exist to read
/// small text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg,
}

/// JPEG quality: high enough that small UI text keeps its shape.
pub const JPEG_QUALITY: u8 = 80;

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

impl std::str::FromStr for ImageFormat {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "jpeg" | "jpg" => Ok(Self::Jpeg),
            other => Err(format!("unknown image format {other:?}: use png or jpeg")),
        }
    }
}

#[derive(Clone)]
pub struct Shot {
    /// The encoded image, in `format`.
    pub data: Arc<Vec<u8>>,
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub capture_ms: f64,
    /// Text to read with the image: which displays it shows and where the mouse is (several
    /// displays only).
    pub note: Option<String>,
    /// Whether the run reads the controls, readable now or not: without them the model is not
    /// offered the actions that go by name (press, set_value, menu).
    pub by_name: bool,
    /// The front app's controls as the model reads them ([`crate::ui::render`]), read right after
    /// the image so their numbers and positions match it. Only the latest one is worth sending.
    pub controls: Option<String>,
    /// An app that runs scripts is in front: the next answer may carry one.
    pub scripts: bool,
}

impl std::fmt::Debug for Shot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Shot({}x{}, {} bytes {})",
            self.width,
            self.height,
            self.data.len(),
            self.format.ext()
        )
    }
}

/// What the last screenshot covers: the main display, or the whole desktop.
#[derive(Debug, Clone, PartialEq)]
struct Geometry {
    origin: (f64, f64),
    logical: (f64, f64),
    model: (u32, u32),
    /// Empty when the screenshot is the main display alone.
    displays: Vec<Display>,
}

pub struct Screen {
    platform: Arc<dyn Platform>,
    max_long_edge: u32,
    mode: DisplayMode,
    pub format: ImageFormat,
    /// Read the front app's controls with every screenshot.
    controls: bool,
    geo: Mutex<Geometry>,
    /// The last screenshot, until an action changes the screen ([`Screen::acted`]).
    seen: Mutex<Option<RgbImage>>,
}

impl Screen {
    /// `max_long_edge` 1280 worked best in the spike: smaller images lose small text.
    pub fn new(platform: Arc<dyn Platform>, max_long_edge: u32) -> Result<Self> {
        let geo = geometry(&*platform, max_long_edge, DisplayMode::All)?;
        Ok(Self {
            platform,
            max_long_edge,
            mode: DisplayMode::All,
            format: ImageFormat::Png,
            controls: false,
            geo: Mutex::new(geo),
            seen: Mutex::new(None),
        })
    }

    /// Every screenshot carries the front app's controls, when the platform can read them, and the
    /// model is offered the actions that go by name.
    pub fn with_controls(mut self, on: bool) -> Self {
        self.controls = on;
        self
    }

    pub fn with_format(mut self, format: ImageFormat) -> Self {
        self.format = format;
        self
    }

    pub fn with_displays(mut self, mode: DisplayMode) -> Self {
        self.mode = mode;
        if let Ok(geo) = geometry(&*self.platform, self.max_long_edge, mode) {
            *self.geo.lock().unwrap() = geo;
        }
        self
    }

    /// The size, in logical points, of what the last screenshot shows.
    pub fn logical(&self) -> (f64, f64) {
        self.geo.lock().unwrap().logical
    }

    /// The size of the last screenshot: the model's coordinate frame.
    pub fn model(&self) -> (u32, u32) {
        self.geo.lock().unwrap().model
    }

    pub fn to_logical(&self, p: Point) -> (f64, f64) {
        to_logical(&self.geo.lock().unwrap(), p)
    }

    pub fn to_model(&self, lx: f64, ly: f64) -> Point {
        to_model(&self.geo.lock().unwrap(), lx, ly)
    }

    /// The displays are read again before every screenshot: one can be added, removed or
    /// moved during a run, and the model's next coordinates refer to the image it got.
    pub fn capture(&self) -> Result<Shot> {
        let t0 = Instant::now();
        let (geo, img) = self.frame()?;
        self.finish(geo, img, t0)
    }

    /// A screenshot of a screen that has stopped moving: frames are taken until two in a row
    /// look the same (less than STILL_SHARE of the pixels changed), or until `max` has passed.
    /// Taken mid-animation, a Finder duplicate showed the copy's icon still flying over the
    /// original, and the model renamed the original (tasks-real, 2026-12-19). A blinking caret
    /// or a small spinner stays under the share; a playing video ends at `max`.
    pub fn capture_still(&self, max: Duration) -> Result<Shot> {
        let t0 = Instant::now();
        let (mut geo, mut img) = self.frame()?;
        while t0.elapsed() < max {
            sleep(STILL_GAP);
            let (g, next) = self.frame()?;
            let still = g.model == geo.model && changed_share(&img, &next) < STILL_SHARE;
            (geo, img) = (g, next);
            if still {
                break;
            }
        }
        self.finish(geo, img, t0)
    }

    /// Guide mode: waits until the user changes the screen (more than CHANGE_SHARE of it since
    /// the wait began), then until it has stayed still for `quiet`, so a word being typed is
    /// finished. `interrupted` is asked between frames (the Done button, the kill switch).
    pub fn wait_change(
        &self,
        quiet: Duration,
        max: Duration,
        interrupted: &dyn Fn() -> bool,
    ) -> Result<Waited> {
        let t0 = Instant::now();
        let strip = self.platform.os().top_strip;
        let base = without_top_strips(strip, self.frame()?);
        let mut last = base.clone();
        let mut moved: Option<Instant> = None;
        loop {
            if interrupted() {
                return Ok(Waited::Interrupted);
            }
            if moved.is_some_and(|t| t.elapsed() >= quiet) {
                return Ok(Waited::Changed);
            }
            if t0.elapsed() >= max {
                return Ok(Waited::TimedOut);
            }
            sleep(WAIT_GAP);
            let next = without_top_strips(strip, self.frame()?);
            let changed = if next.dimensions() != last.dimensions() {
                true
            } else if moved.is_none() {
                // Against the first frame: slow typing adds up.
                base.dimensions() == next.dimensions() && changed_share(&base, &next) > CHANGE_SHARE
            } else {
                changed_share(&last, &next) >= STILL_SHARE
            };
            if changed {
                moved = Some(Instant::now());
            }
            last = next;
        }
    }

    fn frame(&self) -> Result<(Geometry, RgbImage)> {
        let geo = self.geometry();
        let img = DynamicImage::ImageRgba8(self.grab(&geo)?).to_rgb8();
        let img = image::imageops::resize(&img, geo.model.0, geo.model.1, FilterType::Triangle);
        Ok((geo, img))
    }

    fn geometry(&self) -> Geometry {
        geometry(&*self.platform, self.max_long_edge, self.mode)
            .unwrap_or_else(|_| self.geo.lock().unwrap().clone())
    }

    fn finish(&self, geo: Geometry, img: RgbImage, t0: Instant) -> Result<Shot> {
        let note = self.note(&geo);
        let (width, height) = geo.model;
        let data = Arc::new(encode(&img, self.format)?);
        let capture_ms = ms(t0);
        let controls = self
            .controls
            .then(|| self.platform.ui_view())
            .flatten()
            .map(|view| crate::ui::render(&view, &|x, y| to_model(&geo, x, y)));
        let elsewhere = self
            .controls
            .then(|| {
                crate::ui::render_elsewhere(&self.platform.windows_elsewhere(), self.platform.os())
            })
            .flatten();
        let controls = match (controls, elsewhere) {
            (Some(c), Some(e)) => Some(format!("{c}\n{e}")),
            (c, e) => c.or(e),
        };
        *self.geo.lock().unwrap() = geo;
        *self.seen.lock().unwrap() = Some(img);
        Ok(Shot {
            data,
            format: self.format,
            width,
            height,
            capture_ms,
            note,
            by_name: self.controls,
            controls,
            scripts: self.scripts_in_front(),
        })
    }

    fn scripts_in_front(&self) -> bool {
        let apps = self.platform.os().apps.scripts;
        let front = || self.platform.front_app();
        !apps.is_empty() && front().is_some_and(|a| script_app(apps, &a).is_some())
    }

    /// An action ran: the last screenshot no longer says what the screen should look like.
    pub fn acted(&self) {
        *self.seen.lock().unwrap() = None;
    }

    /// Whether the screen around this point is no longer what the last screenshot shows, though
    /// no action ran since: a page moved while the model was thinking. False when it cannot be
    /// told.
    pub fn moved_at(&self, p: Point) -> bool {
        let Some(seen) = self.seen.lock().unwrap().take() else {
            return false;
        };
        let moved = self.frame().is_ok_and(|(_, now)| {
            now.dimensions() != seen.dimensions()
                || changed_share(&target(&seen, p), &target(&now, p)) > TARGET_SHARE
        });
        *self.seen.lock().unwrap() = Some(seen);
        moved
    }

    /// The screen as it is now, to tell later whether it is still the same.
    pub fn picture(&self) -> Option<Picture> {
        let frame = self.frame().ok()?;
        Some(Picture(without_top_strips(
            self.platform.os().top_strip,
            frame,
        )))
    }

    /// The screen once it no longer moves by itself, for an answer that comes minutes later:
    /// looked at every `gap` until twice the same. `None` if it never is (a video, an advert), or
    /// if it cannot be captured.
    pub fn at_rest(&self, gap: Duration, target: Option<Spot>) -> Option<Rest> {
        let mut last = self.rest(target)?;
        for _ in 0..REST_LOOKS {
            sleep(gap);
            let next = self.rest(target)?;
            if next.changed(&last).is_none() {
                return Some(next);
            }
            last = next;
        }
        None
    }

    /// The screen now, to compare with one [`Screen::at_rest`]. In all its pixels: made smaller for
    /// the model, a digit of a large display is as thin as a caret.
    pub fn rest(&self, target: Option<Spot>) -> Option<Rest> {
        let mut geo = self.geometry();
        let img = DynamicImage::ImageRgba8(self.grab(&geo).ok()?).to_rgb8();
        geo.model = img.dimensions();
        let place = |(x, y, w, h): Area| {
            let (a, b) = (to_model(&geo, x, y), to_model(&geo, x + w, y + h));
            [a.x, a.y, b.x, b.y]
        };
        let windows = self.platform.front_areas(target).into_iter().map(place);
        let windows = windows.collect();
        // A page has the keys as a whole, and a bar in it marks a line of a list.
        let caret = match (self.platform.typing_target(), self.platform.focus()) {
            (TypingTarget::Other, _) | (TypingTarget::Unknown, Some(_)) => Caret::Nowhere,
            (_, Some(f)) if f.area.is_some() => Caret::In(place(f.area?)),
            _ => Caret::Anywhere,
        };
        Some(Rest {
            scale: geo.model.0 as f64 / geo.logical.0,
            picture: without_top_strips(self.platform.os().top_strip, (geo, img)),
            windows,
            caret,
        })
    }

    /// The screen around a logical point, to tell whether a scroll there moved anything. `None`
    /// when the platform cannot capture an area.
    pub fn around(&self, x: f64, y: f64) -> Option<Patch> {
        let side = 2.0 * PATCH_REACH;
        let area = self
            .platform
            .capture_area(x - PATCH_REACH, y - PATCH_REACH, side, side);
        Some(Patch(DynamicImage::ImageRgba8(area.ok()?).to_rgb8()))
    }

    fn grab(&self, geo: &Geometry) -> Result<image::RgbaImage> {
        if geo.displays.is_empty() {
            return self.platform.capture();
        }
        let (x, y) = geo.origin;
        let (w, h) = geo.logical;
        self.platform.capture_area(x, y, w, h)
    }

    /// With several displays: the arrangement as macOS has it, with every screenshot (System
    /// Settings shows the displays as a list the model took for the arrangement), and where the
    /// mouse is, so the model knows which display it is working on.
    fn note(&self, geo: &Geometry) -> Option<String> {
        if geo.displays.is_empty() {
            return None;
        }
        let mut out = vec![describe(self.platform.os(), geo)];
        if let Ok((mx, my)) = self.platform.mouse_position() {
            let p = to_model(geo, mx, my);
            let on = geo
                .displays
                .iter()
                .find(|d| mx >= d.x && mx < d.x + d.width && my >= d.y && my < d.y + d.height)
                .map_or("no display".to_string(), |d| d.name.clone());
            out.push(format!("The mouse is on the {on}, at ({}, {}).", p.x, p.y));
        }
        Some(out.join("\n"))
    }

    /// `[x0, y0, x1, y1]` in model space, returned at full resolution and scaled down to fit
    /// the model-space frame (the computer-use toolset's zoom contract).
    pub fn zoom(&self, region: [i32; 4]) -> Result<Shot> {
        let t0 = Instant::now();
        let geo = self.geo.lock().unwrap().clone();
        let model = geo.model;
        let img = DynamicImage::ImageRgba8(self.grab(&geo)?).to_rgb8();
        let (sx, sy) = (
            img.width() as f64 / model.0 as f64,
            img.height() as f64 / model.1 as f64,
        );
        let [x0, y0, x1, y1] = region;
        let left = (x0.min(x1).max(0) as f64 * sx).round() as u32;
        let top = (y0.min(y1).max(0) as f64 * sy).round() as u32;
        let right = ((x0.max(x1) as f64 * sx).round() as u32).min(img.width());
        let bottom = ((y0.max(y1) as f64 * sy).round() as u32).min(img.height());
        if right < left + 2 || bottom < top + 2 {
            bail!("zoom region too small: {region:?}");
        }
        let crop =
            image::imageops::crop_imm(&img, left, top, right - left, bottom - top).to_image();
        let scale = (model.0 as f64 / crop.width() as f64)
            .min(model.1 as f64 / crop.height() as f64)
            .min(1.0);
        let crop = if scale < 1.0 {
            let (w, h) = (
                (crop.width() as f64 * scale).round() as u32,
                (crop.height() as f64 * scale).round() as u32,
            );
            image::imageops::resize(&crop, w.max(1), h.max(1), FilterType::Triangle)
        } else {
            crop
        };
        let (w, h) = crop.dimensions();
        Ok(Shot {
            data: Arc::new(encode(&crop, ImageFormat::Png)?),
            format: ImageFormat::Png,
            width: w,
            height: h,
            capture_ms: ms(t0),
            note: None,
            by_name: self.controls,
            controls: None,
            scripts: self.scripts_in_front(),
        })
    }
}

/// The main display alone, or with several displays in `All` the box around all of them.
fn geometry(platform: &dyn Platform, max_long_edge: u32, mode: DisplayMode) -> Result<Geometry> {
    let displays = match mode {
        DisplayMode::All => platform.displays(),
        DisplayMode::Main => Vec::new(),
    };
    if let Some(geo) = desktop(displays, max_long_edge) {
        return Ok(geo);
    }
    let logical = platform.screen_size()?;
    Ok(Geometry {
        origin: (0.0, 0.0),
        logical,
        model: model_size(logical, max_long_edge),
        displays: Vec::new(),
    })
}

/// The box around several displays; `None` for one display or none.
fn desktop(displays: Vec<Display>, max_long_edge: u32) -> Option<Geometry> {
    if displays.len() < 2 {
        return None;
    }
    let x0 = displays.iter().map(|d| d.x).fold(f64::INFINITY, f64::min);
    let y0 = displays.iter().map(|d| d.y).fold(f64::INFINITY, f64::min);
    let x1 = displays
        .iter()
        .map(|d| d.x + d.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let y1 = displays
        .iter()
        .map(|d| d.y + d.height)
        .fold(f64::NEG_INFINITY, f64::max);
    let logical = (x1 - x0, y1 - y0);
    Some(Geometry {
        origin: (x0, y0),
        logical,
        model: model_size(logical, max_long_edge),
        displays,
    })
}

fn to_logical(geo: &Geometry, p: Point) -> (f64, f64) {
    let x = (p.x.clamp(0, geo.model.0 as i32 - 1)) as f64;
    let y = (p.y.clamp(0, geo.model.1 as i32 - 1)) as f64;
    (
        (geo.origin.0 + x * geo.logical.0 / geo.model.0 as f64).round(),
        (geo.origin.1 + y * geo.logical.1 / geo.model.1 as f64).round(),
    )
}

fn to_model(geo: &Geometry, lx: f64, ly: f64) -> Point {
    Point::new(
        ((lx - geo.origin.0) * geo.model.0 as f64 / geo.logical.0).round() as i32,
        ((ly - geo.origin.1) * geo.model.1 as f64 / geo.logical.1).round() as i32,
    )
}

/// The displays in the screenshot, in its coordinates, and where each sits next to the main one.
fn describe(os: &Os, geo: &Geometry) -> String {
    let main = geo.displays.iter().find(|d| d.main);
    let mut lines = vec![format!(
        "This screenshot ({}x{}) shows {} displays as they are arranged; black is outside every \
         display. Clicks work on any of them. This is the real arrangement, read from {}:",
        geo.model.0,
        geo.model.1,
        geo.displays.len(),
        os.name
    )];
    for d in &geo.displays {
        let a = to_model(geo, d.x, d.y);
        let b = to_model(geo, d.x + d.width, d.y + d.height);
        let place = match main {
            _ if d.main => os.main_display.to_string(),
            Some(m) => side(d, m).to_string(),
            None => "a display".to_string(),
        };
        lines.push(format!(
            "- {} ({place}): x {} to {}, y {} to {}",
            d.name,
            a.x,
            b.x - 1,
            a.y,
            b.y - 1
        ));
    }
    lines.join("\n")
}

/// Where `d` sits next to the main display `m`.
fn side(d: &Display, m: &Display) -> &'static str {
    if d.y + d.height <= m.y {
        "above the main display"
    } else if d.y >= m.y + m.height {
        "below the main display"
    } else if d.x + d.width <= m.x {
        "left of the main display"
    } else if d.x >= m.x + m.width {
        "right of the main display"
    } else {
        "overlapping the main display"
    }
}

pub fn model_size(logical: (f64, f64), max_long_edge: u32) -> (u32, u32) {
    let scale = (max_long_edge as f64 / logical.0.max(logical.1)).min(1.0);
    (
        (logical.0 * scale).round() as u32,
        (logical.1 * scale).round() as u32,
    )
}

/// Two frames 150 ms apart are compared to tell a still screen from a moving one.
const STILL_GAP: Duration = Duration::from_millis(150);
/// The share of pixels that may change between two frames of a still screen: a caret is about
/// 40 pixels of a 1280x800 image (0.005%), a Finder icon in flight about 2500 (0.25%).
const STILL_SHARE: f64 = 0.001;
/// Guide mode: how often the screen is looked at while the user acts, and the share of pixels
/// that counts as the user having done something: a caret is about 0.005%, a few typed
/// characters or a focus ring more than 0.02%.
const WAIT_GAP: Duration = Duration::from_millis(250);
const CHANGE_SHARE: f64 = 0.0002;

/// The frame with the strip at the top of every display that changes by itself painted black
/// ([`Os::top_strip`]): neither a clock nor a recording indicator is the user acting, and a menu
/// the user opens still shows below it.
fn without_top_strips(strip: f64, (geo, mut img): (Geometry, RgbImage)) -> RgbImage {
    let (sx, sy) = (
        geo.model.0 as f64 / geo.logical.0,
        geo.model.1 as f64 / geo.logical.1,
    );
    let one = [Display {
        name: String::new(),
        x: geo.origin.0,
        y: geo.origin.1,
        width: geo.logical.0,
        height: geo.logical.1,
        main: true,
    }];
    let displays = if geo.displays.is_empty() {
        &one[..]
    } else {
        &geo.displays[..]
    };
    for d in displays {
        let x0 = ((d.x - geo.origin.0) * sx).max(0.0) as u32;
        let x1 = (((d.x + d.width - geo.origin.0) * sx) as u32).min(img.width());
        let y0 = ((d.y - geo.origin.1) * sy).max(0.0) as u32;
        let y1 = (((d.y - geo.origin.1 + strip) * sy) as u32).min(img.height());
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x, y, image::Rgb([0, 0, 0]));
            }
        }
    }
    img
}

/// How a wait for the user ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// The screen changed, then stayed still.
    Changed,
    /// `interrupted` said so: the user pressed Done, or the run was stopped.
    Interrupted,
    TimedOut,
}

/// Half the side of the square compared around the pointer by [`Screen::around`], in points: a
/// sidebar's width, so what moves elsewhere (a video, a clock) does not count.
const PATCH_REACH: f64 = 120.0;
/// A list that scrolls changes several per cent of the square; a caret 0.1%.
const PATCH_SHARE: f64 = 0.005;

/// What is compared around a click's target, in the screenshot's pixels to each side: about a
/// line of text and a few words.
const TARGET_REACH: (i32, i32) = (40, 14);
/// A line of text that moved away changes 15% of it or more; a caret about 1%.
const TARGET_SHARE: f64 = 0.08;

fn target(img: &RgbImage, p: Point) -> RgbImage {
    let (rx, ry) = TARGET_REACH;
    let left = (p.x - rx).clamp(0, img.width() as i32) as u32;
    let top = (p.y - ry).clamp(0, img.height() as i32) as u32;
    let right = (p.x + rx).clamp(0, img.width() as i32) as u32;
    let bottom = (p.y + ry).clamp(0, img.height() as i32) as u32;
    image::imageops::crop_imm(img, left, top, right - left, bottom - top).to_image()
}

/// The whole screen, for comparing it with itself after a while.
pub struct Picture(RgbImage);

/// A file selected instead of another in a small Finder window changes about 1%.
const PICTURE_SHARE: f64 = 0.002;

impl Picture {
    pub fn same(&self, other: &Picture) -> bool {
        self.0.dimensions() == other.0.dimensions()
            && changed_share(&self.0, &other.0) < PICTURE_SHARE
    }
}

/// How many times a moving screen is looked at before giving up.
const REST_LOOKS: usize = 4;
/// A caret, in logical points: at most this wide, and between these heights.
const CARET_WIDTH: f64 = 3.0;
const CARET_HEIGHT: std::ops::RangeInclusive<f64> = 8.0..=48.0;

/// Outside the front window: as much as a clock changes, and never more than this many pixels,
/// however large the desktop.
const ELSEWHERE_SHARE: f64 = 0.002;
const ELSEWHERE_MOST: f64 = 4096.0;

/// Where a blinking caret can be: what has the keys, when the platform says.
#[derive(Debug, Clone, Copy)]
enum Caret {
    Anywhere,
    In([i32; 4]),
    Nowhere,
}

/// The screen and the front window on it, compared more strictly than a [`Picture`]: "Pay 10" and
/// "Pay 90" differ by some fifty pixels, and the grey of a selected line by a shade.
pub struct Rest {
    picture: RgbImage,
    /// Left, top, right, bottom in the picture of the windows that count; none counts all of it.
    windows: Vec<[i32; 4]>,
    caret: Caret,
    /// Pixels to a logical point.
    scale: f64,
}

impl Rest {
    /// What is no longer the same, if anything is but a blinking caret. In the windows that count
    /// every pixel must be equal; a clock in a panel is outside them.
    pub fn changed(&self, before: &Rest) -> Option<&'static str> {
        if self.windows != before.windows {
            return Some("the window in front is not where it was");
        }
        if self.picture.dimensions() != before.picture.dimensions() {
            return Some("the screen has another size");
        }
        let inside = |x: u32, y: u32| {
            let at = [x as i32, y as i32, x as i32 + 1, y as i32 + 1];
            self.windows.is_empty() || self.windows.iter().any(|w| within(at, *w))
        };
        let (mut n, mut elsewhere) = (0, 0);
        // Left, top, right, bottom of all that changed, the last two outside.
        let mut at = [i32::MAX, i32::MAX, 0, 0];
        let pixels = self.picture.enumerate_pixels();
        for ((x, y, p), q) in pixels
            .zip(before.picture.pixels())
            .filter(|((_, _, p), q)| p != q)
        {
            if inside(x, y) {
                n += 1;
                let (x, y) = (x as i32, y as i32);
                at = [
                    at[0].min(x),
                    at[1].min(y),
                    at[2].max(x + 1),
                    at[3].max(y + 1),
                ];
            } else if moved(p, q) {
                elsewhere += 1;
            }
        }
        let all = f64::from(self.picture.width()) * f64::from(self.picture.height());
        if f64::from(elsewhere) > (all * ELSEWHERE_SHARE).min(ELSEWHERE_MOST) {
            return Some("the screen looks different");
        }
        if n == 0 {
            return None;
        }
        let (w, h) = (f64::from(at[2] - at[0]), f64::from(at[3] - at[1]));
        // A full bar: the strokes of most letters leave gaps.
        let bar = w <= CARET_WIDTH * self.scale
            && CARET_HEIGHT.contains(&(h / self.scale))
            && f64::from(n) >= 0.8 * w * h;
        let there = |c: &Caret| match c {
            Caret::Anywhere => true,
            Caret::In(area) => within(at, *area),
            Caret::Nowhere => false,
        };
        let caret = bar && there(&self.caret) && there(&before.caret);
        (!caret).then_some("something in the window in front looks different")
    }
}

/// Whether a rectangle is all inside another one.
fn within(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3]
}

pub struct Patch(RgbImage);

impl Patch {
    pub fn differs(&self, other: &Patch) -> bool {
        self.0.dimensions() != other.0.dimensions()
            || changed_share(&self.0, &other.0) > PATCH_SHARE
    }
}

/// Whether a pixel's colour moved by more than a little: 24 on any channel, above JPEG noise.
fn moved(p: &image::Rgb<u8>, q: &image::Rgb<u8>) -> bool {
    p.0.iter().zip(q.0.iter()).any(|(x, y)| x.abs_diff(*y) > 24)
}

/// The share of pixels that [`moved`] between two images of the same size.
fn changed_share(a: &RgbImage, b: &RgbImage) -> f64 {
    let n = a.pixels().len().max(1);
    let changed = a
        .pixels()
        .zip(b.pixels())
        .filter(|(p, q)| moved(p, q))
        .count();
    changed as f64 / n as f64
}

fn encode(img: &RgbImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    let (raw, w, h, color) = (
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgb8,
    );
    match format {
        // Speed over size: the image goes to a model, not to disk.
        ImageFormat::Png => {
            PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, PngFilter::Adaptive)
                .write_image(raw, w, h, color)?
        }
        ImageFormat::Jpeg => {
            JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY).write_image(raw, w, h, color)?
        }
    }
    Ok(buf.into_inner())
}

fn ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::TEST_OS;

    #[test]
    fn a_caret_is_still_a_flying_icon_is_not() {
        let base = RgbImage::from_pixel(1280, 800, image::Rgb([240, 240, 240]));
        assert_eq!(changed_share(&base, &base), 0.0);
        let mut caret = base.clone();
        for y in 300..318 {
            for x in 400..402 {
                caret.put_pixel(x, y, image::Rgb([0, 0, 0]));
            }
        }
        assert!(changed_share(&base, &caret) < STILL_SHARE);
        let mut icon = base.clone();
        for y in 300..350 {
            for x in 400..450 {
                icon.put_pixel(x, y, image::Rgb([30, 120, 220]));
            }
        }
        assert!(changed_share(&base, &icon) > STILL_SHARE);
    }

    #[test]
    fn at_rest_a_caret_may_blink_and_nothing_else_may_change() {
        const FRONT: [i32; 4] = [100, 100, 900, 700];
        const INK: image::Rgb<u8> = image::Rgb([0, 0, 0]);
        let rest = |windows: &[[i32; 4]], caret, scale, marks: &[([u32; 4], u8)]| {
            let mut img = RgbImage::from_pixel(1280, 800, image::Rgb([240, 240, 240]));
            for ([x, y, w, h], ink) in marks {
                for (x, y) in (*y..y + h).flat_map(|y| (*x..x + w).map(move |x| (x, y))) {
                    img.put_pixel(x, y, image::Rgb([*ink; 3]));
                }
            }
            Rest {
                picture: img,
                windows: windows.to_vec(),
                caret,
                scale,
            }
        };
        let with = |caret, scale, marks: &[[u32; 4]]| {
            let marks: Vec<_> = marks.iter().map(|m| (*m, 0)).collect();
            rest(&[FRONT], caret, scale, &marks)
                .changed(&rest(&[FRONT], caret, scale, &[]))
                .is_some()
        };
        let changed = |scale, marks: &[[u32; 4]]| with(Caret::Anywhere, scale, marks);
        assert!(!changed(1.0, &[]));
        assert!(!changed(1.0, &[[400, 300, 1, 17]]));
        assert!(!changed(2.0, &[[400, 300, 4, 34]]));
        // A 1 that becomes a 7 on a display twice as dense, a full stop, two carets apart.
        assert!(changed(1.0, &[[400, 300, 6, 2], [403, 302, 2, 8]]));
        assert!(changed(2.0, &[[400, 300, 5, 1], [403, 301, 1, 17]]));
        assert!(changed(1.0, &[[400, 300, 2, 2]]));
        assert!(changed(1.0, &[[400, 300, 1, 17], [500, 300, 1, 17]]));
        // A caret is in what has the keys: a bar elsewhere marks another line of a list.
        let field = Caret::In([390, 290, 600, 320]);
        assert!(!with(field, 1.0, &[[400, 300, 1, 17]]));
        assert!(with(field, 1.0, &[[400, 330, 1, 17]]));
        assert!(with(Caret::Nowhere, 1.0, &[[400, 300, 1, 17]]));
        // The pale grey of a selected line, a shade away from the white.
        let any = Caret::Anywhere;
        let still = rest(&[FRONT], any, 1.0, &[]);
        let pale = rest(&[FRONT], any, 1.0, &[([300, 300, 200, 20], 232)]);
        assert!(pale.changed(&still).is_some());
        // The clock of a panel, outside the window; the same without knowing where the window is.
        let clock = [([1200, 780, 30, 10], 0)];
        assert!(!changed(1.0, &[clock[0].0]));
        let nowhere = |marks| rest(&[], any, 1.0, marks);
        assert!(nowhere(&clock).changed(&nowhere(&[])).is_some());
        // The window behind a dialog counts as well.
        let dialog = |marks| rest(&[FRONT, [1100, 700, 1280, 800]], any, 1.0, marks);
        assert!(dialog(&clock).changed(&dialog(&[])).is_some());
        // A notification that covers more than a clock, and a window that moved.
        assert!(changed(1.0, &[[950, 20, 300, 60]]));
        let moved = rest(&[[101, 100, 901, 700]], any, 1.0, &[]);
        assert!(moved.changed(&still).is_some());
        // On four displays a share of 0.2% would be a message of 200 by 90.
        let desk = |marked: bool| {
            let mut img = RgbImage::from_pixel(3840, 2400, image::Rgb([240, 240, 240]));
            for (x, y) in (0..90).flat_map(|y| (0..100).map(move |x| (x, y))) {
                if marked {
                    img.put_pixel(2000 + x, 1000 + y, INK);
                }
            }
            Rest {
                picture: img,
                windows: vec![FRONT],
                caret: any,
                scale: 1.0,
            }
        };
        assert!(desk(true).changed(&desk(false)).is_some());
    }

    #[test]
    fn the_menu_bar_is_left_out_of_the_comparison() {
        let geo = || Geometry {
            origin: (0.0, 0.0),
            logical: (1600.0, 1000.0),
            model: (1280, 800),
            displays: Vec::new(),
        };
        let base = RgbImage::from_pixel(1280, 800, image::Rgb([90, 140, 200]));
        let paint = |rows: std::ops::Range<u32>| {
            let mut img = base.clone();
            for y in rows {
                for x in 900..1000 {
                    img.put_pixel(x, y, image::Rgb([150, 60, 230]));
                }
            }
            without_top_strips(30.0, (geo(), img))
        };
        let clean = without_top_strips(30.0, (geo(), base.clone()));
        // The recording indicator, inside the 24 model rows of the menu bar.
        assert_eq!(changed_share(&clean, &paint(2..22)), 0.0);
        // The same just below it counts.
        assert!(changed_share(&clean, &paint(30..50)) > CHANGE_SHARE);
    }

    #[test]
    fn model_size_keeps_aspect() {
        assert_eq!(model_size((1728.0, 1117.0), 1280), (1280, 827));
        assert_eq!(model_size((1024.0, 768.0), 1280), (1024, 768));
    }

    /// The user's desk on 2026-12-19: an iPad (Sidecar) as the main display, the Mac's own
    /// screen above it.
    fn mac_above_ipad() -> Vec<Display> {
        let d = |name: &str, x, y, width, height, main| Display {
            name: name.into(),
            x,
            y,
            width,
            height,
            main,
        };
        vec![
            d("built-in display", -352.0, -1329.0, 2056.0, 1329.0, false),
            d("external display 1", 0.0, 0.0, 1389.0, 970.0, true),
        ]
    }

    #[test]
    fn several_displays_make_one_desktop_with_one_coordinate_space() {
        let geo = desktop(mac_above_ipad(), 1280).unwrap();
        assert_eq!(geo.origin, (-352.0, -1329.0));
        assert_eq!(geo.logical, (2056.0, 2299.0));
        assert_eq!(geo.model, (1145, 1280));
        // The screenshot's corner is the Mac's top-left corner, above the main display.
        assert_eq!(to_logical(&geo, Point::new(0, 0)), (-352.0, -1329.0));
        // The main display's corner, and back.
        let p = to_model(&geo, 0.0, 0.0);
        assert_eq!(p, Point::new(196, 740));
        let (x, y) = to_logical(&geo, p);
        assert!(x.abs() <= 2.0 && y.abs() <= 2.0, "{x} {y}");
        // One display: no desktop, the main display as before.
        assert!(desktop(mac_above_ipad()[1..].to_vec(), 1280).is_none());
    }

    #[test]
    fn the_model_is_told_where_each_display_sits() {
        let geo = desktop(mac_above_ipad(), 1280).unwrap();
        let text = describe(&TEST_OS, &geo);
        assert!(text.contains("shows 2 displays"), "{text}");
        assert!(
            text.contains("- built-in display (above the main display): x 0 to 1144, y 0 to 739"),
            "{text}"
        );
        assert!(
            text.contains("- external display 1 (the main display, with the taskbar): x 196 to"),
            "{text}"
        );
        let mut ds = mac_above_ipad();
        ds[0].y = 970.0;
        let geo = desktop(ds, 1280).unwrap();
        assert!(describe(&TEST_OS, &geo).contains("built-in display (below the main display)"));
    }

    #[test]
    fn formats_encode_and_parse() {
        let img = RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 4, y as u8 * 5, 128]));
        let png = encode(&img, ImageFormat::Png).unwrap();
        let jpg = encode(&img, ImageFormat::Jpeg).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
        assert_eq!("JPG".parse::<ImageFormat>(), Ok(ImageFormat::Jpeg));
        assert_eq!("png".parse::<ImageFormat>(), Ok(ImageFormat::Png));
        assert!("webp".parse::<ImageFormat>().is_err());
    }
}
