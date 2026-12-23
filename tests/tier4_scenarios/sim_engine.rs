//! Simulation engine and mock subsystem models for Tier 4 Real-World Application Scenarios.
//! Implements headless gameplay simulation, hold note state machines,
//! timeline editor command pattern & undo stack, library scanner, calibration wizard,
//! settings persistence, and asset error fallback handlers.

#![allow(dead_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use emmg::core::chart::{Chart, Note, NoteType};
use emmg::core::judgment::{
    evaluate_hit, Judgment, JudgmentResult,
    BAD_WINDOW_MS, HOLD_GRACE_PERIOD_MS,
};
use emmg::core::mode::{
    FrameSnapshot, GameState, InputEvent, KeyAction, NoteRenderSnapshot,
};
use emmg::core::scoring::ScoreTracker;

use crate::common::mock_audio::{MockAudioBuffer, RecordedHitsound};
use crate::common::GridDivision;

// ============================================================================
// 1. NOTE STATE MACHINE & VERTICAL LANE SIMULATION
// ============================================================================

/// State of an individual hold note in the simulation.
#[derive(Debug, Clone, PartialEq)]
pub enum HoldState {
    Pending,
    Holding {
        head_judgment: Judgment,
    },
    GracePeriod {
        head_judgment: Judgment,
        release_time_ms: f64,
    },
    Completed {
        final_judgment: Judgment,
    },
    Dropped,
}

/// Simulated note tracking state.
#[derive(Debug, Clone)]
pub struct SimNote {
    pub note: Note,
    pub hold_state: Option<HoldState>,
    pub judged: bool,
}

/// Complete gameplay simulation state machine for 4K / 7K vertical lanes.
#[derive(Debug, Clone)]
pub struct VerticalLaneSimulation {
    pub chart: Chart,
    pub notes: Vec<SimNote>,
    pub score_tracker: ScoreTracker,
    pub lane_count: usize,
    pub lane_pressed: Vec<bool>,
    pub current_time_ms: f64,
    pub recent_judgments: Vec<JudgmentResult>,
    pub triggered_hitsounds: Vec<RecordedHitsound>,
}

impl VerticalLaneSimulation {
    pub fn new(chart: Chart, lane_count: usize) -> Self {
        let total_notes = chart.notes.len() as u32;
        let sim_notes = chart
            .notes
            .iter()
            .cloned()
            .map(|note| {
                let hold_state = match note.note_type {
                    NoteType::Tap => None,
                    NoteType::Hold { .. } => Some(HoldState::Pending),
                };
                SimNote {
                    note,
                    hold_state,
                    judged: false,
                }
            })
            .collect();

        Self {
            chart,
            notes: sim_notes,
            score_tracker: ScoreTracker::new(total_notes),
            lane_count,
            lane_pressed: vec![false; lane_count],
            current_time_ms: 0.0,
            recent_judgments: Vec::new(),
            triggered_hitsounds: Vec::new(),
        }
    }

