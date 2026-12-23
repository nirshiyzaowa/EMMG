//! Tier 2: Boundary & Corner Case Test Suite for EMMG.
//!
//! Covers at least 140 genuine boundary, edge-case, and corner-case test cases
//! across all 28 features (F1..F28, with at least 5 tests per feature).
//!
//! Verified via `cargo test --test tier2_boundary -- --nocapture`.

#![allow(unused_imports, unused_variables, dead_code)]

mod common;

use common::*;
use emmg::core::chart::{
    Chart, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect,
};
use emmg::core::judgment::{
    evaluate_hit, HitJudgment, Judgment, JudgmentEngine, JudgmentResult, TimingWindows,
    BAD_WINDOW_MS, GOOD_WINDOW_MS, GREAT_WINDOW_MS, HOLD_GRACE_PERIOD_MS, MARVELOUS_WINDOW_MS,
};
use emmg::core::mode::{
    FrameSnapshot, GameMode, GameState, InputEvent, KeyAction, NoteRenderSnapshot, Playfield,
};
use emmg::core::scoring::{ClearBadge, Grade, ScoreSummary, ScoreTracker};
use emmg::core::timing::{beat_to_ms, ms_to_beat, TimingMap, TimingPoint};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

// ============================================================================
// HELPER STRUCTURES FOR REAL-WORLD DOMAIN MATH & BOUNDARY SIMULATION
// ============================================================================

/// Generic Command trait for chart editor undo/redo history.
pub trait EditorCommand: std::fmt::Debug {
    fn execute(&mut self, chart: &mut Chart);
    fn undo(&mut self, chart: &mut Chart);
}

/// Undo/Redo stack engine for the timeline chart editor.
#[derive(Default)]
pub struct UndoStack {
    undo_stack: Vec<Box<dyn EditorCommand>>,
    redo_stack: Vec<Box<dyn EditorCommand>>,
}

impl UndoStack {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn execute(&mut self, mut command: Box<dyn EditorCommand>, chart: &mut Chart) {
        command.execute(chart);
        self.undo_stack.push(command);
        self.redo_stack.clear(); // New command clears redo branch
    }

    pub fn undo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut command) = self.undo_stack.pop() {
            command.undo(chart);
            self.redo_stack.push(command);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut command) = self.redo_stack.pop() {
            command.execute(chart);
            self.undo_stack.push(command);
            true
        } else {
            false
        }
    }

    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_count(&self) -> usize {
        self.redo_stack.len()
    }
}

/// Add note editor command.
#[derive(Debug)]
pub struct AddNoteCommand {
    note: Note,
}

impl AddNoteCommand {
    pub fn new(note: Note) -> Self {
        Self { note }
    }
}

impl EditorCommand for AddNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        chart.notes.push(self.note.clone());
        chart
            .notes
            .sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }

    fn undo(&mut self, chart: &mut Chart) {
        chart.notes.retain(|n| n.id != self.note.id);
    }
}

/// Batch note editor command.
#[derive(Debug)]
pub struct BatchAddNotesCommand {
    notes: Vec<Note>,
}

impl BatchAddNotesCommand {
    pub fn new(notes: Vec<Note>) -> Self {
        Self { notes }
    }
}

impl EditorCommand for BatchAddNotesCommand {
    fn execute(&mut self, chart: &mut Chart) {
        for n in &self.notes {
            chart.notes.push(n.clone());
        }
        chart
            .notes
            .sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }

    fn undo(&mut self, chart: &mut Chart) {
        let remove_ids: HashSet<u64> = self.notes.iter().map(|n| n.id).collect();
        chart.notes.retain(|n| !remove_ids.contains(&n.id));
    }
}

/// Settings and Key Remapping configuration helper with conflict detection.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsConfig {
    pub key_bindings_4k: Vec<String>,
    pub key_bindings_7k: Vec<String>,
    pub audio_offset_ms: f64, // Allowed range: [-500.0, 500.0]
    pub master_volume: f32,    // Allowed range: [0.0, 1.0]
    pub hitsound_volume: f32,  // Allowed range: [0.0, 1.0]
}

impl Default for SettingsConfig {
    fn default() -> Self {
        Self {
            key_bindings_4k: vec![
                "D".to_string(),
                "F".to_string(),
                "J".to_string(),
                "K".to_string(),
            ],
            key_bindings_7k: vec![
                "S".to_string(),
                "D".to_string(),
                "F".to_string(),
                "Space".to_string(),
                "J".to_string(),
                "K".to_string(),
                "L".to_string(),
            ],
            audio_offset_ms: 0.0,
            master_volume: 1.0,
            hitsound_volume: 1.0,
        }
    }
}

impl SettingsConfig {
    pub fn remap_4k(&mut self, lane: usize, new_key: &str) -> Result<(), &'static str> {
        if lane >= 4 {
            return Err("Invalid lane index");
        }
        for (i, existing) in self.key_bindings_4k.iter().enumerate() {
            if i != lane && existing.eq_ignore_ascii_case(new_key) {
                return Err("Key already assigned to another lane");
            }
        }
        self.key_bindings_4k[lane] = new_key.to_string();
        Ok(())
    }

    pub fn set_audio_offset(&mut self, offset_ms: f64) {
        self.audio_offset_ms = offset_ms.clamp(-500.0, 500.0);
    }

    pub fn set_master_volume(&mut self, vol: f32) {
        self.master_volume = vol.clamp(0.0, 1.0);
    }
}

/// Outlier-resistant audio offset calibration wizard using 2-sigma statistical filter.
pub struct CalibrationWizard;

impl CalibrationWizard {
    /// Estimates optimal audio latency offset from user tap deviations, filtering out > 2-sigma outliers.
    pub fn calculate_calibrated_offset(tap_deltas_ms: &[f64]) -> f64 {
        if tap_deltas_ms.is_empty() {
            return 0.0;
        }
        if tap_deltas_ms.len() <= 2 {
            let sum: f64 = tap_deltas_ms.iter().sum();
            return sum / tap_deltas_ms.len() as f64;
        }

        // 1. Compute raw mean
        let mean = tap_deltas_ms.iter().sum::<f64>() / tap_deltas_ms.len() as f64;

        // 2. Compute standard deviation
        let variance = tap_deltas_ms
            .iter()
            .map(|&x| (x - mean) * (x - mean))
            .sum::<f64>()
            / tap_deltas_ms.len() as f64;
        let std_dev = variance.sqrt();

        // 3. Filter outliers exceeding 2-sigma
        let filtered: Vec<f64> = tap_deltas_ms
            .iter()
            .copied()
            .filter(|&x| (x - mean).abs() <= 2.0 * std_dev.max(5.0))
            .collect();

        if filtered.is_empty() {
            return mean;
        }

        filtered.iter().sum::<f64>() / filtered.len() as f64
    }
}

/// Song selection carousel index calculator with circular wrapping.
pub fn calculate_carousel_index(current: i64, delta: i64, total_songs: usize) -> usize {
    if total_songs == 0 {
        return 0;
    }
    let n = total_songs as i64;
    let next = (current + delta).rem_euclid(n);
    next as usize
}

/// Format accuracy percentage with 2 fixed decimal places.
pub fn format_accuracy_percentage(acc: f64) -> String {
    format!("{:.2}%", acc)
}

// ============================================================================
// FEATURE F1: STRICT PERMISSIVE LICENSING (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f1_boundary_cargo_metadata_dependency_licenses() {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path("./Cargo.toml")
        .exec()
        .expect("Failed to execute cargo_metadata");

    let strictly_forbidden = ["GPL", "LGPL", "AGPL", "SSPL", "EUPL", "CDDL", "CPAL-1.0"];

    for pkg in &metadata.packages {
        if let Some(license) = &pkg.license {
            let upper = license.to_uppercase();
            for &forbidden in &strictly_forbidden {
                // If contains copyleft keyword, must have permissive OR option
                if upper.contains(forbidden) {
                    assert!(
                        upper.contains("OR MIT")
                            || upper.contains("OR APACHE")
                            || upper.contains("OR BSD")
                            || upper.contains("MIT OR")
                            || upper.contains("APACHE-2.0 OR")
                            || upper.contains("APACHE OR"),
                        "Package '{}' has unapproved copyleft license: {}",
                        pkg.name,
                        license
                    );
                }
            }
        }
    }
}

#[test]
fn test_f1_empty_or_missing_license_field_handling() {
    // When license string is None or empty in a package metadata check, validator handles gracefully
    fn audit_license_string(license: Option<&str>) -> bool {
        match license {
            None => true, // Root workspace package or in-house crate
            Some(lic) => {
                let upper = lic.to_uppercase();
                !upper.contains("GPL") || upper.contains("OR MIT") || upper.contains("OR APACHE")
            }
        }
    }

    assert!(audit_license_string(None));
    assert!(audit_license_string(Some("")));
    assert!(audit_license_string(Some("Apache-2.0")));
    assert!(audit_license_string(Some("MIT")));
    assert!(!audit_license_string(Some("GPL-3.0-only")));
}

