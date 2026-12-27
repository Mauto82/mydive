//! The displays and their pictures, with the windows of the apps that are kept out painted over.

use anyhow::{Context, Result, bail};
use image::RgbaImage;
use mydive_core::platform::Display;
use mydive_core::region::{Rect, Shown, to_cover};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder};

use super::kept_out::KeptOut;
use super::x::x;
use super::{apps, window_list};

/// What a window that must stay out is painted with.
const COVER: [u8; 4] = [128, 128, 128, 255];

struct Monitor {
    name: String,
    rect: Rect,
    primary: bool,
}

/// The displays in the server's coordinates; the whole screen when it cannot tell them apart.
fn monitors() -> Result<Vec<Monitor>> {
    let x = x()?;
    let reply = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok());
    let mut out: Vec<Monitor> = Vec::new();
    for m in reply.into_iter().flat_map(|r| r.monitors) {
        let (left, top) = (m.x as i32, m.y as i32);
        let rect = Rect::new(left, top, left + m.width as i32, top + m.height as i32);
        // Two that show the same thing are one.
        if !rect.is_empty() && !out.iter().any(|o| o.rect == rect) {
            out.push(Monitor {
                name: x.atom_name(m.name),
                rect,
                primary: m.primary,
            });
        }
    }
    if out.is_empty() {
        let g = x.conn.get_geometry(x.root)?.reply()?;
        out.push(Monitor {
            name: "screen".into(),
            rect: Rect::new(0, 0, g.width as i32, g.height as i32),
            primary: true,
        });
    }
    // Without a primary one the main display is the first.
    if !out.iter().any(|m| m.primary) {
        out[0].primary = true;
    }
    Ok(out)
}

fn main_display() -> Result<Rect> {
    let monitors = monitors()?;
    let main = monitors.iter().find(|m| m.primary);
    Ok(main.context("no display found")?.rect)
}

/// The main display's corner in the server's coordinates, where the core's begin.
pub fn origin() -> (f64, f64) {
    main_display().map_or((0.0, 0.0), |r| (r.left as f64, r.top as f64))
}

pub fn size() -> Result<(f64, f64)> {
    let r = main_display()?;
    Ok(((r.right - r.left) as f64, (r.bottom - r.top) as f64))
}

pub fn displays() -> Vec<Display> {
    let (ox, oy) = origin();
    monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| Display {
            name: m.name,
            x: m.rect.left as f64 - ox,
            y: m.rect.top as f64 - oy,
            width: (m.rect.right - m.rect.left) as f64,
            height: (m.rect.bottom - m.rect.top) as f64,
            main: m.primary,
        })
        .collect()
}

/// An area in the server's coordinates.
pub fn capture_area(out: &KeptOut, area: Rect) -> Result<RgbaImage> {
    // Before and after: a window that moves or opens in between is covered in both places.
    let mut cover = to_cover(&shown(out));
    let mut img = pixels(&area)?;
    cover.extend(to_cover(&shown(out)));
    for r in cover {
        let r = r.intersect(&area);
        for py in r.top..r.bottom {
            for px in r.left..r.right {
                let at = ((px - area.left) as u32, (py - area.top) as u32);
                img.put_pixel(at.0, at.1, image::Rgba(COVER));
            }
        }
    }
    Ok(img)
}

fn shown(out: &KeptOut) -> Vec<Shown> {
    window_list::on_screen()
        .into_iter()
        .filter_map(|(top, client)| {
            Some(Shown {
                rect: window_list::rect_of(top)?,
                // One whose app cannot be read stays in: it cannot be told from any other.
                kept_out: apps::identity(client).is_some_and(|a| out.covers(&a)),
                opaque: window_list::is_opaque(top),
            })
        })
        .collect()
}

/// The root's pixels, black where the area leaves the screen: the server refuses a picture of
/// more than it has.
fn pixels(area: &Rect) -> Result<RgbaImage> {
    let x = x()?;
    let g = x.conn.get_geometry(x.root)?.reply()?;
    let on = area.intersect(&Rect::new(0, 0, g.width as i32, g.height as i32));
    if area.is_empty() {
        bail!("an empty area to capture");
    }
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let mut img = RgbaImage::from_pixel(width as u32, height as u32, image::Rgba([0, 0, 0, 255]));
    if on.is_empty() {
        return Ok(img);
    }
    if x.conn.setup().image_byte_order != ImageOrder::LSB_FIRST || !matches!(g.depth, 24 | 32) {
        bail!(
            "myDive reads screens with 24 bits per pixel, and this one has {}: set the display to \
             24",
            g.depth
        );
    }
    let (w, h) = ((on.right - on.left) as usize, (on.bottom - on.top) as usize);
    let shot = x
        .conn
        .get_image(
            ImageFormat::Z_PIXMAP,
            x.root,
            on.left as i16,
            on.top as i16,
            w as u16,
            h as u16,
            u32::MAX,
        )?
        .reply()
        .context("the X server gave no picture of the screen")?;
    if shot.data.len() < w * h * 4 {
        bail!("the X server gave a picture with too few pixels");
    }
    let (dx, dy) = ((on.left - area.left) as usize, (on.top - area.top) as usize);
    let stride = width as usize * 4;
    let buf: &mut [u8] = &mut img;
    for row in 0..h {
        let from = &shot.data[row * w * 4..(row + 1) * w * 4];
        let start = (row + dy) * stride + dx * 4;
        let to = &mut buf[start..start + w * 4];
        for (s, d) in from
            .as_chunks::<4>()
            .0
            .iter()
            .zip(to.as_chunks_mut::<4>().0)
        {
            // Blue first, and a byte that means nothing.
            *d = [s[2], s[1], s[0], 255];
        }
    }
    Ok(img)
}