    /// Advances simulation time, checks auto-misses and hold completion/grace periods.
    pub fn update_sim(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        self.current_time_ms = current_time_ms;
        let mut new_judgments = Vec::new();

        for sim_note in &mut self.notes {
            if sim_note.judged {
                continue;
            }

            match sim_note.note.note_type {
                NoteType::Tap => {
                    // Tap note auto-miss past Bad window (+135ms)
                    if current_time_ms > sim_note.note.time_ms + BAD_WINDOW_MS {
                        sim_note.judged = true;
                        let res = JudgmentResult {
                            note_id: sim_note.note.id,
                            lane: sim_note.note.lane,
                            judgment: Judgment::Miss,
                            offset_ms: BAD_WINDOW_MS + 1.0,
                            sound_effect: None,
                        };
                        self.score_tracker.record_judgment(&res);
                        new_judgments.push(res);
                    }
                }
                NoteType::Hold { duration_ms } => {
                    let end_time = sim_note.note.time_ms + duration_ms;
                    if let Some(ref mut state) = sim_note.hold_state {
                        match state {
                            HoldState::Pending => {
                                // Head missed past Bad window (+135ms)
                                if current_time_ms > sim_note.note.time_ms + BAD_WINDOW_MS {
                                    *state = HoldState::Dropped;
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Miss,
                                        offset_ms: BAD_WINDOW_MS + 1.0,
                                        sound_effect: None,
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::Holding { .. } => {
                                // Completed hold while holding
                                if current_time_ms >= end_time {
                                    *state = HoldState::Completed {
                                        final_judgment: Judgment::Marvelous,
                                    };
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Marvelous,
                                        offset_ms: 0.0,
                                        sound_effect: sim_note.note.sound_effect.clone(),
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::GracePeriod {
                                release_time_ms, ..
                            } => {
                                // Grace period expired (> 100ms) -> Dropped Miss
                                if current_time_ms > *release_time_ms + HOLD_GRACE_PERIOD_MS {
                                    *state = HoldState::Dropped;
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Miss,
                                        offset_ms: HOLD_GRACE_PERIOD_MS + 1.0,
                                        sound_effect: None,
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                } else if current_time_ms >= end_time {
                                    // Reached completion within grace period
                                    *state = HoldState::Completed {
                                        final_judgment: Judgment::Marvelous,
                                    };
                                    sim_note.judged = true;
                                    let res = JudgmentResult {
                                        note_id: sim_note.note.id,
                                        lane: sim_note.note.lane,
                                        judgment: Judgment::Marvelous,
                                        offset_ms: 0.0,
                                        sound_effect: sim_note.note.sound_effect.clone(),
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    new_judgments.push(res);
                                }
                            }
                            HoldState::Completed { .. } | HoldState::Dropped => {}
                        }
                    }
                }
            }
        }

        self.recent_judgments = new_judgments.clone();
        new_judgments
    }

    /// Handles a discrete key press/release event.
    pub fn handle_input_event(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        let lane = event.lane as usize;
        if lane >= self.lane_count {
            return None;
        }

        match event.action {
            KeyAction::Press => {
                self.lane_pressed[lane] = true;
                self.handle_key_press(event.lane, event.timestamp_ms)
            }
            KeyAction::Release => {
                self.lane_pressed[lane] = false;
                self.handle_key_release(event.lane, event.timestamp_ms);
                None
            }
        }
    }

    fn handle_key_press(&mut self, lane: u32, time_ms: f64) -> Option<JudgmentResult> {
        // Find earliest unjudged or active note in this lane
        let mut target_idx: Option<usize> = None;

        for (idx, sim_note) in self.notes.iter().enumerate() {
            if sim_note.note.lane != lane || sim_note.judged {
                continue;
            }

            match &sim_note.hold_state {
                Some(HoldState::GracePeriod { release_time_ms, .. }) => {
                    // Check if re-pressed within grace period (<= 100ms)
                    if time_ms <= *release_time_ms + HOLD_GRACE_PERIOD_MS {
                        target_idx = Some(idx);
                        break;
                    }
                }
                Some(HoldState::Pending) | None => {
                    let offset = time_ms - sim_note.note.time_ms;
                    // Inside valid hit window [-135ms, +135ms]
                    if offset.abs() <= BAD_WINDOW_MS {
                        target_idx = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }

        let idx = target_idx?;
        let sim_note = &mut self.notes[idx];

        match sim_note.note.note_type {
            NoteType::Tap => {
                let offset = time_ms - sim_note.note.time_ms;
                let judgment = evaluate_hit(offset);
                sim_note.judged = true;

                let res = JudgmentResult {
                    note_id: sim_note.note.id,
                    lane: sim_note.note.lane,
                    judgment,
                    offset_ms: offset,
                    sound_effect: sim_note.note.sound_effect.clone(),
                };

                self.score_tracker.record_judgment(&res);

                if let Some(sfx) = &sim_note.note.sound_effect {
                    self.triggered_hitsounds.push(RecordedHitsound {
                        time_ms,
                        sample_name: sfx.sample.clone(),
                        volume: sfx.volume,
                    });
                }

                Some(res)
            }
            NoteType::Hold { .. } => {
                if let Some(ref mut state) = sim_note.hold_state {
                    match state {
                        HoldState::Pending => {
                            let offset = time_ms - sim_note.note.time_ms;
                            let head_judgment = evaluate_hit(offset);

                            if head_judgment == Judgment::Bad {
                                *state = HoldState::Dropped;
                                sim_note.judged = true;
                                let res = JudgmentResult {
                                    note_id: sim_note.note.id,
                                    lane: sim_note.note.lane,
                                    judgment: Judgment::Bad,
                                    offset_ms: offset,
                                    sound_effect: None,
                                };
                                self.score_tracker.record_judgment(&res);
                                Some(res)
                            } else {
                                *state = HoldState::Holding { head_judgment };
                                if let Some(sfx) = &sim_note.note.sound_effect {
                                    self.triggered_hitsounds.push(RecordedHitsound {
                                        time_ms,
                                        sample_name: sfx.sample.clone(),
                                        volume: sfx.volume,
                                    });
                                }
                                None
                            }
                        }
                        HoldState::GracePeriod { head_judgment, .. } => {
                            // Resume holding
                            *state = HoldState::Holding {
                                head_judgment: *head_judgment,
                            };
                            None
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
        }
    }

    fn handle_key_release(&mut self, lane: u32, time_ms: f64) {
        for sim_note in &mut self.notes {
            if sim_note.note.lane != lane || sim_note.judged {
                continue;
            }

            if let Some(HoldState::Holding { head_judgment }) = sim_note.hold_state {
                if let NoteType::Hold { duration_ms } = sim_note.note.note_type {
                    let end_time = sim_note.note.time_ms + duration_ms;
                    if time_ms < end_time {
                        // Released early -> enter grace period
                        sim_note.hold_state = Some(HoldState::GracePeriod {
                            head_judgment,
                            release_time_ms: time_ms,
                        });
                    }
                }
            }
        }
    }

    /// Pre-rolls state to target start time, marking past notes as completed.
    pub fn pre_roll_to(&mut self, start_time_ms: f64) {
        self.current_time_ms = start_time_ms;
        for sim_note in &mut self.notes {
            if sim_note.note.end_time_ms() < start_time_ms {
                sim_note.judged = true;
                if let Some(ref mut state) = sim_note.hold_state {
                    *state = HoldState::Completed {
                        final_judgment: Judgment::Marvelous,
                    };
                }
            }
        }
    }
}

impl GameState for VerticalLaneSimulation {
    fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        self.update_sim(current_time_ms)
    }

    fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        self.handle_input_event(event)
    }

    fn generate_snapshot(&self, current_time_ms: f64, _speed_multiplier: f32) -> FrameSnapshot {
        let active_notes: Vec<NoteRenderSnapshot> = self
            .notes
            .iter()
            .filter(|n| !n.judged)
            .map(|n| {
                let duration_ms = match n.note.note_type {
                    NoteType::Tap => None,
                    NoteType::Hold { duration_ms } => Some(duration_ms),
                };
                let is_held = matches!(n.hold_state, Some(HoldState::Holding { .. }));
                let hold_progress = if let Some(d) = duration_ms {
                    if is_held && current_time_ms > n.note.time_ms {
                        ((current_time_ms - n.note.time_ms) / d).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                NoteRenderSnapshot {
                    id: n.note.id,
                    lane: n.note.lane,
                    target_time_ms: n.note.time_ms,
                    duration_ms,
                    is_held,
                    hold_progress,
                    visual_y: (1.0 - (n.note.time_ms - current_time_ms) / 1000.0).clamp(0.0, 1.0) as f32,
                }
            })
            .collect();

        FrameSnapshot {
            current_time_ms,
            score: self.score_tracker.current_score(),
            combo: self.score_tracker.current_combo(),
            max_combo: self.score_tracker.max_combo(),
            accuracy: self.score_tracker.accuracy_percentage(),
            active_notes,
            recent_judgments: self.recent_judgments.clone(),
            lane_pressed: self.lane_pressed.clone(),
        }
    }

    fn is_finished(&self) -> bool {
        self.notes.iter().all(|n| n.judged)
    }

    fn score_tracker(&self) -> &ScoreTracker {
        &self.score_tracker
    }
}

// ============================================================================
// 3. EDITOR MODEL & COMMAND PATTERN (UNDO / REDO)
// ============================================================================

/// Trait for reversible editor operations.
pub trait EditorCommand: std::fmt::Debug + Send {
    fn execute(&mut self, chart: &mut Chart);
    fn undo(&mut self, chart: &mut Chart);
}

/// Command: Add a note.
#[derive(Debug, Clone)]
pub struct AddNoteCommand {
    pub note: Note,
}

impl EditorCommand for AddNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        chart.notes.push(self.note.clone());
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }

    fn undo(&mut self, chart: &mut Chart) {
        chart.notes.retain(|n| n.id != self.note.id);
    }
}

/// Command: Delete a note.
#[derive(Debug, Clone)]
pub struct DeleteNoteCommand {
    pub deleted_note: Option<Note>,
    pub note_id: u64,
}

impl DeleteNoteCommand {
    pub fn new(note_id: u64) -> Self {
        Self {
            deleted_note: None,
            note_id,
        }
    }
}

impl EditorCommand for DeleteNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(pos) = chart.notes.iter().position(|n| n.id == self.note_id) {
            self.deleted_note = Some(chart.notes.remove(pos));
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = &self.deleted_note {
            chart.notes.push(note.clone());
            chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
        }
    }
}

/// Command: Move a note in time and/or lane.
#[derive(Debug, Clone)]
pub struct MoveNoteCommand {
    pub note_id: u64,
    pub old_lane: u32,
    pub new_lane: u32,
    pub old_time_ms: f64,
    pub new_time_ms: f64,
}

impl EditorCommand for MoveNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.lane = self.new_lane;
            n.time_ms = self.new_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.lane = self.old_lane;
            n.time_ms = self.old_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }
}

/// Command: Resize a hold note's duration.
#[derive(Debug, Clone)]
pub struct ResizeHoldCommand {
    pub note_id: u64,
    pub old_duration_ms: f64,
    pub new_duration_ms: f64,
}

impl EditorCommand for ResizeHoldCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.note_type = NoteType::Hold {
                duration_ms: self.new_duration_ms,
            };
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(n) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            n.note_type = NoteType::Hold {
                duration_ms: self.old_duration_ms,
            };
        }
    }
}

/// Command history stack supporting unlimited undo/redo operations.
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

    pub fn execute(&mut self, chart: &mut Chart, mut cmd: Box<dyn EditorCommand>) {
        cmd.execute(chart);
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut cmd) = self.undo_stack.pop() {
            cmd.undo(chart);
            self.redo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self, chart: &mut Chart) -> bool {
        if let Some(mut cmd) = self.redo_stack.pop() {
            cmd.execute(chart);
            self.undo_stack.push(cmd);
            true
        } else {
            false
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_count(&self) -> usize {
        self.redo_stack.len()
    }
}

/// Timeline Editor State representation.
pub struct EditorModel {
    pub chart: Chart,
    pub cursor_time_ms: f64,
    pub selected_note_ids: HashSet<u64>,
    pub zoom_level: f32,
    pub active_division: GridDivision,
    pub undo_stack: UndoStack,
}

impl EditorModel {
    pub fn new(chart: Chart) -> Self {
        Self {
            chart,
            cursor_time_ms: 0.0,
            selected_note_ids: HashSet::new(),
            zoom_level: 1.0,
            active_division: GridDivision::Sixteenth,
            undo_stack: UndoStack::new(),
        }
    }

    pub fn execute_command(&mut self, cmd: Box<dyn EditorCommand>) {
        self.undo_stack.execute(&mut self.chart, cmd);
    }

    pub fn undo(&mut self) -> bool {
        self.undo_stack.undo(&mut self.chart)
    }

    pub fn redo(&mut self) -> bool {
        self.undo_stack.redo(&mut self.chart)
    }

    /// Launches in-memory test play from cursor or start without disk I/O.
    pub fn start_test_play(&self, from_cursor: bool) -> (VerticalLaneSimulation, f64) {
        let lane_count = if self.chart.metadata.mode == "7K" { 7 } else { 4 };
        let mut sim = VerticalLaneSimulation::new(self.chart.clone(), lane_count);

        let start_time_ms = if from_cursor {
            (self.cursor_time_ms - 1500.0).max(0.0) // 1.5s pre-roll
        } else {
            0.0
        };

        sim.pre_roll_to(start_time_ms);
        (sim, start_time_ms)
    }
}

// ============================================================================
// 4. SONG LIBRARY SCANNER
// ============================================================================

/// Scanned song library item.
#[derive(Debug, Clone, PartialEq)]
pub struct SongLibraryEntry {
    pub dir_path: PathBuf,
    pub chart: Chart,
    pub audio_file_path: PathBuf,
    pub jacket_file_path: PathBuf,
}

/// Scans directories for valid song packages.
pub struct LibraryScanner;

impl LibraryScanner {
    pub fn scan_directory(library_root: &Path) -> Vec<SongLibraryEntry> {
        let mut results = Vec::new();
        let read_dir = match std::fs::read_dir(library_root) {
            Ok(rd) => rd,
            Err(_) => return results,
        };

        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let chart_path = path.join("chart.json");
                if chart_path.exists() {
                    if let Ok(content) = std::fs::read_to_string(&chart_path) {
                        if let Ok(chart) = serde_json::from_str::<Chart>(&content) {
                            if chart.validate().is_ok() {
                                let audio_file_path = path.join(&chart.metadata.audio_file);
                                let jacket_file_path = path.join(&chart.metadata.jacket_file);
                                results.push(SongLibraryEntry {
                                    dir_path: path,
                                    chart,
                                    audio_file_path,
                                    jacket_file_path,
                                });
                            }
                        }
                    }
                }
            }
        }

        results.sort_by(|a, b| a.chart.metadata.title.cmp(&b.chart.metadata.title));
        results
    }
}

// ============================================================================
// 5. CALIBRATION WIZARD MODEL
// ============================================================================

/// Calibration tap record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationTap {
    pub target_beat_ms: f64,
    pub tap_time_ms: f64,
    pub error_ms: f64,
}

/// Result of statistical calibration analysis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationResult {
    pub raw_tap_count: usize,
    pub clean_tap_count: usize,
    pub mean_offset_ms: f64,
    pub std_dev_ms: f64,
    pub recommended_global_offset_ms: f64,
}

/// Interactive calibration wizard tracking taps and filtering statistical outliers.
#[derive(Debug, Default)]
pub struct CalibrationWizard {
    taps: Vec<CalibrationTap>,
}

impl CalibrationWizard {
    pub fn new() -> Self {
        Self { taps: Vec::new() }
    }

