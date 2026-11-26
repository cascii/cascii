//! Loop discovery and repair planning, independent of any desktop application.
//! Pure analysis/planning is available on WebAssembly; FFmpeg requires `cli`.
mod models;
mod discovery;
mod plan;
#[cfg(feature="cli")]
mod motion;
pub use models::*;
pub use discovery::{find_loop_suggestions,find_transition_gaps};
pub use plan::{LoopPlan,FrameOrigin,frame_map,validate_plan,total_bridges,preview_regions,bridge_columns};
#[cfg(feature="cli")]
pub use motion::interpolate_motion_bridge;
use image::RgbImage;

/// Cancellation and progress callbacks supplied by the host application.
pub struct LoopControl<'a> {
    pub cancelled:&'a dyn Fn()->bool,
    pub progress:&'a dyn Fn(f32,&str),
}
impl LoopControl<'_> {
    pub(crate) fn check(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!(self.cancelled)(),"Loop operation cancelled");
        Ok(())
    }
}

pub fn recommended_count(seam: f64, normal: f64, fps: u32) -> (usize, bool) {
    if seam <= 0.0001 || seam <= normal * 1.15 {return (0, false);}
    if normal <= 0.0001 {return ((fps as usize / 4).clamp(2, 12), true);}
    let estimate = (seam / normal).ceil().max(1.0) as usize - 1;
    let cap = (fps as usize).clamp(2, 30);
    (estimate.min(cap), estimate > cap)
}
fn difference(left: &RgbImage, right: &RgbImage) -> f64 {
    let mut total = 0.0;
    let mut cells = 0usize;
    for (a,b) in left.pixels().zip(right.pixels()) {
        if a.0.iter().chain(b.0.iter()).any(|value| *value > 3) {
            total += a.0.iter().zip(b.0.iter()).map(|(a,b)| f64::from(a.abs_diff(*b)) / 255.0).sum::<f64>() / 3.0;
            cells += 1;
        }
    }
    total / cells.max(1) as f64
}

/// Compare a closing seam with nearby motion using a decoded-frame provider.
pub fn analyze_seam(frame_count:usize,start:usize,end:usize,fps:u32,mut frame:impl FnMut(usize)->anyhow::Result<RgbImage>) -> anyhow::Result<LoopSeamAnalysis> {
    anyhow::ensure!(start<end && end<frame_count && fps>0,"Invalid loop range or frame rate");
    let normalize=|image:RgbImage|image::imageops::resize(&image,64,64,image::imageops::FilterType::Triangle);
    let seam=difference(&normalize(frame(end)?),&normalize(frame(start)?));
    let pairs=(start..end.min(start+4)).chain(end.saturating_sub(4).max(start)..end).collect::<std::collections::BTreeSet<_>>();
    let mut normal=pairs.into_iter().map(|index|Ok(difference(&normalize(frame(index)?),&normalize(frame(index+1)?)))).collect::<anyhow::Result<Vec<_>>>()?;
    normal.sort_by(f64::total_cmp);let middle=normal.len()/2;
    let normal=if normal.len().is_multiple_of(2) {(normal[middle-1]+normal[middle])/2.0} else {normal[middle]};
    let (suggested_frames,low_confidence)=recommended_count(seam,normal,fps);
    Ok(LoopSeamAnalysis {suggested_frames,seam_difference:seam,normal_difference:normal,low_confidence,fps,frame_count})
}

/// A borrowed ASCII grid whose sampled RGB can reconstruct its visual signal.
pub struct FrameSignal<'a> {
    pub columns:u32,
    pub rows:u32,
    pub glyphs:&'a [u8],
    pub foreground:&'a [u8],
    pub color:bool,
}

/// Recover the foreground signal, including edits and text-only luminance ramps.
/// Applications with custom background/font rendering may supply their own images.
pub fn reconstruct_foreground_signal(frame:FrameSignal<'_>,options:&crate::ConversionOptions,width:u32,height:u32) -> anyhow::Result<RgbImage> {
    let cells=u64::from(frame.columns)*u64::from(frame.rows);
    anyhow::ensure!(cells>0 && cells<=crate::multisize::MAX_FRAME_CELLS && frame.glyphs.len()==cells as usize && frame.foreground.len()==cells as usize*3,"Invalid foreground frame dimensions");
    anyhow::ensure!(width>0 && height>0 && u64::from(width)*u64::from(height)<=crate::multisize::MAX_FRAME_CELLS,"Invalid signal dimensions");
    let ramp=options.ascii_chars.as_bytes();
    anyhow::ensure!(!ramp.is_empty() && ramp.iter().all(|byte|(32..=126).contains(byte)),"Invalid ASCII ramp");
    let mut ranks=[None;256];for (index,byte) in ramp.iter().enumerate() {ranks[*byte as usize].get_or_insert(index);}
    let mut image=RgbImage::new(frame.columns,frame.rows);
    for (index,pixel) in image.pixels_mut().enumerate() {
        let glyph=frame.glyphs[index];
        let rank=ranks[glyph as usize].unwrap_or(if glyph==b' ' {0} else {ramp.len()/2});
        let target=if glyph==b' ' {0.0} else {f64::from(options.luminance)+(rank as f64+0.5).min((ramp.len()-1) as f64)/(ramp.len()-1).max(1) as f64*f64::from(255-options.luminance)};
        let rgb=&frame.foreground[index*3..index*3+3];
        let luma=crate::cell_filter::luminance_rgb(rgb[0],rgb[1],rgb[2]);
        let predicted=crate::frame::char_for(luma,options.luminance,ramp) as u8;
        *pixel=if frame.color && predicted==glyph {image::Rgb([rgb[0],rgb[1],rgb[2]])} else if frame.color && luma>1 {image::Rgb([rgb[0],rgb[1],rgb[2]].map(|value|(f64::from(value)*target/f64::from(luma)).round().clamp(0.0,255.0) as u8))} else {image::Rgb([target.round() as u8;3])};
    }
    Ok(image::imageops::resize(&image,width,height,image::imageops::FilterType::Triangle))
}

#[cfg(test)]
mod engine_tests {
    use super::*;
    #[test]
    fn bridge_count_and_signal_work_without_files_or_a_runtime() {
        assert_eq!(recommended_count(0.4,0.1,30),(3,false));
        assert_eq!(recommended_count(0.0,0.0,30),(0,false));
        let options=crate::ConversionOptions::default().with_ascii_chars(" .#".into()).with_luminance(0);
        let image=reconstruct_foreground_signal(FrameSignal {columns:2,rows:1,glyphs:b" #",foreground:&[0,0,0,255,255,255],color:true},&options,2,1).unwrap();
        assert_eq!(image.get_pixel(0,0).0,[0;3]);assert_eq!(image.get_pixel(1,0).0,[255;3]);
        let plan=LoopPlan {before_frame_count:8,start:1,end:5,bridge_count:1,repairs:vec![LoopGapRepair {after_frame:2,frames:2}],output:LoopSmoothOutput::Loop};
        let map=frame_map(8,&plan).unwrap();assert_eq!(map.len(),8);assert_eq!(preview_regions(&map,&plan).len(),2);
    }
}
