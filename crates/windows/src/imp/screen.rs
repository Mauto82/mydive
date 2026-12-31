//! The displays and their pictures, with the windows of the apps that are kept out painted over.

use anyhow::{Result, anyhow, bail};
use image::RgbaImage;
use mydive_core::platform::Display;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
    GetDIBits, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::core::BOOL;

use super::kept_out::KeptOut;
use super::own_windows::LeftOut;
use super::window_list;
use mydive_core::region::{Rect, Shown, to_cover};

/// What a window that must stay out is painted with.
const COVER: [u8; 4] = [128, 128, 128, 255];

pub fn size() -> Result<(f64, f64)> {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    if w <= 0 || h <= 0 {
        bail!("no display found");
    }
    Ok((w as f64, h as f64))
}

unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    // SAFETY: list is the Vec that monitors passed, alive for the whole enumeration.
    unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(m) };
    true.into()
}

pub fn monitors() -> Vec<HMONITOR> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&raw mut monitors as isize),
        )
    };
    monitors
}

pub fn displays() -> Vec<Display> {
    let mut out = Vec::new();
    for m in monitors() {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
            continue;
        }
        let r = info.rcMonitor;
        out.push(Display {
            name: format!("display {}", out.len() + 1),
            x: r.left as f64,
            y: r.top as f64,
            width: (r.right - r.left) as f64,
            height: (r.bottom - r.top) as f64,
            main: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    out
}

pub fn capture_area(out: &KeptOut, x: f64, y: f64, width: f64, height: f64) -> Result<RgbaImage> {
    let area = Rect::new(
        x.round() as i32,
        y.round() as i32,
        (x + width).round() as i32,
        (y + height).round() as i32,
    );
    let own = LeftOut::now();
    // Before and after: a window that moves or opens in between is covered in both places.
    let mut cover = to_cover(&shown(out, &own));
    let mut img = pixels(&area)?;
    cover.extend(to_cover(&shown(out, &own)));
    drop(own);
    for r in cover {
        let r = r.intersect(&area);
        for py in r.top..r.bottom {
            for px in r.left..r.right {
                img.put_pixel(
                    (px - area.left) as u32,
                    (py - area.top) as u32,
                    image::Rgba(COVER),
                );
            }
        }
    }
    Ok(img)
}

fn shown(out: &KeptOut, own: &LeftOut) -> Vec<Shown> {
    let window = |h: HWND| {
        // One whose program cannot be read stays in: it cannot be told from any other.
        let kept_out = window_list::app_of(h).is_some_and(|exe| out.covers(&exe));
        Some(Shown {
            rect: window_list::rect_of(h, kept_out)?,
            kept_out,
            opaque: window_list::is_opaque(h),
        })
    };
    window_list::on_screen()
        .into_iter()
        .filter(|h| !own.has(*h))
        .filter_map(window)
        .collect()
}

fn pixels(area: &Rect) -> Result<RgbaImage> {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if w <= 0 || h <= 0 {
        bail!("nothing to capture: {w}x{h}");
    }
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every object made here is released here, and buf holds w * h pixels of 4 bytes.
    let (copied, lines) = unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bitmap.into());
        let copied = BitBlt(
            mem,
            0,
            0,
            w,
            h,
            Some(screen),
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        );
        SelectObject(mem, old);
        let lines = GetDIBits(
            mem,
            bitmap,
            0,
            h as u32,
            Some(buf.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        (copied, lines)
    };
    copied.map_err(|e| anyhow!("screen capture failed (is the session locked?): {e}"))?;
    if lines != h {
        bail!("screen capture gave {lines} of {h} lines");
    }
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    RgbaImage::from_raw(w as u32, h as u32, buf).ok_or_else(|| anyhow!("screen capture size"))
}
