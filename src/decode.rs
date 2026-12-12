//! Decoding through the Windows Imaging Component, which covers every format
//! we care about without bundling codecs.

use std::path::Path;

use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{Interface, PCWSTR, Result, w};

use crate::files::wide;

/// Upper bound for the composed frames of one animation.
const ANIMATION_BUDGET: u64 = 256 * 1024 * 1024;

pub struct Frame {
    /// Premultiplied BGRA.
    pub pixels: Vec<u8>,
    pub delay_ms: u32,
}

pub struct Image {
    /// Size of the file's picture before orientation is applied.
    pub source: (u32, u32),
    /// Size of the decoded buffers, which may be smaller than `source`.
    pub size: (u32, u32),
    /// EXIF orientation, 1 to 8.
    pub orientation: u16,
    pub frames: Vec<Frame>,
}

pub struct Decoder {
    factory: IWICImagingFactory,
}

fn fit_within(w: u32, h: u32, max: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= max {
        return (w, h);
    }
    let scale = |v: u32| ((v as u64 * max as u64 / long as u64) as u32).max(1);
    (scale(w), scale(h))
}

fn size_of(source: &IWICBitmapSource) -> Result<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe { source.GetSize(&mut w, &mut h)? };
    Ok((w, h))
}

fn query(reader: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut value = PROPVARIANT::default();
        reader.GetMetadataByName(name, &mut value).ok()?;
        let number = u32::try_from(&value).ok();
        let _ = PropVariantClear(&mut value);
        number
    }
}

fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return 1;
    };
    // JPEG keeps the tag inside APP1, TIFF at the top level. The HEIF codec
    // already rotates for us and matches neither.
    query(&reader, w!("/app1/ifd/{ushort=274}"))
        .or_else(|| query(&reader, w!("/ifd/{ushort=274}")))
        .filter(|o| (1..=8).contains(o))
        .map_or(1, |o| o as u16)
}

