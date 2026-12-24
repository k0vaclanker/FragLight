//! Pure forward-only recording pass planner (Slice 4C).
//!
//! Clips are grouped by demo (first-seen demo order) and sorted by `startTick` (ties keep request
//! order via the flat index) so recording always moves forward through the demo. A same-demo clip
//! whose `startTick` is before the previous clip's `endTick` plus the pre-roll (`PREROLL_TICKS`,
//! 192 ticks = 3 s at 64 tick) starts a new pass; the engine reloads the demo for that pass via
//! the existing `playdemo` schedule. Non-overlapping clips keep their request order and one pass.
//!
//! Appended camera inserts (including Slice 6 multi-phase inserts)/replays/tails stay inside their
//! take for 4C: they still perform a backward seek within the clip's take (documented limitation,
//! separate-take seam deferred). The planner only splits on clip windows so each pass starts forward
//! of the previous pass; `take_end_tick` already folds every insert window in request order.

use std::collections::HashMap;

pub const PREROLL_TICKS: u32 = 192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanClip {
    pub flat_index: usize,
    pub job_id: String,
    pub clip_id: String,
    /// Resolved demo key/path used for grouping and `playdemo`.
    pub demo: String,
    pub start_tick: u32,
    pub end_tick: u32,
    /// Last tick visited by appended inserts/replays/tail metadata (diagnostic/separate-take seam;
    /// in-take backward seeks are still used in 4C).
    pub take_end_tick: u32,
}

impl PlanClip {
    pub fn new(
        flat_index: usize,
        job_id: impl Into<String>,
        clip_id: impl Into<String>,
        demo: impl Into<String>,
        start_tick: u32,
        end_tick: u32,
    ) -> Self {
        PlanClip {
            flat_index,
            job_id: job_id.into(),
            clip_id: clip_id.into(),
            demo: demo.into(),
            start_tick,
            end_tick,
            take_end_tick: end_tick,
        }
    }

