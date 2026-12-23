//! Tier 5 Adversarial and Stress Test Suite for Milestone 1 (EMMG Core Rhythm Engine).
//!
//! Covers:
//! 1. Timing conversion stress (10,000 timing points, extreme BPMs [0.001 to 100,000], negative timestamps, boundary precision, roundtrips).
//! 2. Scoring math invariants (0-note, 1-note, 50,000-note, 100,000-note charts, exact combo break thresholds, randomized fuzzing).
//! 3. Hit judgment boundary precision and symmetry.
//! 4. Chart schema validation adversarial edge cases.

mod common;

use common::ChartBuilder;
use emmg::core::chart::{
    Chart, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect, TimingPoint,
};
use emmg::core::judgment::{
    evaluate_hit, HitJudgment, Judgment, JudgmentEngine, JudgmentResult, TimingWindows,
    BAD_WINDOW_MS, GOOD_WINDOW_MS, GREAT_WINDOW_MS, MARVELOUS_WINDOW_MS,
};
use emmg::core::scoring::{ClearBadge, Grade, ScoreSummary, ScoreTracker};
use emmg::core::timing::{beat_to_ms, ms_to_beat, TimingMap};

// ============================================================================
// 1. TIMING CONVERSION STRESS TESTS
// ============================================================================

#[test]
fn test_timing_stress_10000_timing_points() {
    let num_points = 10_000;
    let mut timing_points = Vec::with_capacity(num_points);
    let mut current_time = 0.0;

    for i in 0..num_points {
        let bpm = 60.0 + ((i * 37) % 300) as f64; // BPM ranging from 60.0 to 359.0
        let scroll_speed = 0.5 + ((i * 13) % 25) as f64 * 0.1; // Scroll speed 0.5 to 2.9
        timing_points.push(TimingPoint {
            time_ms: current_time,
            bpm,
            time_signature: (4, 4),
            scroll_speed,
        });
        current_time += 100.0 + ((i * 71) % 400) as f64; // Delta ms 100ms to 499ms
    }

    let map = TimingMap::new(&timing_points);
    assert_eq!(map.timing_points.len(), num_points);
    assert_eq!(map.accumulated_beats.len(), num_points);
    assert_eq!(map.accumulated_distances.len(), num_points);

    // 1. Check all 10,000 boundary points
    for (i, tp) in timing_points.iter().enumerate() {
        let expected_beat = map.accumulated_beats[i];

        let calculated_beat = map.ms_to_beat(tp.time_ms);
        let roundtrip_ms = map.beat_to_ms(expected_beat);

        assert!(
            (calculated_beat - expected_beat).abs() < 1e-7,
            "Boundary ms_to_beat mismatch at index {}: calculated={}, expected={}",
            i,
            calculated_beat,
            expected_beat
        );

        assert!(
            (roundtrip_ms - tp.time_ms).abs() < 1e-6,
            "Boundary beat_to_ms mismatch at index {}: roundtrip={}, expected={}",
            i,
            roundtrip_ms,
            tp.time_ms
        );

        let active_tp = map.active_timing_point_at_ms(tp.time_ms);
        assert_eq!(active_tp.time_ms, tp.time_ms);
        assert_eq!(active_tp.bpm, tp.bpm);
    }

    // 2. Check 5,000 interpolated mid-points
    for i in 0..(num_points - 1) {
        if i % 2 == 0 {
            let t1 = timing_points[i].time_ms;
            let t2 = timing_points[i + 1].time_ms;
            let mid_t = (t1 + t2) / 2.0;

            let mid_beat = map.ms_to_beat(mid_t);
            let roundtrip_t = map.beat_to_ms(mid_beat);

            assert!(
                (roundtrip_t - mid_t).abs() < 1e-6,
                "Interpolated roundtrip mismatch at mid_t {}: roundtrip={}",
                mid_t,
                roundtrip_t
            );

            // Monotonicity check
            let beat1 = map.ms_to_beat(t1);
            let beat2 = map.ms_to_beat(t2);
            assert!(beat1 < mid_beat && mid_beat < beat2);
        }
    }

    // 3. Extrapolation beyond the end
    let beyond_time = current_time + 50_000.0;
    let beyond_beat = map.ms_to_beat(beyond_time);
    let beyond_roundtrip = map.beat_to_ms(beyond_beat);
    assert!((beyond_roundtrip - beyond_time).abs() < 1e-6);
}