impl Decoder {
    pub fn new() -> Result<Self> {
        let factory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self { factory })
    }

    fn open(&self, path: &Path) -> Result<IWICBitmapDecoder> {
        let path = wide(path);
        unsafe {
            self.factory.CreateDecoderFromFilename(
                PCWSTR(path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
    }

    /// Scales before converting, which lets the JPEG codec skip most of the
    /// work when the target is small.
    fn pixels(&self, source: &IWICBitmapSource, (w, h): (u32, u32)) -> Result<Vec<u8>> {
        unsafe {
            let source = if size_of(source)? == (w, h) {
                source.clone()
            } else {
                let scaler = self.factory.CreateBitmapScaler()?;
                scaler.Initialize(source, w, h, WICBitmapInterpolationModeFant)?;
                scaler.cast()?
            };
            let converter = self.factory.CreateFormatConverter()?;
            converter.Initialize(
                &source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            let stride = w * 4;
            let mut out = vec![0; stride as usize * h as usize];
            converter.CopyPixels(std::ptr::null(), stride, &mut out)?;
            Ok(out)
        }
    }

    /// The camera's embedded thumbnail, if it is large enough and not letterboxed.
    fn thumbnail(frame: &IWICBitmapFrameDecode, (w, h): (u32, u32)) -> Option<IWICBitmapSource> {
        let thumb = unsafe { frame.GetThumbnail() }.ok()?;
        let (tw, th) = size_of(&thumb).ok()?;
        let same_shape = (tw as f32 / th as f32 / (w as f32 / h as f32) - 1.0).abs() < 0.02;
        (same_shape && tw.max(th) >= 160).then_some(thumb)
    }

    /// Has the codec itself shrink the picture while reading it, which for
    /// JPEG skips most of the decoding. `None` if it cannot.
    fn reduced(&self, frame: &IWICBitmapFrameDecode, max: u32) -> Option<IWICBitmapSource> {
        let codec: IWICBitmapSourceTransform = frame.cast().ok()?;
        let full = size_of(&frame.cast().ok()?).ok()?;
        let (mut w, mut h) = fit_within(full.0, full.1, max);
        unsafe {
            codec.GetClosestSize(&mut w, &mut h).ok()?;
            if w >= full.0 {
                return None;
            }
            let mut format = GUID_WICPixelFormat24bppBGR;
            codec.GetClosestPixelFormat(&mut format).ok()?;
            if format != GUID_WICPixelFormat24bppBGR {
                return None;
            }
            let stride = (w * 3).next_multiple_of(4);
            let mut pixels = vec![0; stride as usize * h as usize];
            codec
                .CopyPixels(
                    std::ptr::null(),
                    w,
                    h,
                    &format,
                    WICBitmapTransformRotate0,
                    stride,
                    &mut pixels,
                )
                .ok()?;
            let bitmap = self
                .factory
                .CreateBitmapFromMemory(w, h, &format, stride, &pixels)
                .ok()?;
            bitmap.cast().ok()
        }
    }

    /// A small first look, no larger than `max` on its long side.
    pub fn preview(&self, path: &Path, max: u32) -> Result<Image> {
        let frame = unsafe { self.open(path)?.GetFrame(0)? };
        let full: IWICBitmapSource = frame.cast()?;
        let source = size_of(&full)?;
        let from = Self::thumbnail(&frame, source)
            .or_else(|| self.reduced(&frame, max))
            .unwrap_or(full);
        let (w, h) = size_of(&from)?;
        let size = fit_within(w, h, max);
        Ok(Image {
            source,
            size,
            orientation: orientation(&frame),
            frames: vec![Frame {
                pixels: self.pixels(&from, size)?,
                delay_ms: 0,
            }],
        })
    }

    /// The whole picture, shrunk only if the GPU could not hold it.
    pub fn full(&self, path: &Path, max: u32) -> Result<Image> {
        let decoder = self.open(path)?;
        let count = unsafe { decoder.GetFrameCount()? };
        if count > 1
            && unsafe { decoder.GetContainerFormat()? } == GUID_ContainerFormatGif
            && let Some(animation) = self.animation(&decoder, count, max)?
        {
            return Ok(animation);
        }
        let frame = unsafe { decoder.GetFrame(0)? };
        let from: IWICBitmapSource = frame.cast()?;
        let source = size_of(&from)?;
        let size = fit_within(source.0, source.1, max);
        Ok(Image {
            source,
            size,
            orientation: orientation(&frame),
            frames: vec![Frame {
                pixels: self.pixels(&from, size)?,
                delay_ms: 0,
            }],
        })
    }

    /// Composes GIF frames onto the logical screen. Returns `None` when the
    /// result would be too large, so the caller shows a still instead.
    fn animation(
        &self,
        decoder: &IWICBitmapDecoder,
        count: u32,
        max: u32,
    ) -> Result<Option<Image>> {
        let screen = unsafe { decoder.GetMetadataQueryReader()? };
        let (Some(width), Some(height)) = (
            query(&screen, w!("/logscrdesc/Width")),
            query(&screen, w!("/logscrdesc/Height")),
        ) else {
            return Ok(None);
        };
        let bytes = width as u64 * height as u64 * 4;
        if width > max || height > max || bytes == 0 || bytes * count as u64 > ANIMATION_BUDGET {
            return Ok(None);
        }

        let mut canvas = vec![0u8; bytes as usize];
        let mut frames = Vec::with_capacity(count as usize);
        for i in 0..count {
            let frame = unsafe { decoder.GetFrame(i)? };
            let meta = unsafe { frame.GetMetadataQueryReader()? };
            let left = query(&meta, w!("/imgdesc/Left")).unwrap_or(0);
            let top = query(&meta, w!("/imgdesc/Top")).unwrap_or(0);
            let delay = query(&meta, w!("/grctlext/Delay")).unwrap_or(0);
            let disposal = query(&meta, w!("/grctlext/Disposal")).unwrap_or(0);

            let source: IWICBitmapSource = frame.cast()?;
            let (w, h) = size_of(&source)?;
            let patch = self.pixels(&source, (w, h))?;
            let previous = (disposal == 3).then(|| canvas.clone());

            let visible_w = w.min(width.saturating_sub(left)) as usize;
            let visible_h = h.min(height.saturating_sub(top)) as usize;
            let row = |y: usize| ((top as usize + y) * width as usize + left as usize) * 4;
            for y in 0..visible_h {
                let from = &patch[y * w as usize * 4..][..visible_w * 4];
                let to = &mut canvas[row(y)..][..visible_w * 4];
                for (to, from) in to
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(from.as_chunks::<4>().0)
                {
                    if from[3] != 0 {
                        to.copy_from_slice(from);
                    }
                }
            }

            frames.push(Frame {
                pixels: canvas.clone(),
                // Browsers treat near-zero delays as 100 ms; so do we.
                delay_ms: if delay < 2 { 100 } else { delay * 10 },
            });

            match disposal {
                2 => {
                    for y in 0..visible_h {
                        canvas[row(y)..][..visible_w * 4].fill(0);
                    }
                }
                3 => canvas = previous.unwrap_or(canvas),
                _ => {}
            }
        }

        Ok(Some(Image {
            source: (width, height),
            size: (width, height),
            orientation: 1,
            frames,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_within_keeps_aspect_and_never_grows() {
        assert_eq!(fit_within(4000, 3000, 256), (256, 192));
        assert_eq!(fit_within(100, 50, 256), (100, 50));
        assert_eq!(fit_within(10000, 1, 256), (256, 1));
    }
}
