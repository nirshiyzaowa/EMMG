//! Tier 5 Adversarial and Stress Test Suite for Milestones M5 & M6 (Gameplay Simulation Engine).
//!
//! Rigorously stress-tests:
//! 1. 4K and 7K vertical lane note processing, lane boundary enforcement, and anti-ghosting.
//! 2. Tap and Hold note state machines (Press, Hold, Chatter, Release, Auto-miss, Bad drop).
//! 3. 100ms key chatter grace period tolerance vs >100ms drop combo breaks.
//! 4. Extreme BPM charts (999 BPM), 64th note dense streams (~3.75ms), negative offsets (-300ms), and large frame skips.
//! 5. ClearBadge / Grade math oracles.
//! 6. Frame snapshots and rendering coordinate invariants.

mod common;

use common::chart_builder::ChartBuilder;
use common::input_simulator::MockInputSimulator;
use emmg::core::chart::{Chart, Note, NoteType, SongMetadata, TimingPoint};
use emmg::core::judgment::Judgment;
use emmg::core::mode::{GameState, InputEvent, KeyAction};
use emmg::core::scoring::{ClearBadge, Grade, ScoreTracker};
use emmg::engine::input::InputEngine;
use emmg::engine::lane::LaneConfig;
use emmg::engine::note::HoldState;
use emmg::engine::state::VerticalLaneState;

// ============================================================================
// 1. 4K & 7K VERTICAL LANE NOTE PROCESSING & BOUNDARIES
// ============================================================================

#[test]
fn test_adv_engine_lane_bounds_and_out_of_range() {
    let chart = ChartBuilder::new_4k("Lane Boundary Test", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 1000.0)
        .add_tap(2, 1000.0)
        .add_tap(3, 1000.0)
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Invalid lane indices should be rejected without panics
    let out_of_bounds_lanes = [4, 5, 7, 100, u32::MAX];
    for lane in out_of_bounds_lanes {
        let res = state.handle_input_event(InputEvent {
            lane,
            action: KeyAction::Press,
            timestamp_ms: 1000.0,
        });
        assert!(res.is_none(), "Out-of-bounds lane {} must return None", lane);

        state.handle_input_event(InputEvent {
            lane,
            action: KeyAction::Release,
            timestamp_ms: 1050.0,
        });
    }

    // Check LaneConfig properties
    let config_4k = LaneConfig::default_4k();
    assert_eq!(config_4k.lane_count, 4);
    assert_eq!(config_4k.key_to_lane("d"), Some(0));
    assert_eq!(config_4k.key_to_lane("D"), Some(0));
    assert_eq!(config_4k.key_to_lane("f"), Some(1));
    assert_eq!(config_4k.key_to_lane("j"), Some(2));
    assert_eq!(config_4k.key_to_lane("k"), Some(3));
    assert_eq!(config_4k.key_to_lane("z"), None);
    assert_eq!(config_4k.total_width_px(), 320.0);

    let config_7k = LaneConfig::default_7k();
    assert_eq!(config_7k.lane_count, 7);
    assert_eq!(config_7k.key_to_lane("s"), Some(0));
    assert_eq!(config_7k.key_to_lane("space"), Some(3));
    assert_eq!(config_7k.key_to_lane("Space"), Some(3));
    assert_eq!(config_7k.key_to_lane("SPACE"), Some(3));
    assert_eq!(config_7k.key_to_lane("l"), Some(6));
    assert_eq!(config_7k.key_to_lane("q"), None);
    assert_eq!(config_7k.total_width_px(), 420.0);
}

