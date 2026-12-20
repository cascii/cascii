//! Discover chronological loop ranges and internal seams without generating frames.
use super::{LoopConfidence, LoopGapReport, LoopGap, LoopGapRepair, LoopSuggestion, LoopSuggestionKind, LoopSuggestionReport};
use image::RgbImage;
use super::plan::{MAX_REPAIRS, MAX_ADDED};
use std::collections::BTreeSet;
use super::{LoopControl, recommended_count};

struct Descriptor {image:RgbImage, coarse:Vec<u8>}

fn distance(left:&RgbImage,right:&RgbImage) -> f64 {
    left.as_raw().iter().zip(right.as_raw()).map(|(a,b)|f64::from(a.abs_diff(*b))/255.0).sum::<f64>()/left.as_raw().len().max(1) as f64
}


fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {return 0.0;}
    values.sort_by(f64::total_cmp);
    let middle=values.len()/2;
    if values.len().is_multiple_of(2) {(values[middle-1]+values[middle])/2.0} else {values[middle]}
}

fn local_motion(adjacent: &[f64], edge: usize, fallback: f64) -> f64 {
    let mut values=(edge.saturating_sub(4)..(edge+5).min(adjacent.len())).filter(|index|*index!=edge).map(|index|adjacent[index]).collect::<Vec<_>>();
    let local=median(&mut values);
    if local>0.0001 {local} else {fallback}
}

fn gap_list(adjacent: &[f64], typical: f64, fps: u32) -> Vec<LoopGap> {
    adjacent.iter().enumerate().filter_map(|(index,difference)| {
        let normal=local_motion(adjacent,index,typical);
        if *difference<=0.015f64.max(normal*3.0).max(typical*3.0) {return None;}
        let (suggested_frames,_)=recommended_count(*difference,normal,fps);
        Some(LoopGap {after_frame:index,difference:*difference,normal_difference:normal,suggested_frames:suggested_frames.max(1)})
    }).collect()
}

fn cosine(left: impl Iterator<Item=f64>, right: impl Iterator<Item=f64>) -> f64 {
    let (mut dot,mut a,mut b)=(0.0,0.0,0.0);
    for (left,right) in left.zip(right) {dot+=left*right;a+=left*left;b+=right*right;}
    if a<0.01 || b<0.01 {1.0} else {(dot/(a*b).sqrt()).clamp(-1.0,1.0)}
}

fn continuity(frames: &[Descriptor], start: usize, end: usize) -> f64 {
    let incoming=||frames[end].image.as_raw().iter().zip(frames[end-1].image.as_raw()).map(|(a,b)|f64::from(*a)-f64::from(*b));
    let outgoing=||frames[start+1].image.as_raw().iter().zip(frames[start].image.as_raw()).map(|(a,b)|f64::from(*a)-f64::from(*b));
    let closure=||frames[start].image.as_raw().iter().zip(frames[end].image.as_raw()).map(|(a,b)|f64::from(*a)-f64::from(*b));
    let direction=cosine(incoming(),outgoing());
    let bridge=(cosine(incoming(),closure())+cosine(closure(),outgoing()))/2.0;
    ((direction*0.8+bridge*0.2)+1.0)/2.0
}

struct Analysis<'a> {
    frames:&'a [Descriptor],adjacent:&'a [f64],prefix_motion:Vec<f64>,gaps:Vec<LoopGap>,typical:f64,fps:u32,
}

// A gap belongs to [start, end) when both of its frames are retained.
fn too_many_repairs(gaps: &[LoopGap], start: usize, end: usize) -> bool {
    if gaps.len() <= MAX_REPAIRS {
        return false;
    }
    let low = gaps.partition_point(|gap| gap.after_frame < start);
    gaps.get(low + MAX_REPAIRS).is_some_and(|gap| gap.after_frame < end)
}

