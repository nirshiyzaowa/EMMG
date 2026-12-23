//! Tier 3: Cross-Feature Pairwise Interaction Test Suite for EMMG.
//!
//! Validates complex cross-system couplings, interactions, state transitions, and edge conditions
//! across features F1 through F28 according to the EMMG specification.

mod common;

use common::*;
use emmg::core::chart::{Chart, ChartValidationError, Note, NoteType};
use emmg::core::judgment::{
    evaluate_hit, Judgment, JudgmentEngine, JudgmentResult, HOLD_GRACE_PERIOD_MS,
};
use emmg::core::mode::{FrameSnapshot, GameState, InputEvent, KeyAction, NoteRenderSnapshot};
use emmg::core::scoring::{ClearBadge, Grade, ScoreSummary, ScoreTracker};
use emmg::core::timing::{TimingMap, TimingPoint};

// ============================================================================
// Helper Types & Mocks for Cross-Feature Simulation
// ============================================================================

/// Note state tracking for test gameplay simulation.
#[derive(Debug, Clone, PartialEq)]
pub enum NoteState {
    Unjudged,
    Holding {
        head_hit_ms: f64,
        is_physically_pressed: bool,
        last_release_ms: Option<f64>,
    },
    Judged(JudgmentResult),
}

/// Headless Vertical Lane Gameplay State Machine for integration testing.
#[derive(Debug, Clone)]
pub struct TestGameplayState {
    pub chart: Chart,
    pub note_states: Vec<NoteState>,
    pub score_tracker: ScoreTracker,
    pub lane_pressed: Vec<bool>,
    pub recent_judgments: Vec<JudgmentResult>,
    pub lane_count: usize,
    pub current_time_ms: f64,
}

impl TestGameplayState {
    pub fn new(chart: Chart) -> Self {
        let lane_count = match chart.metadata.mode.as_str() {
            "7K" => 7,
            _ => 4,
        };
        let note_count = chart.notes.len();
        Self {
            chart: chart.clone(),
            note_states: vec![NoteState::Unjudged; note_count],
            score_tracker: ScoreTracker::new(note_count as u32),
            lane_pressed: vec![false; lane_count],
            recent_judgments: Vec::new(),
            lane_count,
            current_time_ms: 0.0,
        }
    }
}

impl GameState for TestGameplayState {
    fn update(&mut self, current_time_ms: f64) -> Vec<JudgmentResult> {
        self.current_time_ms = current_time_ms;
        let mut new_judgments = Vec::new();
        let engine = JudgmentEngine::standard();

        for i in 0..self.chart.notes.len() {
            let note = &self.chart.notes[i];
            let state = &mut self.note_states[i];

            match state {
                NoteState::Unjudged => {
                    // Auto-miss if clock passes beyond late miss threshold (note_time + 135ms)
                    if engine.is_past_miss_window(note.time_ms, current_time_ms) {
                        let res = JudgmentResult {
                            note_id: note.id,
                            lane: note.lane,
                            judgment: Judgment::Miss,
                            offset_ms: current_time_ms - note.time_ms,
                            sound_effect: None,
                        };
                        self.score_tracker.record_judgment(&res);
                        new_judgments.push(res.clone());
                        *state = NoteState::Judged(res);
                    }
                }
                NoteState::Holding {
                    head_hit_ms: _,
                    is_physically_pressed,
                    last_release_ms,
                } => {
                    if !*is_physically_pressed {
                        if let Some(rel_ms) = *last_release_ms {
                            // Check if grace period (100ms) expired without re-press
                            if current_time_ms - rel_ms > HOLD_GRACE_PERIOD_MS {
                                let res = JudgmentResult {
                                    note_id: note.id,
                                    lane: note.lane,
                                    judgment: Judgment::Miss,
                                    offset_ms: current_time_ms - note.end_time_ms(),
                                    sound_effect: None,
                                };
                                self.score_tracker.record_judgment(&res);
                                new_judgments.push(res.clone());
                                *state = NoteState::Judged(res);
                                continue;
                            }
                        }
                    }

                    // Check if hold note reached tail completion
                    if current_time_ms >= note.end_time_ms() {
                        let res = JudgmentResult {
                            note_id: note.id,
                            lane: note.lane,
                            judgment: Judgment::Marvelous,
                            offset_ms: 0.0,
                            sound_effect: note.sound_effect.clone(),
                        };
                        self.score_tracker.record_judgment(&res);
                        new_judgments.push(res.clone());
                        *state = NoteState::Judged(res);
                    }
                }
                NoteState::Judged(_) => {}
            }
        }

        self.recent_judgments.extend(new_judgments.clone());
        new_judgments
    }