#[test]
fn test_adv_engine_simultaneous_all_lane_chords_and_anti_ghosting() {
    let config_7k = LaneConfig::default_7k();
    let mut input_engine = InputEngine::new(config_7k);

    // 1. Press all 7 lanes simultaneously
    let keys = ["s", "d", "f", "Space", "j", "k", "l"];
    for (lane, key) in keys.iter().enumerate() {
        let ev = input_engine.process_key(key, KeyAction::Press, 500.0);
        assert!(ev.is_some(), "Key {} press must produce event", key);
        let event = ev.unwrap();
        assert_eq!(event.lane, lane as u32);
        assert_eq!(event.action, KeyAction::Press);
        assert_eq!(event.timestamp_ms, 500.0);
    }

    // Active keys state check
    assert_eq!(input_engine.lane_states(), &[true; 7]);

    // 2. Anti-ghosting: repeated Press events on already active keys (OS key repeat) must be ignored
    for key in keys {
        let ev = input_engine.process_key(key, KeyAction::Press, 550.0);
        assert!(ev.is_none(), "Repeated key press for {} must be ignored by anti-ghosting", key);
    }

    // 3. Pop events and verify chronological FIFO queue
    for lane in 0..7 {
        let popped = input_engine.pop_event();
        assert!(popped.is_some());
        let ev = popped.unwrap();
        assert_eq!(ev.lane, lane as u32);
    }
    assert!(input_engine.pop_event().is_none());

    // 4. Release all keys
    for key in keys {
        let ev = input_engine.process_key(key, KeyAction::Release, 600.0);
        assert!(ev.is_some());
    }
    assert_eq!(input_engine.lane_states(), &[false; 7]);
}

#[test]
fn test_adv_engine_10000_note_stress_stream() {
    let num_notes = 10_000;
    let mut notes = Vec::with_capacity(num_notes);
    for i in 0..num_notes {
        notes.push(Note {
            id: (i + 1) as u64,
            lane: (i % 7) as u32,
            time_ms: 1000.0 + i as f64 * 20.0, // 20ms apart (50 notes/sec)
            note_type: NoteType::Tap,
            sound_effect: None,
        });
    }

    let chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "10k Note Stress Track".to_string(),
            artist: "Stress Generator".to_string(),
            charter: "Empirical Challenger".to_string(),
            source: None,
            bpm: 150.0,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Godlike".to_string(),
            difficulty_level: 25,
            mode: "7K".to_string(),
        },
        timing_points: vec![TimingPoint {
            time_ms: 0.0,
            bpm: 150.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }],
        notes,
    };

    let mut state = VerticalLaneState::new(chart, 7);

    // Simulate perfect play across all 10,000 notes
    for i in 0..num_notes {
        let t = 1000.0 + i as f64 * 20.0;
        let lane = (i % 7) as u32;

        let res = state.handle_input_event(InputEvent {
            lane,
            action: KeyAction::Press,
            timestamp_ms: t,
        });
        assert!(res.is_some(), "Note {} at time {}ms must be judged", i, t);
        let judgment_res = res.unwrap();
        assert_eq!(judgment_res.judgment, Judgment::Marvelous);
        assert_eq!(judgment_res.lane, lane);

        // Update simulation time
        state.update_sim(t);
    }

    assert_eq!(state.score_tracker.judged_count, 10_000);
    assert_eq!(state.score_tracker.marvelous_count, 10_000);
    assert_eq!(state.score_tracker.current_combo(), 10_000);
    assert_eq!(state.score_tracker.max_combo(), 10_000);
    assert_eq!(state.score_tracker.current_score(), 1_000_000);
    assert_eq!(state.score_tracker.accuracy_percentage(), 100.0);
    assert_eq!(state.score_tracker.final_grade(), Grade::SS);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::AllMarvelous);
    assert!(state.is_finished());
}

// ============================================================================
// 2. TAP AND HOLD NOTE STATE MACHINES & TIMING BOUNDARIES
// ============================================================================