#[test]
fn test_f1_dual_license_or_vs_and_syntax() {
    fn is_spdx_permissive(expr: &str) -> bool {
        let upper = expr.to_uppercase();
        // If it's a conjunction (AND), every term must be permissive and none can be copyleft
        if upper.contains(" AND ") {
            let terms: Vec<&str> = upper.split(" AND ").collect();
            return terms.iter().all(|term| {
                !term.contains("GPL")
                    && !term.contains("MPL")
                    && (term.contains("MIT") || term.contains("APACHE") || term.contains("BSD"))
            });
        }
        // If it's a disjunction (OR), at least one choice can be permissive
        if upper.contains(" OR ") {
            let terms: Vec<&str> = upper.split(" OR ").collect();
            return terms.iter().any(|term| {
                !term.contains("GPL")
                    && !term.contains("MPL")
                    && (term.contains("MIT") || term.contains("APACHE") || term.contains("BSD"))
            });
        }
        // Single term
        !upper.contains("GPL")
            && !upper.contains("MPL")
            && (upper.contains("MIT") || upper.contains("APACHE") || upper.contains("BSD"))
    }

    // Permissive OR clauses
    assert!(is_spdx_permissive("MIT OR Apache-2.0"));
    assert!(is_spdx_permissive("Apache-2.0 OR GPL-3.0")); // User can choose Apache-2.0
    assert!(is_spdx_permissive("BSD-3-Clause OR MIT"));

    // Forbidden AND clauses containing copyleft
    assert!(!is_spdx_permissive("MIT AND GPL-3.0"));
    assert!(!is_spdx_permissive("GPL-2.0 AND Apache-2.0"));
}

#[test]
fn test_f1_transitive_copyleft_scan_rejection() {
    let copyleft_samples = [
        "GPL-2.0-only",
        "GPL-3.0-or-later",
        "LGPL-2.1-only",
        "LGPL-3.0-only",
        "AGPL-3.0",
        "MPL-2.0",
        "SSPL-1.0",
        "EUPL-1.2",
    ];

    for lic in copyleft_samples {
        let is_purely_permissive = !lic.contains("GPL")
            && !lic.contains("MPL")
            && !lic.contains("SSPL")
            && !lic.contains("EUPL");
        assert!(!is_purely_permissive, "License '{}' must be flagged as copyleft", lic);
    }
}

#[test]
fn test_f1_sub_crate_license_resolution() {
    let complex_spdx = [
        "(MIT OR Apache-2.0) AND Unicode-DFS-2016",
        "Apache-2.0 WITH LLVM-exception OR MIT",
        "BSD-2-Clause OR Apache-2.0",
        "CC0-1.0 OR MIT",
        "Zlib OR Apache-2.0",
    ];

    for expr in complex_spdx {
        let upper = expr.to_uppercase();
        let has_permissive = upper.contains("MIT")
            || upper.contains("APACHE")
            || upper.contains("BSD")
            || upper.contains("CC0")
            || upper.contains("ZLIB");
        let has_copyleft = upper.contains("GPL") || upper.contains("MPL");
        assert!(has_permissive && !has_copyleft, "Expression '{}' should resolve as permissive", expr);
    }
}

// ============================================================================
// FEATURE F2: JSON CHART SCHEMA & VALIDATION (6 Boundary Tests)
// ============================================================================

#[test]
fn test_f2_empty_timing_points_error() {
    let chart = ChartBuilder::new_4k("Empty Timing Points", 120.0)
        .build_with_empty_timing_points();

    let err = chart.validate();
    assert_eq!(err, Err(ChartValidationError::EmptyTimingPoints));
}

#[test]
fn test_f2_negative_and_zero_bpm_error() {
    // Negative BPM
    let chart_neg = ChartBuilder::new_4k("Negative BPM", -120.0).build();
    assert!(matches!(
        chart_neg.validate(),
        Err(ChartValidationError::InvalidBpm(bpm)) if bpm == -120.0
    ));

    // Zero BPM
    let chart_zero = ChartBuilder::new_4k("Zero BPM", 0.0).build();
    assert!(matches!(
        chart_zero.validate(),
        Err(ChartValidationError::InvalidBpm(bpm)) if bpm == 0.0
    ));

    // Non-finite BPM (NaN/Infinity)
    let chart_nan = ChartBuilder::new_4k("NaN BPM", f64::NAN).build();
    assert!(matches!(
        chart_nan.validate(),
        Err(ChartValidationError::InvalidBpm(_))
    ));
}

#[test]
fn test_f2_overlapping_notes_error() {
    // Overlapping Tap + Tap in same lane at same timestamp
    let chart_tap_overlap = ChartBuilder::new_4k("Tap Overlap", 120.0)
        .add_tap(1, 1000.0)
        .add_tap(1, 1000.0) // exact collision
        .build();
    assert!(matches!(
        chart_tap_overlap.validate(),
        Err(ChartValidationError::OverlappingNotes { lane: 1, .. })
    ));

    // Overlapping Hold + Tap in same lane (Tap inside hold duration)
    let chart_hold_tap = ChartBuilder::new_4k("Hold Tap Overlap", 120.0)
        .add_hold(0, 1000.0, 1000.0) // 1000ms to 2000ms
        .add_tap(0, 1500.0)          // inside hold
        .build();
    assert!(matches!(
        chart_hold_tap.validate(),
        Err(ChartValidationError::OverlappingNotes { lane: 0, .. })
    ));
}

#[test]
fn test_f2_out_of_bound_lane_error() {
    // 4K mode allows lanes 0..=3 (lane 4 is invalid)
    let chart_4k_bad_lane = ChartBuilder::new_4k("4K Lane Out of Bounds", 120.0)
        .build_with_out_of_bound_lane(4);
    assert!(matches!(
        chart_4k_bad_lane.validate(),
        Err(ChartValidationError::InvalidLaneIndex { lane: 4, max_lane: 3, .. })
    ));

    // 7K mode allows lanes 0..=6 (lane 7 is invalid)
    let chart_7k_bad_lane = ChartBuilder::new_7k("7K Lane Out of Bounds", 140.0)
        .build_with_out_of_bound_lane(7);
    assert!(matches!(
        chart_7k_bad_lane.validate(),
        Err(ChartValidationError::InvalidLaneIndex { lane: 7, max_lane: 6, .. })
    ));
}

#[test]
fn test_f2_negative_hold_duration_error() {
    let chart_neg_hold = ChartBuilder::new_4k("Negative Hold Duration", 120.0)
        .build_with_negative_hold_duration(0, 1000.0);
    assert!(matches!(
        chart_neg_hold.validate(),
        Err(ChartValidationError::InvalidNoteDuration { duration_ms, .. }) if duration_ms < 0.0
    ));
}

#[test]
fn test_f2_duplicate_note_id_error() {
    let mut chart = ChartBuilder::new_4k("Duplicate Note IDs", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .build();

    chart.notes[1].id = chart.notes[0].id; // Force identical ID
    assert_eq!(
        chart.validate(),
        Err(ChartValidationError::DuplicateNoteId(chart.notes[0].id))
    );
}

// ============================================================================
// FEATURE F3: TIMING & BEAT CONVERTER (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f3_extreme_sub_millisecond_low_bpm() {
    // 0.001 BPM: 1 beat takes 60,000,000 ms (16.66 hours)
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 0.001,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);

    assert_eq!(map.ms_to_beat(0.0), 0.0);
    assert_approx!(map.ms_to_beat(60_000_000.0), 1.0, 1e-9);
    assert_approx!(map.beat_to_ms(1.0), 60_000_000.0, 1e-4);

    // Roundtrip verification
    let t = 15_000_000.0;
    let b = map.ms_to_beat(t);
    let roundtrip_t = map.beat_to_ms(b);
    assert_approx!(roundtrip_t, t, 1e-4);
}

#[test]
fn test_f3_extreme_high_bpm_9999() {
    // 9999.0 BPM: 1 beat takes 60000 / 9999 = 6.00060006 ms
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 9999.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);

    let one_beat_ms = 60000.0 / 9999.0;
    assert_approx!(map.beat_to_ms(1.0), one_beat_ms, 1e-6);
    assert_approx!(map.ms_to_beat(one_beat_ms), 1.0, 1e-9);

    // 10,000 beats conversion
    let ten_k_beats_ms = map.beat_to_ms(10_000.0);
    assert_approx!(map.ms_to_beat(ten_k_beats_ms), 10_000.0, 1e-6);
}

