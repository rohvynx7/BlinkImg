//! Puts the first picture on screen with GDI, which is ready long before the
//! GPU device is. Direct2D takes over a moment later.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::*;

use crate::decode::Image;
use crate::gfx::{BACKGROUND, client_size};
use crate::view::View;

/// Returns `false` for pictures that need rotating; those wait for the GPU.
pub fn paint(window: HWND, image: &Image) -> bool {
    let Some(frame) = image.frames.first() else {
        return false;
    };
    if image.orientation != 1 {
        return false;
    }
    let (width, height) = client_size(window);
    let source = (image.source.0 as f32, image.source.1 as f32);
    let (x, y, w, h) = View::default().rect(source, (width as f32, height as f32));
    let (x, y, w, h) = (x as i32, y as i32, w.round() as i32, h.round() as i32);

    // Negative height: the rows run top to bottom.
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: image.size.0 as i32,
            biHeight: -(image.size.1 as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // GDI wants 0x00BBGGRR.
    let [_, r, g, b] = BACKGROUND.to_be_bytes();
    let color = windows::Win32::Foundation::COLORREF(u32::from_le_bytes([r, g, b, 0]));
    unsafe {
        let dc = GetDC(Some(window));
        let brush = CreateSolidBrush(color);
        let all = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        // Leave the picture's area alone so it never flashes dark.
        let _ = ExcludeClipRect(dc, x, y, x + w, y + h);
        FillRect(dc, &all, brush);
        SelectClipRgn(dc, None);
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            x,
            y,
            w,
            h,
            0,
            0,
            image.size.0 as i32,
            image.size.1 as i32,
            Some(frame.pixels.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        let _ = DeleteObject(brush.into());
        ReleaseDC(Some(window), dc);
    }
    true
}