#[test]
fn test_adv_engine_tap_note_state_machine_and_windows() {
    let chart = ChartBuilder::new_4k("Tap Window Tests", 120.0)
        // 10 notes spaced by 1000ms
        .add_tap(0, 1000.0) // 1. Early outside window (-150ms -> ignore, then hit at -20ms)
        .add_tap(0, 2000.0) // 2. Hit at exact Marvelous boundary (-22.5ms)
        .add_tap(0, 3000.0) // 3. Hit at exact Great boundary (-45.0ms)
        .add_tap(0, 4000.0) // 4. Hit at exact Good boundary (-90.0ms)
        .add_tap(0, 5000.0) // 5. Hit at exact Bad boundary (-135.0ms)
        .add_tap(0, 6000.0) // 6. Hit at exact Great positive boundary (+45.0ms)
        .add_tap(0, 7000.0) // 7. Hit at exact Good positive boundary (+90.0ms)
        .add_tap(0, 8000.0) // 8. Hit at exact Bad positive boundary (+135.0ms)
        .add_tap(0, 9000.0) // 9. Unhit -> auto-miss at 9000 + 135.001ms
        .add_tap(0, 10000.0) // 10. Hit once at 10000ms, then double-tap at 10020ms
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Note 1: Tap at -150ms (850ms) -> ignored
    let res_early = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 850.0,
    });
    assert!(res_early.is_none(), "Tap at -150ms must be ignored");
    assert!(!state.notes[0].judged);

    // Note 1: Tap at -20ms (980ms) -> Marvelous
    let res_1 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 980.0,
    });
    assert_eq!(res_1.unwrap().judgment, Judgment::Marvelous);
    assert!(state.notes[0].judged);

    // Note 2: Tap at -22.5ms (1977.5ms) -> Marvelous
    let res_2 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1977.5,
    });
    assert_eq!(res_2.unwrap().judgment, Judgment::Marvelous);

    // Note 3: Tap at -45.0ms (2955.0ms) -> Great
    let res_3 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 2955.0,
    });
    assert_eq!(res_3.unwrap().judgment, Judgment::Great);

    // Note 4: Tap at -90.0ms (3910.0ms) -> Good
    let res_4 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 3910.0,
    });
    assert_eq!(res_4.unwrap().judgment, Judgment::Good);

    // Note 5: Tap at -135.0ms (4865.0ms) -> Bad (breaks combo!)
    let res_5 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 4865.0,
    });
    assert_eq!(res_5.unwrap().judgment, Judgment::Bad);
    assert_eq!(state.score_tracker.current_combo(), 0);

    // Note 6: Tap at +45.0ms (6045.0ms) -> Great
    let res_6 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 6045.0,
    });
    assert_eq!(res_6.unwrap().judgment, Judgment::Great);

    // Note 7: Tap at +90.0ms (7090.0ms) -> Good
    let res_7 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 7090.0,
    });
    assert_eq!(res_7.unwrap().judgment, Judgment::Good);

    // Note 8: Tap at +135.0ms (8135.0ms) -> Bad
    let res_8 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 8135.0,
    });
    assert_eq!(res_8.unwrap().judgment, Judgment::Bad);

    // Note 9: Advance update_sim to 9136.0ms (> 9000 + 135ms) -> Auto-Miss
    let auto_misses = state.update_sim(9136.0);
    assert_eq!(auto_misses.len(), 1);
    assert_eq!(auto_misses[0].note_id, 9);
    assert_eq!(auto_misses[0].judgment, Judgment::Miss);
    assert!(state.notes[8].judged);

    // Late tap on Note 9 at 9140.0ms should return None
    let late_tap = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 9140.0,
    });
    assert!(late_tap.is_none(), "Late tap after auto-miss must return None");

    // Note 10: Double tap test
    let res_10_first = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 10000.0,
    });
    assert_eq!(res_10_first.unwrap().judgment, Judgment::Marvelous);

    let res_10_second = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 10020.0,
    });
    assert!(res_10_second.is_none(), "Double tap on already-judged note must return None");
}

