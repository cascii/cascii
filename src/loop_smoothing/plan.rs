use super::{LoopGapRepair, LoopPreviewRegion, LoopSmoothOutput};
use serde::{Deserialize, Serialize};

/// Portable temporal edit plan, independent of project paths and output storage.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoopPlan {
    pub before_frame_count: usize,
    pub start: usize,
    pub end: usize,
    pub bridge_count: usize,
    #[serde(default)]
    pub repairs: Vec<LoopGapRepair>,
    pub output: LoopSmoothOutput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOrigin {Original(usize),Bridge(usize)}
pub(super) const MAX_REPAIRS: usize = 32;
pub(super) const MAX_ADDED: usize = 240;
const MAX_BRIDGE_FRAMES: usize=120;

pub fn total_bridges(edit: &LoopPlan) -> usize {edit.repairs.iter().fold(edit.bridge_count,|total,repair|total.saturating_add(repair.frames))}

pub fn validate_plan(count: usize, edit: &LoopPlan) -> anyhow::Result<()> {
    if edit.before_frame_count!=count || edit.start>=edit.end || edit.end>=count || edit.bridge_count>MAX_BRIDGE_FRAMES || edit.repairs.len()>MAX_REPAIRS {anyhow::bail!("Loop edit no longer matches this collection");}
    if edit.output==LoopSmoothOutput::InsertRepeat && !edit.repairs.is_empty() {anyhow::bail!("Internal repairs require a looping clip");}
    if edit.output==LoopSmoothOutput::RepairGaps && (edit.bridge_count!=0 || edit.start!=0 || edit.end+1!=count) {anyhow::bail!("Gap repair must retain the full animation without a closing bridge");}
    let mut previous=None;
    for repair in &edit.repairs {
        if repair.after_frame<edit.start || repair.after_frame>=edit.end || repair.frames>MAX_BRIDGE_FRAMES || previous.is_some_and(|index|repair.after_frame<=index) {anyhow::bail!("Invalid or duplicate internal transition repair");}
        previous=Some(repair.after_frame);
    }
    if total_bridges(edit)>MAX_ADDED {anyhow::bail!("At most 240 generated frames are supported in one loop plan");}
    Ok(())
}

pub fn frame_map(count: usize, edit: &LoopPlan) -> anyhow::Result<Vec<FrameOrigin>> {
    validate_plan(count,edit)?;
    let mut cycle=Vec::new();let mut bridge=0;
    for index in edit.start..=edit.end {
        cycle.push(FrameOrigin::Original(index));
        if let Some(repair)=edit.repairs.iter().find(|repair|repair.after_frame==index) {
            cycle.extend((bridge..bridge+repair.frames).map(FrameOrigin::Bridge));bridge+=repair.frames;
        }
    }
    let closure=(bridge..bridge+edit.bridge_count).map(FrameOrigin::Bridge);
    Ok(match edit.output {
        LoopSmoothOutput::Loop => cycle.into_iter().chain(closure).collect(),
        LoopSmoothOutput::RepairGaps => cycle,
        LoopSmoothOutput::InsertRepeat => (0..=edit.end).map(FrameOrigin::Original).chain(closure).chain(cycle).chain((edit.end+1..count).map(FrameOrigin::Original)).collect(),
    })
}

pub fn preview_regions(map: &[FrameOrigin], edit: &LoopPlan) -> Vec<LoopPreviewRegion> {
    let mut regions:Vec<LoopPreviewRegion>=Vec::new();
    let internal=total_bridges(edit)-edit.bridge_count;
    for (position,origin) in map.iter().enumerate() {
        if let FrameOrigin::Bridge(index)=origin {
            if let Some(region)=regions.last_mut().filter(|region|region.start+region.count==position) {region.count+=1;} else {
                regions.push(LoopPreviewRegion {id:if *index>=internal {"closure".into()} else {format!("gap-{index}")},start:position,count:1});
            }
        }
    }
    regions
}

/// Select an existing width for a bridge frame from the seam's two endpoints.
pub fn bridge_columns(plan:&LoopPlan,index:usize,available:&[u32],columns:impl Fn(usize)->u32) -> anyhow::Result<u32> {
    validate_plan(plan.before_frame_count,plan)?;
    anyhow::ensure!(index<total_bridges(plan) && !available.is_empty(),"Invalid bridge frame or available widths");
    let mut offset=0;
    let (left,right,step,count)=plan.repairs.iter().find_map(|repair| {
        let start=offset;offset+=repair.frames;
        (index<offset).then_some((repair.after_frame,repair.after_frame+1,index.saturating_sub(start),repair.frames))
    }).unwrap_or((plan.end,plan.start,index.saturating_sub(offset),plan.bridge_count));
    let t=(step+1) as f64/(count+1) as f64;
    let wanted=f64::from(columns(left))*(1.0-t)+f64::from(columns(right))*t;
    Ok(*available.iter().min_by(|a,b|(f64::from(**a)-wanted).abs().total_cmp(&(f64::from(**b)-wanted).abs())).unwrap())
}

#[cfg(test)]
mod gap_repair_tests {
    use super::*;
    #[test]
    fn gap_repairs_insert_between_neighbors_without_trimming_or_repeating() {
        let plan=LoopPlan {before_frame_count:4,start:0,end:3,bridge_count:0,repairs:vec![LoopGapRepair {after_frame:1,frames:2}],output:LoopSmoothOutput::RepairGaps};
        assert_eq!(frame_map(4,&plan).unwrap(),vec![FrameOrigin::Original(0),FrameOrigin::Original(1),FrameOrigin::Bridge(0),FrameOrigin::Bridge(1),FrameOrigin::Original(2),FrameOrigin::Original(3)]);
    }
}