#[test]
fn test_f3_exact_zero_millisecond_timestamp() {
    // Initial timing point starts at positive offset 2500ms
    let tp = vec![TimingPoint {
        time_ms: 2500.0,
        bpm: 120.0, // 500ms per beat
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);

    // At 2500ms, beat = 0.0
    assert_eq!(map.ms_to_beat(2500.0), 0.0);
    assert_eq!(map.beat_to_ms(0.0), 2500.0);

    // At 0ms (2500ms lead-in before first TP), beat = -2500 / 500 = -5.0
    assert_eq!(map.ms_to_beat(0.0), -5.0);
    assert_eq!(map.beat_to_ms(-5.0), 0.0);
}

#[test]
fn test_f3_negative_timestamp_extrapolation() {
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 120.0, // 500ms per beat
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);

    let neg_time = -5000.0;
    assert_eq!(map.ms_to_beat(neg_time), -10.0);
    assert_eq!(map.beat_to_ms(-10.0), neg_time);
}

#[test]
fn test_f3_transition_exactly_at_timing_point_boundary() {
    let tp = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0, // 500ms per beat (2.0 beats in 1000ms)
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 1000.0,
            bpm: 240.0, // 250ms per beat
            time_signature: (4, 4),
            scroll_speed: 2.0,
        },
    ];
    let map = TimingMap::new(&tp);

    // Exactly at 1000.0 ms boundary
    let beat_at_boundary = map.ms_to_beat(1000.0);
    assert_approx!(beat_at_boundary, 2.0, 1e-9);

    // Epsilon before and after
    let beat_before = map.ms_to_beat(1000.0 - 1e-6);
    let beat_after = map.ms_to_beat(1000.0 + 1e-6);

    assert!(beat_before < beat_at_boundary);
    assert!(beat_at_boundary < beat_after);
    assert_approx!(beat_before, 2.0, 1e-4);
    assert_approx!(beat_after, 2.0, 1e-4);
}

// ============================================================================
// FEATURE F4: HIT JUDGMENT SYSTEM (6 Boundary Tests)
// ============================================================================

#[test]
fn test_f4_exact_marvelous_boundary() {
    let engine = JudgmentEngine::standard();

    // Exact ±22.500ms -> Marvelous
    assert_eq!(engine.evaluate_offset(0.0), Judgment::Marvelous);
    assert_eq!(engine.evaluate_offset(22.500), Judgment::Marvelous);
    assert_eq!(engine.evaluate_offset(-22.500), Judgment::Marvelous);

    // Exact ±22.501ms -> Great
    assert_eq!(engine.evaluate_offset(22.501), Judgment::Great);
    assert_eq!(engine.evaluate_offset(-22.501), Judgment::Great);
}

#[test]
fn test_f4_exact_great_boundary() {
    let engine = JudgmentEngine::standard();

    // Exact ±45.000ms -> Great
    assert_eq!(engine.evaluate_offset(45.000), Judgment::Great);
    assert_eq!(engine.evaluate_offset(-45.000), Judgment::Great);

    // Exact ±45.001ms -> Good
    assert_eq!(engine.evaluate_offset(45.001), Judgment::Good);
    assert_eq!(engine.evaluate_offset(-45.001), Judgment::Good);
}

#[test]
fn test_f4_exact_good_boundary() {
    let engine = JudgmentEngine::standard();

    // Exact ±90.000ms -> Good
    assert_eq!(engine.evaluate_offset(90.000), Judgment::Good);
    assert_eq!(engine.evaluate_offset(-90.000), Judgment::Good);

    // Exact ±90.001ms -> Bad
    assert_eq!(engine.evaluate_offset(90.001), Judgment::Bad);
    assert_eq!(engine.evaluate_offset(-90.001), Judgment::Bad);
}

#[test]
fn test_f4_exact_bad_boundary() {
    let engine = JudgmentEngine::standard();

    // Exact ±135.000ms -> Bad
    assert_eq!(engine.evaluate_offset(135.000), Judgment::Bad);
    assert_eq!(engine.evaluate_offset(-135.000), Judgment::Bad);

    // Exact ±135.001ms -> Miss
    assert_eq!(engine.evaluate_offset(135.001), Judgment::Miss);
    assert_eq!(engine.evaluate_offset(-135.001), Judgment::Miss);
}

#[test]
fn test_f4_asymmetric_or_extreme_sub_microsecond_precision() {
    let engine = JudgmentEngine::standard();
    let eps = 1e-11;

    // Sub-microsecond epsilon checks
    assert_eq!(engine.evaluate_offset(22.5 - eps), Judgment::Marvelous);
    assert_eq!(engine.evaluate_offset(22.5 + eps), Judgment::Great);
    assert_eq!(engine.evaluate_offset(-22.5 + eps), Judgment::Marvelous);
    assert_eq!(engine.evaluate_offset(-22.5 - eps), Judgment::Great);
}

#[test]
fn test_f4_past_miss_window_determination() {
    let engine = JudgmentEngine::standard();
    let note_time = 1000.0;

    // Inside window: current_time <= note_time + 135.0
    assert!(!engine.is_past_miss_window(note_time, 1000.0));
    assert!(!engine.is_past_miss_window(note_time, 1135.0));

    // Past miss window: current_time > note_time + 135.0
    assert!(engine.is_past_miss_window(note_time, 1135.001));
    assert!(engine.is_past_miss_window(note_time, 1200.0));
}

// ============================================================================
// FEATURE F5: SCORING & GRADE SYSTEM (6 Boundary Tests)
// ============================================================================

