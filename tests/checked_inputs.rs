#![cfg(feature = "cli")]
use cascii::{crop_frames, packed::unpack_full_cframes, run_trim};
use std::fs;

#[test]
fn inconsistent_sidecars_and_excessive_trim_leave_files_intact() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let txt = dir.path().join("frame_0001.txt");
    let out = dir.path().join("out");
    fs::write(&txt, "AB\n")?;
    for bytes in [&b"\x01\0\0\0\x01\0\0\0A\0\0\0"[..], &[255; 8]] {
        fs::write(txt.with_extension("cframe"), bytes)?;
        assert!(crop_frames(dir.path(), 0, 0, 0, 0, &out).is_err());
        assert!(!out.join("frame_0001.txt").exists());
    }
    assert!(run_trim(&txt, usize::MAX, 1, 0, 0).is_err());
    assert_eq!(fs::read_to_string(txt)?, "AB\n");
    Ok(())
}

#[test]
fn truncated_pack_does_not_reserve_an_untrusted_count() {
    let data = b"CFPK\x01\0\0\0\xff\xff\xff\xff";
    assert!(unpack_full_cframes(data).unwrap_err().to_string().contains("truncated"));
}

#[test]
fn multi_size_background_limit_is_checked_before_publication() -> anyhow::Result<()> {
    use cascii::{AsciiConverter, CellColorMode, MultiSizeOptions};
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.png");
    let output = dir.path().join("frames");
    image::RgbImage::new(1, 1).save(&input)?;
    let mut options = MultiSizeOptions::new("513".parse()?);
    options.conversion.font_ratio = 1.;
    options.conversion.output_mode = cascii::OutputMode::ColorOnly;
    options.conversion.cell_color_mode = CellColorMode::FitForegroundBackgroundOptimized;
    let err = AsciiConverter::new().convert_multi_size(&input, &output, &options, |_, _| {}).unwrap_err();
    assert!(err.to_string().contains("grid is too large"));
    assert!(!output.exists());
    Ok(())
}

#[test]
fn empty_color_fit_ramp_matches_a_space_but_plain_text_needs_glyphs() -> anyhow::Result<()> {
    use cascii::{AsciiConverter, CellColorMode, ConversionOptions, OutputMode};
    let dir = tempfile::tempdir()?;
    image::RgbImage::new(4, 4).save(dir.path().join("input.png"))?;
    let converter = AsciiConverter::new();
    let mut options = ConversionOptions::default().with_columns(2).with_output_mode(OutputMode::ColorOnly);
    for mode in [CellColorMode::FitForegroundBackground, CellColorMode::FitForegroundBackgroundOptimized] {
        options.cell_color_mode = mode;
        let render = |ramp: &str| -> anyhow::Result<Vec<u8>> {
            converter.convert_directory(dir.path(), dir.path(), &options.clone().with_ascii_chars(ramp.into()), true)?;
            Ok(fs::read(dir.path().join("input.cframe"))?)
        };
        assert_eq!(render("")?, render(" ")?);
    }
    options.output_mode = OutputMode::TextOnly;
    options.ascii_chars.clear();
    assert!(converter.convert_directory(dir.path(), dir.path(), &options, true).is_err());
    Ok(())
}