impl Analysis<'_> {
    fn candidate(&self,start:usize,end:usize) -> LoopSuggestion {
        let count=self.frames.len();let retained=end-start+1;
        let kind=if start==0 && end+1==count {LoopSuggestionKind::Whole} else if start==0 {LoopSuggestionKind::Prefix} else {LoopSuggestionKind::Section};
        let low=self.gaps.partition_point(|gap|gap.after_frame<start);
        let high=self.gaps.partition_point(|gap|gap.after_frame<end);
        let gaps=&self.gaps[low..high];
        let mut normal=(start..end.min(start+4)).chain(end.saturating_sub(4).max(start)..end).filter(|index|self.gaps.binary_search_by_key(index,|gap|gap.after_frame).is_err()).map(|index|self.adjacent[index]).collect::<Vec<_>>();
        let normal=median(&mut normal).max(self.typical*0.5);
        let seam=distance(&self.frames[end].image,&self.frames[start].image);
        let (bridge_frames,uncertain)=recommended_count(seam,normal,self.fps);
        let motion=continuity(self.frames,start,end);
        let repairs=gaps.iter().take(33).map(|gap|LoopGapRepair {after_frame:gap.after_frame,frames:gap.suggested_frames}).collect::<Vec<_>>();
        let added=bridge_frames+gaps.iter().map(|gap|gap.suggested_frames).sum::<usize>();
        let feasible=gaps.len() <= MAX_REPAIRS && added <= MAX_ADDED;
        let retention=retained as f64/count as f64;
        let seam_quality=1.0/(1.0+seam/normal.max(0.02)*0.5);
        let energy=(self.prefix_motion[end]-self.prefix_motion[start])/(end-start) as f64;
        let overall=self.prefix_motion[count-1]/(count-1) as f64;
        let static_penalty=if overall>0.005 && energy<overall*0.1 && retention<0.8 {0.2} else {0.0};
        let score=(0.45*seam_quality+0.22*motion+0.2*retention+0.13*(1.0-added as f64/(retained+added) as f64)-static_penalty-(gaps.len() as f64*0.015).min(0.2)).clamp(0.0,1.0);
        let confidence=if !feasible || uncertain || seam>0.45 || motion<0.3 || gaps.iter().any(|gap|gap.difference>0.5) {LoopConfidence::Low} else if seam_quality>0.55 && motion>0.55 && added<=retained/2 {LoopConfidence::High} else {LoopConfidence::Medium};
        let reason=if !feasible {"Too many abrupt joins for automatic repair; choose a shorter range".into()} else if motion<0.3 {"Motion direction may change near the loop boundary".into()} else if !gaps.is_empty() {format!("Repairs {} abrupt internal join{} and closes the loop",gaps.len(),if gaps.len()==1 {""} else {"s"})} else if bridge_frames==0 {"The endpoints already connect at the surrounding motion rate".into()} else {"Closes the end-to-start gap with a short motion bridge".into()};
        let label=match kind {LoopSuggestionKind::Whole=>"whole",LoopSuggestionKind::Prefix=>"prefix",LoopSuggestionKind::Section=>"section"};
        LoopSuggestion {id:format!("{label}-{start}-{end}"),kind,start_frame:start,end_frame:end,bridge_frames,repairs,score,confidence,reason,retained_frames:retained,trimmed_frames:count-retained,final_frame_count:retained+added,feasible}
    }
}