    pub fn with_take_end(mut self, take_end_tick: u32) -> Self {
        self.take_end_tick = self.take_end_tick.max(take_end_tick);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitReason {
    /// Next clip starts before the previous clip ends.
    Overlap,
    /// Next clip starts before the previous clip end + pre-roll lead-in.
    LeadIn,
}

impl SplitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SplitReason::Overlap => "overlap",
            SplitReason::LeadIn => "lead-in",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedClip {
    pub flat_index: usize,
    pub job_id: String,
    pub clip_id: String,
    pub demo: String,
    pub start_tick: u32,
    pub end_tick: u32,
    #[allow(dead_code)]
    pub take_end_tick: u32,
    /// Global 0-based pass id in recording order (`pass` in the engine job clip).
    pub pass_index: usize,
    /// Why this clip starts a new pass (None for the first clip of a demo).
    pub split_reason: Option<SplitReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingPass {
    #[allow(dead_code)]
    pub index: usize,
    pub demo: String,
    /// True when this pass reloads a demo already recorded in an earlier pass.
    #[allow(dead_code)]
    pub reload_same_demo: bool,
    pub clips: Vec<PlannedClip>,
}

#[derive(Debug, Clone, Default)]
pub struct PassPlan {
    pub passes: Vec<RecordingPass>,
    pub warnings: Vec<String>,
}

impl PassPlan {
    pub fn ordered_clips(&self) -> Vec<&PlannedClip> {
        self.passes.iter().flat_map(|p| p.clips.iter()).collect()
    }

    #[cfg(test)]
    pub fn flat_order(&self) -> Vec<usize> {
        self.ordered_clips()
            .into_iter()
            .map(|c| c.flat_index)
            .collect()
    }

    #[cfg(test)]
    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }
}

/// Plan deterministic forward-only passes from flattened request clips.
pub fn plan_passes(clips: &[PlanClip]) -> PassPlan {
    let mut plan = PassPlan::default();
    if clips.is_empty() {
        return plan;
    }

    // Group by demo in first-seen request order; within a demo sort by startTick then flat index.
    let mut demo_order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (pos, clip) in clips.iter().enumerate() {
        if !groups.contains_key(&clip.demo) {
            demo_order.push(clip.demo.clone());
            groups.insert(clip.demo.clone(), Vec::new());
        }
        if let Some(list) = groups.get_mut(&clip.demo) {
            list.push(pos);
        }
    }

    let mut next_pass_index = 0usize;
    for demo in demo_order {
        let Some(mut indices) = groups.remove(&demo) else {
            continue;
        };
        indices.sort_by_key(|&i| (clips[i].start_tick, clips[i].flat_index, i));

        let mut chunks: Vec<(Vec<usize>, Option<SplitReason>)> = Vec::new();
        for &i in &indices {
            let clip = &clips[i];
            let mut start_new = chunks.is_empty();
            let mut reason = None;
            if let Some((current, _)) = chunks.last()
                && let Some(&prev_idx) = current.last()
            {
                let prev = &clips[prev_idx];
                let limit = prev.end_tick as u64 + PREROLL_TICKS as u64;
                if (clip.start_tick as u64) < limit {
                    start_new = true;
                    reason = Some(if clip.start_tick < prev.end_tick {
                        SplitReason::Overlap
                    } else {
                        SplitReason::LeadIn
                    });
                }
            }
            if start_new || chunks.is_empty() {
                chunks.push((vec![i], reason));
            } else if let Some((current, _)) = chunks.last_mut() {
                current.push(i);
            }
        }

        let mut seen_demo_pass = false;
        for (chunk, reason) in chunks {
            let pass_index = next_pass_index;
            next_pass_index += 1;
            let reload_same_demo = seen_demo_pass;
            let mut planned = Vec::with_capacity(chunk.len());
            for &i in &chunk {
                let clip = &clips[i];
                let split_reason = if Some(i) == chunk.first().copied() {
                    reason
                } else {
                    None
                };
                planned.push(PlannedClip {
                    flat_index: clip.flat_index,
                    job_id: clip.job_id.clone(),
                    clip_id: clip.clip_id.clone(),
                    demo: clip.demo.clone(),
                    start_tick: clip.start_tick,
                    end_tick: clip.end_tick,
                    take_end_tick: clip.take_end_tick,
                    pass_index,
                    split_reason,
                });
            }
            if let Some(reason) = reason {
                let first = &planned[0];
                let prev = plan.passes.last().and_then(|p| p.clips.last()).cloned();
                if let Some(prev) = prev {
                    plan.warnings.push(format!(
                        "pass planner: job {} clip {} starts recording pass {} on demo \"{}\" ({}): startTick {} < previous clip job {} clip {} endTick {} + {} lead-in; demo will be reloaded for this pass",
                        first.job_id,
                        first.clip_id,
                        pass_index,
                        demo,
                        reason.as_str(),
                        first.start_tick,
                        prev.job_id,
                        prev.clip_id,
                        prev.end_tick,
                        PREROLL_TICKS
                    ));
                }
            }
            plan.passes.push(RecordingPass {
                index: pass_index,
                demo: demo.clone(),
                reload_same_demo,
                clips: planned,
            });
            seen_demo_pass = true;
        }
    }

    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(flat: usize, job: &str, id: &str, demo: &str, start: u32, end: u32) -> PlanClip {
        PlanClip::new(flat, job, id, demo, start, end)
    }

    #[test]
    fn empty_input_plans_nothing() {
        let plan = plan_passes(&[]);
        assert!(plan.passes.is_empty());
        assert!(plan.warnings.is_empty());
        assert!(plan.flat_order().is_empty());
        assert_eq!(plan.pass_count(), 0);
    }

    #[test]
    fn non_overlapping_clips_stay_one_pass_in_request_order() {
        let clips = vec![
            clip(0, "job-1", "a", "demos/a", 1000, 2000),
            clip(1, "job-1", "b", "demos/a", 2200, 3000),
            clip(2, "job-1", "c", "demos/a", 4000, 5000),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.pass_count(), 1);
        assert_eq!(plan.flat_order(), vec![0, 1, 2]);
        assert_eq!(plan.passes[0].demo, "demos/a");
        assert!(!plan.passes[0].reload_same_demo);
        assert!(
            plan.passes[0]
                .clips
                .iter()
                .all(|c| c.split_reason.is_none())
        );
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        assert_eq!(plan.passes[0].clips[0].pass_index, 0);
    }

    #[test]
    fn exact_preroll_boundary_does_not_split() {
        let clips = vec![
            clip(0, "job-1", "a", "demos/a", 1000, 2000),
            clip(1, "job-1", "b", "demos/a", 2000 + PREROLL_TICKS, 3000),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.pass_count(), 1);
        assert_eq!(plan.flat_order(), vec![0, 1]);
    }

    #[test]
    fn splits_overlap_and_too_close_clips_into_forward_passes() {
        let clips = vec![
            // flat order deliberately scrambled against startTick
            clip(0, "job-1", "late", "demos/a", 5000, 6000),
            clip(1, "job-1", "overlap", "demos/a", 2100, 2500),
            clip(
                2,
                "job-1",
                "too-close",
                "demos/a",
                2500 + PREROLL_TICKS - 1,
                4000,
            ),
            clip(3, "job-1", "first", "demos/a", 1000, 3000),
        ];
        let plan = plan_passes(&clips);
        // sorted starts: first 1000..3000 pass0; overlap 2100 starts before 3000 -> pass1;
        // too-close 2691 < 2500+192=2692? wait 2500+192-1=2691, prev pass end 2500 -> split pass2;
        // late 5000..6000 >= 4000+192 -> one of the last passes? Actually 5000 >= 4192 so joins pass2.
        let order = plan.flat_order();
        assert_eq!(order, vec![3, 1, 2, 0]);
        let passes: Vec<Vec<usize>> = plan
            .passes
            .iter()
            .map(|p| p.clips.iter().map(|c| c.flat_index).collect())
            .collect();
        assert_eq!(passes, vec![vec![3], vec![1], vec![2, 0]]);
        assert_eq!(
            plan.passes[1].clips[0].split_reason,
            Some(SplitReason::Overlap)
        );
        assert_eq!(
            plan.passes[2].clips[0].split_reason,
            Some(SplitReason::LeadIn)
        );
        assert!(!plan.passes[0].reload_same_demo);
        assert!(plan.passes[1].reload_same_demo);
        assert!(plan.passes[2].reload_same_demo);
        assert_eq!(plan.passes[2].clips[1].split_reason, None);
        assert_eq!(
            plan.passes.iter().map(|p| p.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(plan.warnings.len(), 2);
        assert!(plan.warnings[0].contains("starts recording pass 1"));
        assert!(
            plan.warnings[0].contains("(overlap)"),
            "{}",
            plan.warnings[0]
        );
        assert!(plan.warnings[1].contains("starts recording pass 2"));
        assert!(
            plan.warnings[1].contains("(lead-in)"),
            "{}",
            plan.warnings[1]
        );
        assert!(plan.warnings.iter().all(|w| w.contains("job-1")));
    }

    #[test]
    fn lead_in_split_uses_endoftick_plus_preroll() {
        let clips = vec![
            clip(0, "job-1", "a", "demos/a", 1000, 2000),
            clip(1, "job-1", "b", "demos/a", 2000 + PREROLL_TICKS - 1, 4000),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.pass_count(), 2);
        assert_eq!(
            plan.passes[1].clips[0].split_reason,
            Some(SplitReason::LeadIn)
        );
        // exactly at boundary stays merged
        let clips = vec![
            clip(0, "job-1", "a", "demos/a", 1000, 2000),
            clip(1, "job-1", "b", "demos/a", 2000 + PREROLL_TICKS, 4000),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.pass_count(), 1);
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn groups_by_demo_preserves_demo_first_seen_order_and_sorts_within_demo() {
        let clips = vec![
            clip(0, "job-a", "a-late", "demos/a", 5000, 6000),
            clip(1, "job-b", "b-only", "demos/b", 1000, 2000),
            clip(2, "job-a", "a-early", "demos/a", 1000, 2000),
            clip(3, "job-c", "c-only", "demos/c", 1500, 2500),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.flat_order(), vec![2, 0, 1, 3]);
        let demos: Vec<&str> = plan.passes.iter().map(|p| p.demo.as_str()).collect();
        assert_eq!(demos, vec!["demos/a", "demos/b", "demos/c"]);
        assert_eq!(plan.passes[0].clips.len(), 2);
        assert_eq!(plan.passes[0].clips[0].flat_index, 2);
        assert_eq!(plan.passes[0].clips[1].flat_index, 0);
        assert_eq!(plan.passes[1].clips[0].flat_index, 1);
        assert_eq!(plan.passes[2].clips[0].flat_index, 3);
        // new demos do not produce split warnings/reload_same_demo
        assert!(plan.passes.iter().all(|p| !p.reload_same_demo));
        assert!(plan.warnings.is_empty());
        assert_eq!(
            plan.passes.iter().map(|p| p.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn same_demo_multiple_passes_marks_reload_for_second_pass_only() {
        let clips = vec![
            clip(0, "job-a", "a0", "demos/a", 1000, 3000),
            clip(1, "job-a", "a1", "demos/a", 2000, 3000),
            clip(2, "job-b", "b0", "demos/b", 500, 700),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.pass_count(), 3);
        assert_eq!(plan.passes[0].demo, "demos/a");
        assert!(!plan.passes[0].reload_same_demo);
        assert_eq!(plan.passes[1].demo, "demos/a");
        assert!(plan.passes[1].reload_same_demo);
        assert_eq!(plan.passes[2].demo, "demos/b");
        assert!(!plan.passes[2].reload_same_demo);
        assert_eq!(plan.flat_order(), vec![0, 1, 2]);
        assert_eq!(plan.warnings.len(), 1);
    }

    #[test]
    fn tie_break_uses_flat_index_and_preserves_flat_indices() {
        let clips = vec![
            clip(5, "job-1", "z", "demos/a", 2000, 3000),
            clip(2, "job-1", "y", "demos/a", 2000, 2200),
            clip(9, "job-1", "x", "demos/a", 1000, 1500),
        ];
        let plan = plan_passes(&clips);
        assert_eq!(plan.flat_order(), vec![9, 2, 5]);
        // y (2000..2200) then z (2000..3000) overlap -> z starts a second pass
        assert_eq!(plan.pass_count(), 2);
        assert_eq!(
            plan.passes[1].clips[0].split_reason,
            Some(SplitReason::Overlap)
        );
        let flats: Vec<usize> = plan.ordered_clips().iter().map(|c| c.flat_index).collect();
        assert_eq!(flats, vec![9, 2, 5]);
    }

    #[test]
    fn take_end_metadata_keeps_flat_clip_fields_without_changing_split_rule() {
        let clips = vec![
            clip(0, "job-1", "a", "demos/a", 1000, 2000).with_take_end(2800),
            clip(1, "job-1", "b", "demos/a", 2300, 3000),
        ];
        let plan = plan_passes(&clips);
        // 2300 >= 2000 + 192 so still one pass: appended windows stay in-take in 4C
        assert_eq!(plan.pass_count(), 1);
        assert_eq!(plan.passes[0].clips[0].take_end_tick, 2800);
        assert_eq!(plan.passes[0].clips[1].take_end_tick, 3000);
    }
}