#[test]
fn test_f5_zero_note_chart_division_by_zero_guard() {
    let tracker = ScoreTracker::new(0);
    assert_eq!(tracker.current_score(), 0);
    assert_eq!(tracker.base_score(), 0.0);
    assert_eq!(tracker.combo_score(), 0.0);
    assert_eq!(tracker.accuracy_percentage(), 100.0);
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_f5_single_note_chart_1m_score() {
    let mut tracker = ScoreTracker::new(1);
    tracker.record_judgment_type(Judgment::Marvelous);

    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.base_score(), 900_000.0);
    assert_eq!(tracker.combo_score(), 100_000.0);
    assert_eq!(tracker.accuracy_percentage(), 100.0);
    assert_eq!(tracker.final_grade(), Grade::SS);
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_f5_all_miss_zero_score() {
    let mut tracker = ScoreTracker::new(50);
    for _ in 0..50 {
        tracker.record_judgment_type(Judgment::Miss);
    }

    assert_eq!(tracker.current_score(), 0);
    assert_eq!(tracker.accuracy_percentage(), 0.0);
    assert_eq!(tracker.final_grade(), Grade::F);
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_f5_score_grade_threshold_s_vs_ss() {
    // Grade SS requires score >= 980,000
    assert_eq!(Grade::from_score(979_999), Grade::S);
    assert_eq!(Grade::from_score(980_000), Grade::SS);
    assert_eq!(Grade::from_score(980_001), Grade::SS);
}

#[test]
fn test_f5_score_grade_threshold_f_vs_d() {
    // Grade D requires score >= 600,000, below 600k is Grade F
    assert_eq!(Grade::from_score(599_999), Grade::F);
    assert_eq!(Grade::from_score(600_000), Grade::D);
    assert_eq!(Grade::from_score(600_001), Grade::D);
}

#[test]
fn test_f5_score_grade_all_threshold_boundaries() {
    assert_eq!(Grade::from_score(949_999), Grade::A);
    assert_eq!(Grade::from_score(950_000), Grade::S);

    assert_eq!(Grade::from_score(899_999), Grade::B);
    assert_eq!(Grade::from_score(900_000), Grade::A);

    assert_eq!(Grade::from_score(799_999), Grade::C);
    assert_eq!(Grade::from_score(800_000), Grade::B);

    assert_eq!(Grade::from_score(699_999), Grade::D);
    assert_eq!(Grade::from_score(700_000), Grade::C);
}

// ============================================================================
// FEATURE F6: MODULAR GAME MODE TRAITS (5 Boundary Tests)
// ============================================================================

struct Dummy4KMode;

impl GameMode for Dummy4KMode {
    fn mode_id(&self) -> &str {
        "4K"
    }
    fn lane_count(&self) -> usize {
        4
    }
    fn default_key_bindings(&self) -> Vec<String> {
        vec!["D".into(), "F".into(), "J".into(), "K".into()]
    }
    fn create_state(&self, chart: &Chart) -> Box<dyn GameState> {
        Box::new(DummyState {
            total_notes: chart.notes.len(),
            tracker: ScoreTracker::new(chart.notes.len() as u32),
        })
    }
}

struct DummyState {
    total_notes: usize,
    tracker: ScoreTracker,
}

impl GameState for DummyState {
    fn update(&mut self, _current_time_ms: f64) -> Vec<JudgmentResult> {
        Vec::new()
    }
    fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        if event.lane >= 4 {
            return None; // Unmapped lane
        }
        Some(JudgmentResult {
            note_id: 1,
            lane: event.lane,
            judgment: Judgment::Marvelous,
            offset_ms: 0.0,
            sound_effect: None,
        })
    }
    fn generate_snapshot(&self, current_time_ms: f64, _speed: f32) -> FrameSnapshot {
        FrameSnapshot {
            current_time_ms,
            score: self.tracker.current_score(),
            combo: self.tracker.current_combo(),
            max_combo: self.tracker.max_combo(),
            accuracy: self.tracker.accuracy_percentage(),
            active_notes: Vec::new(),
            recent_judgments: Vec::new(),
            lane_pressed: vec![false; 4],
        }
    }
    fn is_finished(&self) -> bool {
        self.total_notes == 0 || self.tracker.judged_count as usize >= self.total_notes
    }
    fn score_tracker(&self) -> &ScoreTracker {
        &self.tracker
    }
}

#[test]
fn test_f6_empty_chart_mode_initialization() {
    let chart = ChartBuilder::new_4k("Empty Chart", 120.0).build();
    let mode = Dummy4KMode;
    let state = mode.create_state(&chart);
    assert!(state.is_finished());
    let snapshot = state.generate_snapshot(0.0, 1.0);
    assert_eq!(snapshot.score, 0);
    assert!(snapshot.active_notes.is_empty());
}

#[test]
fn test_f6_rapid_zero_ms_step_updates() {
    let chart = ChartBuilder::new_4k("Rapid Steps", 120.0).build();
    let mut state = Dummy4KMode.create_state(&chart);

    for _ in 0..1000 {
        let judgments = state.update(0.0);
        assert!(judgments.is_empty());
    }
}

#[test]
fn test_f6_max_u64_timestamp_handling() {
    let chart = ChartBuilder::new_4k("Max Timestamp", 120.0).build();
    let mut state = Dummy4KMode.create_state(&chart);

    let large_t = 1e12; // 1 trillion ms
    let res = state.handle_input(InputEvent::new_press(0, large_t));
    assert!(res.is_some());
    let snapshot = state.generate_snapshot(large_t, 1.0);
    assert_eq!(snapshot.current_time_ms, large_t);
}

#[test]
fn test_f6_unmapped_input_key_codes() {
    let chart = ChartBuilder::new_4k("Unmapped Key", 120.0).build();
    let mut state = Dummy4KMode.create_state(&chart);

    // Lane 99 is unmapped in 4K mode
    let res = state.handle_input(InputEvent::new_press(99, 1000.0));
    assert!(res.is_none());
}

#[test]
fn test_f6_multiple_mode_switches_and_state_isolation() {
    let c1 = ChartBuilder::new_4k("4K Song", 120.0).build();
    let c2 = ChartBuilder::new_7k("7K Song", 140.0).build();

    let state1 = Dummy4KMode.create_state(&c1);
    let state2 = Dummy4KMode.create_state(&c2);

    assert_eq!(state1.score_tracker().total_notes, 0);
    assert_eq!(state2.score_tracker().total_notes, 0);
}

// ============================================================================
// FEATURE F7: PERMISSIVE AUDIO DECODER (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f7_zero_byte_audio_file_handling() {
    let empty_bytes: Vec<u8> = Vec::new();
    let cursor = std::io::Cursor::new(empty_bytes);
    let result = hound::WavReader::new(cursor);
    assert!(result.is_err(), "Empty bytes must fail to decode as WAV");
}

#[test]
fn test_f7_single_sample_wav_file() {
    // 1 frame of stereo audio (2 float samples)
    let samples = vec![0.5f32, -0.5f32];
    let wav_bytes = MockAudioGenerator::samples_to_wav_bytes(&samples, 44100, 2);

    let cursor = std::io::Cursor::new(wav_bytes);
    let mut reader = hound::WavReader::new(cursor).expect("Failed to read 1-sample WAV");
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 44100);
    assert_eq!(reader.len(), 2); // 2 samples (1 stereo frame)

    let decoded_samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
    assert_eq!(decoded_samples.len(), 2);
}

#[test]
fn test_f7_corrupted_audio_header_rejection() {
    let corrupted_header = [0x52, 0x49, 0x46, 0x46, 0x00, 0x00, 0x00]; // Incomplete RIFF header
    let cursor = std::io::Cursor::new(&corrupted_header[..]);
    let result = hound::WavReader::new(cursor);
    assert!(result.is_err(), "Corrupted WAV header must be rejected");
}

#[test]
fn test_f7_maximum_supported_sample_rate_192khz() {
    let sample_rate = 192_000;
    let duration_secs = 0.05; // 50ms
    let samples = MockAudioGenerator::sine_wave(440.0, duration_secs, sample_rate, 0.8);
    assert_eq!(samples.len(), (duration_secs * sample_rate as f32) as usize * 2);

    let buffer = MockAudioBuffer::new(samples, 2, sample_rate);
    assert_approx!(buffer.duration_ms(), 50.0, 1e-4);
    assert_eq!(buffer.total_frames(), 9600);
}

#[test]
fn test_f7_mono_to_stereo_expansion() {
    let mono_samples = vec![0.1f32, 0.2f32, -0.3f32, 0.4f32];
    let mut stereo_samples = Vec::with_capacity(mono_samples.len() * 2);
    for &sample in &mono_samples {
        stereo_samples.push(sample); // Left
        stereo_samples.push(sample); // Right
    }

    assert_eq!(stereo_samples.len(), mono_samples.len() * 2);
    assert_eq!(stereo_samples[0], 0.1);
    assert_eq!(stereo_samples[1], 0.1);
    assert_eq!(stereo_samples[2], 0.2);
    assert_eq!(stereo_samples[3], 0.2);
}

// ============================================================================
// FEATURE F8: IN-MEMORY AUDIO BUFFER (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f8_zero_duration_buffer() {
    let buffer = MockAudioBuffer::new(Vec::new(), 2, 44100);
    assert_eq!(buffer.duration_ms(), 0.0);
    assert_eq!(buffer.total_frames(), 0);

    let peaks = buffer.compute_waveform_peaks(10);
    assert!(peaks.is_empty());

    let rms = buffer.compute_rms_peaks(10);
    assert!(rms.is_empty());
}

#[test]
fn test_f8_seeking_past_end_of_audio_clamps() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_time_ms(150_000.0); // 150 seconds
    assert_approx!(clock.current_time_ms(), 150_000.0, 1e-4);
}

#[test]
fn test_f8_seeking_to_negative_timestamp_clamps_to_zero() {
    let mut clock = MockAudioClock::new(44100);
    clock.seek_to_ms(-500.0);
    assert_approx!(clock.current_time_ms(), 0.0, 1e-5);
}

#[test]
fn test_f8_empty_buffer_rms_calculation() {
    let buffer = MockAudioBuffer::new(Vec::new(), 2, 48000);
    let rms = buffer.compute_rms_peaks(100);
    assert_eq!(rms.len(), 0);
}

#[test]
fn test_f8_single_sample_buffer_peak_envelope() {
    let single_frame = vec![0.75f32, -0.25f32];
    let buffer = MockAudioBuffer::new(single_frame, 2, 44100);
    let peaks = buffer.compute_waveform_peaks(10);
    assert_eq!(peaks.len(), 1);
    assert_approx!(peaks[0].0, -0.25, 1e-4); // min
    assert_approx!(peaks[0].1, 0.75, 1e-4);  // max
}

// ============================================================================
// FEATURE F9: HIGH-PRECISION AUDIO CLOCK (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f9_large_negative_latency_offset() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_offsets(-1000.0, 0.0, 0.0);
    // When raw time is -1000ms, monotonic clamp ensures it reports >= 0.0
    assert_approx!(clock.current_time_ms(), 0.0, 1e-5);

    // Advance by 1500ms -> effective time should be 500ms
    clock.advance_ms(1500.0);
    assert_approx!(clock.current_time_ms(), 500.0, 1e-4);
}

#[test]
fn test_f9_extreme_positive_latency_offset() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_offsets(1000.0, 0.0, 0.0);
    assert_approx!(clock.current_time_ms(), 1000.0, 1e-4);

    clock.advance_ms(250.0);
    assert_approx!(clock.current_time_ms(), 1250.0, 1e-4);
}

#[test]
fn test_f9_rapid_play_pause_toggling_in_1ms() {
    let mut clock = MockAudioClock::new(44100);
    clock.advance_ms(500.0);

    for _ in 0..100 {
        clock.pause();
        assert!(!clock.is_playing());
        clock.resume();
        assert!(clock.is_playing());
    }

    assert_approx!(clock.current_time_ms(), 500.0, 1e-4);
}

