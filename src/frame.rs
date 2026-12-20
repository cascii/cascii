//! In-memory single-image conversion.
//!
//! Everything in this module works on bytes and decoded images only — no filesystem, no
//! subprocesses, no threads — so it compiles and runs on any target, including
//! `wasm32-unknown-unknown` (build the crate with `default-features = false`).

use anyhow::{bail, ensure, Context, Result};
use std::borrow::Cow;
use image::{DynamicImage, RgbImage};

use crate::cell_filter::luminance_rgb;
use crate::{CellColorMode, ConversionOptions};

/// Trailing payload flag bits.
///
/// Stored as the first byte of the optional extension area that follows the legacy `8 + w*h*4` block. Each bit announces an optional payload that
/// follows in a fixed order (lowest bit = earliest payload). Adding a new payload is a forward-compatible change as long as the new bit is appended.
pub(crate) const CFRAME_EXT_FLAG_HAS_BG: u8 = 0b0000_0001;

/// A single converted ASCII frame held in memory.
pub struct ImageFrame {
    /// The ASCII text, rows separated by `\n`
    pub text: String,
    /// Width in characters
    pub width: u32,
    /// Height in characters (rows)
    pub height: u32,
    /// Flat RGB color data, 3 bytes per character, row-major
    pub rgb: Vec<u8>,
}

impl ImageFrame {
    /// Validate manually constructed frames before encoding.
    pub fn try_cframe_bytes(&self) -> Result<Vec<u8>> {
        try_encode_cframe(self.width, self.height, &self.text, &self.rgb, None)
    }

    /// Encode this frame as `.cframe` bytes (foreground colors only).
    pub fn cframe_bytes(&self) -> Vec<u8> {
        encode_cframe(self.width, self.height, &self.text, &self.rgb, None)
    }
}

/// Convert encoded image bytes (PNG or JPEG) into an in-memory ASCII frame.
pub fn image_bytes_to_frame(bytes: &[u8], options: &ConversionOptions) -> Result<ImageFrame> {
    let image = image::load_from_memory(bytes).context("decoding image bytes")?;
    image_to_frame(&image, options)
}

/// Decode once and generate every requested size in memory, including on WASM.
/// This has the same foreground-only capability as image_to_frame.
pub fn image_bytes_to_frames(bytes: &[u8], options: &ConversionOptions, sizes: &crate::multisize::ColumnSizes) -> Result<Vec<ImageFrame>> {
    let image = image::load_from_memory(bytes).context("decoding image bytes")?;
    if options.cell_color_mode != CellColorMode::ForegroundOnly {
        bail!("in-memory conversion supports only CellColorMode::ForegroundOnly");
    }
    ensure!(options.font_ratio.is_finite() && options.font_ratio > 0. && validate_ramp(options.ascii_chars.as_bytes()).is_ok(), "invalid font ratio or printable ASCII ramp");
    let rgb = image.into_rgb8();
    sizes.values().iter().map(|&columns| {
        let (text, width, height, rgb) = rgb_image_to_ascii_with_colors(Cow::Borrowed(&rgb), options.font_ratio, options.luminance, Some(columns), options.ascii_chars.as_bytes())?;
        Ok(ImageFrame {text, width, height, rgb})
    }).collect()
}

/// Convert an already-decoded image into an in-memory ASCII frame.
///
/// Only `CellColorMode::ForegroundOnly` is supported here; the background-fitting modes live in the filesystem pipeline.
pub fn image_to_frame(image: &DynamicImage, options: &ConversionOptions) -> Result<ImageFrame> {
    if options.cell_color_mode != CellColorMode::ForegroundOnly {
        bail!("in-memory conversion supports only CellColorMode::ForegroundOnly");
    }
    validate_ramp(options.ascii_chars.as_bytes())?;
    let source = match image.as_rgb8() {
        Some(rgb) => Cow::Borrowed(rgb),
        None => Cow::Owned(image.to_rgb8()),
    };
    let (text, width, height, rgb) = rgb_image_to_ascii_with_colors(source, options.font_ratio, options.luminance, options.columns, options.ascii_chars.as_bytes())?;
    Ok(ImageFrame {text, width, height, rgb})
}

pub(crate) fn validate_ramp(ramp: &[u8]) -> Result<()> {
    ensure!(!ramp.is_empty(), "ascii_chars must not be empty");
    ensure!(ramp.iter().all(|b| (32..=126).contains(b)), "character ramp must contain printable ASCII");
    Ok(())
}