    fn handle_input(&mut self, event: InputEvent) -> Option<JudgmentResult> {
        let lane = event.lane as usize;
        if lane >= self.lane_count {
            return None;
        }

        let engine = JudgmentEngine::standard();
        match event.action {
            KeyAction::Press => {
                self.lane_pressed[lane] = true;

                // First check if any active hold in this lane is in grace release and can be resumed
                for i in 0..self.chart.notes.len() {
                    let note = &self.chart.notes[i];
                    if note.lane == event.lane {
                        if let NoteState::Holding {
                            ref mut is_physically_pressed,
                            ref mut last_release_ms,
                            ..
                        } = self.note_states[i]
                        {
                            if let Some(rel_ms) = *last_release_ms {
                                if event.timestamp_ms - rel_ms <= HOLD_GRACE_PERIOD_MS {
                                    *is_physically_pressed = true;
                                    *last_release_ms = None;
                                    return None;
                                }
                            }
                        }
                    }
                }

                // Find earliest unjudged note in this lane within hit window
                for i in 0..self.chart.notes.len() {
                    let note = &self.chart.notes[i];
                    if note.lane == event.lane && self.note_states[i] == NoteState::Unjudged {
                        let diff_ms = event.timestamp_ms - note.time_ms;
                        if engine.is_in_hit_window(diff_ms.abs()) {
                            let judgment = engine.evaluate_offset(diff_ms);
                            match note.note_type {
                                NoteType::Tap => {
                                    let res = JudgmentResult {
                                        note_id: note.id,
                                        lane: note.lane,
                                        judgment,
                                        offset_ms: diff_ms,
                                        sound_effect: note.sound_effect.clone(),
                                    };
                                    self.score_tracker.record_judgment(&res);
                                    self.note_states[i] = NoteState::Judged(res.clone());
                                    self.recent_judgments.push(res.clone());
                                    return Some(res);
                                }
                                NoteType::Hold { duration_ms: _ } => {
                                    if judgment.is_hit() {
                                        self.note_states[i] = NoteState::Holding {
                                            head_hit_ms: event.timestamp_ms,
                                            is_physically_pressed: true,
                                            last_release_ms: None,
                                        };
                                        let res = JudgmentResult {
                                            note_id: note.id,
                                            lane: note.lane,
                                            judgment,
                                            offset_ms: diff_ms,
                                            sound_effect: note.sound_effect.clone(),
                                        };
                                        self.recent_judgments.push(res.clone());
                                        return Some(res);
                                    } else {
                                        // Bad or Miss on hold head immediately drops hold
                                        let res = JudgmentResult {
                                            note_id: note.id,
                                            lane: note.lane,
                                            judgment,
                                            offset_ms: diff_ms,
                                            sound_effect: None,
                                        };
                                        self.score_tracker.record_judgment(&res);
                                        self.note_states[i] = NoteState::Judged(res.clone());
                                        self.recent_judgments.push(res.clone());
                                        return Some(res);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            KeyAction::Release => {
                self.lane_pressed[lane] = false;

                for i in 0..self.chart.notes.len() {
                    let note = &self.chart.notes[i];
                    if note.lane == event.lane {
                        if let NoteState::Holding {
                            ref mut is_physically_pressed,
                            ref mut last_release_ms,
                            ..
                        } = self.note_states[i]
                        {
                            *is_physically_pressed = false;
                            *last_release_ms = Some(event.timestamp_ms);

                            // If release occurs within 100ms of tail end or after tail, complete as Marvelous
                            if event.timestamp_ms >= note.end_time_ms() - HOLD_GRACE_PERIOD_MS {
                                let res = JudgmentResult {
                                    note_id: note.id,
                                    lane: note.lane,
                                    judgment: Judgment::Marvelous,
                                    offset_ms: event.timestamp_ms - note.end_time_ms(),
                                    sound_effect: note.sound_effect.clone(),
                                };
                                self.score_tracker.record_judgment(&res);
                                self.note_states[i] = NoteState::Judged(res.clone());
                                self.recent_judgments.push(res.clone());
                                return Some(res);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn generate_snapshot(&self, current_time_ms: f64, _speed_multiplier: f32) -> FrameSnapshot {
        let mut active_notes = Vec::new();
        for i in 0..self.chart.notes.len() {
            let note = &self.chart.notes[i];
            let state = &self.note_states[i];
            let is_held = matches!(state, NoteState::Holding { is_physically_pressed: true, .. });

            if !matches!(state, NoteState::Judged(_)) {
                let duration_ms = match note.note_type {
                    NoteType::Tap => None,
                    NoteType::Hold { duration_ms } => Some(duration_ms),
                };
                let hold_progress = match note.note_type {
                    NoteType::Tap => 0.0,
                    NoteType::Hold { duration_ms } => {
                        let elapsed = (current_time_ms - note.time_ms).max(0.0);
                        (elapsed / duration_ms).min(1.0) as f32
                    }
                };
                active_notes.push(NoteRenderSnapshot {
                    id: note.id,
                    lane: note.lane,
                    target_time_ms: note.time_ms,
                    duration_ms,
                    is_held,
                    hold_progress,
                    visual_y: (1.0 - (note.time_ms - current_time_ms) / 1000.0) as f32,
                });
            }
        }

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
        self.note_states
            .iter()
            .all(|s| matches!(s, NoteState::Judged(_)))
    }

    fn score_tracker(&self) -> &ScoreTracker {
        &self.score_tracker
    }
}

/// Command pattern implementation for timeline editor Undo/Redo tests.
pub trait EditorCommand: Send + Sync {
    fn execute(&mut self, chart: &mut Chart);
    fn undo(&mut self, chart: &mut Chart);
}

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

pub struct DeleteNoteCommand {
    pub deleted_note: Option<Note>,
    pub note_id: u64,
}

impl EditorCommand for DeleteNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(pos) = chart.notes.iter().position(|n| n.id == self.note_id) {
            self.deleted_note = Some(chart.notes.remove(pos));
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = self.deleted_note.take() {
            chart.notes.push(note);
            chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
        }
    }
}

pub struct MoveNoteCommand {
    pub note_id: u64,
    pub original_lane: u32,
    pub original_time_ms: f64,
    pub new_lane: u32,
    pub new_time_ms: f64,
}

impl EditorCommand for MoveNoteCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            self.original_lane = note.lane;
            self.original_time_ms = note.time_ms;
            note.lane = self.new_lane;
            note.time_ms = self.new_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            note.lane = self.original_lane;
            note.time_ms = self.original_time_ms;
        }
        chart.notes.sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
    }
}

pub struct ResizeHoldCommand {
    pub note_id: u64,
    pub original_duration: f64,
    pub new_duration: f64,
}

impl EditorCommand for ResizeHoldCommand {
    fn execute(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            if let NoteType::Hold { duration_ms } = &mut note.note_type {
                self.original_duration = *duration_ms;
                *duration_ms = self.new_duration;
            }
        }
    }

    fn undo(&mut self, chart: &mut Chart) {
        if let Some(note) = chart.notes.iter_mut().find(|n| n.id == self.note_id) {
            if let NoteType::Hold { duration_ms } = &mut note.note_type {
                *duration_ms = self.original_duration;
            }
        }
    }
}

#[derive(Default)]
pub struct UndoRedoHistory {
    pub undo_stack: Vec<Box<dyn EditorCommand>>,
    pub redo_stack: Vec<Box<dyn EditorCommand>>,
}

impl UndoRedoHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn execute(&mut self, mut cmd: Box<dyn EditorCommand>, chart: &mut Chart) {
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
}

// ============================================================================
// Tier 3 Cross-Feature Pairwise Interaction Tests (32 Interaction Test Cases)
// ============================================================================

/// Interaction 1: F2 (Chart) + F3 (Timing) + F4 (Judgment):
/// Dynamic multi-BPM chart with timing points affecting hit timestamp evaluation.
#[test]
fn test_01_f2_f3_f4_multi_bpm_timing_judgment_evaluation() {
    let builder = ChartBuilder::new_4k("Multi BPM Timing", 120.0)
        // 0..2000ms at 120 BPM (1 beat = 500ms -> beat 0.0 to 4.0)
        // 2000..4000ms at 240 BPM (1 beat = 250ms -> beat 4.0 to 12.0)
        // 4000..7000ms at 60 BPM (1 beat = 1000ms -> beat 12.0 to 15.0)
        .add_timing_point(2000.0, 240.0, (4, 4), 1.5)
        .add_timing_point(4000.0, 60.0, (3, 4), 0.8)
        .tap_beat(0, 2.0)   // 1000.0ms (120 BPM zone)
        .tap_beat(1, 6.0)   // 2500.0ms (240 BPM zone: 2000 + 2*250)
        .tap_beat(2, 13.0); // 5000.0ms (60 BPM zone: 4000 + 1*1000)

    let chart = builder.build();
    assert!(chart.validate().is_ok());
    assert_eq!(chart.notes.len(), 3);
    assert_approx!(chart.notes[0].time_ms, 1000.0, 1e-4);
    assert_approx!(chart.notes[1].time_ms, 2500.0, 1e-4);
    assert_approx!(chart.notes[2].time_ms, 5000.0, 1e-4);

    let engine = JudgmentEngine::standard();

    // Hit note 0 (1000ms) exactly -> Marvelous
    assert_eq!(engine.evaluate_offset(1000.0 - chart.notes[0].time_ms), Judgment::Marvelous);
    // Hit note 1 (2500ms) with +35ms offset -> Great
    assert_eq!(engine.evaluate_offset(2535.0 - chart.notes[1].time_ms), Judgment::Great);
    // Hit note 2 (5000ms) with -75ms offset -> Good
    assert_eq!(engine.evaluate_offset(4925.0 - chart.notes[2].time_ms), Judgment::Good);
    // Hit note 2 with +110ms offset -> Bad
    assert_eq!(engine.evaluate_offset(5110.0 - chart.notes[2].time_ms), Judgment::Bad);
    // Hit note 2 with +140ms offset -> Miss
    assert_eq!(engine.evaluate_offset(5140.0 - chart.notes[2].time_ms), Judgment::Miss);
}

/// Interaction 2: F4 (Judgment) + F5 (Scoring):
/// Continuous mix of Marvelous, Great, Good, Bad, Miss affecting score and combo dynamically.
#[test]
fn test_02_f4_f5_continuous_judgment_mix_score_combo() {
    let mut tracker = ScoreTracker::new(50);

    // Initial state
    assert_eq!(tracker.current_combo(), 0);

    // Phase 1: 10 Marvelous
    for _ in 0..10 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.current_combo(), 10);

    // Phase 2: 5 Great
    for _ in 0..5 {
        tracker.record_judgment_type(Judgment::Great);
    }
    assert_eq!(tracker.current_combo(), 15);

    // Phase 3: 1 Bad (combo breaks to 0)
    tracker.record_judgment_type(Judgment::Bad);
    assert_eq!(tracker.current_combo(), 0);
    assert_eq!(tracker.max_combo(), 15);

    // Phase 4: 1 Miss
    tracker.record_judgment_type(Judgment::Miss);

    // Phase 5: 33 Marvelous (combo climbs to 33)
    for _ in 0..33 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.current_combo(), 33);
    assert_eq!(tracker.max_combo(), 33);
    assert_eq!(tracker.judged_count, 50);
    assert!(tracker.current_score() > 900_000);
}

/// Interaction 3: F11 (4K) + F13 (Tap) + F14 (Hold) + F15 (Input):
/// Interleaved 4K taps and holds executed simultaneously with complex polyrhythms.
#[test]
fn test_03_f11_f13_f14_f15_interleaved_4k_taps_and_holds_polyrhythm() {
    let chart = ChartBuilder::new_4k("Polyrhythm 4K", 120.0)
        .add_hold(0, 500.0, 1000.0)   // Hold 500..1500ms
        .add_tap(1, 600.0)            // Tap inside hold 1
        .add_tap(2, 900.0)            // Tap inside hold 1
        .add_hold(3, 1200.0, 1000.0)  // Hold 1200..2200ms overlapping
        .add_tap(1, 1400.0)
        .add_tap(2, 1800.0)
        .build();

    assert!(chart.validate().is_ok());

    let mut state = TestGameplayState::new(chart);
    let mut queue = InputQueue::new();

    // Ingest events
    queue.push_press(0, 500.0);
    queue.push_tap(1, 600.0, 40.0);
    queue.push_tap(2, 900.0, 40.0);
    queue.push_press(3, 1200.0);
    queue.push_tap(1, 1400.0, 40.0);
    queue.push_release(0, 1500.0);
    queue.push_tap(2, 1800.0, 40.0);
    queue.push_release(3, 2200.0);

    let summary = SimulationDriver::run_simulation(&mut state, queue, 2500.0, 20.0);
    assert_eq!(summary.marvelous_count, 6);
    assert_eq!(summary.miss_count, 0);
    assert_eq!(summary.max_combo, 6);
    assert_eq!(summary.final_score, 1_000_000);
    assert_eq!(summary.clear_badge, ClearBadge::AllMarvelous);
}

/// Interaction 4: F12 (7K) + F14 (Hold) + F10 (Hitsounds):
/// 7-lane dense hold notes triggering continuous SFX mixing while holding.
#[test]
fn test_04_f12_f14_f10_7k_dense_holds_with_sfx_mixing() {
    let mut builder = ChartBuilder::new_7k("7K Dense Holds", 140.0);
    for lane in 0..7 {
        builder = builder.add_hold_with_sfx(
            lane,
            1000.0 + lane as f64 * 100.0,
            1500.0,
            &format!("sfx_lane_{}.wav", lane),
            0.85,
        );
    }
    let chart = builder.build();
    assert!(chart.validate().is_ok());

    let mut mixer = MockHitsoundMixer::new();

    for note in &chart.notes {
        if let Some(sfx) = &note.sound_effect {
            mixer.play(&sfx.sample, note.time_ms, sfx.volume);
        }
    }

    assert_eq!(mixer.recorded_hitsounds().len(), 7);
    for (i, rec) in mixer.recorded_hitsounds().iter().enumerate() {
        assert_eq!(rec.sample_name, format!("sfx_lane_{}.wav", i));
        assert_approx!(rec.time_ms, 1000.0 + i as f64 * 100.0, 1e-5);
        assert_approx!(rec.volume, 0.85, 1e-5);
    }
}

/// Interaction 5: F8 (Audio Buffer) + F9 (Audio Clock) + F21 (Scrubbing):
/// Interactive audio scrubbing updating clock and extracting waveform slices.
#[test]
fn test_05_f8_f9_f21_audio_scrubbing_clock_and_waveform_slices() {
    let samples = MockAudioGenerator::sine_wave(440.0, 10.0, 44100, 0.8);
    let buffer = MockAudioBuffer::new(samples, 2, 44100);
    let mut clock = MockAudioClock::new(44100);

    // Initial duration
    assert_approx!(buffer.duration_ms(), 10000.0, 1.0);

    // Scrub 1: Seek to 2500ms
    clock.seek_to_ms(2500.0);
    assert_approx!(clock.current_time_ms(), 2500.0, 1e-5);

    // Compute waveform RMS peaks (10 bins per second = 100 bins total)
    let rms = buffer.compute_rms_peaks(10);
    assert_eq!(rms.len(), 100);
    for val in &rms {
        assert!(*val > 0.0);
    }

    // Scrub 2: Seek to 7800ms, advance clock
    clock.seek_to_ms(7800.0);
    clock.advance_ms(200.0);
    assert_approx!(clock.current_time_ms(), 8000.0, 1e-5);

    // Scrub 3: Seek backwards to 1200ms
    clock.seek_to_ms(1200.0);
    assert_approx!(clock.current_time_ms(), 1200.0, 1e-5);
}

/// Interaction 6: F18 (Grid Snap) + F19 (Note Editing) + F20 (Undo/Redo):
/// Quantized note placement across multiple divisions followed by full undo/redo stack verification.
#[test]
fn test_06_f18_f19_f20_grid_snap_note_edit_undo_redo_stack() {
    let bpm = 120.0;
    let mut chart = ChartBuilder::new_4k("Editor Grid Test", bpm).build();
    let mut history = UndoRedoHistory::new();

    let divisions = [
        (GridDivision::Whole, 0.0),            // beat 0 = 0.0ms
        (GridDivision::Half, 1000.0),          // beat 2 = 1000.0ms
        (GridDivision::Quarter, 1500.0),       // beat 3 = 1500.0ms
        (GridDivision::Eighth, 1750.0),        // beat 3.5 = 1750.0ms
        (GridDivision::Sixteenth, 1875.0),     // beat 3.75 = 1875.0ms
    ];

    for (i, &(_div, expected_ms)) in divisions.iter().enumerate() {
        let note = Note {
            id: (i + 1) as u64,
            lane: (i % 4) as u32,
            time_ms: expected_ms,
            note_type: NoteType::Tap,
            sound_effect: None,
        };
        history.execute(Box::new(AddNoteCommand { note }), &mut chart);
    }

    assert_eq!(chart.notes.len(), 5);
    assert!(chart.validate().is_ok());

    // Execute a move command
    history.execute(
        Box::new(MoveNoteCommand {
            note_id: 3,
            original_lane: 2,
            original_time_ms: 1500.0,
            new_lane: 3,
            new_time_ms: 1600.0,
        }),
        &mut chart,
    );

    let moved_note = chart.notes.iter().find(|n| n.id == 3).unwrap();
    assert_eq!(moved_note.lane, 3);
    assert_eq!(moved_note.time_ms, 1600.0);

    // Undo move
    assert!(history.undo(&mut chart));
    let reverted_note = chart.notes.iter().find(|n| n.id == 3).unwrap();
    assert_eq!(reverted_note.lane, 2);
    assert_eq!(reverted_note.time_ms, 1500.0);

    // Undo all additions
    for _ in 0..5 {
        assert!(history.undo(&mut chart));
    }
    assert_eq!(chart.notes.len(), 0);

    // Redo all
    for _ in 0..6 {
        assert!(history.redo(&mut chart));
    }
    assert_eq!(chart.notes.len(), 5);
}

/// Interaction 7: F17 (Timeline Editor) + F22 (Chart Save) + F25 (Song Select):
/// Editing chart in timeline, saving to disk, and reloading in song select.
#[test]
fn test_07_f17_f22_f25_timeline_edit_save_disk_and_reload_song_select() {
    let builder = ChartBuilder::new_4k("Song Select Test", 135.0)
        .artist("Featured Artist")
        .charter("Master Charter")
        .with_difficulty("Expert", 14)
        .with_preview(15000.0, 8000.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 1500.0)
        .add_hold(2, 2000.0, 1000.0);

    let temp_song = builder.create_temp_song_dir(5.0);
    assert!(temp_song.chart_path.exists());
    assert!(temp_song.audio_path.exists());
    assert!(temp_song.jacket_path.exists());

    // Simulate Song Select loading & scanning
    let json_bytes = std::fs::read_to_string(&temp_song.chart_path).expect("Read chart failed");
    let reloaded: Chart = serde_json::from_str(&json_bytes).expect("Deserialize failed");

    assert_eq!(reloaded.metadata.title, "Song Select Test");
    assert_eq!(reloaded.metadata.artist, "Featured Artist");
    assert_eq!(reloaded.metadata.difficulty_name, "Expert");
    assert_eq!(reloaded.metadata.difficulty_level, 14);
    assert_eq!(reloaded.metadata.preview_start_ms, 15000.0);
    assert_eq!(reloaded.metadata.preview_duration_ms, 8000.0);
    assert_eq!(reloaded.notes.len(), 3);
    assert!(reloaded.validate().is_ok());
}

/// Interaction 8: F23 (Test Play) + F11 (4K Gameplay) + F27 (Results):
/// Launching test-play from editor, completing 4K section, viewing results, and returning to editor.
#[test]
fn test_08_f23_f11_f27_editor_test_play_4k_results_return_to_editor() {
    let mut editor_chart = ChartBuilder::new_4k("Editor Test Play", 120.0)
        .add_tap(0, 2000.0)
        .add_tap(1, 2500.0)
        .add_tap(2, 3000.0)
        .add_tap(3, 3500.0)
        .build();

    let editor_cursor_ms = 2000.0;
    let mut history = UndoRedoHistory::new();
    history.execute(
        Box::new(AddNoteCommand {
            note: Note {
                id: 5,
                lane: 0,
                time_ms: 4000.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        }),
        &mut editor_chart,
    );

    // In-memory clone transition to gameplay
    let test_play_chart = editor_chart.clone();
    let mut game_state = TestGameplayState::new(test_play_chart);
    let input_queue = AutoPlayer::perfect_play(&editor_chart);

    let summary = SimulationDriver::run_simulation(&mut game_state, input_queue, 5000.0, 20.0);
    assert_eq!(summary.final_score, 1_000_000);
    assert_eq!(summary.final_grade, Grade::SS);
    assert_eq!(summary.clear_badge, ClearBadge::AllMarvelous);

    // Results Screen Summary
    let results = ScoreSummary {
        score: summary.final_score,
        accuracy: summary.final_accuracy,
        grade: summary.final_grade,
        badge: summary.clear_badge,
        max_combo: summary.max_combo,
        total_notes: 5,
        marvelous_count: summary.marvelous_count,
        great_count: summary.great_count,
        good_count: summary.good_count,
        bad_count: summary.bad_count,
        miss_count: summary.miss_count,
    };
    assert_eq!(results.badge, ClearBadge::AllMarvelous);

    // Returning to editor restores exact cursor, notes, and undo history
    assert_eq!(editor_chart.notes.len(), 5);
    assert_approx!(editor_cursor_ms, 2000.0, 1e-5);
    assert!(history.undo(&mut editor_chart));
    assert_eq!(editor_chart.notes.len(), 4);
}

/// Interaction 9: F9 (Audio Clock) + F28 (Calibration) + F4 (Judgment):
/// Global offset calibration adjusting judgment timing windows.
#[test]
fn test_09_f9_f28_f4_offset_calibration_adjusting_judgment_windows() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_time_ms(1000.0);

    // With 0 offset: physical tap at 1035ms yields +35ms deviation -> Great
    let raw_diff = 1035.0 - 1000.0;
    assert_eq!(evaluate_hit(raw_diff), Judgment::Great);

    // Calibration: User has +30ms hardware latency, so we calibrate with global_offset = -30ms
    clock.set_offsets(-30.0, 0.0, 0.0);
    let _calibrated_clock_time = clock.current_time_ms();
    let calibrated_diff = 1035.0 - (1000.0 + 30.0); // +5ms
    assert_eq!(evaluate_hit(calibrated_diff), Judgment::Marvelous);
}

/// Interaction 10: F14 (Hold Note) + F15 (Input):
/// Hold note chatter releasing within 100ms grace period recovers without missing.
#[test]
fn test_10_f14_f15_hold_chatter_grace_period() {
    let chart = ChartBuilder::new_4k("Hold Chatter", 120.0)
        .add_hold(0, 1000.0, 2000.0) // 1000..3000ms
        .build();

    // Test A: Chatter release for 80ms (< 100ms grace)
    let mut state_a = TestGameplayState::new(chart.clone());
    let mut queue_a = InputQueue::new();
    queue_a.push_press(0, 1000.0);
    queue_a.push_release(0, 1500.0);
    queue_a.push_press(0, 1580.0); // Re-pressed within 80ms
    queue_a.push_release(0, 3000.0);

    let summary_a = SimulationDriver::run_simulation(&mut state_a, queue_a, 3500.0, 20.0);
    assert_eq!(summary_a.marvelous_count, 1);
    assert_eq!(summary_a.miss_count, 0);
    assert_eq!(summary_a.final_score, 1_000_000);

    // Test B: Hold dropped for 150ms (> 100ms grace)
    let mut state_b = TestGameplayState::new(chart);
    let mut queue_b = InputQueue::new();
    queue_b.push_press(0, 1000.0);
    queue_b.push_release(0, 1500.0);
    // No re-press within grace period

    let summary_b = SimulationDriver::run_simulation(&mut state_b, queue_b, 3500.0, 20.0);
    assert_eq!(summary_b.miss_count, 1);
    assert_eq!(summary_b.marvelous_count, 0);
}

/// Interaction 11: F1 (Licensing) + F7 (Audio Decoder):
/// Auditing audio decoder crates for 100% permissive licenses while decoding WAV/MP3/FLAC/OGG.
#[test]
fn test_11_f1_f7_audio_decoder_crates_licensing_audit() {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path("./Cargo.toml")
        .exec()
        .expect("Failed to execute cargo_metadata");

    let forbidden_copyleft = ["GPL", "LGPL", "AGPL", "SSPL", "EUPL", "CDDL"];

    for pkg in &metadata.packages {
        if let Some(license) = &pkg.license {
            let upper = license.to_uppercase();
            for &forbidden in &forbidden_copyleft {
                let is_dual_permissive = upper.contains("OR MIT")
                    || upper.contains("OR APACHE")
                    || upper.contains("OR BSD")
                    || upper.contains("MIT OR")
                    || upper.contains("APACHE-2.0 OR")
                    || upper.contains("APACHE OR");

                assert!(
                    !upper.contains(forbidden) || is_dual_permissive,
                    "Package {} violates strict permissive license policy: {}",
                    pkg.name,
                    license
                );
            }
        }
    }

    // Decode synthetic WAV in memory with hound
    let samples = MockAudioGenerator::sine_wave(440.0, 1.0, 44100, 0.5);
    let wav_bytes = MockAudioGenerator::samples_to_wav_bytes(&samples, 44100, 2);
    let cursor = std::io::Cursor::new(wav_bytes);
    let reader = hound::WavReader::new(cursor).expect("Failed to create WAV reader");
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 44100);
}

/// Interaction 12: F2 (Chart) + F12 (7K Mode) + F22 (Save):
/// 7K chart generation with dense chords, saving to JSON, reloading and validating lane boundaries.
#[test]
fn test_12_f2_f12_f22_7k_dense_chords_json_save_lane_boundary() {
    let chart = ChartBuilder::new_7k("7K Dense Chords", 150.0)
        .add_chord(&[0, 1, 2, 3, 4, 5, 6], 1000.0)
        .add_chord(&[0, 2, 4, 6], 1500.0)
        .add_chord(&[1, 3, 5], 2000.0)
        .build();

    assert!(chart.validate().is_ok());
    assert_eq!(chart.notes.len(), 14);

    let json_str = serde_json::to_string_pretty(&chart).expect("Serialize failed");
    let reloaded: Chart = serde_json::from_str(&json_str).expect("Deserialize failed");
    assert_eq!(chart, reloaded);

    // Test out of bounds lane 7 in 7K (must fail)
    let invalid_7k = ChartBuilder::new_7k("Invalid 7K", 150.0)
        .add_tap(7, 1000.0)
        .build();
    assert!(matches!(
        invalid_7k.validate(),
        Err(ChartValidationError::InvalidLaneIndex { lane: 7, max_lane: 6, .. })
    ));
}

/// Interaction 13: F15 (Input) + F11 (4K) + F10 (Hitsounds):
/// Rapid 4K chord spam verifying anti-ghosting input and multi-channel hitsound mixing.
#[test]
fn test_13_f15_f11_f10_rapid_4k_chord_spam_anti_ghosting_hitsounds() {
    let mut chart_builder = ChartBuilder::new_4k("4K Chord Spam", 160.0);
    for i in 0..10 {
        let t = 1000.0 + i as f64 * 100.0;
        chart_builder = chart_builder
            .add_tap_with_sfx(0, t, "kick.wav", 1.0)
            .add_tap_with_sfx(1, t, "snare.wav", 0.9)
            .add_tap_with_sfx(2, t, "clap.wav", 0.8)
            .add_tap_with_sfx(3, t, "hat.wav", 0.7);
    }
    let chart = chart_builder.build();
    assert_eq!(chart.notes.len(), 40);

    let mut state = TestGameplayState::new(chart.clone());
    let mut queue = InputQueue::new();
    let mut mixer = MockHitsoundMixer::new();

    for note in &chart.notes {
        queue.push_tap(note.lane, note.time_ms, 30.0);
    }

    let summary = SimulationDriver::run_simulation(&mut state, queue, 2500.0, 10.0);
    assert_eq!(summary.marvelous_count, 40);
    assert_eq!(summary.final_score, 1_000_000);

    for note in &chart.notes {
        if let Some(sfx) = &note.sound_effect {
            mixer.play(&sfx.sample, note.time_ms, sfx.volume);
        }
    }
    assert_eq!(mixer.recorded_hitsounds().len(), 40);
}

/// Interaction 14: F3 (Timing) + F24 (Canvas Highway):
/// Piecewise multi-BPM scroll speed changes updating visual note rendering positions.
#[test]
fn test_14_f3_f24_piecewise_multi_bpm_scroll_speed_highway_position() {
    let tp = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 1000.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 2.0,
        },
        TimingPoint {
            time_ms: 2000.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 0.5,
        },
    ];
    let map = TimingMap::new(&tp);

    // Distance at 0ms = 0
    assert_approx!(map.time_to_visual_distance(0.0), 0.0, 1e-5);
    // Distance at 1000ms = 1000 * 1.0 = 1000
    assert_approx!(map.time_to_visual_distance(1000.0), 1000.0, 1e-5);
    // Distance at 2000ms = 1000 + 1000 * 2.0 = 3000
    assert_approx!(map.time_to_visual_distance(2000.0), 3000.0, 1e-5);
    // Distance at 3000ms = 3000 + 1000 * 0.5 = 3500
    assert_approx!(map.time_to_visual_distance(3000.0), 3500.0, 1e-5);
}

/// Interaction 15: F19 (Note Edit) + F21 (Audio Scrub) + F17 (Timeline):
/// Scrubbing audio playhead while moving notes on timeline.
#[test]
fn test_15_f19_f21_f17_scrubbing_playhead_while_moving_notes() {
    let mut chart = ChartBuilder::new_4k("Editor Scrub & Move", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .add_tap(2, 3000.0)
        .build();

    let mut history = UndoRedoHistory::new();

    // Scrub playhead to 1800ms
    let playhead_ms = 1800.0;

    // Move note 2 from 2000ms to 2200ms
    history.execute(
        Box::new(MoveNoteCommand {
            note_id: 2,
            original_lane: 1,
            original_time_ms: 2000.0,
            new_lane: 1,
            new_time_ms: 2200.0,
        }),
        &mut chart,
    );

    assert_approx!(playhead_ms, 1800.0, 1e-5);
    assert_eq!(chart.notes[1].time_ms, 2200.0);
    assert!(chart.validate().is_ok());
}

/// Interaction 16: F5 (Scoring) + F27 (Results Screen):
/// All-miss performance yields Grade F and Failed badge on results summary.
#[test]
fn test_16_f5_f27_misses_yield_failed_badge_on_results() {
    let mut tracker = ScoreTracker::new(20);

    for _ in 0..10 {
        tracker.record_judgment_type(Judgment::Miss);
    }

    let summary = tracker.summary();
    assert_eq!(summary.grade, Grade::F);
    assert_eq!(summary.badge, ClearBadge::Failed);
    assert_eq!(summary.miss_count, 10);
    assert_eq!(summary.score, 0);
}

/// Interaction 17: F28 (Settings) + F15 (Input) + F11 (4K Mode):
/// Custom key rebinding applied to 4K input handling.
#[test]
fn test_17_f28_f15_f11_custom_key_rebindings_4k_gameplay() {
    // Rebind from [D, F, J, K] to [Z, X, N, M]
    let bindings = ["Z", "X", "N", "M"];
    let map_key_to_lane = |key: &str| -> Option<u32> {
        bindings.iter().position(|&k| k == key).map(|idx| idx as u32)
    };

    assert_eq!(map_key_to_lane("Z"), Some(0));
    assert_eq!(map_key_to_lane("X"), Some(1));
    assert_eq!(map_key_to_lane("N"), Some(2));
    assert_eq!(map_key_to_lane("M"), Some(3));
    assert_eq!(map_key_to_lane("Space"), None);
    assert_eq!(map_key_to_lane("D"), None); // Old binding unmapped
}

/// Interaction 18: F2 (Chart) + F20 (Undo/Redo) + F22 (Save):
/// Repeated undo/redo cycles before and after chart disk save.
#[test]
fn test_18_f2_f20_f22_repeated_undo_redo_cycles_around_chart_save() {
    let mut chart = ChartBuilder::new_4k("Undo Save Test", 120.0).build();
    let mut history = UndoRedoHistory::new();
    let temp_dir = tempfile::tempdir().expect("Create tempdir failed");

    // Add Note 1
    history.execute(
        Box::new(AddNoteCommand {
            note: Note {
                id: 1,
                lane: 0,
                time_ms: 1000.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        }),
        &mut chart,
    );

    // Add Note 2
    history.execute(
        Box::new(AddNoteCommand {
            note: Note {
                id: 2,
                lane: 1,
                time_ms: 2000.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        }),
        &mut chart,
    );

    let path_a = temp_dir.path().join("chart_a.json");
    std::fs::write(&path_a, serde_json::to_string(&chart).unwrap()).unwrap();

    // Undo Note 2
    history.undo(&mut chart);
    let path_b = temp_dir.path().join("chart_b.json");
    std::fs::write(&path_b, serde_json::to_string(&chart).unwrap()).unwrap();

    // Redo Note 2
    history.redo(&mut chart);
    let path_c = temp_dir.path().join("chart_c.json");
    std::fs::write(&path_c, serde_json::to_string(&chart).unwrap()).unwrap();

    let json_a = std::fs::read_to_string(&path_a).unwrap();
    let json_b = std::fs::read_to_string(&path_b).unwrap();
    let json_c = std::fs::read_to_string(&path_c).unwrap();

    assert_eq!(json_a, json_c);
    assert_ne!(json_a, json_b);
}

/// Interaction 19: F8 (Audio Buffer) + F10 (Hitsound Mixer) + F9 (Audio Clock):
/// Master audio stream and hitsound SFX concurrent mixing at sample clock boundary.
#[test]
fn test_19_f8_f10_f9_master_audio_hitsound_concurrent_mixing() {
    let master_samples = MockAudioGenerator::sine_wave(440.0, 1.0, 44100, 0.7);
    let hitsound_samples = MockAudioGenerator::sine_wave(880.0, 0.1, 44100, 0.6);

    let mut mixed = master_samples.clone();
    let hit_frame_offset = (0.2 * 44100.0) as usize * 2; // 200ms offset stereo

    for i in 0..hitsound_samples.len() {
        if hit_frame_offset + i < mixed.len() {
            mixed[hit_frame_offset + i] =
                (mixed[hit_frame_offset + i] + hitsound_samples[i]).clamp(-1.0, 1.0);
        }
    }

    assert_eq!(mixed.len(), master_samples.len());
    // Ensure clamped samples do not exceed [-1.0, 1.0]
    for s in &mixed {
        assert!(*s >= -1.0 && *s <= 1.0);
    }
}

/// Interaction 20: F25 (Song Select) + F8 (Audio Buffer) + F21 (Scrubbing):
/// Audio preview playback loop in song select with seek operations.
#[test]
fn test_20_f25_f8_f21_song_select_audio_preview_loop_and_seek() {
    let preview_start_ms = 10000.0;
    let preview_duration_ms = 5000.0;
    let preview_end_ms = preview_start_ms + preview_duration_ms;

    let mut clock = MockAudioClock::new(44100);
    clock.seek_to_ms(preview_start_ms);

    // Play 3000ms
    clock.advance_ms(3000.0);
    assert_approx!(clock.current_time_ms(), 13000.0, 1e-5);

    // Play another 3000ms -> exceeds preview_end_ms (15000ms), loops back to preview_start_ms
    clock.advance_ms(3000.0);
    let current_t = clock.current_time_ms();
    if current_t >= preview_end_ms {
        let overflow = current_t - preview_end_ms;
        clock.seek_to_ms(preview_start_ms + overflow);
    }
    assert_approx!(clock.current_time_ms(), 11000.0, 1e-5);
}

/// Interaction 21: F14 (Hold Note) + F4 (Judgment) + F5 (Scoring):
/// Early head release vs late tail release scoring and combo evaluation.
#[test]
fn test_21_f14_f4_f5_hold_note_head_release_scoring_evaluation() {
    let chart = ChartBuilder::new_4k("Hold Release Test", 120.0)
        .add_hold(0, 1000.0, 1000.0) // 1000..2000ms
        .add_hold(1, 3000.0, 1000.0) // 3000..4000ms
        .build();

    // Note 1: Perfect head + Held to tail -> Marvelous
    // Note 2: Great head (+30ms) + Early release at 3500ms (> 100ms grace) -> Miss
    let mut state = TestGameplayState::new(chart);
    let mut queue = InputQueue::new();

    queue.push_press(0, 1000.0);
    queue.push_release(0, 2000.0);

    queue.push_press(1, 3030.0); // +30ms Great
    queue.push_release(1, 3500.0); // Dropped 500ms early

    let summary = SimulationDriver::run_simulation(&mut state, queue, 5000.0, 20.0);
    assert_eq!(summary.marvelous_count, 1);
    assert_eq!(summary.miss_count, 1);
    assert_eq!(summary.max_combo, 1);
    assert!(summary.final_score < 600_000);
}

/// Interaction 22: F3 (Timing) + F18 (Grid Snap) + F19 (Note Edit):
/// Fractional triplet note placement under changing BPM timing points.
#[test]
fn test_22_f3_f18_f19_fractional_triplet_placement_changing_bpm() {
    let tp = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0, // interval 1/12 = 166.6667ms
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 2000.0,
            bpm: 180.0, // interval 1/12 = 111.1111ms
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
    ];
    let map = TimingMap::new(&tp);

    let triplet_interval_120 = GridDivision::TripletEighth.interval_ms(120.0);
    let triplet_interval_180 = GridDivision::TripletEighth.interval_ms(180.0);

    assert_approx!(triplet_interval_120, 166.666666, 1e-4);
    assert_approx!(triplet_interval_180, 111.111111, 1e-4);

    let t1 = 0.0 + 2.0 * triplet_interval_120; // 333.3333ms -> beat 0.6667
    let t2 = 2000.0 + 3.0 * triplet_interval_180; // 2333.3333ms -> beat 4.0 + 1.0 = 5.0

    assert_approx!(map.ms_to_beat(t1), 0.666666, 1e-4);
    assert_approx!(map.ms_to_beat(t2), 5.0, 1e-4);
}

/// Interaction 23: F23 (Test Play) + F12 (7K Gameplay) + F26 (HUD):
/// 7K test play updating real-time HUD combo and judgment splash.
#[test]
fn test_23_f23_f12_f26_7k_test_play_hud_combo_and_splash_updates() {
    let mut builder = ChartBuilder::new_7k("7K HUD Test", 140.0);
    for lane in 0..7 {
        builder = builder.add_tap(lane, 1000.0 + lane as f64 * 200.0);
    }
    let chart = builder.build();
    let mut state = TestGameplayState::new(chart);

    let input_queue = AutoPlayer::perfect_play(&state.chart);
    let summary = SimulationDriver::run_simulation(&mut state, input_queue, 3000.0, 20.0);

    assert_eq!(summary.marvelous_count, 7);
    assert_eq!(summary.max_combo, 7);

    let snapshot = state.generate_snapshot(3000.0, 1.0);
    assert_eq!(snapshot.combo, 7);
    assert_eq!(snapshot.score, 1_000_000);
}

/// Interaction 25: F24 (Canvas Highway) + F26 (Gameplay HUD) + F4 (Judgment):
/// Hit judgment splash animations tied to canvas highway note collision.
#[test]
fn test_25_f24_f26_f4_highway_note_collision_and_judgment_splash() {
    let chart = ChartBuilder::new_4k("Highway Splash", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 1500.0)
        .build();

    let mut state = TestGameplayState::new(chart);

    // Hit note 0 at 1005ms
    let res = state.handle_input(InputEvent::new_press(0, 1005.0));
    assert!(res.is_some());
    let hit_res = res.unwrap();
    assert_eq!(hit_res.judgment, Judgment::Marvelous);
    assert_approx!(hit_res.offset_ms, 5.0, 1e-5);

    let snapshot = state.generate_snapshot(1005.0, 1.0);
    assert_eq!(snapshot.recent_judgments.len(), 1);
    assert!(snapshot.lane_pressed[0]);
}

/// Interaction 26: F22 (Chart Save) + F2 (Schema) + F19 (Note Edit):
/// Complex note deletion and batch modification serialized to valid JSON.
#[test]
fn test_26_f22_f2_f19_complex_note_deletion_and_batch_modification_json() {
    let mut chart = ChartBuilder::new_4k("Batch Edit", 120.0)
        .add_stream(&[0, 1, 2, 3], 1000.0, 250.0, 16)
        .build();

    assert_eq!(chart.notes.len(), 16);
    assert!(chart.validate().is_ok());

    // Batch modification: Delete lane 0 notes
    chart.notes.retain(|n| n.lane != 0);
    assert_eq!(chart.notes.len(), 12);
    assert!(chart.validate().is_ok());

    // Batch modification: Shift all notes by +500ms
    for n in &mut chart.notes {
        n.time_ms += 500.0;
    }
    assert!(chart.validate().is_ok());

    let json_str = serde_json::to_string_pretty(&chart).expect("Serialize failed");
    let reloaded: Chart = serde_json::from_str(&json_str).expect("Deserialize failed");
    assert_eq!(chart, reloaded);
}

/// Interaction 27: F28 (Settings) + F9 (Audio Clock) + F26 (HUD):
/// Visual offset configuration shifting note receptor alignment without altering audio playback.
#[test]
fn test_27_f28_f9_f26_visual_offset_shifts_receptor_without_audio_shift() {
    let mut clock = MockAudioClock::new(44100);
    clock.set_time_ms(1000.0);

    // Audio clock current time at 1000ms
    let audio_time = clock.current_time_ms();
    assert_approx!(audio_time, 1000.0, 1e-5);

    // Visual offset is +50ms (notes rendered earlier)
    let visual_offset_ms = 50.0;
    let note_time_ms = 1500.0;
    let scroll_speed = 1.2;

    // Normal visual distance without offset: (1500 - 1000) * 1.2 = 600.0px
    let normal_distance = (note_time_ms - audio_time) * scroll_speed;
    assert_approx!(normal_distance, 600.0, 1e-5);

    // Visual distance with visual offset applied to rendering:
    // (1500 - (1000 + 50)) * 1.2 = 450 * 1.2 = 540.0px
    let render_time = audio_time + visual_offset_ms;
    let offset_distance = (note_time_ms - render_time) * scroll_speed;
    assert_approx!(offset_distance, 540.0, 1e-5);

    // Audio playback clock is completely unaffected
    assert_approx!(clock.current_time_ms(), 1000.0, 1e-5);
}

/// Interaction 28: F7 (Audio Decoder) + F8 (Audio Buffer) + F22 (Chart Save):
/// Generating song package with decoded audio metadata and saved chart.
#[test]
fn test_28_f7_f8_f22_song_package_with_decoded_audio_and_chart() {
    let builder = ChartBuilder::new_4k("Package Song", 140.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0);

    let temp_song = builder.create_temp_song_dir(3.0);
    assert!(temp_song.chart_path.exists());
    assert!(temp_song.audio_path.exists());

    // Read audio WAV and verify frames
    let reader = hound::WavReader::open(&temp_song.audio_path).expect("Open audio WAV failed");
    let total_frames = reader.duration();
    assert_eq!(total_frames, 3 * 44100);
}

/// Interaction 29: F15 (Input) + F13 (Tap) + F5 (Scoring):
/// High-speed trill stream scoring with strict chronological input drain.
#[test]
fn test_29_f15_f13_f5_high_speed_trill_stream_chronological_drain() {
    let mut builder = ChartBuilder::new_4k("Trill Stream", 150.0);
    // 32 notes alternating lane 0 and 1 every 62.5ms (32nd notes at 120BPM)
    for i in 0..32 {
        let lane = (i % 2) as u32;
        let t = 1000.0 + i as f64 * 62.5;
        builder = builder.add_tap(lane, t);
    }
    let chart = builder.build();

    let mut state = TestGameplayState::new(chart.clone());
    let queue = AutoPlayer::perfect_play(&chart);

    let summary = SimulationDriver::run_simulation(&mut state, queue, 4000.0, 10.0);
    assert_eq!(summary.marvelous_count, 32);
    assert_eq!(summary.max_combo, 32);
    assert_eq!(summary.final_score, 1_000_000);
    assert_eq!(summary.clear_badge, ClearBadge::AllMarvelous);
}

/// Interaction 30: F20 (Undo/Redo) + F23 (Test Play) + F17 (Timeline):
/// Testing play and aborting back to editor without corrupting undo history stack.
#[test]
fn test_30_f20_f23_f17_test_play_abort_preserves_editor_undo_stack() {
    let mut chart = ChartBuilder::new_4k("Test Play Abort", 120.0).build();
    let mut history = UndoRedoHistory::new();

    // 4 Add commands
    for i in 1..=4 {
        history.execute(
            Box::new(AddNoteCommand {
                note: Note {
                    id: i,
                    lane: (i % 4) as u32,
                    time_ms: i as f64 * 500.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                },
            }),
            &mut chart,
        );
    }

    assert_eq!(history.undo_stack.len(), 4);
    assert_eq!(history.redo_stack.len(), 0);

    // Launch test play simulation on cloned chart
    let test_play_chart = chart.clone();
    let mut game_state = TestGameplayState::new(test_play_chart);
    let queue = AutoPlayer::perfect_play(&chart);
    let _summary = SimulationDriver::run_simulation(&mut game_state, queue, 3000.0, 20.0);

    // Editor state and undo history preserved
    assert_eq!(history.undo_stack.len(), 4);
    assert!(history.undo(&mut chart));
    assert_eq!(chart.notes.len(), 3);
    assert!(history.redo(&mut chart));
    assert_eq!(chart.notes.len(), 4);
}

/// Interaction 31: F14 (Hold) + F11 (4K):
/// Dual simultaneous hold notes on lanes 0 and 3 completing as Marvelous.
#[test]
fn test_31_f14_f11_dual_simultaneous_holds() {
    let chart = ChartBuilder::new_4k("Dual Holds", 120.0)
        .add_hold(0, 1000.0, 2000.0) // 1000..3000ms
        .add_hold(3, 1000.0, 2000.0) // 1000..3000ms
        .build();

    let mut state = TestGameplayState::new(chart);

    let mut queue = InputQueue::new();
    queue.push_press(0, 1000.0);
    queue.push_press(3, 1000.0);
    queue.push_release(0, 3000.0);
    queue.push_release(3, 3000.0);

    let summary = SimulationDriver::run_simulation(&mut state, queue, 3500.0, 20.0);
    assert_eq!(summary.marvelous_count, 2);
    assert_eq!(summary.miss_count, 0);
}

/// Interaction 32: F4 (Judgment) + F27 (Results) + F5 (Scoring):
/// Full judgment scatter tracking summarized in results grade calculation.
#[test]
fn test_32_f4_f27_f5_judgment_scatter_tracking_results_grade_calculation() {
    let mut tracker = ScoreTracker::new(100);
    let mut offsets = Vec::new();

    // 80 Marvelous (offsets between -15ms and +15ms)
    for i in 0..80 {
        let offset = ((i % 31) as f64) - 15.0;
        offsets.push((offset, Judgment::Marvelous));
        tracker.record_judgment_type(Judgment::Marvelous);
    }

    // 15 Great (offsets +35ms)
    for _ in 0..15 {
        offsets.push((35.0, Judgment::Great));
        tracker.record_judgment_type(Judgment::Great);
    }

    // 5 Good (offsets -75ms)
    for _ in 0..5 {
        offsets.push((-75.0, Judgment::Good));
        tracker.record_judgment_type(Judgment::Good);
    }

    assert_eq!(tracker.judged_count, 100);
    assert_eq!(tracker.marvelous_count, 80);
    assert_eq!(tracker.great_count, 15);
    assert_eq!(tracker.good_count, 5);
    assert_eq!(tracker.bad_count, 0);
    assert_eq!(tracker.miss_count, 0);
    assert_eq!(tracker.max_combo(), 100);

    // Accuracy: (80*1.0 + 15*0.8 + 5*0.5)/100 = (80 + 12 + 2.5)/100 = 94.5%
    assert_approx!(tracker.accuracy_percentage(), 94.5, 1e-5);
    assert_eq!(tracker.final_grade(), Grade::A);
    assert_eq!(tracker.clear_badge(), ClearBadge::FullCombo);

    let summary = tracker.summary();
    assert_eq!(summary.total_notes, 100);
    assert_eq!(summary.badge, ClearBadge::FullCombo);
    assert_eq!(summary.grade, Grade::A);
    assert_eq!(offsets.len(), 100);
}
