use crate::camera::CameraTrack;
use crate::model::{EPS, ManifestIssue, ManifestIssueKind, OutputSchedule, PointerEvent, PointerKind, ResolvedPolicy};
use crate::pointer::PointerTrack;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCode {
    EventAfterEnd,
    EventAfterLastSample,
    ImpactMissedBySampling,
    ImpactClippedOutOfViewport,
    ImpactPartiallyVisible,
    MoveSuperseded,
    DuplicateEventAtSameTime,
    ManifestStartsAfterZero,
    ManifestDuplicateTimestamp,
    ManifestOutOfOrder,
    SourceShorterThanOutput,
    VideoMetadataWarning,
}

impl DiagnosticCode {
    pub fn is_critical(self) -> bool {
        matches!(
            self,
            Self::EventAfterEnd
                | Self::EventAfterLastSample
                | Self::ImpactMissedBySampling
                | Self::ImpactClippedOutOfViewport
        )
    }

    pub fn is_info(self) -> bool {
        matches!(self, Self::MoveSuperseded)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    AfterEnd,
    AfterLastSample,
    Superseded,
    Sampled,
    MissedBySampling,
    ClippedOut,
    PartiallyVisible,
    SampledInViewport,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventAudit {
    pub event_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<usize>,
    pub kind: PointerKind,
    pub t: f64,
    pub first_output_frame: Option<usize>,
    pub affected_frame_range: Option<(usize, usize)>,
    pub viewport_visible_frames: usize,
    pub status: EventStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PointerKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_output_frame: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected_frame_range: Option<(usize, usize)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Diagnostic {
    fn global(code: DiagnosticCode, source_line: Option<usize>, t: Option<f64>, first_output_frame: Option<usize>, detail: Option<String>) -> Self {
        Self { code, event_index: None, source_line, kind: None, t, first_output_frame, affected_frame_range: None, detail }
    }

    fn for_event(code: DiagnosticCode, ev: &PointerEvent, first_output_frame: Option<usize>, affected_frame_range: Option<(usize, usize)>, detail: Option<String>) -> Self {
        Self {
            code,
            event_index: Some(ev.source_index),
            source_line: ev.source_line,
            kind: Some(ev.kind),
            t: Some(ev.t.get()),
            first_output_frame,
            affected_frame_range,
            detail,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PreflightSummary {
    pub total_events: usize,
    pub impacts_total: usize,
    pub events_with_errors: usize,
    pub events_with_warnings: usize,
    pub missed_impacts: usize,
    pub clipped_impacts: usize,
    pub superseded_moves: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PreflightReport {
    pub schedule: OutputSchedule,
    pub policy: ResolvedPolicy,
    pub summary: PreflightSummary,
    pub events: Vec<EventAudit>,
    pub diagnostics: Vec<Diagnostic>,
    pub has_critical_warnings: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn analyze_timeline(
    events: &[PointerEvent],
    pointer_track: Option<&PointerTrack>,
    camera_track: &CameraTrack,
    schedule: &OutputSchedule,
    policy: ResolvedPolicy,
    manifest_issues: &[ManifestIssue],
    source_end_sec: Option<f64>,
    extra_warnings: &[String],
) -> PreflightReport {
    let mut diagnostics = Vec::new();
    let mut audits = Vec::with_capacity(events.len());
    let mut error_events: HashSet<usize> = HashSet::new();
    let mut warning_events: HashSet<usize> = HashSet::new();
    let (mut missed_impacts, mut clipped_impacts, mut superseded_moves, mut impacts_total) = (0usize, 0usize, 0usize, 0usize);

    for issue in manifest_issues {
        let code = match issue.kind {
            ManifestIssueKind::StartsAfterZero => DiagnosticCode::ManifestStartsAfterZero,
            ManifestIssueKind::DuplicateTimestamp => DiagnosticCode::ManifestDuplicateTimestamp,
            ManifestIssueKind::OutOfOrder => DiagnosticCode::ManifestOutOfOrder,
        };
        diagnostics.push(Diagnostic::global(code, issue.source_line, Some(issue.t), None, Some(issue.message.clone())));
    }
    if let Some(src_end) = source_end_sec && src_end + EPS < schedule.last_sample_time.get() {
        diagnostics.push(Diagnostic::global(
            DiagnosticCode::SourceShorterThanOutput,
            None,
            Some(src_end),
            schedule.first_sample_at_or_after(src_end),
            Some(format!("{src_end:.6}s < {:.6}s", schedule.last_sample_time.get())),
        ));
    }
    for msg in extra_warnings {
        diagnostics.push(Diagnostic::global(DiagnosticCode::VideoMetadataWarning, None, None, None, Some(msg.clone())));
    }

    type EventDupKey<'a> = (u64, u64, u64, PointerKind, Option<&'a str>, Option<bool>);
    let mut dup_seen: HashMap<EventDupKey<'_>, usize> = HashMap::new();
    let mut ordered_events: Vec<&PointerEvent> = events.iter().collect();
    ordered_events.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()).then_with(|| a.source_index.cmp(&b.source_index)));

    let ripple_sec = pointer_track.map_or(0.0, PointerTrack::ripple_sec);
    let mut move_by_frame: HashMap<usize, Vec<usize>> = HashMap::new();

    for ev in &ordered_events {
        let key = (ev.t.get().to_bits(), ev.pos.x.bits(), ev.pos.y.bits(), ev.kind, ev.cursor.as_deref(), ev.visible);
        if let Some(&first_idx) = dup_seen.get(&key) {
            warning_events.insert(ev.source_index);
            diagnostics.push(Diagnostic::for_event(
                DiagnosticCode::DuplicateEventAtSameTime,
                ev,
                schedule.first_sample_at_or_after(ev.t.get()),
                None,
                Some(format!("event[{first_idx}]")),
            ));
        } else {
            dup_seen.insert(key, ev.source_index);
        }
        if ev.kind == PointerKind::Move && let Some(fidx) = schedule.first_sample_at_or_after(ev.t.get()) {
            move_by_frame.entry(fidx).or_default().push(ev.source_index);
        }
    }

    let superseded_set: HashSet<usize> = move_by_frame.values()
        .filter(|v| v.len() > 1)
        .flat_map(|v| v[..v.len() - 1].iter().copied())
        .collect();

    let mut by_source: Vec<&PointerEvent> = events.iter().collect();
    by_source.sort_by_key(|e| e.source_index);

    for ev in by_source {
        let t = ev.t.get();
        let is_impact = ev.kind.is_impact();
        if is_impact { impacts_total += 1; }
        let first_frame = schedule.first_sample_at_or_after(t);

        let (affected, visible, status) = if t > schedule.requested_duration.get() + EPS {
            error_events.insert(ev.source_index);
            if is_impact { missed_impacts += 1; }
            diagnostics.push(Diagnostic::for_event(DiagnosticCode::EventAfterEnd, ev, None, None, None));
            (None, 0, EventStatus::AfterEnd)
        } else if first_frame.is_none() {
            error_events.insert(ev.source_index);
            if is_impact { missed_impacts += 1; }
            diagnostics.push(Diagnostic::for_event(DiagnosticCode::EventAfterLastSample, ev, None, None, None));
            (None, 0, EventStatus::AfterLastSample)
        } else if !is_impact {
            let fi = first_frame.unwrap();
            let vis = usize::from(camera_track.evaluate(schedule.fps.frame_time(fi)).viewport().contains_point(ev.pos.x.get(), ev.pos.y.get()));
            let superseded = superseded_set.contains(&ev.source_index);
            if superseded {
                superseded_moves += 1;
                diagnostics.push(Diagnostic::for_event(DiagnosticCode::MoveSuperseded, ev, first_frame, Some((fi, fi)), None));
            }
            (Some((fi, fi)), vis, if superseded { EventStatus::Superseded } else { EventStatus::Sampled })
        } else if let Some((f0, f1)) = schedule.active_frame_range(t, t + ripple_sec) {
            let total_active = f1 - f0 + 1;
            let vis = (f0..=f1).filter(|&fi| camera_track.evaluate(schedule.fps.frame_time(fi)).viewport().contains_point(ev.pos.x.get(), ev.pos.y.get())).count();
            let truncated_end = t + ripple_sec > schedule.encoded_duration.get() + EPS;
            let st = if vis == 0 {
                error_events.insert(ev.source_index);
                clipped_impacts += 1;
                diagnostics.push(Diagnostic::for_event(DiagnosticCode::ImpactClippedOutOfViewport, ev, first_frame, Some((f0, f1)), None));
                EventStatus::ClippedOut
            } else if vis < total_active || truncated_end {
                warning_events.insert(ev.source_index);
                diagnostics.push(Diagnostic::for_event(DiagnosticCode::ImpactPartiallyVisible, ev, first_frame, Some((f0, f1)), Some(format!("{vis}/{total_active} truncated_end={truncated_end}"))));
                EventStatus::PartiallyVisible
            } else {
                EventStatus::SampledInViewport
            };
            (Some((f0, f1)), vis, st)
        } else {
            error_events.insert(ev.source_index);
            missed_impacts += 1;
            diagnostics.push(Diagnostic::for_event(DiagnosticCode::ImpactMissedBySampling, ev, first_frame, None, None));
            (None, 0, EventStatus::MissedBySampling)
        };

        audits.push(EventAudit {
            event_index: ev.source_index,
            source_line: ev.source_line,
            kind: ev.kind,
            t,
            first_output_frame: if matches!(status, EventStatus::AfterEnd | EventStatus::AfterLastSample) { None } else { first_frame },
            affected_frame_range: affected,
            viewport_visible_frames: visible,
            status,
        });
    }

    let has_critical_warnings = diagnostics.iter().any(|d| d.code.is_critical());
    PreflightReport {
        schedule: *schedule,
        policy,
        summary: PreflightSummary {
            total_events: events.len(),
            impacts_total,
            events_with_errors: error_events.len(),
            events_with_warnings: warning_events.len(),
            missed_impacts,
            clipped_impacts,
            superseded_moves,
        },
        events: audits,
        diagnostics,
        has_critical_warnings,
    }
}