#[test]
fn test_timing_extreme_bpms() {
    // Ultra-low BPM: 0.001 BPM (1 beat = 60,000,000 ms = 16.66 hours)
    // Ultra-high BPM: 100,000.0 BPM (1 beat = 0.6 ms)
    let timing_points = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 0.001,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 60_000_000.0, // Exactly 1 beat at 0.001 BPM
            bpm: 100_000.0,
            time_signature: (4, 4),
            scroll_speed: 2.0,
        },
        TimingPoint {
            time_ms: 60_000_060.0, // +60ms = 100 beats at 100,000 BPM
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
    ];

    let map = TimingMap::new(&timing_points);

    // Check boundary 0
    assert_eq!(map.ms_to_beat(0.0), 0.0);
    assert_eq!(map.beat_to_ms(0.0), 0.0);

    // Check boundary 1 (at 60,000,000ms = 1.0 beat)
    let beat_at_b1 = map.ms_to_beat(60_000_000.0);
    assert!((beat_at_b1 - 1.0).abs() < 1e-9);
    assert!((map.beat_to_ms(1.0) - 60_000_000.0).abs() < 1e-6);

    // Check boundary 2 (at 60,000,060ms = 1.0 + 100.0 = 101.0 beats)
    let beat_at_b2 = map.ms_to_beat(60_000_060.0);
    assert!((beat_at_b2 - 101.0).abs() < 1e-9);
    assert!((map.beat_to_ms(101.0) - 60_000_060.0).abs() < 1e-6);

    // Roundtrip tests across extreme range
    let test_times = [
        -10_000.0,
        0.0,
        30_000_000.0,
        60_000_000.0,
        60_000_030.0,
        60_000_060.0,
        60_000_560.0,
    ];
    for &t in &test_times {
        let b = map.ms_to_beat(t);
        assert!(!b.is_nan(), "Beat is NaN at t={}", t);
        assert!(!b.is_infinite(), "Beat is Inf at t={}", t);
        let roundtrip = map.beat_to_ms(b);
        assert!(
            (roundtrip - t).abs() < 1e-5,
            "Extreme BPM roundtrip failed for t={}: b={}, roundtrip={}",
            t,
            b,
            roundtrip
        );
    }
}

#[test]
fn test_timing_negative_timestamps_and_offsets() {
    // Initial timing point starts at positive offset 5000ms
    let timing_points = vec![
        TimingPoint {
            time_ms: 5000.0,
            bpm: 120.0, // 500ms per beat
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 10000.0,
            bpm: 240.0, // 250ms per beat
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
    ];

    let map = TimingMap::new(&timing_points);

    // Querying at 5000ms should be beat 0.0
    assert_eq!(map.ms_to_beat(5000.0), 0.0);
    assert_eq!(map.beat_to_ms(0.0), 5000.0);

    // Querying at 0ms (5000ms before first TP = -10 beats at 120 BPM)
    assert_eq!(map.ms_to_beat(0.0), -10.0);
    assert_eq!(map.beat_to_ms(-10.0), 0.0);

    // Querying at -100,000ms
    let neg_ms = -100_000.0;
    let neg_beat = map.ms_to_beat(neg_ms);
    let roundtrip_ms = map.beat_to_ms(neg_beat);
    assert!(
        (roundtrip_ms - neg_ms).abs() < 1e-7,
        "Negative extrapolation roundtrip failed: got {}, expected {}",
        roundtrip_ms,
        neg_ms
    );
}

#[test]
fn test_timing_exact_boundary_floating_point_precision() {
    let timing_points = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 1000.0,
            bpm: 180.0,
            time_signature: (4, 4),
            scroll_speed: 1.5,
        },
        TimingPoint {
            time_ms: 2000.0,
            bpm: 240.0,
            time_signature: (4, 4),
            scroll_speed: 2.0,
        },
    ];

    let map = TimingMap::new(&timing_points);

    // Exact boundary at 1000.0 ms
    let b_left = map.ms_to_beat(1000.0 - 1e-9);
    let b_exact = map.ms_to_beat(1000.0);
    let b_right = map.ms_to_beat(1000.0 + 1e-9);

    assert!((b_exact - 2.0).abs() < 1e-9);
    assert!((b_left - 2.0).abs() < 1e-6);
    assert!((b_right - 2.0).abs() < 1e-6);
    assert!(b_left <= b_exact);
    assert!(b_exact <= b_right);

    // Visual distance continuity at boundary
    let d_left = map.time_to_visual_distance(1000.0 - 1e-9);
    let d_exact = map.time_to_visual_distance(1000.0);
    let d_right = map.time_to_visual_distance(1000.0 + 1e-9);

    assert!((d_exact - 1000.0).abs() < 1e-9);
    assert!((d_left - 1000.0).abs() < 1e-6);
    assert!((d_right - 1000.0).abs() < 1e-6);
}