// Check the same f32 rounding that determines output bytes, including when
// columns are inherited from an already scaled video frame.
pub(crate) fn grid((width, height): (u32, u32), columns: Option<u32>, ratio: f32, limit: u64) -> Result<(u32, u32)> {
    ensure!(width > 0 && height > 0 && columns != Some(0), "grid dimensions must be positive");
    ensure!(ratio.is_finite() && ratio > 0., "font ratio must be finite and positive");
    let rows = match columns {
        Some(cols) => height as f32 / width as f32 * cols as f32 * ratio,
        None => height as f32 * ratio,
    }.round().max(1.) as u32;
    let cols = columns.unwrap_or(width);
    ensure!(u64::from(cols) * u64::from(rows) <= limit, "requested grid is too large");
    Ok((cols, rows))
}

pub(crate) fn rgb_image_to_ascii_with_colors(img: Cow<'_, RgbImage>, font_ratio: f32, threshold: u8, columns: Option<u32>, ascii_chars: &[u8]) -> Result<(String, u32, u32, Vec<u8>)> {
    validate_ramp(ascii_chars)?;
    let (target_w, target_h) = grid(img.dimensions(), columns, font_ratio, crate::multisize::MAX_FRAME_CELLS)?;
    let img = if img.dimensions() == (target_w, target_h) {
        img.into_owned()
    } else {
        image::imageops::resize(&*img, target_w, target_h, image::imageops::FilterType::Triangle)
    };
    let (w, h) = img.dimensions();
    let rgb_data = img.into_raw();
    let mut out = String::with_capacity((w as usize + 1) * (h as usize));
    for row in rgb_data.chunks_exact(w as usize * 3) {
        for px in row.as_chunks::<3>().0 {
            let l = luminance_rgb(px[0], px[1], px[2]);
            out.push(char_for(l, threshold, ascii_chars));
        }
        out.push('\n');
    }
    Ok((out, w, h, rgb_data))
}

pub(crate) fn char_for(luma: u8, threshold: u8, ascii_chars: &[u8]) -> char {
    if luma < threshold {
        return ' ';
    }

    let scale = ascii_chars.len() - 1;
    let luma = usize::from(luma - threshold);
    let range = usize::from((255 - threshold).max(1));
    let idx = match luma.checked_mul(scale) {
        Some(product) => product / range,
        None => (luma as u128 * scale as u128 / range as u128) as usize,
    };
    ascii_chars[idx] as char
}

/// Encode the combined binary format (.cframe): text + color in one buffer.
///
/// Layout:
/// 1. Header (8 bytes): `width: u32 LE` + `height: u32 LE`
/// 2. Body (`width * height * 4` bytes): `char: u8 + r: u8 + g: u8 + b: u8` per cell, row-major
/// 3. Optional extension area:
///    - `flags: u8` — bit 0 (`CFRAME_EXT_FLAG_HAS_BG`) announces a background payload
///    - if `flags & HAS_BG`: `width * height * 3` bytes of background RGB, row-major
///
/// Older readers that don't know about the extension still parse the body correctly and ignore the trailing bytes. New readers detect the extension
/// by looking past the legacy body for the `flags` byte instead of inferring payload presence from total file length.
pub(crate) fn encode_cframe(width: u32, height: u32, ascii_content: &str, rgb_data: &[u8], bg_rgb_data: Option<&[u8]>) -> Vec<u8> {
    try_encode_cframe(width, height, ascii_content, rgb_data, bg_rgb_data).expect("invalid ImageFrame, use try_cframe_bytes for untrusted frames")
}

