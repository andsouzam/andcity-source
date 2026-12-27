//! The page's pictures, one an achievement, and what lies behind them: built into the program (`build.rs`, from a folder outside the
//! repository) or read from Darner's folder (`%LOCALAPPDATA%\darner\Achievements\icons\<number>.png`, `background.png` beside it). Windows
//! decodes them. (Darner's `achievements/icons.rs`, GPL-3.0-or-later.)

use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/achievement_icons.rs"));

/// Pixels a side, as decoded.
pub(super) const SIZE: u32 = crate::panels::awards::ICON_SIDE;

/// The pictures, by index (id - 1): built in first, then the folder.
pub(super) fn load() -> Vec<Option<Vec<u8>>> {
    let folder = super::file().map(|f| f.with_file_name("icons"));
    let mut found = 0;
    let icons: Vec<Option<Vec<u8>>> = (0..super::WORTH.len())
        .map(|i| {
            let picture = EMBEDDED[i].and_then(|bytes| decode(Source::Bytes(bytes)).ok()).or_else(|| {
                let path = folder.as_ref()?.join(format!("{}.png", i + 1));
                path.is_file().then(|| decode(Source::File(&path)).ok()).flatten()
            });
            found += usize::from(picture.is_some());
            picture
        })
        .collect();
    tracing::info!("achievements: {found} pictures, {} of them built in", EMBEDDED.iter().flatten().count());
    icons
}

/// The page's background, as width, height and BGR pixels: built in first, then the file.
pub(super) fn background() -> Option<(u32, u32, Vec<u8>)> {
    let picture = EMBEDDED_BACKGROUND.and_then(|bytes| decode_sized(Source::Bytes(bytes), None).ok()).or_else(|| {
        let path = super::file()?.with_file_name("background.png");
        path.is_file().then(|| decode_sized(Source::File(&path), None).ok()).flatten()
    });
    let Some((w, h, bgra)) = picture else {
        tracing::info!("achievements: no background picture (a gradient instead)");
        return None;
    };
    tracing::info!("achievements: a background of {w}x{h}");
    Some((w, h, bgra.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()))
}

enum Source<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}

/// Decodes an in-memory PNG/JPEG/BMP image into `(width, height, straight_alpha_bgra)`.
pub(crate) fn decode_bytes(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_sized(Source::Bytes(bytes), None).ok()
}

/// Decodes a disk image file and center-crops/scales it cleanly to `side x side` straight-alpha BGRA.
pub(crate) fn decode_file_square(path: &Path, side: u32) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
        IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::{Interface, PCWSTR};
    use std::os::windows::ffi::OsStrExt;
    if side == 0 || side > 4096 {
        return None;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: local WIC COM objects created and released on this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let to_pre = factory.CreateFormatConverter().ok()?;
        to_pre
            .Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)
            .ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let crop_side = w.min(h);
        if crop_side == 0 || w > 8192 || h > 8192 {
            return None;
        }
        let clipper = factory.CreateBitmapClipper().ok()?;
        let rect = windows::Win32::Graphics::Imaging::WICRect {
            X: ((w - crop_side) / 2) as i32,
            Y: ((h - crop_side) / 2) as i32,
            Width: crop_side as i32,
            Height: crop_side as i32,
        };
        clipper.Initialize(&to_pre, &rect).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&clipper, side, side, WICBitmapInterpolationModeFant).ok()?;
        let to_straight = factory.CreateFormatConverter().ok()?;
        to_straight
            .Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)
            .ok()?;
        let source: IWICBitmapSource = to_straight.cast().ok()?;
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        source.CopyPixels(std::ptr::null(), side * 4, &mut pixels).ok()?;
        Some(pixels)
    }
}

fn decode(source: Source<'_>) -> Result<Vec<u8>, windows::core::Error> {
    decode_sized(source, Some(SIZE)).map(|(_, _, px)| px)
}

/// Straight-alpha BGRA, scaled to `side` square when given, else at its own size
/// (at most 4096 a side).
fn decode_sized(source: Source<'_>, side: Option<u32>) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
        IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::{Interface, PCWSTR};
    // SAFETY: COM calls on this thread; the bytes and the path outlive the decoder,
    // which is dropped before they are.
    unsafe {
        // Already initialised another way is fine too.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = match source {
            Source::Bytes(bytes) => {
                let stream = factory.CreateStream()?;
                stream.InitializeFromMemory(bytes)?;
                factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            }
            Source::File(path) => {
                use std::os::windows::ffi::OsStrExt;
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                factory.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?
            }
        };
        let frame = decoder.GetFrame(0)?;
        // Scaled premultiplied, so edges do not pick up the colour behind clear pixels.
        let to_pre = factory.CreateFormatConverter()?;
        to_pre.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let (w, h) = side.map_or((w, h), |s| (s, s));
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG));
        }
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&to_pre, w, h, WICBitmapInterpolationModeFant)?;
        let to_straight = factory.CreateFormatConverter()?;
        to_straight.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)?;
        let source: IWICBitmapSource = to_straight.cast()?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        source.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok((w, h, pixels))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_manifest_has_a_slot_for_every_achievement() {
        assert_eq!(super::EMBEDDED.len(), super::super::WORTH.len());
    }

    #[test]
    fn a_picture_is_decoded_to_the_size_asked_for() {
        // Two texels, red and half clear blue.
        const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 14, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 66, 13, 0, 15, 122, 3, 126, 119, 233, 127, 151, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];
        let (w, h, px) = super::decode_sized(super::Source::Bytes(PNG), None).expect("decodes");
        assert_eq!((w, h, px), (2, 1, vec![0, 0, 255, 255, 255, 0, 0, 128]));
        assert_eq!(super::decode(super::Source::Bytes(PNG)).expect("decodes").len(), (super::SIZE * super::SIZE * 4) as usize);
        assert!(super::decode(super::Source::Bytes(b"no picture")).is_err());
    }

    #[test]
    fn a_built_in_picture_decodes_to_the_page_size() {
        for bytes in super::EMBEDDED.iter().flatten() {
            let px = super::decode(super::Source::Bytes(bytes)).expect("decodes");
            assert_eq!(px.len(), (super::SIZE * super::SIZE * 4) as usize);
        }
    }
}