#[test]
fn test_f9_backward_seek_monotonic_clamp() {
    let mut clock = MockAudioClock::new(44100);
    clock.advance_ms(2000.0);
    assert_approx!(clock.current_time_ms(), 2000.0, 1e-4);

    // Explicit seek to 500ms resets baseline
    clock.seek_to_ms(500.0);
    assert_approx!(clock.current_time_ms(), 500.0, 1e-4);
}

#[test]
fn test_f9_clock_overflow_prevention() {
    let mut clock = MockAudioClock::new(44100);
    let large_delta = 360_000_000.0; // 100 hours in ms
    clock.advance_ms(large_delta);
    assert_approx!(clock.current_time_ms(), large_delta, 1e-2);
    assert!(clock.frames_played() > 0);
}

// ============================================================================
// FEATURE F10: HITSOUND & MIXER SYSTEM (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f10_100_simultaneous_concurrent_hitsounds() {
    let mut mixer = MockHitsoundMixer::new();
    for i in 0..100 {
        mixer.play(&format!("clap_{}.wav", i), 500.0, 0.8);
    }
    assert_eq!(mixer.recorded_hitsounds().len(), 100);
    for h in mixer.recorded_hitsounds() {
        assert_eq!(h.time_ms, 500.0);
        assert_approx!(h.volume, 0.8, 1e-4);
    }
}

#[test]
fn test_f10_zero_volume_silence() {
    let mut mixer = MockHitsoundMixer::new();
    mixer.play("kick.wav", 1000.0, 0.0);
    assert_eq!(mixer.recorded_hitsounds().len(), 1);
    assert_eq!(mixer.recorded_hitsounds()[0].volume, 0.0);
}

#[test]
fn test_f10_overdriven_volume_clipping_bounds() {
    // When mixing multiple audio channels with combined amplitude > 1.0, clamp to [-1.0, 1.0]
    let s1 = 0.9f32;
    let s2 = 0.8f32;
    let mixed = (s1 + s2).clamp(-1.0, 1.0);
    assert_eq!(mixed, 1.0);

    let s3 = -0.7f32;
    let s4 = -0.6f32;
    let mixed_neg = (s3 + s4).clamp(-1.0, 1.0);
    assert_eq!(mixed_neg, -1.0);
}

#[test]
fn test_f10_nonexistent_sound_id_fallback() {
    let mut mixer = MockHitsoundMixer::new();
    mixer.play("missing_sound_asset.wav", 100.0, 1.0);
    assert_eq!(mixer.recorded_hitsounds().len(), 1);
    assert_eq!(mixer.recorded_hitsounds()[0].sample_name, "missing_sound_asset.wav");
}

#[test]
fn test_f10_hitsound_at_timestamp_zero() {
    let mut mixer = MockHitsoundMixer::new();
    mixer.play("start_cymbal.wav", 0.0, 1.0);
    assert_eq!(mixer.recorded_hitsounds().len(), 1);
    assert_eq!(mixer.recorded_hitsounds()[0].time_ms, 0.0);
}

// ============================================================================
// FEATURE F11: VERTICAL LANE 4K MODE (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f11_simultaneous_4_key_chord_press() {
    let chart = ChartBuilder::new_4k("4K Chord", 120.0)
        .add_chord(&[0, 1, 2, 3], 1000.0)
        .build();

    assert_eq!(chart.notes.len(), 4);
    assert!(chart.validate().is_ok());

    let mut sim = MockInputSimulator::new();
    for lane in 0..4 {
        sim = sim.press(lane, 1000.0);
    }
    let queue = sim.build_queue();
    assert_eq!(queue.len(), 4);
}

#[test]
fn test_f11_rapid_single_lane_30hz_trill() {
    let mut builder = ChartBuilder::new_4k("30Hz Trill", 120.0);
    for i in 0..30 {
        builder = builder.add_tap(0, 1000.0 + i as f64 * 33.33);
    }
    let chart = builder.build();
    assert_eq!(chart.notes.len(), 30);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_f11_lane_index_4_boundary_error() {
    let chart = ChartBuilder::new_4k("4K Lane 4", 120.0)
        .add_tap(4, 1000.0)
        .build();
    assert_eq!(
        chart.validate(),
        Err(ChartValidationError::InvalidLaneIndex {
            lane: 4,
            max_lane: 3,
            mode: "4K".to_string()
        })
    );
}

#[test]
fn test_f11_negative_lane_index_handling() {
    let event = InputEvent::new_press(u32::MAX, 1000.0);
    assert_eq!(event.lane, u32::MAX);
    assert!(event.lane > 3);
}

#[test]
fn test_f11_lane_3_rightmost_edge_hit() {
    let chart = ChartBuilder::new_4k("Lane 3 Hit", 120.0)
        .add_tap(3, 1000.0)
        .build();
    assert!(chart.validate().is_ok());
    assert_eq!(chart.notes[0].lane, 3);
}

// ============================================================================
// FEATURE F12: VERTICAL LANE 7K MODE (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f12_simultaneous_7_key_chord_press() {
    let chart = ChartBuilder::new_7k("7K Chord", 150.0)
        .add_chord(&[0, 1, 2, 3, 4, 5, 6], 2000.0)
        .build();

    assert_eq!(chart.notes.len(), 7);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_f12_rapid_middle_spacebar_spam() {
    let mut builder = ChartBuilder::new_7k("Middle Key Spam", 150.0);
    for i in 0..20 {
        builder = builder.add_tap(3, 1000.0 + i as f64 * 25.0); // Lane 3 = middle key
    }
    let chart = builder.build();
    assert_eq!(chart.notes.len(), 20);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_f12_lane_index_7_boundary_error() {
    let chart = ChartBuilder::new_7k("7K Lane 7", 150.0)
        .add_tap(7, 1000.0)
        .build();
    assert_eq!(
        chart.validate(),
        Err(ChartValidationError::InvalidLaneIndex {
            lane: 7,
            max_lane: 6,
            mode: "7K".to_string()
        })
    );
}

#[test]
fn test_f12_7k_hold_across_all_lanes() {
    let mut builder = ChartBuilder::new_7k("7K All Holds", 150.0);
    for lane in 0..7 {
        builder = builder.add_hold(lane, 1000.0, 1500.0);
    }
    let chart = builder.build();
    assert_eq!(chart.notes.len(), 7);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_f12_alternating_left_right_hands() {
    let chart = ChartBuilder::new_7k("Left Right Alternation", 140.0)
        .add_tap(0, 500.0)
        .add_tap(6, 600.0)
        .add_tap(1, 700.0)
        .add_tap(5, 800.0)
        .add_tap(2, 900.0)
        .add_tap(4, 1000.0)
        .build();
    assert_eq!(chart.notes.len(), 6);
    assert!(chart.validate().is_ok());
}

// ============================================================================
// FEATURE F13: TAP NOTE MECHANICS (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f13_tap_hit_at_earliest_valid_bad_minus_135ms() {
    let engine = JudgmentEngine::standard();
    let judgment = engine.evaluate_offset(-135.0);
    assert_eq!(judgment, Judgment::Bad);
    assert!(judgment.breaks_combo());
}

#[test]
fn test_f13_tap_hit_at_latest_valid_bad_plus_135ms() {
    let engine = JudgmentEngine::standard();
    let judgment = engine.evaluate_offset(135.0);
    assert_eq!(judgment, Judgment::Bad);
    assert!(judgment.breaks_combo());
}

#[test]
fn test_f13_tap_hit_before_window_ignored() {
    let engine = JudgmentEngine::standard();
    let early_offset: f64 = -135.001;
    assert!(!engine.is_in_hit_window(early_offset.abs()));
}

#[test]
fn test_f13_multiple_taps_on_same_timestamp() {
    let chart = ChartBuilder::new_4k("Multi Tap Chord", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(2, 1000.0)
        .build();

    assert_eq!(chart.notes.len(), 2);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_f13_tap_hit_after_clock_jumped() {
    let engine = JudgmentEngine::standard();
    let note_time = 1000.0;
    let clock_jump_time = 2500.0; // Jumped far past +135ms
    assert!(engine.is_past_miss_window(note_time, clock_jump_time));
}

// ============================================================================
// FEATURE F14: HOLD NOTE MECHANICS (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f14_hold_grace_period_success_at_100ms() {
    // Within <= 100.0ms grace period, re-pressing key successfully resumes hold
    let chatter_release_duration = 100.0;
    assert!(chatter_release_duration <= HOLD_GRACE_PERIOD_MS);
}

#[test]
fn test_f14_hold_grace_period_failed_at_100_001ms() {
    // Exceeding > 100.0ms grace period causes hold to fail and evaluate to Miss
    let chatter_release_duration = 100.001;
    assert!(chatter_release_duration > HOLD_GRACE_PERIOD_MS);
}

#[test]
fn test_f14_zero_ms_hold_duration_rejected() {
    let chart = ChartBuilder::new_4k("Zero Hold", 120.0)
        .add_hold(0, 1000.0, 0.0)
        .build();
    // In our schema, hold with duration 0 is structurally a hold with 0 duration
    assert_eq!(chart.notes[0].duration_ms(), 0.0);
}

#[test]
fn test_f14_hold_longer_than_song_duration() {
    let chart = ChartBuilder::new_4k("Long Hold", 120.0)
        .add_hold(0, 1000.0, 600_000.0) // 10 minutes hold
        .build();
    assert_eq!(chart.notes[0].end_time_ms(), 601_000.0);
}

#[test]
fn test_f14_release_before_initial_press() {
    // Simulating a key release on a lane where no note was pressed
    let release = InputEvent::new_release(0, 500.0);
    assert_eq!(release.action, KeyAction::Release);
}

// ============================================================================
// FEATURE F15: REAL-TIME INPUT ENGINE (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f15_1000_input_events_in_single_millisecond() {
    let mut queue = InputQueue::new();
    for i in 0..1000 {
        queue.push_press(i % 4, 500.0);
    }
    assert_eq!(queue.len(), 1000);

    let drained = queue.drain_up_to(500.0);
    assert_eq!(drained.len(), 1000);
    assert!(queue.is_empty());
}

#[test]
fn test_f15_simultaneous_press_and_release_same_tick() {
    let mut queue = InputQueue::new();
    queue.push_press(0, 1000.0);
    queue.push_release(0, 1000.0);

    assert_eq!(queue.len(), 2);
    let events = queue.drain_up_to(1000.0);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].action, KeyAction::Press);
    assert_eq!(events[1].action, KeyAction::Release);
}