#[test]
fn test_adv_engine_hold_note_state_transitions() {
    let chart = ChartBuilder::new_4k("Hold State Machine", 120.0)
        // Hold 1: Perfect complete hold (1000ms to 2000ms)
        .add_hold(0, 1000.0, 1000.0)
        // Hold 2: Bad head hit -> Dropped immediately (3000ms to 4000ms)
        .add_hold(1, 3000.0, 1000.0)
        // Hold 3: Unhit head -> Auto-miss at 5000 + 135ms
        .add_hold(2, 5000.0, 1000.0)
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // --- Hold 1 ---
    // Press at 1000.0ms -> transitions to Holding
    let press_res = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });
    assert!(press_res.is_none(), "Valid hold head press should not yield instant judgment");
    assert_eq!(
        state.notes[0].hold_state,
        Some(HoldState::Holding {
            head_judgment: Judgment::Marvelous
        })
    );
    assert!(!state.notes[0].judged);
    assert_eq!(state.notes[0].hold_progress(1500.0), 0.5);

    // Advance to 1500.0ms
    state.update_sim(1500.0);
    assert_eq!(
        state.notes[0].hold_state,
        Some(HoldState::Holding {
            head_judgment: Judgment::Marvelous
        })
    );

    // Advance to 2000.0ms (tail completion)
    let comp_judgments = state.update_sim(2000.0);
    assert_eq!(comp_judgments.len(), 1);
    assert_eq!(comp_judgments[0].note_id, 1);
    assert_eq!(comp_judgments[0].judgment, Judgment::Marvelous);
    assert!(state.notes[0].judged);
    assert_eq!(
        state.notes[0].hold_state,
        Some(HoldState::Completed {
            final_judgment: Judgment::Marvelous
        })
    );

    // --- Hold 2: Bad Head Hit ---
    // Note 2 is at 3000.0ms. Press at 2890.0ms (-110ms -> Bad)
    let bad_head_res = state.handle_input_event(InputEvent {
        lane: 1,
        action: KeyAction::Press,
        timestamp_ms: 2890.0,
    });
    assert!(bad_head_res.is_some());
    assert_eq!(bad_head_res.unwrap().judgment, Judgment::Bad);
    assert_eq!(state.notes[1].hold_state, Some(HoldState::Dropped));
    assert!(state.notes[1].judged);

    // --- Hold 3: Unhit Head ---
    // Note 3 is at 5000.0ms. Advance time past 5135.0ms without pressing
    let miss_head_res = state.update_sim(5136.0);
    assert_eq!(miss_head_res.len(), 1);
    assert_eq!(miss_head_res[0].note_id, 3);
    assert_eq!(miss_head_res[0].judgment, Judgment::Miss);
    assert_eq!(state.notes[2].hold_state, Some(HoldState::Dropped));
    assert!(state.notes[2].judged);
}

// ============================================================================
// 3. 100MS KEY CHATTER GRACE PERIOD TOLERANCE & COMBO PRESERVATION
// ============================================================================

#[test]
fn test_adv_engine_hold_key_chatter_sub_100ms_preserves_combo() {
    // 5000ms long hold note from 1000ms to 6000ms
    let chart = ChartBuilder::new_4k("Long Chatter Hold", 120.0)
        .add_hold(0, 1000.0, 5000.0)
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Press head at 1000.0ms
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });
    state.update_sim(1000.0);

    // Perform 20 cycles of key chatter: 40ms released, 60ms held (total 100ms cycle)
    // Every release is 40ms (< 100ms grace period)
    let mut current_t = 1000.0;
    for cycle in 0..20 {
        current_t += 100.0;
        // Release at current_t
        state.handle_input_event(InputEvent {
            lane: 0,
            action: KeyAction::Release,
            timestamp_ms: current_t,
        });

        // Advance 40ms during grace period
        state.update_sim(current_t + 20.0);
        assert!(
            matches!(state.notes[0].hold_state, Some(HoldState::GracePeriod { .. })),
            "Cycle {}: Hold must be in GracePeriod",
            cycle
        );

        // Repress at current_t + 40ms
        state.handle_input_event(InputEvent {
            lane: 0,
            action: KeyAction::Press,
            timestamp_ms: current_t + 40.0,
        });
        assert!(
            matches!(state.notes[0].hold_state, Some(HoldState::Holding { .. })),
            "Cycle {}: Hold must resume Holding after repress",
            cycle
        );

        // Advance remaining 60ms
        current_t += 100.0;
        state.update_sim(current_t);
    }

    // Advance to 6000.0ms (hold completion)
    let judgments = state.update_sim(6000.0);
    assert_eq!(judgments.len(), 1);
    assert_eq!(judgments[0].judgment, Judgment::Marvelous);
    assert_eq!(state.score_tracker.current_combo(), 1);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_adv_engine_hold_drop_exceeding_100ms_breaks_combo() {
    let chart = ChartBuilder::new_4k("Drop Hold Test", 120.0)
        .add_hold(0, 1000.0, 3000.0) // 1000ms to 4000ms
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Press head at 1000.0ms
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });
    state.update_sim(1000.0);

    // Release at 2000.0ms
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Release,
        timestamp_ms: 2000.0,
    });

    // Advance to 2099.9ms (99.9ms elapsed <= 100ms grace)
    let j1 = state.update_sim(2099.9);
    assert!(j1.is_empty(), "Must not drop at 99.9ms");
    assert!(matches!(state.notes[0].hold_state, Some(HoldState::GracePeriod { .. })));

    // Advance to 2100.1ms (100.1ms elapsed > 100ms grace)
    let j2 = state.update_sim(2100.1);
    assert_eq!(j2.len(), 1, "Must drop and judge Miss at 100.1ms");
    assert_eq!(j2[0].judgment, Judgment::Miss);
    assert_eq!(state.notes[0].hold_state, Some(HoldState::Dropped));
    assert!(state.notes[0].judged);
    assert_eq!(state.score_tracker.current_combo(), 0);
    assert_eq!(state.score_tracker.miss_count, 1);

    // Late repress at 2150.0ms should be ignored
    let repress = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 2150.0,
    });
    assert!(repress.is_none());
}

