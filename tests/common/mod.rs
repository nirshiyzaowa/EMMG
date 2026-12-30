//! Common Test Harness & Test Infrastructure for EMMG.
//! Re-exports synthetic audio generation, fluent chart builders, input simulation,
//! timing and scoring constants, assertion macros, and standard chart fixtures.

#![allow(dead_code, unused_imports, unused_variables)]

pub mod chart_builder;
pub mod input_simulator;
pub mod mock_audio;

pub use chart_builder::{
    Chart, ChartBuilder, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect,
    TempSongDir, TimingPoint,
};
pub use input_simulator::{
    AutoPlayer, ClearBadge, GameMode, GameState, Grade, HitJudgment, InputEvent, InputQueue,
    JudgmentResult, KeyAction, MockInputSimulator, ScoreTracker, SimulationDriver,
    SimulationJudgement, SimulationSummary,
};
pub use mock_audio::{
    MockAudioBuffer, MockAudioClock, MockAudioDevice, MockAudioGenerator, MockHitsoundMixer,
    RecordedHitsound,
};

/// Standard timing window tolerances in milliseconds.
pub const MARVELOUS_WINDOW_MS: f64 = 22.5;
pub const GREAT_WINDOW_MS: f64 = 45.0;
pub const GOOD_WINDOW_MS: f64 = 90.0;
pub const BAD_WINDOW_MS: f64 = 135.0;
pub const HOLD_GRACE_PERIOD_MS: f64 = 100.0;

/// Standard scoring constants.
pub const MAX_SCORE: u32 = 1_000_000;
pub const BASE_SCORE_MAX: f64 = 900_000.0;
pub const COMBO_SCORE_MAX: f64 = 100_000.0;

/// Quantization grid division denominators and color metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridDivision {
    Whole,        // 1/1
    Half,         // 1/2
    Quarter,      // 1/4
    Eighth,       // 1/8
    TripletEighth,// 1/12
    Sixteenth,    // 1/16
    Triplet16th,  // 1/24
    ThirtySecond, // 1/32
    Triplet32nd,  // 1/48
    SixtyFourth,  // 1/64
    Free,         // Unquantized
}

impl GridDivision {
    pub fn denominator(self) -> u32 {
        match self {
            GridDivision::Whole => 1,
            GridDivision::Half => 2,
            GridDivision::Quarter => 4,
            GridDivision::Eighth => 8,
            GridDivision::TripletEighth => 12,
            GridDivision::Sixteenth => 16,
            GridDivision::Triplet16th => 24,
            GridDivision::ThirtySecond => 32,
            GridDivision::Triplet32nd => 48,
            GridDivision::SixtyFourth => 64,
            GridDivision::Free => 0,
        }
    }

    pub fn interval_ms(self, bpm: f64) -> f64 {
        let d = self.denominator();
        if d == 0 || bpm <= 0.0 {
            0.0
        } else {
            240_000.0 / (bpm * d as f64)
        }
    }
}

/// Evaluates hit timing deviation into a standard HitJudgment tier.
pub fn evaluate_hit_window(offset_ms: f64) -> HitJudgment {
    emmg::core::judgment::evaluate_hit(offset_ms)
}

/// Computes the expected score for an array of judgment weights and total notes.
pub fn calculate_expected_score(weights: &[f64], total_notes: u32) -> u32 {
    let mut tracker = ScoreTracker::new(total_notes);
    for &w in weights {
        let judgment = if (w - 1.0).abs() < 1e-5 {
            HitJudgment::Marvelous
        } else if (w - 0.8).abs() < 1e-5 {
            HitJudgment::Great
        } else if (w - 0.5).abs() < 1e-5 {
            HitJudgment::Good
        } else {
            HitJudgment::Miss
        };
        tracker.record_judgment_type(judgment);
    }
    tracker.current_score()
}

/// Custom assertion macro for approximate floating point values.
#[macro_export]
macro_rules! assert_approx {
    ($actual:expr, $expected:expr, $epsilon:expr) => {{
        let actual_val: f64 = $actual as f64;
        let expected_val: f64 = $expected as f64;
        let eps_val: f64 = $epsilon as f64;
        let diff = (actual_val - expected_val).abs();
        assert!(
            diff <= eps_val,
            "Assertion failed: |{} - {}| = {} > tolerance {}",
            actual_val,
            expected_val,
            diff,
            eps_val
        );
    }};
}

/// Custom assertion macro for judgment count breakdowns.
#[macro_export]
macro_rules! assert_judgement_counts {
    ($tracker:expr, $marv:expr, $great:expr, $good:expr, $bad:expr, $miss:expr) => {
        assert_eq!($tracker.marvelous_count, $marv, "Marvelous count mismatch");
        assert_eq!($tracker.great_count, $great, "Great count mismatch");
        assert_eq!($tracker.good_count, $good, "Good count mismatch");
        assert_eq!($tracker.bad_count, $bad, "Bad count mismatch");
        assert_eq!($tracker.miss_count, $miss, "Miss count mismatch");
    };
}

/// Standard 4K sample chart fixture.
pub fn fixture_simple_4k() -> Chart {
    ChartBuilder::new_4k("Simple 4K Test", 120.0)
        .add_tap(0, 500.0)
        .add_tap(1, 1000.0)
        .add_tap(2, 1500.0)
        .add_tap(3, 2000.0)
        .add_hold(0, 2500.0, 1000.0)
        .build()
}

/// Standard 7K sample chart fixture.
pub fn fixture_simple_7k() -> Chart {
    ChartBuilder::new_7k("Simple 7K Test", 140.0)
        .add_tap(0, 400.0)
        .add_tap(1, 800.0)
        .add_tap(2, 1200.0)
        .add_tap(3, 1600.0)
        .add_tap(4, 2000.0)
        .add_tap(5, 2400.0)
        .add_tap(6, 2800.0)
        .build()
}

/// Multi-BPM timing point chart fixture.
pub fn fixture_multi_bpm() -> Chart {
    ChartBuilder::new_4k("Multi BPM Test", 120.0)
        .add_timing_point(2000.0, 180.0, (4, 4), 1.2)
        .add_timing_point(5000.0, 90.0, (3, 4), 0.8)
        .add_tap(0, 1000.0)
        .add_tap(1, 3000.0)
        .add_tap(2, 6000.0)
        .build()
}

/// Dense 4K tap stream fixture.
pub fn fixture_dense_stream_4k() -> Chart {
    ChartBuilder::new_4k("Dense 4K Stream", 160.0)
        .add_stream(&[0, 1, 2, 3, 2, 1], 1000.0, 125.0, 32)
        .build()
}

/// Complex 7K hold and chord chart fixture.
pub fn fixture_hold_chords_7k() -> Chart {
    ChartBuilder::new_7k("7K Hold Chords", 150.0)
        .add_chord(&[0, 6], 1000.0)
        .add_hold(1, 1500.0, 1000.0)
        .add_hold(5, 1500.0, 1000.0)
        .add_chord(&[2, 3, 4], 3000.0)
        .build()
}