pub(crate) fn try_encode_cframe(width: u32, height: u32, ascii_content: &str, rgb_data: &[u8], bg_rgb_data: Option<&[u8]>) -> Result<Vec<u8>> {
    ensure!(width > 0 && height > 0, "cframe dimensions must be non-zero");
    let cells = (width as usize).checked_mul(height as usize).context("cframe dimension overflow")?;
    let bytes = cells.checked_mul(3).context("cframe color length overflow")?;
    ensure!(rgb_data.len() == bytes, "invalid foreground payload: expected {} bytes, got {}", bytes, rgb_data.len());
    if let Some(bg) = bg_rgb_data {
        ensure!(bg.len() == bytes, "invalid background payload: expected {} bytes, got {}", bytes, bg.len());
    }
    let mut rows = 0usize;
    for line in ascii_content.lines() {
        ensure!(line.len() == width as usize && line.is_ascii() && !line.contains('\r'), "invalid ASCII row dimensions or glyphs");
        rows += 1;
    }
    ensure!(rows == height as usize, "invalid ASCII row count");
    let size = cells.checked_mul(4).and_then(|n| n.checked_add(8))
        .and_then(|n| n.checked_add(bg_rgb_data.map_or(0, |bg| bg.len() + 1))).context("cframe length overflow")?;
    let mut output = Vec::new();
    output.try_reserve_exact(size)?;
    output.extend_from_slice(&width.to_le_bytes());
    output.extend_from_slice(&height.to_le_bytes());

    for (char_idx, byte) in ascii_content.lines().flat_map(str::bytes).enumerate() {
        let rgb_offset = char_idx * 3;
        output.extend_from_slice(&[byte, rgb_data[rgb_offset], rgb_data[rgb_offset + 1], rgb_data[rgb_offset + 2]]);
    }
    if let Some(bg_rgb_data) = bg_rgb_data {
        output.push(CFRAME_EXT_FLAG_HAS_BG);
        output.extend_from_slice(bg_rgb_data);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OutputMode;

    fn gradient_image(width: u32, height: u32) -> DynamicImage {
        let mut img = RgbImage::new(width, height);
        for (x, _y, pixel) in img.enumerate_pixels_mut() {
            let value = ((x * 255) / width.max(1)) as u8;
            *pixel = image::Rgb([value, value, value]);
        }
        DynamicImage::ImageRgb8(img)
    }

    fn options() -> ConversionOptions {
        ConversionOptions {columns: Some(8), font_ratio: 1.0, ..ConversionOptions::default()}
    }

    #[test]
    fn rejects_bad_grids_and_payloads() {
        let image = DynamicImage::new_rgb8(1, 1);
        for ratio in [0., f32::NAN, f32::INFINITY, f32::MAX] {
            assert!(image_to_frame(&image, &ConversionOptions {font_ratio: ratio, ..Default::default()}).is_err());
        }
        let mut frame = ImageFrame {width: 2, height: 1, text: "AB\r\n".into(), rgb: vec![0; 6]};
        assert_eq!(frame.try_cframe_bytes().unwrap().len(), 16);
        frame.rgb.pop();
        assert!(frame.try_cframe_bytes().is_err());
        frame.width = u32::MAX;
        frame.height = u32::MAX;
        assert!(frame.try_cframe_bytes().is_err());
    }

    #[test]
    fn test_char_for_thresholds() {
        let chars = b" .:#";
        assert_eq!(char_for(0, 10, chars), ' ');
        assert_eq!(char_for(9, 10, chars), ' ');
        assert_eq!(char_for(255, 10, chars), '#');
    }

    #[test]
    fn test_image_to_frame_dimensions_and_payloads() {
        let frame = image_to_frame(&gradient_image(16, 16), &options()).expect("conversion should succeed");
        assert_eq!(frame.width, 8);
        assert_eq!(frame.height, 8);
        assert_eq!(frame.text.lines().count(), 8);
        assert!(frame.text.lines().all(|line| line.chars().count() == 8));
        assert_eq!(frame.rgb.len(), 8 * 8 * 3);
    }

    #[test]
    fn test_cframe_bytes_layout() {
        let frame = image_to_frame(&gradient_image(16, 16), &options()).expect("conversion should succeed");
        let bytes = frame.cframe_bytes();
        assert_eq!(bytes.len(), 8 + 8 * 8 * 4);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 8);
    }

    #[test]
    fn test_image_bytes_to_frame_decodes_png() {
        let mut png = Vec::new();
        gradient_image(16, 16).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("png encoding should succeed");
        let frame = image_bytes_to_frame(&png, &options()).expect("conversion should succeed");
        assert_eq!((frame.width, frame.height), (8, 8));
    }

    #[test]
    fn multiple_in_memory_sizes_match_independent_conversions() {
        let image = gradient_image(32, 20);
        let mut png = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let sizes = "55,58,61,67,73,80".parse::<crate::multisize::ColumnSizes>().unwrap();
        let frames = image_bytes_to_frames(&png, &options(), &sizes).unwrap();
        for (frame, &columns) in frames.iter().zip(sizes.values()) {
            let mut single = options();
            single.columns = Some(columns);
            let expected = image_to_frame(&image, &single).unwrap();
            assert_eq!(frame.width, columns);
            assert_eq!(frame.text, expected.text);
            assert_eq!(frame.cframe_bytes(), expected.cframe_bytes());
        }
        let mut invalid = options();
        invalid.font_ratio = f32::NAN;
        assert!(image_bytes_to_frames(&png, &invalid, &sizes).is_err());
        invalid = options();
        invalid.ascii_chars = "é".to_string();
        assert!(image_bytes_to_frames(&png, &invalid, &sizes).is_err());
    }

    #[test]
    fn test_image_to_frame_rejects_background_modes() {
        let unsupported = ConversionOptions {cell_color_mode: crate::CellColorMode::FitForegroundBackground, output_mode: OutputMode::ColorOnly, ..options()};
        assert!(image_to_frame(&gradient_image(4, 4), &unsupported).is_err());
    }

    #[test]
    fn test_encode_cframe_with_background_extension() {
        let bytes = encode_cframe(2, 1, "ab\n", &[1, 2, 3, 4, 5, 6], Some(&[7, 8, 9, 10, 11, 12]));
        assert_eq!(bytes.len(), 8 + 2 * 4 + 1 + 6);
        assert_eq!(bytes[8..12], [b'a', 1, 2, 3]);
        assert_eq!(bytes[16], CFRAME_EXT_FLAG_HAS_BG);
    }
}