#[test]
fn test_adv_engine_hold_release_near_tail_within_grace_completes() {
    let chart = ChartBuilder::new_4k("Tail Grace Hold Test", 120.0)
        .add_hold(0, 1000.0, 2000.0) // 1000ms to 3000ms
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Press head at 1000.0ms
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });

    // Player releases early at 2950.0ms (50ms before 3000ms tail)
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Release,
        timestamp_ms: 2950.0,
    });

    // Advance update_sim to 3000.0ms (50ms elapsed <= 100ms grace)
    let j = state.update_sim(3000.0);
    assert_eq!(j.len(), 1, "Hold reaching tail within grace period must complete successfully");
    assert_eq!(j[0].judgment, Judgment::Marvelous);
    assert_eq!(
        state.notes[0].hold_state,
        Some(HoldState::Completed {
            final_judgment: Judgment::Marvelous
        })
    );
    assert!(state.notes[0].judged);
    assert_eq!(state.score_tracker.current_combo(), 1);
}

// ============================================================================
// 4. EXTREME BPM, DENSE STREAMS, NEGATIVE OFFSETS & LARGE FRAME SKIPS
// ============================================================================

#[test]
fn test_adv_engine_extreme_999_bpm_64th_dense_streams() {
    // 999 BPM: 1 beat = 60000 / 999 = 60.06006ms
    // 64th note interval = 60000 / (999 * 16) = 3.75375ms
    let snap_interval = 240_000.0 / (999.0 * 64.0);

    let mut builder = ChartBuilder::new_7k("999 BPM Hyper Stream", 999.0)
        .with_offset(-300.0);

    let count = 256;
    let mut curr_t = 500.0;
    for i in 0..count {
        let lane = (i % 7) as u32;
        builder = builder.add_tap(lane, curr_t);
        curr_t += snap_interval;
    }

    let chart = builder.build();
    assert_eq!(chart.notes.len(), count);
    assert!(chart.validate().is_ok());

    let mut state = VerticalLaneState::new(chart, 7);

    // Test simulation with perfect play
    let mut inputs = MockInputSimulator::new();
    let mut t = 500.0;
    for i in 0..count {
        let lane = (i % 7) as u32;
        inputs = inputs.tap(lane, t, 1.0);
        t += snap_interval;
    }

    let mut queue = inputs.build_queue();
    let mut sim_t = 0.0;
    let end_t = curr_t + 200.0;
    while sim_t <= end_t {
        let ready = queue.drain_up_to(sim_t);
        for ev in ready {
            state.handle_input_event(ev);
        }
        state.update_sim(sim_t);
        sim_t += 1.0; // 1ms step
    }

    assert_eq!(state.score_tracker.judged_count, count as u32);
    assert_eq!(state.score_tracker.marvelous_count, count as u32);
    assert_eq!(state.score_tracker.current_score(), 1_000_000);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_adv_engine_negative_offsets_and_negative_timestamps() {
    let chart = ChartBuilder::new_4k("Negative Timestamp Chart", 120.0)
        .with_offset(-300.0)
        .add_tap(0, -200.0)
        .add_tap(1, -100.0)
        .add_tap(2, 0.0)
        .add_tap(3, 100.0)
        .build();

    assert!(chart.validate().is_ok());
    let mut state = VerticalLaneState::new(chart, 4);

    // Hit note 1 at -200.0ms
    let r1 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: -200.0,
    });
    assert_eq!(r1.unwrap().judgment, Judgment::Marvelous);

    // Hit note 2 at -100.0ms
    let r2 = state.handle_input_event(InputEvent {
        lane: 1,
        action: KeyAction::Press,
        timestamp_ms: -100.0,
    });
    assert_eq!(r2.unwrap().judgment, Judgment::Marvelous);

    // Hit note 3 at 0.0ms
    let r3 = state.handle_input_event(InputEvent {
        lane: 2,
        action: KeyAction::Press,
        timestamp_ms: 0.0,
    });
    assert_eq!(r3.unwrap().judgment, Judgment::Marvelous);

    // Hit note 4 at 100.0ms
    let r4 = state.handle_input_event(InputEvent {
        lane: 3,
        action: KeyAction::Press,
        timestamp_ms: 100.0,
    });
    assert_eq!(r4.unwrap().judgment, Judgment::Marvelous);

    state.update_sim(200.0);
    assert_eq!(state.score_tracker.current_score(), 1_000_000);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::AllMarvelous);
}