#[test]
fn test_timing_standalone_helpers_precision() {
    let tp = vec![TimingPoint {
        time_ms: 0.0,
        bpm: 120.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    }];

    assert_eq!(beat_to_ms(&tp, 1.5, 120.0), 750.0);
    assert_eq!(ms_to_beat(&tp, 750.0, 120.0), 1.5);

    // Fallback when empty
    let empty_tp: Vec<TimingPoint> = vec![];
    assert_eq!(beat_to_ms(&empty_tp, 4.0, 60.0), 4000.0);
    assert_eq!(ms_to_beat(&empty_tp, 4000.0, 60.0), 4.0);
}

// ============================================================================
// 2. SCORING MATH INVARIANT TESTS
// ============================================================================

#[test]
fn test_scoring_zero_note_chart_invariants() {
    let mut tracker = ScoreTracker::new(0);

    assert_eq!(tracker.current_score(), 0);
    assert_eq!(tracker.base_score(), 0.0);
    assert_eq!(tracker.combo_score(), 0.0);
    assert_eq!(tracker.accuracy_percentage(), 100.0);
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);

    // Even if record_judgment is somehow invoked on 0 notes, it must not panic or NaN
    tracker.record_judgment_type(Judgment::Marvelous);
    assert_eq!(tracker.current_score(), 0);
    assert_eq!(tracker.base_score(), 0.0);
    assert_eq!(tracker.combo_score(), 0.0);
    assert!(!tracker.accuracy_percentage().is_nan());
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_scoring_single_note_chart_all_outcomes() {
    // Marvelous
    let mut t_marv = ScoreTracker::new(1);
    t_marv.record_judgment_type(Judgment::Marvelous);
    assert_eq!(t_marv.current_score(), 1_000_000);
    assert_eq!(t_marv.base_score(), 900_000.0);
    assert_eq!(t_marv.combo_score(), 100_000.0);
    assert_eq!(t_marv.accuracy_percentage(), 100.0);
    assert_eq!(t_marv.final_grade(), Grade::SS);
    assert_eq!(t_marv.clear_badge(), ClearBadge::AllMarvelous);

    // Great (weight 0.8)
    let mut t_great = ScoreTracker::new(1);
    t_great.record_judgment_type(Judgment::Great);
    assert_eq!(t_great.current_score(), 800_000);
    assert_eq!(t_great.base_score(), 720_000.0);
    assert_eq!(t_great.combo_score(), 80_000.0);
    assert_eq!(t_great.accuracy_percentage(), 80.0);
    assert_eq!(t_great.final_grade(), Grade::B);
    assert_eq!(t_great.clear_badge(), ClearBadge::FullCombo);

    // Good (weight 0.5)
    let mut t_good = ScoreTracker::new(1);
    t_good.record_judgment_type(Judgment::Good);
    assert_eq!(t_good.current_score(), 500_000);
    assert_eq!(t_good.base_score(), 450_000.0);
    assert_eq!(t_good.combo_score(), 50_000.0);
    assert_eq!(t_good.accuracy_percentage(), 50.0);
    assert_eq!(t_good.final_grade(), Grade::F);
    assert_eq!(t_good.clear_badge(), ClearBadge::FullCombo);

    // Bad (weight 0.0, breaks combo)
    let mut t_bad = ScoreTracker::new(1);
    t_bad.record_judgment_type(Judgment::Bad);
    assert_eq!(t_bad.current_score(), 0);
    assert_eq!(t_bad.accuracy_percentage(), 0.0);
    assert_eq!(t_bad.final_grade(), Grade::F);
    assert_eq!(t_bad.clear_badge(), ClearBadge::Failed);

    // Miss (weight 0.0, breaks combo)
    let mut t_miss = ScoreTracker::new(1);
    t_miss.record_judgment_type(Judgment::Miss);
    assert_eq!(t_miss.current_score(), 0);
    assert_eq!(t_miss.accuracy_percentage(), 0.0);
    assert_eq!(t_miss.final_grade(), Grade::F);
    assert_eq!(t_miss.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_scoring_massive_chart_50000_notes_all_marvelous() {
    let total_notes = 50_000;
    let mut tracker = ScoreTracker::new(total_notes);

    for _ in 0..total_notes {
        tracker.record_judgment_type(Judgment::Marvelous);
    }

    assert_eq!(tracker.judged_count, total_notes);
    assert_eq!(tracker.marvelous_count, total_notes);
    assert_eq!(tracker.current_combo(), total_notes);
    assert_eq!(tracker.max_combo(), total_notes);

    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.accuracy_percentage(), 100.0);
    assert_eq!(tracker.final_grade(), Grade::SS);
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);

    let summary = tracker.summary();
    assert_eq!(summary.score, 1_000_000);
    assert_eq!(summary.badge, ClearBadge::AllMarvelous);
    assert_eq!(summary.grade, Grade::SS);
}