fn discover(frames: &[Descriptor], fps:u32, control:&LoopControl<'_>) -> Result<LoopSuggestionReport,String> {
    control.check().map_err(|error|error.to_string())?;
    let count=frames.len();
    if count<2 {return Err("At least two frames are needed to find a loop".into());}
    let adjacent=frames.windows(2).map(|pair|distance(&pair[0].image,&pair[1].image)).collect::<Vec<_>>();
    let typical=median(&mut adjacent.clone());
    let gaps=gap_list(&adjacent,typical,fps);
    let mut prefix_motion=vec![0.0];
    for value in &adjacent {prefix_motion.push(prefix_motion.last().copied().unwrap()+value);}
    let analysis=Analysis {frames,adjacent:&adjacent,prefix_motion,gaps,typical,fps};
    let minimum=(fps as usize/3).max(2).min((count/3).max(2)).min(count);
    let mut ranges=BTreeSet::new();ranges.insert((0,count-1));
    // Every prefix and suffix is examined, including every middle-to-first cut.
    for end in minimum-1..count {ranges.insert((0,end));}
    for start in 1..=count-minimum {ranges.insert((start,count-1));}
    // Scene boundaries are valuable cut points even if they are off the sample grid.
    let mut cut_ranges=Vec::new();
    let mut segment_start=0;
    for gap in &analysis.gaps {
        if gap.after_frame+1-segment_start>=minimum {ranges.insert((segment_start,gap.after_frame));cut_ranges.push((segment_start,gap.after_frame));}
        segment_start=gap.after_frame+1;
    }
    if count-segment_start>=minimum {ranges.insert((segment_start,count-1));cut_ranges.push((segment_start,count-1));}
    let step=count.div_ceil(512).max(1);
    let mut endpoints=(0..count).step_by(step).collect::<BTreeSet<_>>();endpoints.insert(count-1);
    let mut strongest=analysis.gaps.iter().collect::<Vec<_>>();
    strongest.sort_by(|a,b|b.difference.total_cmp(&a.difference));
    for gap in strongest.into_iter().take(32) {endpoints.insert(gap.after_frame);endpoints.insert(gap.after_frame+1);}
    let sampled=endpoints.into_iter().collect::<Vec<_>>();
    let mut shortlist=Vec::new();
    for (position,end) in sampled.iter().copied().enumerate() {
        control.check().map_err(|error|error.to_string())?;
        let mut nearest=Vec::new();
        for start in sampled.iter().copied().take_while(|start|*start+minimum<=end+1) {
            let distance=frames[start].coarse.iter().zip(&frames[end].coarse).map(|(a,b)|u32::from(a.abs_diff(*b))).sum::<u32>();
            nearest.push((distance,start,end));
        }
        nearest.sort_unstable();shortlist.extend(nearest.into_iter().take(2));
        if position.is_multiple_of(32) {(control.progress)(70.0+position as f32/sampled.len().max(1) as f32*15.0,"Finding possible loop cut points");}
    }
    shortlist.sort_unstable();
    let radius=step.min(4);
    for (_,start,end) in shortlist.into_iter().take(96) {
        for a in start.saturating_sub(radius)..=(start+radius).min(count-2) {
            for b in end.saturating_sub(radius).max(a+minimum-1)..=(end+radius).min(count-1) {ranges.insert((a,b));}
        }
    }
    let mut pool=Vec::new();
    for (position,(start,end)) in ranges.into_iter().enumerate() {
        if position.is_multiple_of(32) {control.check().map_err(|error|error.to_string())?;}
        // The whole sequence is always shown, even if it cannot be repaired.
        if (start != 0 || end + 1 != count) && too_many_repairs(&analysis.gaps, start, end) {
            continue;
        }
        let candidate = analysis.candidate(start, end);
        if candidate.feasible || candidate.kind==LoopSuggestionKind::Whole {pool.push(candidate);}
        if pool.len()>96 {
            pool.sort_by(|a,b|b.score.total_cmp(&a.score));
            let alternatives=[LoopSuggestionKind::Whole,LoopSuggestionKind::Prefix,LoopSuggestionKind::Section].into_iter().filter_map(|kind|pool.iter().find(|candidate|candidate.kind==kind).cloned()).collect::<Vec<_>>();
            pool.truncate(64);
            for candidate in alternatives {if !pool.iter().any(|other|other.id==candidate.id) {pool.push(candidate);}}
        }
    }
    pool.sort_by(|a,b|b.score.total_cmp(&a.score).then_with(||b.retained_frames.cmp(&a.retained_frames)));
    let mut suggestions=Vec::<LoopSuggestion>::new();
    // Preserve the full-video, prefix and subsection alternatives, then add diverse choices.
    for kind in [LoopSuggestionKind::Whole,LoopSuggestionKind::Prefix,LoopSuggestionKind::Section] {
        if let Some(candidate)=pool.iter().find(|candidate|candidate.kind==kind) {suggestions.push(candidate.clone());}
    }
    // Preserve exact cut boundaries as alternatives even when a nearby pose
    // scores slightly higher. Artists should be able to keep a complete section.
    let mut boundary_choices=cut_ranges.into_iter().map(|(start,end)|analysis.candidate(start,end)).filter(|candidate|candidate.feasible).collect::<Vec<_>>();
    boundary_choices.sort_by(|a,b|b.score.total_cmp(&a.score));
    for candidate in boundary_choices.into_iter().take(4) {
        if !suggestions.iter().any(|other|other.id==candidate.id) {suggestions.push(candidate);}
    }
    for candidate in pool {
        if suggestions.len()>=10 {break;}
        let near=suggestions.iter().any(|other|other.start_frame.abs_diff(candidate.start_frame)<=2 && other.end_frame.abs_diff(candidate.end_frame)<=2);
        if !near {suggestions.push(candidate);}
    }
    suggestions.sort_by(|a,b|b.score.total_cmp(&a.score));
    control.check().map_err(|error|error.to_string())?;(control.progress)(100.0,"Loop suggestions ready");
    let gap_count=analysis.gaps.len();
    let mut gaps=analysis.gaps;gaps.sort_by(|a,b|b.difference.total_cmp(&a.difference));gaps.truncate(64);gaps.sort_by_key(|gap|gap.after_frame);
    Ok(LoopSuggestionReport {frame_count:count,fps,suggestions,gap_count,gaps})
}