#[test]
fn test_adv_engine_large_frame_skip_auto_miss() {
    // 50 notes spaced 10ms apart from 100ms to 600ms
    let mut builder = ChartBuilder::new_4k("Frame Skip Chart", 120.0);
    for i in 0..50 {
        builder = builder.add_tap((i % 4) as u32, 100.0 + i as f64 * 10.0);
    }
    let chart = builder.build();
    let mut state = VerticalLaneState::new(chart, 4);

    // Jump simulation time from 0.0ms to 2000.0ms in a single update_sim call
    let missed_notes = state.update_sim(2000.0);
    assert_eq!(missed_notes.len(), 50, "All 50 overdue notes must be auto-missed on large frame jump");
    for res in missed_notes {
        assert_eq!(res.judgment, Judgment::Miss);
    }
    assert_eq!(state.score_tracker.miss_count, 50);
    assert_eq!(state.score_tracker.current_score(), 0);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::Failed);
    assert!(state.is_finished());
}

#[test]
fn test_adv_engine_pre_roll_clamping_and_skip() {
    let chart = ChartBuilder::new_4k("Pre-roll Test", 120.0)
        .add_tap(0, 1000.0)
        .add_hold(1, 2000.0, 1000.0) // 2000ms to 3000ms
        .add_tap(2, 4000.0)
        .add_tap(3, 5000.0)
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Pre-roll to 3500.0ms (notes at 1000ms and 2000ms-3000ms are before 3500ms)
    state.pre_roll_to(3500.0);

    assert!(state.notes[0].judged);
    assert!(state.notes[1].judged);
    assert_eq!(
        state.notes[1].hold_state,
        Some(HoldState::Completed {
            final_judgment: Judgment::Marvelous
        })
    );
    assert!(!state.notes[2].judged);
    assert!(!state.notes[3].judged);

    // Notes after 3500ms are still playable
    let r3 = state.handle_input_event(InputEvent {
        lane: 2,
        action: KeyAction::Press,
        timestamp_ms: 4000.0,
    });
    assert_eq!(r3.unwrap().judgment, Judgment::Marvelous);

    let r4 = state.handle_input_event(InputEvent {
        lane: 3,
        action: KeyAction::Press,
        timestamp_ms: 5000.0,
    });
    assert_eq!(r4.unwrap().judgment, Judgment::Marvelous);

    state.update_sim(5200.0);
    assert!(state.is_finished());
}

// ============================================================================
// 5. CLEAR BADGE ORACLES
// ============================================================================