#[test]
fn test_scoring_massive_chart_100000_notes_all_marvelous() {
    let total_notes = 100_000;
    let mut tracker = ScoreTracker::new(total_notes);

    for _ in 0..total_notes {
        tracker.record_judgment_type(Judgment::Marvelous);
    }

    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.accuracy_percentage(), 100.0);
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_scoring_combo_multiplier_exact_thresholds() {
    // Step thresholds: min(1.0 + floor(c / 20) * 0.1, 2.0)
    for c in 0..=19 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.0).abs() < 1e-9, "c={}", c);
    }
    for c in 20..=39 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.1).abs() < 1e-9, "c={}", c);
    }
    for c in 40..=59 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.2).abs() < 1e-9, "c={}", c);
    }
    for c in 60..=79 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.3).abs() < 1e-9, "c={}", c);
    }
    for c in 80..=99 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.4).abs() < 1e-9, "c={}", c);
    }
    for c in 100..=119 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.5).abs() < 1e-9, "c={}", c);
    }
    for c in 120..=139 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.6).abs() < 1e-9, "c={}", c);
    }
    for c in 140..=159 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.7).abs() < 1e-9, "c={}", c);
    }
    for c in 160..=179 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.8).abs() < 1e-9, "c={}", c);
    }
    for c in 180..=199 {
        assert!((ScoreTracker::combo_multiplier(c) - 1.9).abs() < 1e-9, "c={}", c);
    }
    for c in 200..=500 {
        assert!((ScoreTracker::combo_multiplier(c) - 2.0).abs() < 1e-9, "c={}", c);
    }
}

#[test]
fn test_scoring_combo_breaks_at_exact_step_thresholds() {
    // Test combo break at step boundary 19 -> 20
    let mut t19 = ScoreTracker::new(40);
    for _ in 0..19 {
        t19.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t19.current_combo(), 19);
    assert_eq!(t19.max_combo(), 19);
    t19.record_judgment_type(Judgment::Bad); // Break at 20th note
    assert_eq!(t19.current_combo(), 0);
    assert_eq!(t19.max_combo(), 19);
    for _ in 0..20 {
        t19.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t19.current_combo(), 20);
    assert_eq!(t19.max_combo(), 20);

    // Test combo break at step boundary 39 -> 40
    let mut t39 = ScoreTracker::new(80);
    for _ in 0..39 {
        t39.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t39.current_combo(), 39);
    t39.record_judgment_type(Judgment::Miss); // Break at 40th note
    assert_eq!(t39.current_combo(), 0);
    assert_eq!(t39.max_combo(), 39);

    // Test combo break at step boundary 199 -> 200
    let mut t199 = ScoreTracker::new(400);
    for _ in 0..199 {
        t199.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t199.current_combo(), 199);
    t199.record_judgment_type(Judgment::Bad); // Break at 200th note
    assert_eq!(t199.current_combo(), 0);
    assert_eq!(t199.max_combo(), 199);
}

