use std::ptr::null_mut;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
// Keep all GDI handles on the capture thread. The DIB owns the pixel memory.
pub(super) fn desktop() -> Option<Vec<u8>> {
    unsafe {
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let scale = (1280. / sw as f32).min(720. / sh as f32).min(1.);
        let (w, h) = ((sw as f32 * scale) as i32, (sh as f32 * scale) as i32);
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let dib = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut pixels = Vec::with_capacity((w * h * 3) as usize);
        if !dc.is_null() && !dib.is_null() && !bits.is_null() {
            let old = SelectObject(dc, dib);
            SetStretchBltMode(dc, HALFTONE);
            if StretchBlt(dc, 0, 0, w, h, screen, 0, 0, sw, sh, SRCCOPY | CAPTUREBLT) != 0 {
                GdiFlush();
                let buf = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
                for p in buf.as_chunks::<4>().0 {
                    pixels.extend_from_slice(&[p[2], p[1], p[0]]);
                }
            }
            SelectObject(dc, old);
        }
        DeleteObject(dib);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if pixels.is_empty() {
            return None;
        }
        let mut data = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 74)
            .encode(&pixels, w as u32, h as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
        Some(data)
    }
}