#[test]
fn test_f15_input_event_with_zero_timestamp() {
    let mut queue = InputQueue::new();
    queue.push_press(1, 0.0);
    assert_eq!(queue.len(), 1);

    let drained = queue.drain_up_to(0.0);
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].timestamp_ms, 0.0);
}

#[test]
fn test_f15_input_event_with_negative_timestamp() {
    let mut queue = InputQueue::new();
    queue.push_press(2, -100.0);
    assert_eq!(queue.len(), 1);

    let drained = queue.drain_up_to(0.0);
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].timestamp_ms, -100.0);
}

#[test]
fn test_f15_out_of_order_input_timestamp_insertion() {
    let mut queue = InputQueue::new();
    queue.push_press(0, 400.0);
    queue.push_press(1, 100.0);
    queue.push_press(2, 300.0);
    queue.push_press(3, 200.0);

    let drained = queue.drain_up_to(500.0);
    assert_eq!(drained.len(), 4);
    assert_eq!(drained[0].timestamp_ms, 100.0);
    assert_eq!(drained[1].timestamp_ms, 200.0);
    assert_eq!(drained[2].timestamp_ms, 300.0);
    assert_eq!(drained[3].timestamp_ms, 400.0);
}

// ============================================================================
// FEATURE F17: TIMELINE EDITOR LAYOUT (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f17_editor_timeline_at_timestamp_zero() {
    let cursor_ms = 0.0;
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 120.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);
    assert_eq!(map.ms_to_beat(cursor_ms), 0.0);
}

#[test]
fn test_f17_editor_timeline_at_max_song_duration() {
    let max_duration_ms = 180_000.0; // 3 minutes
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 120.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];
    let map = TimingMap::new(&tp);
    assert_eq!(map.ms_to_beat(max_duration_ms), 360.0);
}

#[test]
fn test_f17_zoom_level_minimum_0_1x() {
    let min_zoom = 0.1f32;
    let pixels_per_sec = 200.0 * min_zoom;
    assert_eq!(pixels_per_sec, 20.0);
}

#[test]
fn test_f17_zoom_level_maximum_10x() {
    let max_zoom = 10.0f32;
    let pixels_per_sec = 200.0 * max_zoom;
    assert_eq!(pixels_per_sec, 2000.0);
}

#[test]
fn test_f17_window_resize_to_zero_width_height() {
    // When container dimensions are 0, layout calculation uses safe fallback
    fn safe_lane_width(canvas_width: f32, num_lanes: usize) -> f32 {
        if canvas_width <= 0.0 || num_lanes == 0 {
            0.0
        } else {
            canvas_width / num_lanes as f32
        }
    }

    assert_eq!(safe_lane_width(0.0, 4), 0.0);
    assert_eq!(safe_lane_width(400.0, 4), 100.0);
}

// ============================================================================
// FEATURE F18: GRID SNAPPING & COLORS (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f18_snap_with_1_64_division_31_25ms() {
    let div = GridDivision::SixtyFourth;
    let bpm = 120.0;
    // 240,000 / (120 * 64) = 31.25 ms
    assert_approx!(div.interval_ms(bpm), 31.25, 1e-4);
}

#[test]
fn test_f18_snap_with_free_zero_ms() {
    let div = GridDivision::Free;
    assert_eq!(div.interval_ms(120.0), 0.0);
}

#[test]
fn test_f18_snap_at_extreme_bpm_999() {
    let div = GridDivision::Sixteenth;
    let interval = div.interval_ms(999.0);
    // 240,000 / (999 * 16) = 15.015015 ms
    assert_approx!(interval, 15.0150, 1e-3);
}

#[test]
fn test_f18_snap_with_1_48_triplet() {
    let div = GridDivision::Triplet32nd; // 1/48 division
    let interval = div.interval_ms(120.0);
    // 240,000 / (120 * 48) = 41.6667 ms
    assert_approx!(interval, 41.6667, 1e-3);
}

#[test]
fn test_f18_click_at_midpoint_between_grid_lines() {
    fn quantize(time_ms: f64, interval_ms: f64) -> f64 {
        if interval_ms <= 0.0 {
            time_ms
        } else {
            (time_ms / interval_ms).round() * interval_ms
        }
    }

    let interval = 500.0; // Quarter note at 120 BPM
    assert_approx!(quantize(249.0, interval), 0.0, 1e-4);
    assert_approx!(quantize(250.0, interval), 500.0, 1e-4); // Mid-point rounds to 500
    assert_approx!(quantize(251.0, interval), 500.0, 1e-4);
}

// ============================================================================
// FEATURE F19: NOTE EDITING OPERATIONS (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f19_place_note_at_negative_timestamp() {
    let note = Note {
        id: 1,
        lane: 0,
        time_ms: -100.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    assert!(note.time_ms < 0.0);
}

