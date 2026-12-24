//! The displays and their pictures, without the apps that are kept out.

use std::collections::HashMap;
use std::ffi::c_void;

use anyhow::{Context, Result, anyhow};
use core_foundation::array::CFArray;
use core_graphics::display::CGDisplay;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::image::CGImage;
use core_graphics::window::{
    create_image_from_array, kCGWindowImageDefault, kCGWindowListOptionOnScreenOnly,
};
use image::RgbaImage;
use mydive_core::platform::Display;

use super::apps::app_path_of_pid;
use super::kept_out::KeptOut;
use super::window_list::windows;

pub fn size() -> Result<(f64, f64)> {
    let b = CGDisplay::main().bounds();
    Ok((b.size.width, b.size.height))
}

pub fn displays() -> Vec<Display> {
    let Ok(ids) = CGDisplay::active_displays() else {
        return Vec::new();
    };
    let mut external = 0;
    ids.into_iter()
        .map(|id| {
            let d = CGDisplay::new(id);
            let b = d.bounds();
            // Core Graphics has no display names off the main thread: built-in, or a number.
            let name = if d.is_builtin() {
                "built-in display".to_string()
            } else {
                external += 1;
                format!("external display {external}")
            };
            Display {
                name,
                x: b.origin.x,
                y: b.origin.y,
                width: b.size.width,
                height: b.size.height,
                main: d.is_main(),
            }
        })
        .collect()
}

pub fn capture_area(out: &KeptOut, x: f64, y: f64, width: f64, height: f64) -> Result<RgbaImage> {
    let bounds = CGRect::new(&CGPoint::new(x, y), &CGSize::new(width, height));
    capture_windows(out, bounds, false)
        .ok_or_else(|| anyhow!("screen capture failed (Screen Recording permission?)"))
}

/// The main display; the faster plain capture when nothing has to stay out of it.
pub fn capture(out: &KeptOut) -> Result<RgbaImage> {
    if let Some(image) = capture_windows(out, CGDisplay::main().bounds(), true) {
        return Ok(image);
    }
    let monitors =
        xcap::Monitor::all().context("cannot list displays (Screen Recording permission?)")?;
    let main = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| anyhow!("no display found"))?;
    main.capture_image()
        .context("screen capture failed (Screen Recording permission?)")
}

/// The windows in `bounds` (global points) without those of the apps kept out: the model does not
/// need them, and they show the user's own chat or shell. With `only_if_hiding`, `None` when none
/// of them is on screen: the caller takes the faster capture.
fn capture_windows(out: &KeptOut, bounds: CGRect, only_if_hiding: bool) -> Option<RgbaImage> {
    let mut hidden_pid: HashMap<i32, bool> = HashMap::new();
    let mut keep: Vec<*const c_void> = Vec::new();
    let mut dropped = false;
    for w in windows(kCGWindowListOptionOnScreenOnly)? {
        let (Some(pid), Some(id)) = (w.int("kCGWindowOwnerPID"), w.int("kCGWindowNumber")) else {
            continue;
        };
        let pid = pid as i32;
        let hide = *hidden_pid
            .entry(pid)
            .or_insert_with(|| out.covers(pid, app_path_of_pid(pid).as_deref()));
        if hide {
            dropped = true;
        } else {
            // A CFArray of window ids holds the numbers themselves, not pointers.
            keep.push(id as usize as *const c_void);
        }
    }
    if only_if_hiding && !dropped {
        return None;
    }
    let image =
        create_image_from_array(bounds, CFArray::from_copyable(&keep), kCGWindowImageDefault)?;
    rgba_of(&image)
}

/// A CGImage in the window server's BGRA layout as RGBA, dropping each row's padding.
fn rgba_of(image: &CGImage) -> Option<RgbaImage> {
    let (w, h, row) = (image.width(), image.height(), image.bytes_per_row());
    if image.bits_per_pixel() != 32 || row < w * 4 {
        return None;
    }
    let data = image.data();
    let bytes = data.bytes();
    let mut buf = Vec::with_capacity(w * h * 4);
    for line in bytes.chunks_exact(row).take(h) {
        for px in line[..w * 4].chunks_exact(4) {
            buf.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    RgbaImage::from_raw(w as u32, h as u32, buf)
}
