use anyhow::{anyhow, Context, Result};
use rayon::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::{background_fit_optimized, render, BgFitQuality, CancelToken, Cancelled, CellColorMode, OutputMode, Progress};

/// Intermediate representation of one converted ASCII frame
pub(crate) struct AsciiFrameData {
    /// The ASCII text (with newlines between rows)
    pub(crate) ascii_text: String,
    /// Width in characters
    pub(crate) width_chars: u32,
    /// Height in characters (rows)
    pub(crate) height_chars: u32,
    /// Flat RGB color data, 3 bytes per character, row-major
    pub(crate) rgb_colors: Vec<u8>,
    /// Optional per-cell background RGB data, 3 bytes per character, row-major
    pub(crate) bg_rgb_colors: Vec<u8>,
}

pub(crate) enum BackgroundAnalysisContext {
    Legacy(render::BackgroundAnalysisContext),
    Optimized(background_fit_optimized::OptimizedBackgroundAnalysisContext),
    #[cfg(all(feature = "metal", target_os = "macos"))]
    Metal(crate::background_fit_metal::MetalBackgroundContext),
}

pub(crate) fn decoded_image_to_frame(image: &image::RgbImage, options: &crate::ConversionOptions, columns: u32, analysis: Option<&BackgroundAnalysisContext>) -> Result<AsciiFrameData> {
    match analysis {
        None => {
            let (ascii_text, width_chars, height_chars, rgb_colors) = crate::frame::rgb_image_to_ascii_with_colors(image.clone(), options.font_ratio, options.luminance, Some(columns), options.ascii_chars.as_bytes());
            Ok(AsciiFrameData {ascii_text, width_chars, height_chars, rgb_colors, bg_rgb_colors: Vec::new()})
        }
        Some(BackgroundAnalysisContext::Legacy(context)) => render::fit_rgb_to_ascii_with_context(image.clone(), options.font_ratio, options.luminance, options.resolve_bg_threshold(), Some(columns), context),
        Some(BackgroundAnalysisContext::Optimized(context)) => background_fit_optimized::fit_rgb_to_ascii_with_context(image.clone(), options.font_ratio, options.luminance, options.resolve_bg_threshold(), Some(columns), context),
        #[cfg(all(feature = "metal", target_os = "macos"))]
        Some(BackgroundAnalysisContext::Metal(context)) => crate::background_fit_metal::fit_rgb_to_ascii_with_context(image.clone(), options.font_ratio, options.luminance, options.resolve_bg_threshold(), Some(columns), context),
    }
}