    pub fn record_tap(&mut self, target_beat_ms: f64, tap_time_ms: f64) {
        let error_ms = tap_time_ms - target_beat_ms;
        self.taps.push(CalibrationTap {
            target_beat_ms,
            tap_time_ms,
            error_ms,
        });
    }

    /// Computes calibrated offset after filtering >2-sigma outliers.
    pub fn compute_calibration(&self) -> Option<CalibrationResult> {
        let n = self.taps.len();
        if n < 4 {
            return None;
        }

        // 1. Initial mean
        let raw_mean: f64 = self.taps.iter().map(|t| t.error_ms).sum::<f64>() / n as f64;

        // 2. Initial standard deviation
        let variance: f64 = self
            .taps
            .iter()
            .map(|t| (t.error_ms - raw_mean).powi(2))
            .sum::<f64>()
            / n as f64;
        let std_dev = variance.sqrt();

        // 3. Outlier filtering (|x - mean| <= 2 * sigma)
        let threshold = 2.0 * std_dev;
        let clean_taps: Vec<&CalibrationTap> = self
            .taps
            .iter()
            .filter(|t| (t.error_ms - raw_mean).abs() <= threshold)
            .collect();

        let clean_n = clean_taps.len();
        if clean_n == 0 {
            return None;
        }

        let clean_mean: f64 = clean_taps.iter().map(|t| t.error_ms).sum::<f64>() / clean_n as f64;
        let clean_variance: f64 = clean_taps
            .iter()
            .map(|t| (t.error_ms - clean_mean).powi(2))
            .sum::<f64>()
            / clean_n as f64;

        Some(CalibrationResult {
            raw_tap_count: n,
            clean_tap_count: clean_n,
            mean_offset_ms: clean_mean,
            std_dev_ms: clean_variance.sqrt(),
            recommended_global_offset_ms: -clean_mean, // Inverted to compensate latency
        })
    }
}

// ============================================================================
// 6. SETTINGS PERSISTENCE MODEL
// ============================================================================

/// User configuration settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsConfig {
    pub key_bindings_4k: Vec<String>,
    pub key_bindings_7k: Vec<String>,
    pub global_audio_offset_ms: f64,
    pub master_volume: f32,
    pub hitsound_volume: f32,
    pub hi_speed: f32,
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
            global_audio_offset_ms: 0.0,
            master_volume: 1.0,
            hitsound_volume: 1.0,
            hi_speed: 2.0,
        }
    }
}