#[test]
fn test_scoring_strict_bounds_and_randomized_invariants() {
    // Pseudo-random linear congruential generator for reproducible fuzz testing
    let mut rng_state: u64 = 0xDEADBEEFCAFE;
    let mut next_u32 = || -> u32 {
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (rng_state >> 32) as u32
    };

    let judgments = [
        Judgment::Marvelous,
        Judgment::Great,
        Judgment::Good,
        Judgment::Bad,
        Judgment::Miss,
    ];

    for _test_iter in 0..100 {
        let total_notes = (next_u32() % 500) + 1; // 1 to 500 notes
        let mut tracker = ScoreTracker::new(total_notes);

        for _note_idx in 0..total_notes {
            let j_idx = (next_u32() % 5) as usize;
            let judgment = judgments[j_idx];
            tracker.record_judgment_type(judgment);

            // Invariants to verify at EVERY note step:
            let score = tracker.current_score();
            assert!(
                score <= 1_000_000,
                "Score {} exceeded 1,000,000 at note {}/{}",
                score,
                _note_idx + 1,
                total_notes
            );

            let acc = tracker.accuracy_percentage();
            assert!(
                (0.0..=100.0).contains(&acc),
                "Accuracy {} out of [0, 100] bounds",
                acc
            );

            assert!(
                tracker.current_combo() <= tracker.max_combo(),
                "current_combo {} > max_combo {}",
                tracker.current_combo(),
                tracker.max_combo()
            );

            assert!(
                tracker.max_combo() <= tracker.judged_count,
                "max_combo {} > judged_count {}",
                tracker.max_combo(),
                tracker.judged_count
            );

            let sum_counts = tracker.marvelous_count
                + tracker.great_count
                + tracker.good_count
                + tracker.bad_count
                + tracker.miss_count;
            assert_eq!(tracker.judged_count, sum_counts);
        }

        // Final badge and grade sanity checks
        let badge = tracker.clear_badge();
        let grade = tracker.final_grade();

        if tracker.miss_count == 0
            && tracker.bad_count == 0
            && tracker.good_count == 0
            && tracker.great_count == 0
        {
            assert_eq!(badge, ClearBadge::AllMarvelous);
            assert_eq!(grade, Grade::SS);
            assert_eq!(tracker.current_score(), 1_000_000);
        } else if tracker.miss_count == 0 && tracker.bad_count == 0 {
            assert_eq!(badge, ClearBadge::FullCombo);
            assert_eq!(tracker.max_combo(), total_notes);
        }
    }
}

#[test]
fn test_scoring_all_great_good_across_chart_sizes() {
    for &total_notes in &[10, 100, 1000, 5000, 10000] {
        // All Great
        let mut t_great = ScoreTracker::new(total_notes);
        for _ in 0..total_notes {
            t_great.record_judgment_type(Judgment::Great);
        }
        assert_eq!(t_great.current_score(), 800_000, "All Great failed for size {}", total_notes);
        assert!((t_great.accuracy_percentage() - 80.0).abs() < 1e-9);
        assert_eq!(t_great.clear_badge(), ClearBadge::FullCombo);
        assert_eq!(t_great.final_grade(), Grade::B);

        // All Good
        let mut t_good = ScoreTracker::new(total_notes);
        for _ in 0..total_notes {
            t_good.record_judgment_type(Judgment::Good);
        }
        assert_eq!(t_good.current_score(), 500_000, "All Good failed for size {}", total_notes);
        assert!((t_good.accuracy_percentage() - 50.0).abs() < 1e-9);
        assert_eq!(t_good.clear_badge(), ClearBadge::FullCombo);
        assert_eq!(t_good.final_grade(), Grade::F);

        // All Miss
        let mut t_miss = ScoreTracker::new(total_notes);
        for _ in 0..total_notes {
            t_miss.record_judgment_type(Judgment::Miss);
        }
        assert_eq!(t_miss.current_score(), 0, "All Miss failed for size {}", total_notes);
        assert_eq!(t_miss.accuracy_percentage(), 0.0);
        assert_eq!(t_miss.clear_badge(), ClearBadge::Failed);
        assert_eq!(t_miss.final_grade(), Grade::F);
    }
}

#[test]
fn test_scoring_alternating_marvelous_miss_combo_resets() {
    let total_notes = 1000;
    let mut tracker = ScoreTracker::new(total_notes);

    for i in 0..total_notes {
        if i % 2 == 0 {
            tracker.record_judgment_type(Judgment::Marvelous);
            assert_eq!(tracker.current_combo(), 1);
        } else {
            tracker.record_judgment_type(Judgment::Miss);
            assert_eq!(tracker.current_combo(), 0);
        }
    }

    assert_eq!(tracker.max_combo(), 1);
    assert_eq!(tracker.marvelous_count, 500);
    assert_eq!(tracker.miss_count, 500);
    assert_eq!(tracker.accuracy_percentage(), 50.0);

    // Base score should be 900,000 * 0.5 = 450,000
    assert_eq!(tracker.base_score(), 450_000.0);
    assert_eq!(tracker.clear_badge(), ClearBadge::Failed);
}

