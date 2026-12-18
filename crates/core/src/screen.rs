//! Screenshots in *model space*.
//!
//! Three coordinate spaces exist:
//!   physical pixels (Retina, e.g. 3456x2234) -> what the platform captures
//!   logical points  (e.g. 1728x1117)         -> what the platform clicks
//!   model space     (e.g. 1280x827)          -> what the model sees and answers in
//! Everything outside this module and the platform talks in model space.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, bail};
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageEncoder, RgbImage};

use crate::action::Point;
use crate::platform::Platform;

#[derive(Clone)]
pub struct Shot {
    pub png: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub capture_ms: f64,
}

impl std::fmt::Debug for Shot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Shot({}x{}, {} bytes)",
            self.width,
            self.height,
            self.png.len()
        )
    }
}

pub struct Screen {
    platform: Arc<dyn Platform>,
    pub logical: (f64, f64),
    pub model: (u32, u32),
}

impl Screen {
    /// `max_long_edge` 1280 worked best in the spike: smaller images lose small text.
    pub fn new(platform: Arc<dyn Platform>, max_long_edge: u32) -> Result<Self> {
        let logical = platform.screen_size()?;
        Ok(Self {
            platform,
            logical,
            model: model_size(logical, max_long_edge),
        })
    }

    pub fn to_logical(&self, p: Point) -> (f64, f64) {
        let x = (p.x.clamp(0, self.model.0 as i32 - 1)) as f64;
        let y = (p.y.clamp(0, self.model.1 as i32 - 1)) as f64;
        (
            (x * self.logical.0 / self.model.0 as f64).round(),
            (y * self.logical.1 / self.model.1 as f64).round(),
        )
    }

    pub fn to_model(&self, lx: f64, ly: f64) -> Point {
        Point::new(
            (lx * self.model.0 as f64 / self.logical.0).round() as i32,
            (ly * self.model.1 as f64 / self.logical.1).round() as i32,
        )
    }

    pub fn capture(&self) -> Result<Shot> {
        let t0 = Instant::now();
        let img = DynamicImage::ImageRgba8(self.platform.capture()?).to_rgb8();
        let img = image::imageops::resize(&img, self.model.0, self.model.1, FilterType::Triangle);
        let png = encode(&img)?;
        Ok(Shot {
            png: Arc::new(png),
            width: self.model.0,
            height: self.model.1,
            capture_ms: ms(t0),
        })
    }

    /// `[x0, y0, x1, y1]` in model space, returned at full resolution and scaled down to fit
    /// the model-space frame (the computer-use toolset's zoom contract).
    pub fn zoom(&self, region: [i32; 4]) -> Result<Shot> {
        let t0 = Instant::now();
        let img = DynamicImage::ImageRgba8(self.platform.capture()?).to_rgb8();
        let (sx, sy) = (
            img.width() as f64 / self.model.0 as f64,
            img.height() as f64 / self.model.1 as f64,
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
        let scale = (self.model.0 as f64 / crop.width() as f64)
            .min(self.model.1 as f64 / crop.height() as f64)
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
            png: Arc::new(encode(&crop)?),
            width: w,
            height: h,
            capture_ms: ms(t0),
        })
    }
}

pub fn model_size(logical: (f64, f64), max_long_edge: u32) -> (u32, u32) {
    let scale = (max_long_edge as f64 / logical.0.max(logical.1)).min(1.0);
    (
        (logical.0 * scale).round() as u32,
        (logical.1 * scale).round() as u32,
    )
}

fn encode(img: &RgbImage) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    // Speed over size: the image goes to a model, not to disk.
    PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, PngFilter::Adaptive)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )?;
    Ok(buf.into_inner())
}

fn ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_size_keeps_aspect() {
        assert_eq!(model_size((1728.0, 1117.0), 1280), (1280, 827));
        assert_eq!(model_size((1024.0, 768.0), 1280), (1024, 768));
    }
}