#[test]
fn test_adv_engine_clear_badge_oracle() {
    // 1. All Marvelous
    let mut t1 = ScoreTracker::new(10);
    for _ in 0..10 {
        t1.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t1.clear_badge(), ClearBadge::AllMarvelous);
    assert_eq!(t1.final_grade(), Grade::SS);

    // 2. Full Combo with Greats
    let mut t2 = ScoreTracker::new(10);
    for _ in 0..9 {
        t2.record_judgment_type(Judgment::Marvelous);
    }
    t2.record_judgment_type(Judgment::Great);
    assert_eq!(t2.clear_badge(), ClearBadge::FullCombo);

    // 3. Full Combo with Goods
    let mut t3 = ScoreTracker::new(10);
    for _ in 0..9 {
        t3.record_judgment_type(Judgment::Marvelous);
    }
    t3.record_judgment_type(Judgment::Good);
    assert_eq!(t3.clear_badge(), ClearBadge::FullCombo);

    // 4. Clear with Bad (Combo break, but passing grade)
    let mut t4 = ScoreTracker::new(10);
    for _ in 0..9 {
        t4.record_judgment_type(Judgment::Marvelous);
    }
    t4.record_judgment_type(Judgment::Bad);
    assert_eq!(t4.clear_badge(), ClearBadge::Clear);
    assert_ne!(t4.final_grade(), Grade::F);

    // 5. Failed with All Misses
    let mut t5 = ScoreTracker::new(10);
    for _ in 0..10 {
        t5.record_judgment_type(Judgment::Miss);
    }
    assert_eq!(t5.clear_badge(), ClearBadge::Failed);
    assert_eq!(t5.final_grade(), Grade::F);

    // 6. Failed if unfinished
    let mut t6 = ScoreTracker::new(10);
    for _ in 0..5 {
        t6.record_judgment_type(Judgment::Marvelous);
    }
    assert_eq!(t6.clear_badge(), ClearBadge::Failed, "Unfinished chart must return Failed badge");
}

// ============================================================================
// 6. FRAME SNAPSHOT & VISUAL INVARIANTS
// ============================================================================

#[test]
fn test_adv_engine_frame_snapshot_invariants() {
    let chart = ChartBuilder::new_4k("Snapshot Test", 120.0)
        .add_tap(0, 1000.0)
        .add_hold(1, 1500.0, 500.0)
        .add_tap(2, 2000.0)
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Snapshot at t = 500.0ms: all 3 notes active
    let snap1 = state.generate_snapshot(500.0, 1.0);
    assert_eq!(snap1.current_time_ms, 500.0);
    assert_eq!(snap1.score, 0);
    assert_eq!(snap1.combo, 0);
    assert_eq!(snap1.active_notes.len(), 3);
    assert!(snap1.lane_pressed.iter().all(|&p| !p));

    // Hit Note 1 at 1000.0ms
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });

    // Snapshot at t = 1000.0ms: Note 1 judged, only 2 active notes remain
    let snap2 = state.generate_snapshot(1000.0, 1.0);
    assert_eq!(snap2.active_notes.len(), 2);
    assert_eq!(snap2.combo, 1);
    assert!(snap2.score > 0);
    assert!(snap2.lane_pressed[0]);

    // Release Lane 0
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Release,
        timestamp_ms: 1050.0,
    });
    let snap3 = state.generate_snapshot(1050.0, 1.0);
    assert!(!snap3.lane_pressed[0]);
}

// ============================================================================
// 7. DEEP ADVERSARIAL STRESS & FUZZING INVARIANTS
// ============================================================================

#[test]
fn test_adv_engine_score_tracker_fuzzing_invariants() {
    let mut tracker = ScoreTracker::new(5000);
    let mut rng_state: u64 = 0xdeadbeef12345678;

    for i in 1..=5000 {
        // Simple LCG pseudo-random generator for determinism
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let roll = (rng_state >> 32) % 100;

        let judgment = match roll {
            0..=49 => Judgment::Marvelous,
            50..=69 => Judgment::Great,
            70..=84 => Judgment::Good,
            85..=94 => Judgment::Bad,
            _ => Judgment::Miss,
        };

        tracker.record_judgment_type(judgment);

        assert_eq!(tracker.judged_count, i as u32);
        assert!(tracker.current_score() <= 1_000_000, "Score cannot exceed 1M");
        assert!(tracker.accuracy_percentage() >= 0.0 && tracker.accuracy_percentage() <= 100.0);
        assert!(tracker.current_combo() <= tracker.max_combo());
        assert!(tracker.max_combo() <= i as u32);
    }

    assert_eq!(tracker.judged_count, 5000);
    let summary = tracker.summary();
    assert_eq!(summary.total_notes, 5000);
    assert_eq!(
        summary.marvelous_count + summary.great_count + summary.good_count + summary.bad_count + summary.miss_count,
        5000
    );
}