#[test]
fn test_scoring_reset_isolation() {
    let mut tracker = ScoreTracker::new(100);
    for _ in 0..50 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.judged_count, 50);
    assert_eq!(tracker.current_combo(), 50);

    tracker.reset(20);
    assert_eq!(tracker.total_notes, 20);
    assert_eq!(tracker.judged_count, 0);
    assert_eq!(tracker.marvelous_count, 0);
    assert_eq!(tracker.current_combo(), 0);
    assert_eq!(tracker.max_combo(), 0);
    assert_eq!(tracker.current_score(), 0);

    for _ in 0..20 {
        tracker.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_grade_exact_boundaries() {
    assert_eq!(Grade::from_score(1_000_000), Grade::SS);
    assert_eq!(Grade::from_score(980_000), Grade::SS);
    assert_eq!(Grade::from_score(979_999), Grade::S);
    assert_eq!(Grade::from_score(950_000), Grade::S);
    assert_eq!(Grade::from_score(949_999), Grade::A);
    assert_eq!(Grade::from_score(900_000), Grade::A);
    assert_eq!(Grade::from_score(899_999), Grade::B);
    assert_eq!(Grade::from_score(800_000), Grade::B);
    assert_eq!(Grade::from_score(799_999), Grade::C);
    assert_eq!(Grade::from_score(700_000), Grade::C);
    assert_eq!(Grade::from_score(699_999), Grade::D);
    assert_eq!(Grade::from_score(600_000), Grade::D);
    assert_eq!(Grade::from_score(599_999), Grade::F);
    assert_eq!(Grade::from_score(0), Grade::F);

    // Score and accuracy dual-condition evaluation
    assert_eq!(Grade::from_score_and_accuracy(985_000, 98.5), Grade::SS);
    assert_eq!(Grade::from_score_and_accuracy(985_000, 97.9), Grade::S);
    assert_eq!(Grade::from_score_and_accuracy(955_000, 95.0), Grade::S);
    assert_eq!(Grade::from_score_and_accuracy(955_000, 94.9), Grade::A);
    assert_eq!(Grade::from_score_and_accuracy(920_000, 80.0), Grade::A);
}

#[test]
fn test_as_judgment_flexible_signatures() {
    let mut tracker = ScoreTracker::new(4);
    let j1 = Judgment::Marvelous;
    let res = JudgmentResult {
        note_id: 1,
        lane: 0,
        judgment: Judgment::Great,
        offset_ms: 30.0,
        sound_effect: None,
    };

    tracker.record_judgment(j1);
    tracker.record_judgment(j1);
    tracker.record_judgment(res.clone());
    tracker.record_judgment(&res);

    assert_eq!(tracker.judged_count, 4);
    assert_eq!(tracker.marvelous_count, 2);
    assert_eq!(tracker.great_count, 2);
}

#[test]
fn test_score_summary_serde_roundtrip() {
    let summary = ScoreSummary {
        score: 985_000,
        accuracy: 98.5,
        grade: Grade::SS,
        badge: ClearBadge::FullCombo,
        max_combo: 500,
        total_notes: 500,
        marvelous_count: 480,
        great_count: 20,
        good_count: 0,
        bad_count: 0,
        miss_count: 0,
    };

    let serialized = serde_json::to_string(&summary).expect("Serialization failed");
    let deserialized: ScoreSummary =
        serde_json::from_str(&serialized).expect("Deserialization failed");
    assert_eq!(summary, deserialized);
}

// ============================================================================
// 3. HIT JUDGMENT BOUNDARY PRECISION & SYMMETRY TESTS
// ============================================================================

#[test]
fn test_judgment_exact_boundary_symmetry() {
    let engine = JudgmentEngine::standard();

    // Verify window thresholds: Marvelous 22.5, Great 45.0, Good 90.0, Bad 135.0
    let epsilon = 1e-9;

    let test_cases = [
        (0.0, Judgment::Marvelous),
        (MARVELOUS_WINDOW_MS - epsilon, Judgment::Marvelous),
        (MARVELOUS_WINDOW_MS, Judgment::Marvelous),
        (MARVELOUS_WINDOW_MS + epsilon, Judgment::Great),
        (GREAT_WINDOW_MS - epsilon, Judgment::Great),
        (GREAT_WINDOW_MS, Judgment::Great),
        (GREAT_WINDOW_MS + epsilon, Judgment::Good),
        (GOOD_WINDOW_MS - epsilon, Judgment::Good),
        (GOOD_WINDOW_MS, Judgment::Good),
        (GOOD_WINDOW_MS + epsilon, Judgment::Bad),
        (BAD_WINDOW_MS - epsilon, Judgment::Bad),
        (BAD_WINDOW_MS, Judgment::Bad),
        (BAD_WINDOW_MS + epsilon, Judgment::Miss),
        (500.0, Judgment::Miss),
    ];

    for &(offset, expected) in &test_cases {
        let result_pos = engine.evaluate_offset(offset);
        let result_neg = engine.evaluate_offset(-offset);

        assert_eq!(
            result_pos, expected,
            "Positive offset {} gave {:?}, expected {:?}",
            offset, result_pos, expected
        );
        assert_eq!(
            result_neg, expected,
            "Negative offset -{} gave {:?}, expected {:?}",
            offset, result_neg, expected
        );
    }
}

#[test]
fn test_judgment_standalone_evaluate_and_anti_ghosting() {
    let engine = JudgmentEngine::standard();

    assert_eq!(evaluate_hit(0.0), HitJudgment::Marvelous);
    assert_eq!(evaluate_hit(22.5), HitJudgment::Marvelous);
    assert_eq!(evaluate_hit(45.0), HitJudgment::Great);
    assert_eq!(evaluate_hit(90.0), HitJudgment::Good);
    assert_eq!(evaluate_hit(135.0), HitJudgment::Bad);
    assert_eq!(evaluate_hit(135.1), HitJudgment::Miss);

    let ghost_offsets: &[f64] = &[-500.0, -200.0, -135.1, 135.1, 200.0, 1000.0];
    for &offset in ghost_offsets {
        assert!(
            !engine.is_in_hit_window(offset.abs()),
            "Offset {}ms must not be within the active hit window",
            offset
        );
        assert_eq!(
            engine.evaluate_offset(offset),
            Judgment::Miss,
            "Offset {}ms must evaluate to Miss",
            offset
        );
    }
}

#[test]
fn test_timing_windows_custom_validation() {
    let valid_custom = TimingWindows {
        marvelous_ms: 15.0,
        great_ms: 30.0,
        good_ms: 60.0,
        bad_ms: 100.0,
    };
    assert!(valid_custom.is_valid());

    let invalid_non_monotonic = TimingWindows {
        marvelous_ms: 30.0,
        great_ms: 20.0, // Great < Marvelous is invalid
        good_ms: 60.0,
        bad_ms: 100.0,
    };
    assert!(!invalid_non_monotonic.is_valid());

    let invalid_zero = TimingWindows {
        marvelous_ms: 0.0, // 0.0 is invalid (must be > 0)
        great_ms: 30.0,
        good_ms: 60.0,
        bad_ms: 100.0,
    };
    assert!(!invalid_zero.is_valid());
}

// ============================================================================
// 4. CHART SCHEMA & VALIDATION ADVERSARIAL EDGE CASES
// ============================================================================

#[test]
fn test_chart_validation_adversarial_timing_points() {
    // 1. Zero BPM in metadata
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.metadata.bpm = 0.0;
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidBpm(_))));

    // 2. Negative BPM in timing point
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points[0].bpm = -120.0;
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidBpm(_))));

    // 3. NaN BPM in timing point
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points[0].bpm = f64::NAN;
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidBpm(_))));

    // 4. Inf BPM in timing point
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points[0].bpm = f64::INFINITY;
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidBpm(_))));

    // 5. Zero time signature numerator or denominator
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points[0].time_signature = (0, 4);
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidTimeSignature(0, 4))));

    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points[0].time_signature = (4, 0);
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidTimeSignature(4, 0))));

    // 6. Duplicate timing point timestamp (non-strictly increasing)
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.timing_points.push(TimingPoint {
        time_ms: 0.0, // Duplicate 0.0ms
        bpm: 180.0,
        time_signature: (4, 4),
        scroll_speed: 1.0,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::UnsortedTimingPoints { .. })));
}

