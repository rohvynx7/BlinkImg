//! Thin layer over Direct2D. All coordinates are physical pixels.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, Result, w};
use windows_numerics::Matrix3x2;

pub const BACKGROUND: u32 = 0x121316;
pub const TILE: u32 = 0x1c1e23;
pub const ACCENT: u32 = 0xffc43d;
pub const TEXT: u32 = 0x9a9da6;

/// Left, top, width, height.
pub type Rect = (f32, f32, f32, f32);

fn color(rgb: u32) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.0,
    }
}

fn rect((x, y, w, h): Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

pub fn client_size(window: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut r) };
    (
        (r.right - r.left).max(1) as u32,
        (r.bottom - r.top).max(1) as u32,
    )
}

struct Target {
    window: ID2D1HwndRenderTarget,
    context: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
}

pub struct Gfx {
    factory: ID2D1Factory1,
    write: IDWriteFactory,
    window: HWND,
    target: Option<Target>,
    text: IDWriteTextFormat,
}

fn text_format(write: &IDWriteFactory, scale: f32) -> Result<IDWriteTextFormat> {
    unsafe {
        let format = write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            14.0 * scale,
            w!("en-us"),
        )?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        Ok(format)
    }
}

impl Gfx {
    pub fn new(window: HWND, scale: f32) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = text_format(&write, scale)?;
            let mut gfx = Self {
                factory,
                write,
                window,
                target: None,
                text,
            };
            gfx.target()?;
            Ok(gfx)
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if let Ok(text) = text_format(&self.write, scale) {
            self.text = text;
        }
    }

    fn target(&mut self) -> Result<&Target> {
        if self.target.is_none() {
            let (width, height) = client_size(self.window);
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let window_properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.window,
                pixelSize: D2D_SIZE_U { width, height },
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            unsafe {
                let window = self
                    .factory
                    .CreateHwndRenderTarget(&properties, &window_properties)?;
                let context = window.cast()?;
                let brush = window.CreateSolidColorBrush(&color(TEXT), None)?;
                self.target = Some(Target {
                    window,
                    context,
                    brush,
                });
            }
        }
        Ok(self.target.as_ref().unwrap())
    }

    pub fn bitmap(&mut self, (width, height): (u32, u32), pixels: &[u8]) -> Result<ID2D1Bitmap> {
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let target = self.target()?;
        unsafe {
            target.window.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(pixels.as_ptr().cast()),
                width * 4,
                &properties,
            )
        }
    }

    /// Returns `false` if the device was lost, in which case every bitmap made
    /// so far is dead and the caller has to load them again.
    pub fn draw(&mut self, paint: impl FnOnce(&Canvas)) -> bool {
        let (width, height) = client_size(self.window);
        let text = self.text.clone();
        let Ok(target) = self.target() else {
            return true;
        };
        let result = unsafe {
            let current = target.window.GetPixelSize();
            if (current.width, current.height) != (width, height) {
                let _ = target.window.Resize(&D2D_SIZE_U { width, height });
            }
            target.window.BeginDraw();
            target.window.Clear(Some(&color(BACKGROUND)));
            paint(&Canvas {
                target,
                text: &text,
            });
            target.window.EndDraw(None, None)
        };
        if result.is_err() {
            self.target = None;
            return false;
        }
        true
    }
}

pub struct Canvas<'a> {
    target: &'a Target,
    text: &'a IDWriteTextFormat,
}

impl Canvas<'_> {
    /// Draws `bitmap` so that it covers `area` after applying an EXIF orientation.
    pub fn image(&self, bitmap: &ID2D1Bitmap, area: Rect, orientation: u16) {
        let (x, y, w, h) = area;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (m11, m12, m21, m22) = match orientation {
            2 => (-1.0, 0.0, 0.0, 1.0),
            3 => (-1.0, 0.0, 0.0, -1.0),
            4 => (1.0, 0.0, 0.0, -1.0),
            5 => (0.0, 1.0, 1.0, 0.0),
            6 => (0.0, 1.0, -1.0, 0.0),
            7 => (0.0, -1.0, -1.0, 0.0),
            8 => (0.0, -1.0, 1.0, 0.0),
            _ => (1.0, 0.0, 0.0, 1.0),
        };
        let (dw, dh) = if orientation >= 5 { (h, w) } else { (w, h) };
        let destination = rect((-dw / 2.0, -dh / 2.0, dw, dh));
        unsafe {
            let shrink = dw / bitmap.GetPixelSize().width as f32;
            let mode = if shrink < 0.999 {
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
            } else if shrink >= 4.0 {
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
            } else {
                D2D1_INTERPOLATION_MODE_LINEAR
            };
            let transform = Matrix3x2 {
                m11,
                m12,
                m21,
                m22,
                m31: cx,
                m32: cy,
            };
            self.target.window.SetTransform(&transform);
            self.target
                .context
                .DrawBitmap(bitmap, Some(&destination), 1.0, mode, None, None);
            self.target.window.SetTransform(&Matrix3x2::identity());
        }
    }

    pub fn fill(&self, area: Rect, rgb: u32) {
        unsafe {
            self.target.brush.SetColor(&color(rgb));
            self.target
                .window
                .FillRectangle(&rect(area), &self.target.brush);
        }
    }

    pub fn outline(&self, area: Rect, rgb: u32, width: f32) {
        unsafe {
            self.target.brush.SetColor(&color(rgb));
            self.target
                .window
                .DrawRectangle(&rect(area), &self.target.brush, width, None);
        }
    }

    pub fn text(&self, area: Rect, message: &str) {
        let message: Vec<u16> = message.encode_utf16().collect();
        unsafe {
            self.target.brush.SetColor(&color(TEXT));
            self.target.window.DrawText(
                &message,
                self.text,
                &rect(area),
                &self.target.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}
