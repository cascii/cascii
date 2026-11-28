use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopInterpolationMethod {
    #[default]
    MotionCompensated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopSmoothOutput {
    Loop,
    #[default]
    InsertRepeat,
    RepairGaps,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopGapRepair {
    /// Insert between this source frame and its next consecutive frame.
    pub after_frame: usize,
    pub frames: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopSuggestionKind {Whole, Prefix, Section}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopConfidence {High, Medium, Low}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopSuggestion {
    pub id: String,
    pub kind: LoopSuggestionKind,
    pub start_frame: usize,
    pub end_frame: usize,
    pub bridge_frames: usize,
    pub repairs: Vec<LoopGapRepair>,
    pub score: f64,
    pub confidence: LoopConfidence,
    pub reason: String,
    pub retained_frames: usize,
    pub trimmed_frames: usize,
    pub final_frame_count: usize,
    pub feasible: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopGap {
    pub after_frame: usize,
    pub difference: f64,
    pub normal_difference: f64,
    pub suggested_frames: usize,
}

/// All anomalous consecutive-frame joins, without loop-candidate ranking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopGapReport {
    pub frame_count: usize,
    pub fps: u32,
    pub gaps: Vec<LoopGap>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopSuggestionReport {
    pub frame_count: usize,
    pub fps: u32,
    pub suggestions: Vec<LoopSuggestion>,
    pub gap_count: usize,
    pub gaps: Vec<LoopGap>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopPreviewRegion {
    pub id: String,
    pub start: usize,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopSeamAnalysis {
    pub suggested_frames: usize,
    pub seam_difference: f64,
    pub normal_difference: f64,
    pub low_confidence: bool,
    pub fps: u32,
    pub frame_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopPreviewFrame {
    pub text: String,
    pub columns: u32,
    pub rows: u32,
    pub rgb: Vec<u8>,
    pub background: Vec<u8>,
}