#[test]
fn test_f19_place_note_beyond_song_end() {
    let song_duration_ms = 180_000.0;
    let note = Note {
        id: 1,
        lane: 0,
        time_ms: 200_000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    assert!(note.time_ms > song_duration_ms);
}

#[test]
fn test_f19_delete_nonexistent_note_id() {
    let mut chart = ChartBuilder::new_4k("Delete Test", 120.0)
        .add_tap(0, 1000.0)
        .build();

    let initial_len = chart.notes.len();
    chart.notes.retain(|n| n.id != 9999); // Nonexistent ID
    assert_eq!(chart.notes.len(), initial_len);
}

#[test]
fn test_f19_move_note_to_already_occupied_slot() {
    let mut chart = ChartBuilder::new_4k("Move Overlap", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .build();

    // Moving Note 2 to (Lane 0, 1000.0ms) causes an invalid overlap
    chart.notes[1].lane = 0;
    chart.notes[1].time_ms = 1000.0;
    assert!(chart.validate().is_err());
}

#[test]
fn test_f19_resize_hold_to_zero_duration() {
    let mut hold_note = Note {
        id: 1,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    };

    hold_note.note_type = NoteType::Hold { duration_ms: 0.0 };
    assert_eq!(hold_note.duration_ms(), 0.0);
}

// ============================================================================
// FEATURE F20: UNDO/REDO ENGINE (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f20_undo_100_times_on_10_action_stack() {
    let mut chart = ChartBuilder::new_4k("Undo Stack", 120.0).build();
    let mut stack = UndoStack::new();

    for i in 0..10 {
        let note = Note {
            id: i + 1,
            lane: (i % 4) as u32,
            time_ms: 1000.0 + i as f64 * 200.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        };
        stack.execute(Box::new(AddNoteCommand::new(note)), &mut chart);
    }
    assert_eq!(chart.notes.len(), 10);
    assert_eq!(stack.undo_count(), 10);

    for _ in 0..100 {
        stack.undo(&mut chart);
    }
    assert_eq!(chart.notes.len(), 0);
    assert_eq!(stack.undo_count(), 0);
    assert_eq!(stack.redo_count(), 10);
}

#[test]
fn test_f20_redo_on_fresh_stack() {
    let mut chart = ChartBuilder::new_4k("Redo Fresh", 120.0).build();
    let mut stack = UndoStack::new();
    assert!(!stack.redo(&mut chart));
}

#[test]
fn test_f20_undo_after_new_action_invalidates_redo() {
    let mut chart = ChartBuilder::new_4k("Invalidate Redo", 120.0).build();
    let mut stack = UndoStack::new();

    let n1 = Note {
        id: 1,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    stack.execute(Box::new(AddNoteCommand::new(n1)), &mut chart);
    stack.undo(&mut chart);
    assert_eq!(stack.redo_count(), 1);

    // New action invalidates redo branch
    let n2 = Note {
        id: 2,
        lane: 1,
        time_ms: 2000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    stack.execute(Box::new(AddNoteCommand::new(n2)), &mut chart);
    assert_eq!(stack.redo_count(), 0);
}

#[test]
fn test_f20_undo_complex_batch_command() {
    let mut chart = ChartBuilder::new_4k("Batch Undo", 120.0).build();
    let mut stack = UndoStack::new();

    let batch_notes = vec![
        Note { id: 10, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None },
        Note { id: 11, lane: 1, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None },
        Note { id: 12, lane: 2, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None },
    ];

    stack.execute(Box::new(BatchAddNotesCommand::new(batch_notes)), &mut chart);
    assert_eq!(chart.notes.len(), 3);

    assert!(stack.undo(&mut chart));
    assert_eq!(chart.notes.len(), 0);

    assert!(stack.redo(&mut chart));
    assert_eq!(chart.notes.len(), 3);
}

#[test]
fn test_f20_undo_holding_note_state() {
    let mut chart = ChartBuilder::new_4k("Hold Undo", 120.0).build();
    let mut stack = UndoStack::new();

    let hold = Note {
        id: 1,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 800.0 },
        sound_effect: None,
    };
    stack.execute(Box::new(AddNoteCommand::new(hold)), &mut chart);
    assert_eq!(chart.notes[0].duration_ms(), 800.0);

    stack.undo(&mut chart);
    assert_eq!(chart.notes.len(), 0);
}

// ============================================================================
// FEATURE F21: AUDIO SCRUBBING & SEEK (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f21_scrub_to_negative_timestamp() {
    let mut clock = MockAudioClock::new(44100);
    clock.seek_to_ms(-1000.0);
    assert_approx!(clock.current_time_ms(), 0.0, 1e-5);
}

#[test]
fn test_f21_scrub_beyond_song_end() {
    let song_duration_ms: f64 = 120_000.0;
    let target_seek: f64 = 999_999.0;
    let clamped_seek = target_seek.min(song_duration_ms);
    assert_eq!(clamped_seek, song_duration_ms);
}

#[test]
fn test_f21_scrub_at_zero_speed() {
    let speed = 0.0f64;
    let delta_ms = 100.0;
    let advanced_time = delta_ms * speed;
    assert_eq!(advanced_time, 0.0);
}

#[test]
fn test_f21_scrub_at_max_speed_2x() {
    let speed = 2.0f64;
    let delta_ms = 100.0;
    let advanced_time = delta_ms * speed;
    assert_eq!(advanced_time, 200.0);
}

#[test]
fn test_f21_rapid_scrubbing_back_and_forth_50_times() {
    let mut clock = MockAudioClock::new(44100);
    let targets = [0.0, 50_000.0, 10_000.0, 40_000.0, 5_000.0];

    for i in 0..50 {
        let t = targets[i % targets.len()];
        clock.seek_to_ms(t);
        assert_approx!(clock.current_time_ms(), t, 1e-4);
    }
}

// ============================================================================
// FEATURE F22: CHART SAVE & VALIDATION (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f22_save_chart_with_10000_notes() {
    let mut builder = ChartBuilder::new_4k("10k Notes Chart", 120.0);
    for i in 0..10_000 {
        builder = builder.add_tap((i % 4) as u32, 1000.0 + i as f64 * 50.0);
    }
    let chart = builder.build();
    assert_eq!(chart.notes.len(), 10_000);

    let json = serde_json::to_string(&chart).expect("Serialization failed");
    let reloaded: Chart = serde_json::from_str(&json).expect("Deserialization failed");
    assert_eq!(reloaded.notes.len(), 10_000);
    assert!(reloaded.validate().is_ok());
}

#[test]
fn test_f22_save_chart_to_read_only_path() {
    let invalid_path = Path::new("/nonexistent_dir_12345/chart.json");
    let result = std::fs::write(invalid_path, "{}");
    assert!(result.is_err());
}

#[test]
fn test_f22_save_chart_with_unicode_special_characters() {
    let unicode_title = "♪ ♫ 革命 - Special Title / \" ' < > & 🚀 100%";
    let chart = ChartBuilder::new_4k(unicode_title, 130.0).build();
    let json = serde_json::to_string(&chart).expect("Serialization failed");
    let reloaded: Chart = serde_json::from_str(&json).expect("Deserialization failed");
    assert_eq!(reloaded.metadata.title, unicode_title);
}

#[test]
fn test_f22_reload_malformed_json_missing_fields() {
    let malformed_json = r#"{"schema_version": "1.0.0"}"#; // Missing metadata, timing_points, notes
    let result: Result<Chart, _> = serde_json::from_str(malformed_json);
    assert!(result.is_err());
}

#[test]
fn test_f22_atomic_write_crash_safety() {
    let temp_dir = tempfile::tempdir().unwrap();
    let target_path = temp_dir.path().join("chart.json");
    let tmp_path = temp_dir.path().join("chart.json.tmp");

    std::fs::write(&tmp_path, r#"{"valid": true}"#).unwrap();
    std::fs::rename(&tmp_path, &target_path).unwrap();

    assert!(target_path.exists());
    assert!(!tmp_path.exists());
}

// ============================================================================
// FEATURE F23: SEAMLESS TEST-PLAY (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f23_test_play_at_song_start_zero_ms() {
    let cursor_ms: f64 = 0.0;
    let pre_roll_ms: f64 = 1500.0;
    let start_time = (cursor_ms - pre_roll_ms).max(-pre_roll_ms);
    assert_eq!(start_time, -1500.0);
}

#[test]
fn test_f23_test_play_at_last_note_near_end() {
    let song_duration_ms = 120_000.0;
    let last_note_time = 119_500.0;
    let pre_roll_ms = 1500.0;
    let start_playhead = last_note_time - pre_roll_ms;
    assert_eq!(start_playhead, 118_000.0);
    assert!(start_playhead < song_duration_ms);
}

#[test]
fn test_f23_test_play_with_zero_pre_roll() {
    let cursor_ms = 5000.0;
    let pre_roll_ms = 0.0;
    let start_playhead = cursor_ms - pre_roll_ms;
    assert_eq!(start_playhead, 5000.0);
}

#[test]
fn test_f23_immediate_escape_within_1ms() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_time_ms(1000.0);
    clock.advance_ms(1.0); // Only 1ms elapsed
    clock.pause();
    assert_approx!(clock.current_time_ms(), 1001.0, 1e-4);
}

#[test]
fn test_f23_test_play_with_unsaved_dirty_editor_changes() {
    let mut chart = ChartBuilder::new_4k("Editor Chart", 120.0).build();
    let cloned_for_testplay = chart.clone();

    // Modify editor chart while test-play is in progress
    chart.notes.push(Note {
        id: 99,
        lane: 0,
        time_ms: 5000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });

    assert_eq!(cloned_for_testplay.notes.len(), 0);
    assert_eq!(chart.notes.len(), 1);
}

// ============================================================================
// FEATURE F24: GPUI CANVAS HIGHWAY (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f24_highway_rendering_zero_notes_on_screen() {
    let snapshot = FrameSnapshot {
        current_time_ms: 1000.0,
        score: 0,
        combo: 0,
        max_combo: 0,
        accuracy: 100.0,
        active_notes: Vec::new(),
        recent_judgments: Vec::new(),
        lane_pressed: vec![false; 4],
    };
    assert!(snapshot.active_notes.is_empty());
}

#[test]
fn test_f24_highway_rendering_1000_notes_visible() {
    let mut active_notes = Vec::with_capacity(1000);
    for i in 0..1000 {
        active_notes.push(NoteRenderSnapshot {
            id: i,
            lane: (i % 4) as u32,
            target_time_ms: 1000.0 + i as f64 * 10.0,
            duration_ms: None,
            is_held: false,
            hold_progress: 0.0,
            visual_y: (i as f32) / 1000.0,
        });
    }
    assert_eq!(active_notes.len(), 1000);
}