/// Review source frames once and return ranked, chronological loop plans.
/// This operation creates no files and performs no interpolation.
pub fn find_loop_suggestions(frame_count:usize,fps:u32,mut frame:impl FnMut(usize)->anyhow::Result<RgbImage>,control:&LoopControl<'_>) -> anyhow::Result<LoopSuggestionReport> {
    control.check()?;
    anyhow::ensure!((2..=1_000_000).contains(&frame_count),"Choose between 2 and 1,000,000 source frames");
    anyhow::ensure!((1..=1000).contains(&fps),"Invalid frame rate");
    let mut frames=Vec::with_capacity(frame_count);
    for index in 0..frame_count {
        control.check()?;
        let image=frame(index)?;
        anyhow::ensure!(image.width()>0 && image.height()>0,"Empty source frame");
        let image=image::imageops::resize(&image,16,16,image::imageops::FilterType::Triangle);
        let coarse=image::imageops::resize(&image,4,4,image::imageops::FilterType::Triangle).into_raw();
        frames.push(Descriptor {image,coarse});
        if index.is_multiple_of(8) {(control.progress)(index as f32/frame_count as f32*70.0,&format!("Reviewing frame {} / {}",index+1,frame_count));}
    }
    discover(&frames,fps,control).map_err(anyhow::Error::msg)
}