pub(crate) fn background_analysis_for_mode(ascii_chars: &[u8], cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality) -> Result<Option<BackgroundAnalysisContext>> {
    match cell_color_mode {
        CellColorMode::ForegroundOnly => Ok(None),
        CellColorMode::FitForegroundBackground => render::background_analysis_context(ascii_chars, bg_fit_quality).map(BackgroundAnalysisContext::Legacy).map(Some),
        CellColorMode::FitForegroundBackgroundOptimized => background_fit_optimized::background_analysis_context(ascii_chars, bg_fit_quality).map(BackgroundAnalysisContext::Optimized).map(Some),
        CellColorMode::FitForegroundBackgroundMetal => {
            #[cfg(all(feature = "metal", target_os = "macos"))]
            {crate::background_fit_metal::background_analysis_context(ascii_chars, bg_fit_quality).map(BackgroundAnalysisContext::Metal).map(Some)}
            #[cfg(not(all(feature = "metal", target_os = "macos")))]
            {Err(anyhow!("Metal fitting requires macOS and a build with --features metal"))}
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn image_to_ascii_frame_data(img_path: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, ascii_chars: &[u8], cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality) -> Result<AsciiFrameData> {
    let background_analysis = background_analysis_for_mode(ascii_chars, cell_color_mode, bg_fit_quality)?;
    image_to_ascii_frame_data_with_analysis(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality, background_analysis.as_ref())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn image_to_ascii_frame_data_with_analysis(img_path: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, ascii_chars: &[u8], cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, background_analysis: Option<&BackgroundAnalysisContext>) -> Result<AsciiFrameData> {
    match cell_color_mode {
        CellColorMode::ForegroundOnly => {
            let (ascii_text, width_chars, height_chars, rgb_colors) = image_to_ascii_with_colors(img_path, font_ratio, threshold, columns, ascii_chars)?;
            Ok(AsciiFrameData {ascii_text, width_chars, height_chars, rgb_colors, bg_rgb_colors: Vec::new()})
        }
        CellColorMode::FitForegroundBackground => match background_analysis {
            Some(BackgroundAnalysisContext::Legacy(background_analysis)) => render::fit_image_to_ascii_with_cell_backgrounds_with_context(img_path, font_ratio, threshold, bg_threshold, columns, background_analysis),
            None => render::fit_image_to_ascii_with_cell_backgrounds(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, bg_fit_quality),
            Some(_) => Err(anyhow!("legacy background mode received a mismatched analysis context")),
        },
        CellColorMode::FitForegroundBackgroundOptimized => match background_analysis {
            Some(BackgroundAnalysisContext::Optimized(background_analysis)) => background_fit_optimized::fit_image_to_ascii_with_cell_backgrounds_with_context(img_path, font_ratio, threshold, bg_threshold, columns, background_analysis),
            None => background_fit_optimized::fit_image_to_ascii_with_cell_backgrounds(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, bg_fit_quality),
            Some(_) => Err(anyhow!("optimized background mode received a mismatched analysis context")),
        },
        CellColorMode::FitForegroundBackgroundMetal => {
            #[cfg(all(feature = "metal", target_os = "macos"))]
            {
                if let Some(BackgroundAnalysisContext::Metal(context)) = background_analysis {
                    let image = image::open(img_path).with_context(|| format!("opening {}", img_path.display()))?.to_rgb8();
                    return crate::background_fit_metal::fit_rgb_to_ascii_with_context(image, font_ratio, threshold, bg_threshold, columns, context);
                }
            }
            if background_analysis.is_some() {
                return Err(anyhow!("Metal background mode received a mismatched analysis context"));
            }
            let analysis = background_analysis_for_mode(ascii_chars, cell_color_mode, bg_fit_quality)?;
            image_to_ascii_frame_data_with_analysis(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality, analysis.as_ref())
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_image_to_ascii(img_path: &Path, out_txt: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality) -> Result<()> {
    match output_mode {
        OutputMode::TextOnly => {
            let ascii_string = image_to_ascii_string(img_path, font_ratio, threshold, columns, ascii_chars)?;
            fs::write(out_txt, ascii_string).with_context(|| format!("writing {}", out_txt.display()))?;
        }
        OutputMode::ColorOnly => {
            let frame = image_to_ascii_frame_data(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality)?;
            let cframe_path = out_txt.with_extension("cframe");
            write_frame_cframe(&frame, &cframe_path, cell_color_mode)?;
        }
        OutputMode::TextAndColor => {
            let frame = image_to_ascii_frame_data(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality)?;
            fs::write(out_txt, &frame.ascii_text).with_context(|| format!("writing {}", out_txt.display()))?;
            let cframe_path = out_txt.with_extension("cframe");
            write_frame_cframe(&frame, &cframe_path, cell_color_mode)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn convert_image_to_ascii_with_analysis(img_path: &Path, out_txt: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, background_analysis: Option<&BackgroundAnalysisContext>) -> Result<()> {
    match output_mode {
        OutputMode::TextOnly => {
            let ascii_string = image_to_ascii_string(img_path, font_ratio, threshold, columns, ascii_chars)?;
            fs::write(out_txt, ascii_string).with_context(|| format!("writing {}", out_txt.display()))?;
        }
        OutputMode::ColorOnly => {
            let frame = image_to_ascii_frame_data_with_analysis(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality, background_analysis)?;
            let cframe_path = out_txt.with_extension("cframe");
            write_frame_cframe(&frame, &cframe_path, cell_color_mode)?;
        }
        OutputMode::TextAndColor => {
            let frame = image_to_ascii_frame_data_with_analysis(img_path, font_ratio, threshold, bg_threshold, columns, ascii_chars, cell_color_mode, bg_fit_quality, background_analysis)?;
            fs::write(out_txt, &frame.ascii_text).with_context(|| format!("writing {}", out_txt.display()))?;
            let cframe_path = out_txt.with_extension("cframe");
            write_frame_cframe(&frame, &cframe_path, cell_color_mode)?;
        }
    }
    Ok(())
}

fn write_frame_cframe(frame: &AsciiFrameData, path: &Path, cell_color_mode: CellColorMode) -> Result<()> {
    let background = if frame.bg_rgb_colors.is_empty() {None} else {Some(frame.bg_rgb_colors.as_slice())};
    if cell_color_mode == CellColorMode::FitForegroundBackgroundOptimized {
        write_cframe_binary_buffered(frame.width_chars, frame.height_chars, &frame.ascii_text, &frame.rgb_colors, background, path)
    } else {
        write_cframe_binary(frame.width_chars, frame.height_chars, &frame.ascii_text, &frame.rgb_colors, background, path)
    }
}

pub(crate) fn image_to_ascii_string(img_path: &Path, font_ratio: f32, threshold: u8, columns: Option<u32>, ascii_chars: &[u8]) -> Result<String> {
    let img = image::open(img_path).with_context(|| format!("opening {}", img_path.display()))?.to_rgb8();
    Ok(crate::frame::rgb_image_to_ascii_with_colors(img, font_ratio, threshold, columns, ascii_chars).0)
}

/// Returns (ascii_string, width, height, rgb_bytes)
/// rgb_bytes is a flat Vec<u8> with 3 bytes (R, G, B) per character, row-major order
pub(crate) fn image_to_ascii_with_colors(img_path: &Path, font_ratio: f32, threshold: u8, columns: Option<u32>, ascii_chars: &[u8]) -> Result<(String, u32, u32, Vec<u8>)> {
    let img = image::open(img_path).with_context(|| format!("opening {}", img_path.display()))?.to_rgb8();
    Ok(crate::frame::rgb_image_to_ascii_with_colors(img, font_ratio, threshold, columns, ascii_chars))
}

pub(crate) use crate::frame::CFRAME_EXT_FLAG_HAS_BG;

/// Which part of a `.cframe` cell should be erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CframeEraseLayer {
    /// Clear the glyph, foreground color, and background color.
    All,
    /// Clear only the glyph and foreground color, preserving any background payload.
    Text,
    /// Clear only the background payload, preserving glyphs and foreground colors.
    Background,
}

/// Combined binary format (.cframe): text + color in one file.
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
pub(crate) fn write_cframe_binary(width: u32, height: u32, ascii_content: &str, rgb_data: &[u8], bg_rgb_data: Option<&[u8]>, path: &Path) -> Result<()> {
    fs::write(path, crate::frame::encode_cframe(width, height, ascii_content, rgb_data, bg_rgb_data)).with_context(|| format!("writing cframe file {}", path.display()))
}

fn write_cframe_binary_buffered(width: u32, height: u32, ascii_content: &str, rgb_data: &[u8], bg_rgb_data: Option<&[u8]>, path: &Path) -> Result<()> {
    let cell_count = (width * height) as usize;
    if rgb_data.len() != cell_count * 3 {
        return Err(anyhow!("invalid foreground payload: expected {} bytes, got {}", cell_count * 3, rgb_data.len()));
    }
    if let Some(background) = bg_rgb_data {
        if background.len() != cell_count * 3 {
            return Err(anyhow!("invalid background payload: expected {} bytes, got {}", cell_count * 3, background.len()));
        }
    }

    let extension_size = bg_rgb_data.map_or(0, |background| 1 + background.len());
    let mut output = Vec::with_capacity(8 + cell_count * 4 + extension_size);
    output.extend_from_slice(&width.to_le_bytes());
    output.extend_from_slice(&height.to_le_bytes());

    let mut cell_index = 0usize;
    for byte in ascii_content.bytes().filter(|byte| *byte != b'\n') {
        if cell_index >= cell_count {
            return Err(anyhow!("ASCII payload contains more than {} cells", cell_count));
        }
        let color_offset = cell_index * 3;
        output.extend_from_slice(&[byte, rgb_data[color_offset], rgb_data[color_offset + 1], rgb_data[color_offset + 2]]);
        cell_index += 1;
    }
    if cell_index != cell_count {
        return Err(anyhow!("ASCII payload contains {} cells, expected {}", cell_index, cell_count));
    }
    if let Some(background) = bg_rgb_data {
        output.push(CFRAME_EXT_FLAG_HAS_BG);
        output.extend_from_slice(background);
    }
    fs::write(path, output).with_context(|| format!("writing cframe file {}", path.display()))
}

/// Read a .cframe binary file into AsciiFrameData.
///
/// Recognises both the legacy fg-only layout and the new extension area. For backward compatibility with `.cframe` files written by older builds that
/// appended the background payload **without** a leading flag byte, the reader also accepts an exact `width * height * 3` trailing block.
pub(crate) fn read_cframe_to_frame_data(path: &Path) -> Result<AsciiFrameData> {
    let data = fs::read(path).with_context(|| format!("reading cframe {}", path.display()))?;
    if data.len() < 8 {
        return Err(anyhow!("cframe file too small: {}", path.display()));
    }

    let width = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let height = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let expected_body = (width * height * 4) as usize;
    let cell_count = (width * height) as usize;

    if data.len() < 8 + expected_body {
        return Err(anyhow!("cframe file truncated: expected {} body bytes, got {} in {}", expected_body, data.len() - 8, path.display()));
    }

    let mut ascii_text = String::with_capacity((width as usize + 1) * height as usize);
    let mut rgb_colors = Vec::with_capacity((width * height * 3) as usize);
    let mut bg_rgb_colors = Vec::new();

    if width > 0 {
        for row in data[8..8 + expected_body].chunks_exact(width as usize * 4) {
            for cell in row.as_chunks::<4>().0 {
                ascii_text.push(cell[0] as char);
                rgb_colors.extend_from_slice(&cell[1..4]);
            }
            ascii_text.push('\n');
        }
    } else {
        for _ in 0..height {
            ascii_text.push('\n');
        }
    }

    let ext_offset = 8 + expected_body;
    let expected_bg_len = cell_count * 3;
    if data.len() > ext_offset {
        let trailing = data.len() - ext_offset;
        if trailing > expected_bg_len && (data[ext_offset] & CFRAME_EXT_FLAG_HAS_BG) != 0 {
            // New format: leading flag byte announces the bg payload.
            let bg_start = ext_offset + 1;
            bg_rgb_colors.extend_from_slice(&data[bg_start..bg_start + expected_bg_len]);
        } else if trailing == expected_bg_len {
            // Legacy bg-augmented format: exact bg-sized trailing block, no flag byte.
            bg_rgb_colors.extend_from_slice(&data[ext_offset..ext_offset + expected_bg_len]);
        }
    }

    Ok(AsciiFrameData {ascii_text, width_chars: width, height_chars: height, rgb_colors, bg_rgb_colors})
}

fn cframe_background_range(data: &[u8], body_end: usize, background_len: usize) -> Option<std::ops::Range<usize>> {
    let trailing = data.len().saturating_sub(body_end);
    if trailing > background_len && (data[body_end] & CFRAME_EXT_FLAG_HAS_BG) != 0 {
        let start = body_end + 1;
        Some(start..start + background_len)
    } else if trailing == background_len {
        Some(body_end..body_end + background_len)
    } else {
        None
    }
}

/// Erase selected cells in a raw `.cframe` payload while preserving unrelated channels. Returns `Ok(None)` when no selected cell changes the payload.
pub fn erase_cframe_cells(data: &[u8], cells: &[(usize, usize)], layer: CframeEraseLayer) -> Result<Option<Vec<u8>>> {
    if data.len() < 8 {
        return Err(anyhow!("cframe file too small"));
    }

    let width = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let height = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let cell_count = width.checked_mul(height).ok_or_else(|| anyhow!("cframe dimensions overflow"))?;
    let body_len = cell_count.checked_mul(4).ok_or_else(|| anyhow!("cframe body size overflow"))?;
    let body_end = 8usize.checked_add(body_len).ok_or_else(|| anyhow!("cframe body offset overflow"))?;
    if data.len() < body_end {
        return Err(anyhow!("cframe file truncated"));
    }

    let background_len = cell_count.checked_mul(3).ok_or_else(|| anyhow!("cframe background size overflow"))?;
    let background_range = cframe_background_range(data, body_end, background_len);
    if layer == CframeEraseLayer::Background && background_range.is_none() {
        return Ok(None);
    }

    let mut output = data.to_vec();
    let mut modified = false;

    for &(row, col) in cells {
        if row >= height || col >= width {
            continue;
        }

        let cell_index = row * width + col;
        if matches!(layer, CframeEraseLayer::All | CframeEraseLayer::Text) {
            let offset = 8 + cell_index * 4;
            if output[offset] != b' ' || output[offset + 1] != 0 || output[offset + 2] != 0 || output[offset + 3] != 0 {
                output[offset] = b' ';
                output[offset + 1] = 0;
                output[offset + 2] = 0;
                output[offset + 3] = 0;
                modified = true;
            }
        }

        if matches!(layer, CframeEraseLayer::All | CframeEraseLayer::Background) {
            if let Some(range) = background_range.as_ref() {
                let offset = range.start + cell_index * 3;
                if output[offset] != 0 || output[offset + 1] != 0 || output[offset + 2] != 0 {
                    output[offset] = 0;
                    output[offset + 1] = 0;
                    output[offset + 2] = 0;
                    modified = true;
                }
            }
        }
    }

    Ok(modified.then_some(output))
}

/// Read a .txt ASCII frame file into AsciiFrameData (white-on-black, no color)
pub(crate) fn read_txt_to_frame_data(path: &Path) -> Result<AsciiFrameData> {
    let content = fs::read_to_string(path).with_context(|| format!("reading txt frame {}", path.display()))?;
    let lines: Vec<&str> = content.lines().collect();

    if lines.is_empty() {
        return Err(anyhow!("empty frame file: {}", path.display()));
    }

    anyhow::ensure!(!lines[0].is_empty() && lines.iter().all(|line| line.len() == lines[0].len()), "inconsistent row dimensions in {}", path.display());
    let width = u32::try_from(lines[0].len())?;
    let height = u32::try_from(lines.len())?;

    // Rebuild with consistent newlines
    let ascii_text = lines.join("\n") + "\n";

    Ok(AsciiFrameData {ascii_text, width_chars: width, height_chars: height, rgb_colors: Vec::new(), /* empty = renderer uses white */ bg_rgb_colors: Vec::new()})
}


#[derive(Debug, PartialEq, Eq)]
struct DedupPlan {
    representatives: Vec<usize>,
    duplicates: Vec<(usize, usize)>,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

// Hashes all files in parallel without retaining their bytes; on a hash match the candidate and representative are
// re-read (page-cache hot from the hashing pass) to confirm byte equality before declaring a duplicate.
fn dedup_buckets(pngs: &[PathBuf]) -> DedupPlan {
    let hashes: Vec<Option<u64>> = pngs.par_iter().map(|path| fs::read(path).ok().map(|bytes| hash_bytes(&bytes))).collect();

    let mut representatives = Vec::new();
    let mut duplicates = Vec::new();
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();

    for (idx, hash) in hashes.into_iter().enumerate() {
        let Some(hash) = hash else {
            representatives.push(idx);
            continue;
        };
        let bucket = buckets.entry(hash).or_default();

        if let Some(rep_idx) = matching_representative(pngs, bucket, idx) {
            duplicates.push((idx, rep_idx));
        } else {
            representatives.push(idx);
            bucket.push(idx);
        }
    }

    DedupPlan { representatives, duplicates }
}

fn matching_representative(pngs: &[PathBuf], bucket: &[usize], idx: usize) -> Option<usize> {
    if bucket.is_empty() {
        return None;
    }
    let bytes = fs::read(&pngs[idx]).ok()?;
    bucket.iter().copied().find(|&rep_idx| fs::read(&pngs[rep_idx]).map(|rep_bytes| rep_bytes == bytes).unwrap_or(false))
}

fn outputs_for_stem(dst_dir: &Path, stem: &str, output_mode: &OutputMode) -> Vec<PathBuf> {
    match output_mode {
        OutputMode::TextOnly => vec![dst_dir.join(format!("{stem}.txt"))],
        OutputMode::ColorOnly => vec![dst_dir.join(format!("{stem}.cframe"))],
        OutputMode::TextAndColor => vec![dst_dir.join(format!("{stem}.txt")), dst_dir.join(format!("{stem}.cframe"))],
    }
}

fn file_stem_str(path: &Path) -> Result<&str> {
    path.file_stem().and_then(|s| s.to_str()).ok_or_else(|| anyhow!("bad file name"))
}

fn copy_duplicate_outputs(dst_dir: &Path, pngs: &[PathBuf], duplicate_idx: usize, representative_idx: usize, output_mode: &OutputMode) -> Result<()> {
    let duplicate_stem = file_stem_str(&pngs[duplicate_idx])?;
    let representative_stem = file_stem_str(&pngs[representative_idx])?;
    let representative_outputs = outputs_for_stem(dst_dir, representative_stem, output_mode);
    let duplicate_outputs = outputs_for_stem(dst_dir, duplicate_stem, output_mode);

    for (src, dst) in representative_outputs.iter().zip(duplicate_outputs.iter()) {
        fs::copy(src, dst).with_context(|| format!("copying duplicate output {} -> {}", src.display(), dst.display()))?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn convert_directory_parallel(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, cancel: Option<&CancelToken>) -> Result<usize> {
    convert_directory_parallel_with_progress(src_dir, dst_dir, font_ratio, threshold, bg_threshold, keep_images, ascii_chars, output_mode, cell_color_mode, bg_fit_quality, None::<fn(usize, usize)>, cancel)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_with_progress<F: Fn(usize, usize) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, progress_callback: Option<F>, cancel: Option<&CancelToken>) -> Result<usize> {
    convert_directory_parallel_with_progress_at_columns(src_dir, dst_dir, font_ratio, threshold, bg_threshold, None, keep_images, ascii_chars, output_mode, cell_color_mode, bg_fit_quality, progress_callback, cancel)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_optimized_with_progress<F: Fn(usize, usize) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: u32, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, bg_fit_quality: BgFitQuality, progress_callback: Option<F>, cancel: Option<&CancelToken>) -> Result<usize> {
    let _ = columns;
    convert_directory_parallel_with_progress_at_columns(src_dir, dst_dir, font_ratio, threshold, bg_threshold, None, keep_images, ascii_chars, output_mode, CellColorMode::FitForegroundBackgroundOptimized, bg_fit_quality, progress_callback, cancel)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_with_progress_at_columns<F: Fn(usize, usize) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, progress_callback: Option<F>, cancel: Option<&CancelToken>) -> Result<usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fs::create_dir_all(dst_dir)?;
    let mut pngs: Vec<PathBuf> = WalkDir::new(src_dir).min_depth(1).max_depth(1).into_iter().filter_map(|e| e.ok()).map(|e| e.into_path()).filter(|p| p.extension().map(|e| e == "png").unwrap_or(false)).collect();
    crate::sort_frames(&mut pngs);

    let total = pngs.len();
    let completed = Arc::new(AtomicUsize::new(0));
    let background_analysis = background_analysis_for_mode(ascii_chars, cell_color_mode, bg_fit_quality)?;
    let dedup_plan = dedup_buckets(&pngs);

    dedup_plan.representatives.par_iter().try_for_each(|&idx| -> Result<()> {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(Cancelled.into());
        }
        let img_path = &pngs[idx];
        let file_stem = file_stem_str(img_path)?;
        let out_txt = dst_dir.join(format!("{}.txt", file_stem));
        convert_image_to_ascii_with_analysis(img_path, &out_txt, font_ratio, threshold, bg_threshold, columns, ascii_chars, output_mode, cell_color_mode, bg_fit_quality, background_analysis.as_ref())?;

        // Update progress
        let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(ref callback) = progress_callback {
            callback(current, total);
        }

        Ok(())
    })?;

    dedup_plan.duplicates.par_iter().try_for_each(|&(duplicate_idx, representative_idx)| -> Result<()> {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(Cancelled.into());
        }
        copy_duplicate_outputs(dst_dir, &pngs, duplicate_idx, representative_idx, output_mode)?;

        let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(ref callback) = progress_callback {
            callback(current, total);
        }

        Ok(())
    })?;

    // Only the in-place extraction directory owns disposable intermediates.
    // A separate input directory contains caller-owned original images.
    if !keep_images && fs::canonicalize(src_dir)? == fs::canonicalize(dst_dir)? {
        for img_path in &pngs {
            fs::remove_file(img_path)?;
        }
    }

    Ok(total)
}

/// Internal function for directory conversion with detailed Progress reporting
#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_with_detailed_progress<F: Fn(Progress) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, progress_callback: &F, cancel: Option<&CancelToken>) -> Result<usize> {
    convert_directory_parallel_with_detailed_progress_at_columns(src_dir, dst_dir, font_ratio, threshold, bg_threshold, None, keep_images, ascii_chars, output_mode, cell_color_mode, bg_fit_quality, progress_callback, cancel)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_optimized_with_detailed_progress<F: Fn(Progress) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: u32, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, bg_fit_quality: BgFitQuality, progress_callback: &F, cancel: Option<&CancelToken>) -> Result<usize> {
    let _ = columns;
    convert_directory_parallel_with_detailed_progress_at_columns(src_dir, dst_dir, font_ratio, threshold, bg_threshold, None, keep_images, ascii_chars, output_mode, CellColorMode::FitForegroundBackgroundOptimized, bg_fit_quality, progress_callback, cancel)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_directory_parallel_with_detailed_progress_at_columns<F: Fn(Progress) + Send + Sync>(src_dir: &Path, dst_dir: &Path, font_ratio: f32, threshold: u8, bg_threshold: u8, columns: Option<u32>, keep_images: bool, ascii_chars: &[u8], output_mode: &OutputMode, cell_color_mode: CellColorMode, bg_fit_quality: BgFitQuality, progress_callback: &F, cancel: Option<&CancelToken>) -> Result<usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fs::create_dir_all(dst_dir)?;
    let mut pngs: Vec<PathBuf> = WalkDir::new(src_dir).min_depth(1).max_depth(1).into_iter().filter_map(|e| e.ok()).map(|e| e.into_path()).filter(|p| p.extension().map(|e| e == "png").unwrap_or(false)).collect();
    crate::sort_frames(&mut pngs);

    let total = pngs.len();
    let completed = Arc::new(AtomicUsize::new(0));
    let last_reported_percent = Arc::new(AtomicUsize::new(0));
    let background_analysis = background_analysis_for_mode(ascii_chars, cell_color_mode, bg_fit_quality)?;
    let dedup_plan = dedup_buckets(&pngs);

    // Report initial progress
    progress_callback(Progress::converting_frames(0, total));

    dedup_plan.representatives.par_iter().try_for_each(|&idx| -> Result<()> {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(Cancelled.into());
        }
        let img_path = &pngs[idx];
        let file_stem = file_stem_str(img_path)?;
        let out_txt = dst_dir.join(format!("{}.txt", file_stem));
        convert_image_to_ascii_with_analysis(img_path, &out_txt, font_ratio, threshold, bg_threshold, columns, ascii_chars, output_mode, cell_color_mode, bg_fit_quality, background_analysis.as_ref())?;

        // Update progress - throttle to only report every 1% change
        let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
        let current_percent = current.checked_mul(100).and_then(|value| value.checked_div(total)).unwrap_or(0);
        let last_percent = last_reported_percent.load(Ordering::Relaxed);

        // Only report if percentage changed (throttle to ~100 updates max)
        if current_percent > last_percent || current == total {
            last_reported_percent.store(current_percent, Ordering::Relaxed);
            progress_callback(Progress::converting_frames(current, total));
        }

        Ok(())
    })?;

    dedup_plan.duplicates.par_iter().try_for_each(|&(duplicate_idx, representative_idx)| -> Result<()> {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(Cancelled.into());
        }
        copy_duplicate_outputs(dst_dir, &pngs, duplicate_idx, representative_idx, output_mode)?;

        let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
        let current_percent = current.checked_mul(100).and_then(|value| value.checked_div(total)).unwrap_or(0);
        let last_percent = last_reported_percent.load(Ordering::Relaxed);

        if current_percent > last_percent || current == total {
            last_reported_percent.store(current_percent, Ordering::Relaxed);
            progress_callback(Progress::converting_frames(current, total));
        }

        Ok(())
    })?;

    // Only the in-place extraction directory owns disposable intermediates.
    // A separate input directory contains caller-owned original images.
    if !keep_images && fs::canonicalize(src_dir)? == fs::canonicalize(dst_dir)? {
        for img_path in &pngs {
            fs::remove_file(img_path)?;
        }
    }

    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tempfile::NamedTempFile;

    #[test]
    fn convert_directory_returns_cancelled_when_token_tripped() {
        let dir = tempfile::tempdir().unwrap();
        // Write a few small PNGs to convert.
        for i in 0..5 {
            let path = dir.path().join(format!("frame_{:04}.png", i));
            image::RgbImage::from_pixel(8, 8, image::Rgb([200, 200, 200])).save(&path).unwrap();
        }

        let token = CancelToken::new();
        token.cancel(); // pre-cancel so the very first frame bails out

        // Keep images so cleanup does not affect the cancellation assertion.
        let err = convert_directory_parallel(dir.path(), dir.path(), 0.5, 20, 20, true, b" .:-=+*#%@", &OutputMode::TextOnly, CellColorMode::ForegroundOnly, BgFitQuality::Fidelity, Some(&token)).expect_err("a pre-cancelled token should make conversion fail");

        assert!(crate::is_cancelled_error(&err), "expected Cancelled, got: {err}");
    }

    #[test]
    fn convert_directory_completes_without_cancel_token() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..3 {
            let path = dir.path().join(format!("frame_{:04}.png", i));
            image::RgbImage::from_pixel(8, 8, image::Rgb([200, 200, 200])).save(&path).unwrap();
        }

        let total = convert_directory_parallel(dir.path(), dir.path(), 0.5, 20, 20, true, b" .:-=+*#%@", &OutputMode::TextOnly, CellColorMode::ForegroundOnly, BgFitQuality::Fidelity, None).expect("conversion without a token should succeed");

        assert_eq!(total, 3);
    }

    #[test]
    fn dedup_buckets_groups_adjacent_and_non_adjacent_identical_pngs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["frame_0000.png", "frame_0001.png", "frame_0002.png", "frame_0003.png"].into_iter().map(|name| dir.path().join(name)).collect::<Vec<_>>();

        fs::write(&paths[0], b"red").unwrap();
        fs::write(&paths[1], b"green").unwrap();
        fs::write(&paths[2], b"red").unwrap();
        fs::write(&paths[3], b"red").unwrap();

        let plan = dedup_buckets(&paths);

        assert_eq!(plan.representatives, vec![0, 1]);
        assert_eq!(plan.duplicates, vec![(2, 0), (3, 0)]);
    }

    #[test]
    fn convert_directory_copies_outputs_for_duplicate_pngs() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let colors = [image::Rgb([220, 0, 0]), image::Rgb([0, 220, 0]), image::Rgb([220, 0, 0]), image::Rgb([220, 0, 0])];
        for (i, color) in colors.into_iter().enumerate() {
            let path = src.path().join(format!("frame_{:04}.png", i));
            image::RgbImage::from_pixel(8, 8, color).save(&path).unwrap();
        }

        let last_progress = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&last_progress);
        let total = convert_directory_parallel_with_progress(
            src.path(),
            dst.path(),
            0.5,
            20,
            20,
            true,
            b" .:-=+*#%@",
            &OutputMode::TextAndColor,
            CellColorMode::ForegroundOnly,
            BgFitQuality::Fidelity,
            Some(move |current, _total| {
                progress.store(current, Ordering::SeqCst);
            }),
            None,
        )
        .expect("deduplicated conversion should succeed");

        assert_eq!(total, 4);
        assert_eq!(last_progress.load(Ordering::SeqCst), 4);
        for ext in ["txt", "cframe"] {
            let original = fs::read(dst.path().join(format!("frame_0000.{ext}"))).unwrap();
            let non_adjacent_duplicate = fs::read(dst.path().join(format!("frame_0002.{ext}"))).unwrap();
            let adjacent_duplicate = fs::read(dst.path().join(format!("frame_0003.{ext}"))).unwrap();
            assert_eq!(non_adjacent_duplicate, original);
            assert_eq!(adjacent_duplicate, original);
        }
    }

    fn ascii_content_for(width: u32, height: u32, chars: &[u8]) -> String {
        let mut out = String::with_capacity(((width as usize) + 1) * height as usize);
        for row in 0..height as usize {
            let start = row * width as usize;
            let end = start + width as usize;
            for &b in &chars[start..end] {
                out.push(b as char);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn cframe_round_trip_without_background() {
        let chars = [b'A', b'B', b'C', b'D'];
        let rgb = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128];
        let text = ascii_content_for(2, 2, &chars);

        let tmp = NamedTempFile::new().unwrap();
        write_cframe_binary(2, 2, &text, &rgb, None, tmp.path()).unwrap();

        let frame = read_cframe_to_frame_data(tmp.path()).unwrap();
        assert_eq!(frame.width_chars, 2);
        assert_eq!(frame.height_chars, 2);
        assert_eq!(frame.rgb_colors, rgb);
        assert!(frame.bg_rgb_colors.is_empty());
    }

    #[test]
    fn cframe_round_trip_with_background_uses_flag_byte() {
        let chars = [b'X', b'Y'];
        let rgb = vec![10, 20, 30, 40, 50, 60];
        let bg = vec![100, 110, 120, 130, 140, 150];
        let text = ascii_content_for(2, 1, &chars);

        let tmp = NamedTempFile::new().unwrap();
        write_cframe_binary(2, 1, &text, &rgb, Some(&bg), tmp.path()).unwrap();

        // 8-byte header + 8-byte body + 1 flag byte + 6 bg bytes = 23 bytes.
        let raw = fs::read(tmp.path()).unwrap();
        assert_eq!(raw.len(), 8 + 8 + 1 + 6);
        assert_eq!(raw[16], CFRAME_EXT_FLAG_HAS_BG);

        let frame = read_cframe_to_frame_data(tmp.path()).unwrap();
        assert_eq!(frame.rgb_colors, rgb);
        assert_eq!(frame.bg_rgb_colors, bg);
    }

    #[test]
    fn buffered_cframe_round_trip_matches_legacy_layout() {
        let chars = [b'A', b'B'];
        let rgb = vec![1, 2, 3, 4, 5, 6];
        let bg = vec![7, 8, 9, 10, 11, 12];
        let text = ascii_content_for(2, 1, &chars);
        let tmp = NamedTempFile::new().unwrap();

        write_cframe_binary_buffered(2, 1, &text, &rgb, Some(&bg), tmp.path()).unwrap();
        let frame = read_cframe_to_frame_data(tmp.path()).unwrap();

        assert_eq!(frame.ascii_text, text);
        assert_eq!(frame.rgb_colors, rgb);
        assert_eq!(frame.bg_rgb_colors, bg);
    }

    #[test]
    fn cframe_reads_legacy_bg_without_flag_byte() {
        // Simulate a file written by the pre-flag-byte build: no leading flag,
        // bg payload appended directly after the body.
        let header: Vec<u8> = [2u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
        let body: Vec<u8> = vec![b'X', 10, 20, 30, b'Y', 40, 50, 60];
        let bg: Vec<u8> = vec![100, 110, 120, 130, 140, 150];
        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(&header);
        file_bytes.extend_from_slice(&body);
        file_bytes.extend_from_slice(&bg);

        let tmp = NamedTempFile::new().unwrap();
        fs::write(tmp.path(), &file_bytes).unwrap();

        let frame = read_cframe_to_frame_data(tmp.path()).unwrap();
        assert_eq!(frame.rgb_colors, vec![10, 20, 30, 40, 50, 60]);
        assert_eq!(frame.bg_rgb_colors, bg);
    }

    #[test]
    fn erase_cframe_text_preserves_background() {
        let text = ascii_content_for(2, 1, &[b'A', b'B']);
        let rgb = vec![10, 20, 30, 40, 50, 60];
        let bg = vec![100, 110, 120, 130, 140, 150];
        let tmp = NamedTempFile::new().unwrap();
        write_cframe_binary(2, 1, &text, &rgb, Some(&bg), tmp.path()).unwrap();
        let raw = fs::read(tmp.path()).unwrap();

        let erased = erase_cframe_cells(&raw, &[(0, 1)], CframeEraseLayer::Text).unwrap().unwrap();
        let frame = read_cframe_to_frame_data_from_bytes_for_test(&erased);

        assert_eq!(&erased[12..16], &[b' ', 0, 0, 0]);
        assert_eq!(frame.bg_rgb_colors, bg);
    }

    #[test]
    fn erase_cframe_background_preserves_text_and_foreground() {
        let text = ascii_content_for(2, 1, &[b'A', b'B']);
        let rgb = vec![10, 20, 30, 40, 50, 60];
        let bg = vec![100, 110, 120, 130, 140, 150];
        let tmp = NamedTempFile::new().unwrap();
        write_cframe_binary(2, 1, &text, &rgb, Some(&bg), tmp.path()).unwrap();
        let raw = fs::read(tmp.path()).unwrap();

        let erased = erase_cframe_cells(&raw, &[(0, 0)], CframeEraseLayer::Background).unwrap().unwrap();
        assert_eq!(&erased[8..16], &raw[8..16]);
        assert_eq!(&erased[17..20], &[0, 0, 0]);
        assert_eq!(&erased[20..23], &[130, 140, 150]);
    }

    fn read_cframe_to_frame_data_from_bytes_for_test(data: &[u8]) -> AsciiFrameData {
        let tmp = NamedTempFile::new().unwrap();
        fs::write(tmp.path(), data).unwrap();
        read_cframe_to_frame_data(tmp.path()).unwrap()
    }
}