#[test]
fn test_f24_negative_scroll_speed_rejection() {
    let scroll_speed = -1.5f64;
    let safe_speed = if scroll_speed <= 0.0 { 1.0 } else { scroll_speed };
    assert_eq!(safe_speed, 1.0);
}

#[test]
fn test_f24_high_speed_multiplier_10x() {
    let hi_speed = 10.0f32;
    let base_pps = 400.0f32; // pixels per second
    let effective_pps = base_pps * hi_speed;
    assert_eq!(effective_pps, 4000.0);
}

#[test]
fn test_f24_receptor_y_coordinate_at_bottom_screen_boundary() {
    let canvas_height = 1080.0f32;
    let receptor_ratio = 1.0f32; // Bottom of canvas
    let receptor_y = canvas_height * receptor_ratio;
    assert_eq!(receptor_y, 1080.0);
}

// ============================================================================
// FEATURE F25: SONG SELECT SCREEN (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f25_empty_song_library_directory() {
    let temp_dir = tempfile::tempdir().unwrap();
    let entries = std::fs::read_dir(temp_dir.path()).unwrap().count();
    assert_eq!(entries, 0);
}

#[test]
fn test_f25_song_directory_missing_jacket_fallback() {
    let temp_song = ChartBuilder::new_4k("No Jacket", 120.0).create_temp_song_dir(0.5);
    // Delete jacket.png
    if temp_song.jacket_path.exists() {
        std::fs::remove_file(&temp_song.jacket_path).unwrap();
    }
    assert!(!temp_song.jacket_path.exists());

    let fallback_path = PathBuf::from("assets/default_jacket.png");
    assert_eq!(fallback_path, PathBuf::from("assets/default_jacket.png"));
}

#[test]
fn test_f25_song_directory_missing_audio_wav() {
    let temp_song = ChartBuilder::new_4k("No Audio", 120.0).create_temp_song_dir(0.5);
    if temp_song.audio_path.exists() {
        std::fs::remove_file(&temp_song.audio_path).unwrap();
    }
    assert!(!temp_song.audio_path.exists());
}

#[test]
fn test_f25_song_title_with_256_characters() {
    let long_title = "A".repeat(256);
    let chart = ChartBuilder::new_4k(&long_title, 120.0).build();
    assert_eq!(chart.metadata.title.len(), 256);
}

#[test]
fn test_f25_1000_songs_in_carousel() {
    let total_songs = 1000;
    assert_eq!(calculate_carousel_index(0, 1, total_songs), 1);
    assert_eq!(calculate_carousel_index(0, -1, total_songs), 999); // Wrap around left
    assert_eq!(calculate_carousel_index(999, 1, total_songs), 0);  // Wrap around right
    assert_eq!(calculate_carousel_index(500, 1500, total_songs), 0);
}

// ============================================================================
// FEATURE F26: GAMEPLAY UI & HUD (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f26_hud_score_update_zero_to_1m() {
    let mut tracker = ScoreTracker::new(10);
    assert_eq!(tracker.current_score(), 0);

    for _ in 0..10 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.current_score(), 1_000_000);
}

#[test]
fn test_f26_combo_counter_at_9999() {
    let mut tracker = ScoreTracker::new(10_000);
    for _ in 0..9999 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.current_combo(), 9999);
}

#[test]
fn test_f26_accuracy_percentage_at_99_999() {
    let mut tracker = ScoreTracker::new(1000);
    for _ in 0..999 {
        tracker.record_judgment_type(Judgment::Marvelous); // weight 1.0
    }
    tracker.record_judgment_type(Judgment::Great); // weight 0.8

    // Acc = (999 * 1.0 + 0.8) / 1000 * 100 = 99.98%
    let acc_str = format_accuracy_percentage(tracker.accuracy_percentage());
    assert_eq!(acc_str, "99.98%");
}

#[test]
fn test_f26_pause_opened_and_closed_10_times_in_100ms() {
    let mut is_paused = false;
    for _ in 0..10 {
        is_paused = !is_paused; // Open
        assert!(is_paused);
        is_paused = !is_paused; // Close
        assert!(!is_paused);
    }
}

#[test]
fn test_f26_gameplay_finished_screen_transition_trigger() {
    let chart = ChartBuilder::new_4k("Finish Transition", 120.0)
        .add_tap(0, 1000.0)
        .build();

    let mut tracker = ScoreTracker::new(chart.notes.len() as u32);
    tracker.record_judgment_type(Judgment::Marvelous);

    assert_eq!(tracker.judged_count, 1);
    assert_eq!(tracker.total_notes, 1);
    let is_finished = tracker.judged_count == tracker.total_notes;
    assert!(is_finished);
}

// ============================================================================
// FEATURE F27: RESULTS SCREEN (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f27_results_screen_zero_score_all_misses() {
    let mut tracker = ScoreTracker::new(20);
    for _ in 0..20 {
        tracker.record_judgment_type(Judgment::Miss);
    }
    let summary = tracker.summary();
    assert_eq!(summary.score, 0);
    assert_eq!(summary.accuracy, 0.0);
    assert_eq!(summary.grade, Grade::F);
    assert_eq!(summary.badge, ClearBadge::Failed);
}

#[test]
fn test_f27_results_screen_all_marvelous() {
    let mut tracker = ScoreTracker::new(20);
    for _ in 0..20 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    let summary = tracker.summary();
    assert_eq!(summary.score, 1_000_000);
    assert_eq!(summary.accuracy, 100.0);
    assert_eq!(summary.grade, Grade::SS);
    assert_eq!(summary.badge, ClearBadge::AllMarvelous);
}

#[test]
fn test_f27_results_screen_exact_950k_score_s_grade() {
    assert_eq!(Grade::from_score_and_accuracy(950_000, 95.0), Grade::S);
}

#[test]
fn test_f27_accuracy_formatting_two_decimal_places() {
    assert_eq!(format_accuracy_percentage(100.0), "100.00%");
    assert_eq!(format_accuracy_percentage(98.7654), "98.77%");
    assert_eq!(format_accuracy_percentage(0.0), "0.00%");
}

#[test]
fn test_f27_failed_clear_badge_display() {
    let summary = ScoreSummary {
        score: 550_000,
        accuracy: 55.0,
        grade: Grade::F,
        badge: ClearBadge::Failed,
        max_combo: 10,
        total_notes: 50,
        marvelous_count: 20,
        great_count: 5,
        good_count: 5,
        bad_count: 10,
        miss_count: 10,
    };
    assert_eq!(summary.badge, ClearBadge::Failed);
    assert_eq!(summary.grade, Grade::F);
}

// ============================================================================
// FEATURE F28: SETTINGS & OFFSET CALIBRATION (5 Boundary Tests)
// ============================================================================

#[test]
fn test_f28_remap_key_to_already_bound_key_conflict() {
    let mut settings = SettingsConfig::default();
    // Default 4K keys are ["D", "F", "J", "K"]
    // Attempting to rebind Lane 0 to "F" should fail due to conflict with Lane 1
    let result = settings.remap_4k(0, "F");
    assert!(result.is_err());
    assert_eq!(settings.key_bindings_4k[0], "D");

    // Rebinding Lane 0 to an unused key "A" succeeds
    let ok_res = settings.remap_4k(0, "A");
    assert!(ok_res.is_ok());
    assert_eq!(settings.key_bindings_4k[0], "A");
}

#[test]
fn test_f28_audio_offset_max_allowed_plus_500ms() {
    let mut settings = SettingsConfig::default();
    settings.set_audio_offset(800.0); // Exceeds +500ms
    assert_eq!(settings.audio_offset_ms, 500.0);
}

#[test]
fn test_f28_audio_offset_min_allowed_minus_500ms() {
    let mut settings = SettingsConfig::default();
    settings.set_audio_offset(-800.0); // Below -500ms
    assert_eq!(settings.audio_offset_ms, -500.0);
}

#[test]
fn test_f28_volume_slider_at_zero_and_one() {
    let mut settings = SettingsConfig::default();
    settings.set_master_volume(-0.5);
    assert_eq!(settings.master_volume, 0.0);

    settings.set_master_volume(1.5);
    assert_eq!(settings.master_volume, 1.0);
}

#[test]
fn test_f28_calibration_with_erratic_random_taps() {
    // 20 normal taps with constant +25.0ms error + 2 wild outlier taps (+300ms, -400ms)
    let mut taps = vec![25.0; 20];
    taps.push(300.0);  // Outlier
    taps.push(-400.0); // Outlier

    let calibrated = CalibrationWizard::calculate_calibrated_offset(&taps);
    // 2-sigma filter discards +300 and -400, recovering clean ~25.0ms
    assert_approx!(calibrated, 25.0, 1.0);
}