#[test]
fn test_chart_validation_adversarial_notes_and_lanes() {
    // 1. Lane out of bounds for 4K (lane 4 is invalid, max is 3)
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes.push(Note {
        id: 999,
        lane: 4,
        time_ms: 3000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidLaneIndex { lane: 4, max_lane: 3, .. })));

    // 2. Lane out of bounds for 7K (lane 7 is invalid, max is 6)
    let mut chart = ChartBuilder::new_7k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes.push(Note {
        id: 999,
        lane: 7,
        time_ms: 3000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidLaneIndex { lane: 7, max_lane: 6, .. })));

    // 3. Duplicate Note ID
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes.push(Note {
        id: chart.notes[0].id,
        lane: 3,
        time_ms: 4000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    assert_eq!(chart.validate(), Err(ChartValidationError::DuplicateNoteId(chart.notes[0].id)));

    // 4. Negative Hold duration
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes.push(Note {
        id: 999,
        lane: 0,
        time_ms: 4000.0,
        note_type: NoteType::Hold { duration_ms: -50.0 },
        sound_effect: None,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidNoteDuration { .. })));

    // 5. Sound effect volume out of bounds (< 0.0 or > 1.0 or NaN)
    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes[0].sound_effect = Some(SoundEffect {
        sample: "kick.wav".to_string(),
        volume: 1.5,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidSoundVolume { .. })));

    let mut chart = ChartBuilder::new_4k("Test", 120.0).add_tap(0, 500.0).build();
    chart.notes[0].sound_effect = Some(SoundEffect {
        sample: "kick.wav".to_string(),
        volume: -0.1,
    });
    assert!(matches!(chart.validate(), Err(ChartValidationError::InvalidSoundVolume { .. })));
}