impl SettingsConfig {
    pub fn save_to_file(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, json)
    }

    pub fn load_from_file(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        serde_json::from_str(&content)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
}

// ============================================================================
// 7. ASSET ERROR TYPES & FALLBACK LOADERS
// ============================================================================

/// Audio subsystem errors.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum AudioError {
    #[error("Audio file not found: '{0}'")]
    FileNotFound(String),

    #[error("Failed to decode audio stream: '{0}'")]
    DecodeFailed(String),

    #[error("Unsupported audio format: '{0}'")]
    UnsupportedFormat(String),
}

/// Mock audio asset loader with explicit typed error checking.
pub struct AudioLoader;

impl AudioLoader {
    pub fn load(path: &Path) -> Result<MockAudioBuffer, AudioError> {
        if !path.exists() {
            return Err(AudioError::FileNotFound(path.to_string_lossy().to_string()));
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        match ext.as_str() {
            "wav" => {
                let reader = hound::WavReader::open(path)
                    .map_err(|e| AudioError::DecodeFailed(e.to_string()))?;
                let spec = reader.spec();
                let samples: Vec<f32> = reader
                    .into_samples::<i16>()
                    .filter_map(Result::ok)
                    .map(|s| s as f32 / i16::MAX as f32)
                    .collect();

                Ok(MockAudioBuffer::new(
                    samples,
                    spec.channels,
                    spec.sample_rate,
                ))
            }
            "mp3" | "flac" | "ogg" => {
                // Return synthetic mock buffer for approved formats
                let samples = vec![0.0f32; 44100 * 2];
                Ok(MockAudioBuffer::new(samples, 2, 44100))
            }
            _ => Err(AudioError::UnsupportedFormat(ext)),
        }
    }
}

/// Fallback jacket art loader that gracefully recovers from corrupted files.
pub struct JacketLoader;

impl JacketLoader {
    /// Built-in fallback 1x1 dummy PNG bytes.
    pub const FALLBACK_PNG_BYTES: &'static [u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
        0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
        0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
        0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    /// Loads image bytes or falls back to built-in default PNG if corrupt/missing.
    pub fn load_or_fallback(path: &Path) -> (Vec<u8>, bool) {
        if !path.exists() {
            return (Self::FALLBACK_PNG_BYTES.to_vec(), true);
        }

        match std::fs::read(path) {
            Ok(bytes) => {
                // Verify valid PNG header (0x89, 'P', 'N', 'G') or JPEG header (0xFF, 0xD8)
                let is_valid = (bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
                    || (bytes.len() >= 2 && bytes.starts_with(&[0xFF, 0xD8]));

                if is_valid {
                    (bytes, false) // Loaded successfully
                } else {
                    (Self::FALLBACK_PNG_BYTES.to_vec(), true) // Fallback due to corrupt header
                }
            }
            Err(_) => (Self::FALLBACK_PNG_BYTES.to_vec(), true),
        }
    }
}