#[test]
fn test_adv_engine_7k_polyrhythmic_dense_chords_and_holds() {
    let mut builder = ChartBuilder::new_7k("7K Polyrhythmic Storm", 180.0);

    // Build 7 simultaneous holds of different durations:
    // Lane 0: 500ms, Lane 1: 1000ms, Lane 2: 1500ms, Lane 3: 2000ms, Lane 4: 2500ms, Lane 5: 3000ms, Lane 6: 3500ms
    for lane in 0..7 {
        builder = builder.add_hold(lane as u32, 1000.0, 500.0 * (lane + 1) as f64);
    }

    let chart = builder.build();
    assert!(chart.validate().is_ok());

    let mut state = VerticalLaneState::new(chart, 7);

    // Press all 7 lanes at 1000.0ms
    for lane in 0..7 {
        state.handle_input_event(InputEvent {
            lane: lane as u32,
            action: KeyAction::Press,
            timestamp_ms: 1000.0,
        });
    }

    // Step through time in 10ms intervals up to 5000ms, holding all keys
    for step in 100..=500 {
        let t = step as f64 * 10.0;
        state.update_sim(t);
    }

    // Release all keys at 5000ms
    for lane in 0..7 {
        state.handle_input_event(InputEvent {
            lane: lane as u32,
            action: KeyAction::Release,
            timestamp_ms: 5000.0,
        });
    }

    assert_eq!(state.score_tracker.judged_count, 7);
    assert_eq!(state.score_tracker.marvelous_count, 7);
    assert_eq!(state.score_tracker.current_score(), 1_000_000);
    assert_eq!(state.score_tracker.clear_badge(), ClearBadge::AllMarvelous);
    assert!(state.is_finished());
}

#[test]
fn test_adv_engine_zero_duration_hold_note() {
    let chart = ChartBuilder::new_4k("Zero Duration Hold", 120.0)
        .add_hold(0, 1000.0, 0.0)
        .build();

    assert!(chart.validate().is_ok());
    let mut state = VerticalLaneState::new(chart, 4);

    // Press at 1000ms -> transitions to Holding
    state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 1000.0,
    });

    // Update at 1000ms -> duration is 0.0, so end_time = 1000ms -> completes immediately as Marvelous
    let res = state.update_sim(1000.0);
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].judgment, Judgment::Marvelous);
    assert_eq!(state.score_tracker.current_score(), 1_000_000);
    assert!(state.is_finished());
}

#[test]
fn test_adv_engine_sub_microsecond_boundary_precision() {
    let chart = ChartBuilder::new_4k("Precision Boundary", 120.0)
        .add_tap(0, 1000.0) // Marvelous boundary: 1000.0 - 22.5 = 977.5ms
        .add_tap(1, 2000.0) // Great boundary: 2000.0 - 22.5001 = 1977.4999ms
        .build();

    let mut state = VerticalLaneState::new(chart, 4);

    // Tap 0 at 977.5ms (exact -22.5ms) -> Marvelous
    let r0 = state.handle_input_event(InputEvent {
        lane: 0,
        action: KeyAction::Press,
        timestamp_ms: 977.5,
    });
    assert_eq!(r0.unwrap().judgment, Judgment::Marvelous);

    // Tap 1 at 1977.4999ms (-22.5001ms) -> Great
    let r1 = state.handle_input_event(InputEvent {
        lane: 1,
        action: KeyAction::Press,
        timestamp_ms: 1977.4999,
    });
    assert_eq!(r1.unwrap().judgment, Judgment::Great);
}