#[test]
fn test_chart_validation_overlapping_and_touching_notes() {
    // 1. Hold [1000ms..2000ms] and Tap at 1500ms in same lane -> OVERLAP ERROR
    let mut chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "Overlap Test".to_string(),
            artist: "Tester".to_string(),
            charter: "Tester".to_string(),
            source: None,
            bpm: 120.0,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Normal".to_string(),
            difficulty_level: 5,
            mode: "4K".to_string(),
        },
        timing_points: vec![TimingPoint {
            time_ms: 0.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }],
        notes: vec![
            Note {
                id: 1,
                lane: 0,
                time_ms: 1000.0,
                note_type: NoteType::Hold { duration_ms: 1000.0 }, // [1000..2000]
                sound_effect: None,
            },
            Note {
                id: 2,
                lane: 0,
                time_ms: 1500.0, // Inside [1000..2000]
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        ],
    };
    assert!(matches!(chart.validate(), Err(ChartValidationError::OverlappingNotes { .. })));

    // 2. Hold [1000ms..2000ms] and Tap at 2000ms (touching boundary) in same lane -> VALID
    chart.notes[1].time_ms = 2000.0;
    assert!(chart.validate().is_ok(), "Touching boundary at 2000ms should be valid");

    // 3. Two hold notes [1000ms..2000ms] and [2000ms..3000ms] touching boundary -> VALID
    chart.notes[1].note_type = NoteType::Hold { duration_ms: 1000.0 };
    assert!(chart.validate().is_ok(), "Adjacent hold notes touching at 2000ms should be valid");

    // 4. Chords in different lanes at the exact same timestamp -> VALID
    chart.notes[1].time_ms = 1000.0;
    chart.notes[1].lane = 1; // Different lane
    assert!(chart.validate().is_ok(), "Chords across different lanes at same timestamp should be valid");
}

#[test]
fn test_large_chart_serde_roundtrip() {
    let num_tp = 500;
    let num_notes = 2000;

    let mut timing_points = Vec::with_capacity(num_tp);
    for i in 0..num_tp {
        timing_points.push(TimingPoint {
            time_ms: i as f64 * 500.0,
            bpm: 120.0 + (i % 50) as f64,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        });
    }

    let mut notes = Vec::with_capacity(num_notes);
    for i in 0..num_notes {
        notes.push(Note {
            id: i as u64 + 1,
            lane: (i % 4) as u32,
            time_ms: i as f64 * 125.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
    }

    let chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "Large Serde Chart".to_string(),
            artist: "Stress Test".to_string(),
            charter: "Challenger".to_string(),
            source: None,
            bpm: 120.0,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Master".to_string(),
            difficulty_level: 20,
            mode: "4K".to_string(),
        },
        timing_points,
        notes,
    };

    assert!(chart.validate().is_ok());

    let serialized = serde_json::to_string(&chart).expect("Serialization failed");
    let deserialized: Chart = serde_json::from_str(&serialized).expect("Deserialization failed");
    assert_eq!(chart, deserialized);
    assert!(deserialized.validate().is_ok());
}