/// Review every consecutive pair and return every large gap. Only one previous
/// descriptor and the scalar distance sequence are retained during the review.
pub fn find_transition_gaps(frame_count:usize,fps:u32,mut frame:impl FnMut(usize)->anyhow::Result<RgbImage>,control:&LoopControl<'_>) -> anyhow::Result<LoopGapReport> {
    control.check()?;
    anyhow::ensure!((2..=1_000_000).contains(&frame_count) && (1..=1000).contains(&fps),"Invalid animation length or frame rate");
    let mut previous=None;let mut adjacent=Vec::with_capacity(frame_count-1);
    for index in 0..frame_count {
        control.check()?;
        let image=frame(index)?;
        anyhow::ensure!(image.width()>0 && image.height()>0,"Empty source frame");
        let image=image::imageops::resize(&image,16,16,image::imageops::FilterType::Triangle);
        if let Some(last)=previous {adjacent.push(distance(&last,&image));}
        previous=Some(image);
        if index.is_multiple_of(8) {(control.progress)(index as f32/frame_count as f32*90.0,&format!("Checking frame {} / {}",index+1,frame_count));}
    }
    let typical=median(&mut adjacent.clone());
    let gaps=gap_list(&adjacent,typical,fps);
    control.check()?;(control.progress)(100.0,"Frame gap review complete");
    Ok(LoopGapReport {frame_count,fps,gaps})
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn pruning_counts_only_internal_gaps_and_allows_the_exact_limit() {
        let gaps: Vec<_> = (0..35).map(|after_frame| LoopGap {
            after_frame, difference: 1., normal_difference: 0., suggested_frames: 1,
        }).collect();
        assert!(!too_many_repairs(&gaps, 1, 33));
        assert!(too_many_repairs(&gaps, 1, 34));
        assert!(!too_many_repairs(&gaps, 3, 35));
    }

    fn circle(count:usize) -> Vec<Descriptor> {
        (0..count).map(|index| {
            let angle=index as f64/count as f64*std::f64::consts::TAU;
            let x=(8.0+4.0*angle.cos()).round() as u32;let y=(8.0+4.0*angle.sin()).round() as u32;
            let mut image=RgbImage::new(16,16);
            for yy in y..(y+3).min(16) {for xx in x..(x+3).min(16) {image.put_pixel(xx,yy,Rgb([220,180,120]));}}
            let coarse=image::imageops::resize(&image,4,4,image::imageops::FilterType::Triangle).into_raw();Descriptor {image,coarse}
        }).collect()
    }
    fn solid(rgb:[u8;3]) -> Descriptor {let image=RgbImage::from_pixel(16,16,Rgb(rgb));let coarse=image::imageops::resize(&image,4,4,image::imageops::FilterType::Triangle).into_raw();Descriptor {image,coarse}}

    #[test]
    fn offers_full_video_and_middle_to_first_candidates_with_explicit_trim_counts() {
        let mut frames=circle(15);frames.extend((0..15).map(|_|solid([20,80,160])));
        let report=discover(&frames,30,&LoopControl {cancelled:&||false,progress:&|_,_|{}}).unwrap();
        assert!(report.suggestions.iter().any(|candidate|candidate.kind==LoopSuggestionKind::Whole));
        assert!(report.suggestions.iter().any(|candidate|candidate.kind==LoopSuggestionKind::Prefix && candidate.end_frame==14 && candidate.trimmed_frames==15));
        assert!(report.gaps.iter().any(|gap|gap.after_frame==14));
        for candidate in &report.suggestions {assert_eq!(candidate.retained_frames+candidate.trimmed_frames,30);assert_eq!(candidate.final_frame_count,candidate.retained_frames+candidate.bridge_frames+candidate.repairs.iter().map(|repair|repair.frames).sum::<usize>());}
    }
    #[test]
    fn finds_a_subsection_between_abrupt_cuts_and_accounts_for_internal_repairs() {
        let mut frames=(0..5).map(|_|solid([140,10,20])).collect::<Vec<_>>();frames.extend(circle(15));frames.extend((0..5).map(|_|solid([10,100,180])));
        let report=discover(&frames,30,&LoopControl {cancelled:&||false,progress:&|_,_|{}}).unwrap();
        assert!(report.suggestions.iter().any(|candidate|candidate.kind==LoopSuggestionKind::Section && candidate.start_frame>=4 && candidate.end_frame<=20));
        let full=report.suggestions.iter().find(|candidate|candidate.kind==LoopSuggestionKind::Whole).unwrap();assert!(!full.repairs.is_empty());
    }
    #[test]
    fn cancelled_scan_stops_before_ranking() {
        assert!(discover(&circle(20),30,&LoopControl {cancelled:&||true,progress:&|_,_|{}}).is_err());
    }
    #[test]
    fn opposite_motion_is_not_ranked_as_a_high_confidence_seam() {
        let frames=[4,5,6,6,5,4].into_iter().map(|x| {
            let mut image=RgbImage::new(16,16);
            for y in 5..8 {for xx in x..x+3 {image.put_pixel(xx,y,Rgb([255;3]));}}
            let coarse=image::imageops::resize(&image,4,4,image::imageops::FilterType::Triangle).into_raw();Descriptor {image,coarse}
        }).collect::<Vec<_>>();
        let adjacent=frames.windows(2).map(|pair|distance(&pair[0].image,&pair[1].image)).collect::<Vec<_>>();
        let mut prefix=vec![0.0];for value in &adjacent {prefix.push(prefix.last().unwrap()+value);}
        let analysis=Analysis {frames:&frames,adjacent:&adjacent,prefix_motion:prefix,gaps:Vec::new(),typical:0.02,fps:30};
        let candidate=analysis.candidate(0,5);
        assert_eq!(candidate.confidence,LoopConfidence::Low);
        assert!(candidate.reason.contains("direction"));
    }
}

#[cfg(test)]
mod gap_scan_tests {
    use super::*;
    #[test]
    fn consecutive_review_returns_all_gaps_including_the_end_of_the_animation() {
        let report=find_transition_gaps(1100,30,|index| {
            let value=if (index/10)%2==0 {0} else {255};
            Ok(RgbImage::from_pixel(16,16,image::Rgb([value;3])))
        },&LoopControl {cancelled:&||false,progress:&|_,_|{}}).unwrap();
        assert_eq!(report.gaps.len(),109);assert_eq!(report.gaps.first().unwrap().after_frame,9);assert_eq!(report.gaps.last().unwrap().after_frame,1089);
        let cancelled=find_transition_gaps(10,30,|_|panic!("cancelled scan cannot load frames"),&LoopControl {cancelled:&||true,progress:&|_,_|{}});
        assert!(cancelled.is_err());
    }
}
