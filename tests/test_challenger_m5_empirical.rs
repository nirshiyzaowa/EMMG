//! Empirical Challenger Test Suite for Milestones M5 & M6:
//! Timeline Editor, Canvas Highway UI Math, Calibration Wizard, and Test-Play Bridge.
//!
//! Author: Challenger 2 (`teamwork_preview_challenger_m5_2`)
//!
//! Scope of Adversarial Verification:
//! 1. Multi-step Undo/Redo Command Stack Reversibility (10+ steps, 50-step compound chains, fuzzing, branch pruning).
//! 2. Beat Division Grid Quantization (1/1 to 1/64, triplets, multi-BPM piecewise maps, idempotency, extreme BPMs).
//! 3. In-Memory Seamless Test Play Bridge (1.5s pre-roll, clamping, state isolation, abort recovery).
//! 4. Offset Calibration Statistical Analysis (>2σ outlier rejection, zero variance, oracle comparison, sample size guards).
//! 5. Binary Search Viewport Culling & Highway Geometry ($O(\log N)$ on 100k notes, spanning holds, coordinate projections).

mod common;

use std::collections::HashSet;
use common::ChartBuilder;
use emmg::core::chart::{Chart, Note, NoteType, SoundEffect};
use emmg::core::judgment::Judgment;
use emmg::core::mode::GameState;
use emmg::core::timing::{TimingMap, TimingPoint};
use emmg::editor::command::{
    AddNoteCommand, AddTimingPointCommand, DeleteNoteCommand, EditorCommand, MoveNoteCommand,
    ResizeHoldCommand,
};
use emmg::editor::grid::GridDivision;
use emmg::editor::state::EditorModel;
use emmg::editor::test_play::TestPlayBridge;
use emmg::ui::canvas::{calculate_note_y, cull_visible_notes, HighwayLayout, JudgmentSplashAnimation};
use emmg::ui::screens::settings::{
    calculate_calibration_offset, CalibrationWizard, SettingsConfig, SettingsScreen,
};

// ============================================================================
// 1. MULTI-STEP UNDO/REDO COMMAND STACK REVERSIBILITY & INVARIANTS
// ============================================================================

#[test]
fn test_undo_redo_50_step_compound_chain_full_reversibility() {
    // Start with a clean 4-note base chart
    let base_chart = ChartBuilder::new_4k("UndoRedo 50-Step Stress", 130.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .add_tap(2, 3000.0)
        .add_tap(3, 4000.0)
        .build();

    let mut editor = EditorModel::new(base_chart.clone());
    let mut snapshots: Vec<Chart> = Vec::with_capacity(51);
    snapshots.push(editor.chart.clone());

    // Generate and execute 50 diverse, sequential editing operations
    for step in 1..=50 {
        let cmd: Box<dyn EditorCommand> = match step % 5 {
            1 => {
                // Add Tap or Hold note
                let note_id = 100 + step as u64;
                let lane = (step % 4) as u32;
                let time_ms = 5000.0 + (step as f64 * 250.0);
                let note = if step % 2 == 0 {
                    Note {
                        id: note_id,
                        lane,
                        time_ms,
                        note_type: NoteType::Hold { duration_ms: 500.0 },
                        sound_effect: None,
                    }
                } else {
                    Note {
                        id: note_id,
                        lane,
                        time_ms,
                        note_type: NoteType::Tap,
                        sound_effect: Some(SoundEffect {
                            sample: "tap.wav".to_string(),
                            volume: 1.0,
                        }),
                    }
                };
                Box::new(AddNoteCommand::new(note))
            }
            2 => {
                // Move an existing note if available
                if let Some(target) = editor.chart.notes.first() {
                    let note_id = target.id;
                    let old_lane = target.lane;
                    let new_lane = (old_lane + 1) % 4;
                    let old_time = target.time_ms;
                    let new_time = old_time + 75.0;
                    Box::new(MoveNoteCommand::new(note_id, old_lane, new_lane, old_time, new_time))
                } else {
                    // Fallback to add note if empty
                    Box::new(AddNoteCommand::new(Note {
                        id: 200 + step as u64,
                        lane: 0,
                        time_ms: 10000.0 + step as f64 * 100.0,
                        note_type: NoteType::Tap,
                        sound_effect: None,
                    }))
                }
            }
            3 => {
                // Resize a hold note or add one
                if let Some(target) = editor.chart.notes.iter().find(|n| matches!(n.note_type, NoteType::Hold { .. })) {
                    let note_id = target.id;
                    let old_dur = match target.note_type {
                        NoteType::Hold { duration_ms } => duration_ms,
                        _ => 500.0,
                    };
                    let new_dur = old_dur + 200.0;
                    Box::new(ResizeHoldCommand::new(note_id, old_dur, new_dur))
                } else {
                    // Add new hold note
                    Box::new(AddNoteCommand::new(Note {
                        id: 300 + step as u64,
                        lane: (step % 4) as u32,
                        time_ms: 8000.0 + step as f64 * 100.0,
                        note_type: NoteType::Hold { duration_ms: 600.0 },
                        sound_effect: None,
                    }))
                }
            }
            4 => {
                // Add a timing point
                let tp = TimingPoint {
                    time_ms: 15000.0 + (step as f64 * 500.0),
                    bpm: 140.0 + (step as f64 * 2.0),
                    time_signature: (4, 4),
                    scroll_speed: 1.0 + (step as f64 * 0.05),
                };
                Box::new(AddTimingPointCommand::new(tp))
            }
            _ => {
                // Delete a note from middle/tail if we have more than 2 notes
                if editor.chart.notes.len() > 2 {
                    let idx = editor.chart.notes.len() / 2;
                    let note_id = editor.chart.notes[idx].id;
                    Box::new(DeleteNoteCommand::new(note_id))
                } else {
                    Box::new(AddNoteCommand::new(Note {
                        id: 400 + step as u64,
                        lane: 2,
                        time_ms: 12000.0 + step as f64 * 100.0,
                        note_type: NoteType::Tap,
                        sound_effect: None,
                    }))
                }
            }
        };

        editor.execute_command(cmd);
        assert_eq!(editor.undo_stack.undo_count(), step);
        assert_eq!(editor.undo_stack.redo_count(), 0);

        // Invariant checks after execution
        assert!(editor.chart.notes.windows(2).all(|w| w[0].time_ms <= w[1].time_ms), "Notes must remain sorted by time");
        assert!(editor.chart.timing_points.windows(2).all(|w| w[0].time_ms <= w[1].time_ms), "Timing points must remain sorted");

        snapshots.push(editor.chart.clone());
    }

    assert_eq!(snapshots.len(), 51);

    // UNWIND: Undo all 50 operations backwards from 50 to 0
    for step in (1..=50).rev() {
        let undone = editor.undo();
        assert!(undone, "Undo step {} must succeed", step);
        assert_eq!(editor.undo_stack.undo_count(), step - 1);
        assert_eq!(editor.undo_stack.redo_count(), 51 - step);

        let expected_snapshot = &snapshots[step - 1];
        assert_eq!(
            &editor.chart, expected_snapshot,
            "Chart at undo step {} must be bitwise/structurally identical to snapshot {}",
            step, step - 1
        );
    }

    // Now at step 0 (initial base chart)
    assert_eq!(editor.chart, base_chart);
    assert!(!editor.undo(), "Undo at base state must return false");

    // REWIND: Redo all 50 operations forwards from 0 to 50
    for (step, expected_snapshot) in snapshots.iter().enumerate().skip(1) {
        let redone = editor.redo();
        assert!(redone, "Redo step {} must succeed", step);
        assert_eq!(editor.undo_stack.undo_count(), step);
        assert_eq!(editor.undo_stack.redo_count(), 50 - step);

        assert_eq!(
            &editor.chart, expected_snapshot,
            "Chart at redo step {} must match snapshot {}",
            step, step
        );
    }

    assert!(!editor.redo(), "Redo at top of stack must return false");
}

#[test]
fn test_undo_redo_random_fuzzing_state_machine() {
    let base_chart = ChartBuilder::new_4k("UndoRedo Fuzzing Chart", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .add_tap(2, 3000.0)
        .add_tap(3, 4000.0)
        .build();

    let mut editor = EditorModel::new(base_chart.clone());

    // Simple LCG PRNG for deterministic, reproducible test runs
    let mut rng_state: u64 = 0x5EED_F00D_1234_5678;
    let mut next_u32 = || -> u32 {
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rng_state >> 32) as u32
    };

    let mut next_id = 1000u64;

    for iter in 0..150 {
        let action = next_u32() % 10;
        match action {
            0..=4 => {
                // 50% chance: Execute a new command
                let cmd_type = next_u32() % 4;
                let cmd: Box<dyn EditorCommand> = match cmd_type {
                    0 => {
                        let id = next_id;
                        next_id += 1;
                        let lane = next_u32() % 4;
                        // Use distinct timestamp grid slot per note ID to avoid accidental lane collision
                        let time_ms = 5000.0 + (id as f64 * 100.0);
                        Box::new(AddNoteCommand::new(Note {
                            id,
                            lane,
                            time_ms,
                            note_type: NoteType::Tap,
                            sound_effect: None,
                        }))
                    }
                    1 => {
                        if !editor.chart.notes.is_empty() {
                            let idx = (next_u32() as usize) % editor.chart.notes.len();
                            let target = &editor.chart.notes[idx];
                            // Shift to unique time offset
                            Box::new(MoveNoteCommand::new(
                                target.id,
                                target.lane,
                                (target.lane + 1) % 4,
                                target.time_ms,
                                target.time_ms + 10.0,
                            ))
                        } else {
                            let id = next_id;
                            next_id += 1;
                            Box::new(AddNoteCommand::new(Note {
                                id,
                                lane: 0,
                                time_ms: 5000.0 + (id as f64 * 100.0),
                                note_type: NoteType::Tap,
                                sound_effect: None,
                            }))
                        }
                    }
                    2 => {
                        if editor.chart.notes.len() > 1 {
                            let idx = (next_u32() as usize) % editor.chart.notes.len();
                            let id = editor.chart.notes[idx].id;
                            Box::new(DeleteNoteCommand::new(id))
                        } else {
                            let id = next_id;
                            next_id += 1;
                            Box::new(AddNoteCommand::new(Note {
                                id,
                                lane: 1,
                                time_ms: 5000.0 + (id as f64 * 100.0),
                                note_type: NoteType::Tap,
                                sound_effect: None,
                            }))
                        }
                    }
                    _ => {
                        let time_ms = 1000.0 + (next_u32() % 15000) as f64;
                        let bpm = 100.0 + (next_u32() % 100) as f64;
                        Box::new(AddTimingPointCommand::new(TimingPoint {
                            time_ms,
                            bpm,
                            time_signature: (4, 4),
                            scroll_speed: 1.0,
                        }))
                    }
                };
                editor.execute_command(cmd);
            }
            5..=7 => {
                // 30% chance: Undo
                editor.undo();
            }
            _ => {
                // 20% chance: Redo
                editor.redo();
            }
        }

        // Validate invariants after EVERY action
        assert!(
            editor.chart.notes.windows(2).all(|w| w[0].time_ms <= w[1].time_ms),
            "Iteration {}: notes must be sorted by time_ms",
            iter
        );
        assert!(
            editor.chart.timing_points.windows(2).all(|w| w[0].time_ms <= w[1].time_ms),
            "Iteration {}: timing points must be sorted by time_ms",
            iter
        );
    }

    // Now unwind all remaining operations on the undo stack back to step 0
    while editor.undo() {}
    assert_eq!(editor.chart, base_chart, "Full unwind of fuzzed stack must return exactly to base chart");
}

#[test]
fn test_undo_overlapping_note_restores_validity() {
    let base_chart = ChartBuilder::new_4k("Overlap Undo Test", 120.0)
        .add_tap(0, 1000.0)
        .build();

    assert!(base_chart.validate().is_ok());

    let mut editor = EditorModel::new(base_chart.clone());

    // Place an overlapping note at same lane 0 and time 1000.0
    let overlap_note = Note {
        id: 999,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    editor.execute_command(Box::new(AddNoteCommand::new(overlap_note)));

    // Chart should now fail validation due to overlapping notes
    assert!(editor.chart.validate().is_err());

    // Undo the overlapping note addition
    assert!(editor.undo());

    // Chart must immediately be valid again
    assert!(editor.chart.validate().is_ok());
    assert_eq!(editor.chart, base_chart);
}

#[test]
fn test_undo_redo_branch_pruning_on_new_command() {
    let base_chart = ChartBuilder::new_4k("Branch Pruning Test", 120.0)
        .add_tap(0, 1000.0)
        .build();

    let mut editor = EditorModel::new(base_chart.clone());

    // Execute 10 commands
    for i in 1..=10 {
        editor.execute_command(Box::new(AddNoteCommand::new(Note {
            id: 10 + i,
            lane: (i % 4) as u32,
            time_ms: 1000.0 + (i as f64 * 500.0),
            note_type: NoteType::Tap,
            sound_effect: None,
        })));
    }

    assert_eq!(editor.undo_stack.undo_count(), 10);
    assert_eq!(editor.undo_stack.redo_count(), 0);

    // Undo 6 commands
    for _ in 0..6 {
        assert!(editor.undo());
    }
    assert_eq!(editor.undo_stack.undo_count(), 4);
    assert_eq!(editor.undo_stack.redo_count(), 6);

    // Execute 1 brand-new command (this should prune the 6 redos)
    let branch_note = Note {
        id: 9999,
        lane: 3,
        time_ms: 99999.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    editor.execute_command(Box::new(AddNoteCommand::new(branch_note.clone())));

    assert_eq!(editor.undo_stack.undo_count(), 5);
    assert_eq!(editor.undo_stack.redo_count(), 0, "Redo stack must be completely cleared upon new branch execution");
    assert!(!editor.redo(), "Redo must not be available");

    // Undo the branch command
    assert!(editor.undo());
    assert_eq!(editor.undo_stack.undo_count(), 4);
    assert_eq!(editor.undo_stack.redo_count(), 1);
    assert!(!editor.chart.notes.iter().any(|n| n.id == 9999));

    // Redo the branch command
    assert!(editor.redo());
    assert_eq!(editor.undo_stack.undo_count(), 5);
    assert!(editor.chart.notes.iter().any(|n| n.id == 9999));
}

#[test]
fn test_undo_redo_delete_and_resize_on_nonexistent_ids_safe_noop() {
    let base_chart = ChartBuilder::new_4k("Nonexistent ID Safe", 120.0)
        .add_tap(0, 1000.0)
        .build();

    let mut editor = EditorModel::new(base_chart.clone());

    // 1. Delete on non-existent note id 99999
    let del_cmd = DeleteNoteCommand::new(99999);
    editor.execute_command(Box::new(del_cmd));
    assert_eq!(editor.chart.notes.len(), 1);

    // Undo non-existent delete
    assert!(editor.undo());
    assert_eq!(editor.chart.notes.len(), 1);

    // 2. Move on non-existent note id
    let move_cmd = MoveNoteCommand::new(88888, 0, 1, 1000.0, 2000.0);
    editor.execute_command(Box::new(move_cmd));
    assert_eq!(editor.chart.notes.len(), 1);
    assert_eq!(editor.chart.notes[0].lane, 0);

    // Undo non-existent move
    assert!(editor.undo());
    assert_eq!(editor.chart.notes[0].lane, 0);

    // 3. Resize on non-existent note id
    let resize_cmd = ResizeHoldCommand::new(77777, 500.0, 1000.0);
    editor.execute_command(Box::new(resize_cmd));
    assert!(editor.undo());
}

// ============================================================================
// 2. BEAT DIVISION GRID QUANTIZATION MATH & SNAPPING
// ============================================================================

#[test]
fn test_grid_quantization_all_denominators_and_color_coding() {
    let divisions = [
        (GridDivision::Whole, 1, "1/1"),
        (GridDivision::Half, 2, "1/2"),
        (GridDivision::Quarter, 4, "1/4"),
        (GridDivision::Eighth, 8, "1/8"),
        (GridDivision::TripletEighth, 12, "1/12"),
        (GridDivision::Sixteenth, 16, "1/16"),
        (GridDivision::Triplet16th, 24, "1/24"),
        (GridDivision::ThirtySecond, 32, "1/32"),
        (GridDivision::Triplet32nd, 48, "1/48"),
        (GridDivision::SixtyFourth, 64, "1/64"),
        (GridDivision::Free, 0, "Free"),
    ];

    let bpms = [60.0, 120.0, 150.0, 180.0, 240.0, 999.0];

    for (div, expected_d, expected_name) in divisions {
        assert_eq!(div.denominator(), expected_d);
        assert_eq!(div.name(), expected_name);

        let (r, g, b, a) = div.color_rgba();
        assert!((0.0..=1.0).contains(&r), "R channel out of bounds for {:?}", div);
        assert!((0.0..=1.0).contains(&g), "G channel out of bounds for {:?}", div);
        assert!((0.0..=1.0).contains(&b), "B channel out of bounds for {:?}", div);
        assert!((0.0..=1.0).contains(&a), "A channel out of bounds for {:?}", div);
        assert!(a > 0.0, "Alpha must be positive for {:?}", div);

        for &bpm in &bpms {
            let interval = div.interval_ms(bpm);
            if expected_d == 0 {
                assert_eq!(interval, 0.0);
            } else {
                let expected_interval = 240_000.0 / (bpm * expected_d as f64);
                assert!(
                    (interval - expected_interval).abs() < 1e-9,
                    "Interval mismatch for {:?} at {} BPM: got {}, expected {}",
                    div, bpm, interval, expected_interval
                );
            }
        }
    }
}

#[test]
fn test_grid_quantization_piecewise_multi_bpm_snapping() {
    let timing_points = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0, // 1 beat = 500ms
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 4000.0, // 8 beats at 120 BPM
            bpm: 240.0, // 1 beat = 250ms
            time_signature: (4, 4),
            scroll_speed: 1.5,
        },
        TimingPoint {
            time_ms: 8000.0, // 8 + 16 = 24 beats
            bpm: 60.0, // 1 beat = 1000ms
            time_signature: (3, 4),
            scroll_speed: 0.8,
        },
    ];

    let timing_map = TimingMap::new(&timing_points);

    // 1. Quarter note (1/4 division = 1 beat step)
    let div_quarter = GridDivision::Quarter;

    // In seg 1 (120 BPM): beats at 0, 500, 1000, 1500, 2000, 2500, 3000, 3500, 4000
    assert_eq!(div_quarter.quantize(240.0, &timing_map), 0.0);
    assert_eq!(div_quarter.quantize(260.0, &timing_map), 500.0);
    assert_eq!(div_quarter.quantize(1200.0, &timing_map), 1000.0);
    assert_eq!(div_quarter.quantize(1300.0, &timing_map), 1500.0);

    // In seg 2 (240 BPM, 4000ms..8000ms): beats at 4000, 4250, 4500, 4750, 5000, ...
    assert_eq!(div_quarter.quantize(4100.0, &timing_map), 4000.0);
    assert_eq!(div_quarter.quantize(4130.0, &timing_map), 4250.0);
    assert_eq!(div_quarter.quantize(5020.0, &timing_map), 5000.0);

    // In seg 3 (60 BPM, 8000ms..): beats at 8000, 9000, 10000, 11000, ...
    assert_eq!(div_quarter.quantize(8400.0, &timing_map), 8000.0);
    assert_eq!(div_quarter.quantize(8600.0, &timing_map), 9000.0);
    assert_eq!(div_quarter.quantize(10490.0, &timing_map), 10000.0);

    // 2. Triplet 1/12 (TripletEighth: 3 divisions per quarter note = 1/3 beat step)
    let div_triplet = GridDivision::TripletEighth;
    // In seg 1 (120 BPM): 1 beat = 500ms -> triplet step = 500 / 3 = 166.6667ms
    let snapped_t1 = div_triplet.quantize(160.0, &timing_map);
    assert!((snapped_t1 - 166.66666666666666).abs() < 1e-4);

    let snapped_t2 = div_triplet.quantize(330.0, &timing_map);
    assert!((snapped_t2 - 333.3333333333333).abs() < 1e-4);

    // 3. 1/64 division (step = 4 / 64 = 1/16 beat = 31.25ms at 120 BPM)
    let div_64 = GridDivision::SixtyFourth;
    let snapped_64 = div_64.quantize(30.0, &timing_map);
    assert!((snapped_64 - 31.25).abs() < 1e-4);

    // 4. Free division (must return exact timestamp unquantized)
    let div_free = GridDivision::Free;
    for test_time in [-123.456, 0.0, 137.892, 4521.11, 99999.999] {
        assert_eq!(div_free.quantize(test_time, &timing_map), test_time);
    }
}

#[test]
fn test_grid_quantization_idempotency_and_extreme_values() {
    let tp = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 10000.0,
            bpm: 300.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
    ];
    let map = TimingMap::new(&tp);

    let divisions = [
        GridDivision::Whole,
        GridDivision::Half,
        GridDivision::Quarter,
        GridDivision::Eighth,
        GridDivision::TripletEighth,
        GridDivision::Sixteenth,
        GridDivision::Triplet16th,
        GridDivision::ThirtySecond,
        GridDivision::Triplet32nd,
        GridDivision::SixtyFourth,
        GridDivision::Free,
    ];

    // Check idempotency: quantize(quantize(t)) == quantize(t)
    for &div in &divisions {
        for t in [-1000.0, -12.5, 0.0, 33.33, 500.0, 1250.75, 9999.0, 10000.0, 10050.0, 25000.0] {
            let once = div.quantize(t, &map);
            let twice = div.quantize(once, &map);
            assert!(
                (once - twice).abs() < 1e-6,
                "Quantization not idempotent for {:?} at t={}: once={}, twice={}",
                div, t, once, twice
            );
        }
    }

    // Direct quantization checks at extreme BPM
    assert_eq!(GridDivision::Quarter.quantize_direct(100.0, 0.0), 100.0);
    assert_eq!(GridDivision::Quarter.quantize_direct(100.0, -120.0), 100.0);
    assert_eq!(GridDivision::Free.quantize_direct(100.0, 120.0), 100.0);

    // High BPM: 9999 BPM -> interval = 240000 / (9999 * 4) = 6.0006 ms
    let snapped_high = GridDivision::Quarter.quantize_direct(5.0, 9999.0);
    assert!((snapped_high - 6.00060006).abs() < 1e-4);
}

// ============================================================================
// 3. IN-MEMORY SEAMLESS TEST PLAY BRIDGE
// ============================================================================

#[test]
fn test_test_play_bridge_preroll_exact_clamping_and_abort() {
    // 1. Cursor at 0.0ms -> start_time = 0.0ms
    let b1 = TestPlayBridge::launch_from_cursor(0.0);
    assert_eq!(b1.start_time_ms(), 0.0);

    // 2. Cursor at 1000.0ms -> 1000 - 1500 = -500 -> clamped to 0.0ms
    let b2 = TestPlayBridge::launch_from_cursor(1000.0);
    assert_eq!(b2.start_time_ms(), 0.0);

    // 3. Cursor at exact 1500.0ms -> 1500 - 1500 = 0.0ms
    let b3 = TestPlayBridge::launch_from_cursor(1500.0);
    assert_eq!(b3.start_time_ms(), 0.0);

    // 4. Cursor at 1500.5ms -> 1500.5 - 1500.0 = 0.5ms
    let b4 = TestPlayBridge::launch_from_cursor(1500.5);
    assert_approx!(b4.start_time_ms(), 0.5, 1e-6);

    // 5. Cursor at 50,000.0ms -> start_time = 48,500.0ms
    let mut b5 = TestPlayBridge::launch_from_cursor(50000.0);
    assert_eq!(b5.start_time_ms(), 48500.0);
    assert!(b5.is_active);

    // Abort session -> returns original cursor position
    let restored_cursor = b5.abort();
    assert_eq!(restored_cursor, 50000.0);
    assert!(!b5.is_active);

    // 6. Negative cursor -> clamped to 0.0ms
    let b6 = TestPlayBridge::launch_from_cursor(-500.0);
    assert_eq!(b6.start_time_ms(), 0.0);
}

#[test]
fn test_test_play_bridge_pre_roll_note_state_partition() {
    let mut builder = ChartBuilder::new_4k("Pre-roll Partition Chart", 120.0);
    // 10 notes at 500ms intervals: 500, 1000, 1500, 2000, 2500, 3000, 3500, 4000, 4500, 5000
    for i in 1..=10 {
        builder = builder.add_tap((i % 4) as u32, i as f64 * 500.0);
    }
    let chart = builder.build();

    let mut editor = EditorModel::new(chart);
    // Position cursor at 3500.0ms -> Pre-roll start time = 3500 - 1500 = 2000.0ms
    editor.cursor_time_ms = 3500.0;

    let (sim, start_time_ms) = editor.start_test_play(true);
    assert_eq!(start_time_ms, 2000.0);
    assert_eq!(sim.current_time_ms, 2000.0);

    // Notes at 500ms, 1000ms, 1500ms (< 2000ms) must be marked judged/culled
    let judged_before_start = sim.notes.iter().filter(|n| n.note.time_ms < 2000.0).all(|n| n.judged);
    assert!(judged_before_start, "Notes prior to pre-roll start must be pre-judged");

    // Notes at 2000ms..5000ms (7 notes) must be unjudged and ready for gameplay
    let unjudged_notes: Vec<&_> = sim.notes.iter().filter(|n| !n.judged).collect();
    assert_eq!(unjudged_notes.len(), 7);
    assert_eq!(unjudged_notes[0].note.time_ms, 2000.0);
    assert_eq!(unjudged_notes[6].note.time_ms, 5000.0);
}

#[test]
fn test_test_play_bridge_editor_state_complete_isolation() {
    let chart = ChartBuilder::new_4k("Editor Isolation Chart", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .add_tap(2, 3000.0)
        .build();

    let mut editor = EditorModel::new(chart.clone());

    // Execute 2 commands in editor
    editor.execute_command(Box::new(AddNoteCommand::new(Note {
        id: 100,
        lane: 3,
        time_ms: 4000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    })));
    editor.execute_command(Box::new(AddNoteCommand::new(Note {
        id: 101,
        lane: 0,
        time_ms: 5000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    })));

    editor.cursor_time_ms = 4500.0;
    editor.zoom_level = 2.25;
    editor.selected_note_ids.insert(100);
    editor.selected_note_ids.insert(101);

    let editor_chart_snapshot = editor.chart.clone();
    let undo_count = editor.undo_stack.undo_count();

    // Launch test play
    let (mut sim, start_time) = editor.start_test_play(true);
    assert_eq!(start_time, 3000.0);

    // Mutate simulation state heavily during test play
    sim.update(4000.0);
    sim.update(5500.0); // Trigger auto-misses
    sim.notes.clear(); // Destroy simulation notes

    // Verify editor state was completely unaffected by simulation mutations
    assert_eq!(editor.chart, editor_chart_snapshot);
    assert_eq!(editor.cursor_time_ms, 4500.0);
    assert_eq!(editor.zoom_level, 2.25);
    assert_eq!(editor.selected_note_ids.len(), 2);
    assert_eq!(editor.undo_stack.undo_count(), undo_count);

    // Assert editor undo still works cleanly
    assert!(editor.undo());
    assert_eq!(editor.chart.notes.len(), 4);
}

// ============================================================================
// 4. CALIBRATION WIZARD STATISTICAL OUTLIER REJECTION (>2σ)
// ============================================================================

/// Independent mathematical oracle for 2-sigma calibration filter.
fn oracle_calibration(taps: &[f64]) -> Option<(usize, usize, f64, f64, f64)> {
    let n = taps.len();
    if n < 4 {
        return None;
    }
    let raw_mean = taps.iter().sum::<f64>() / n as f64;
    let variance = taps.iter().map(|&x| (x - raw_mean).powi(2)).sum::<f64>() / n as f64;
    let std_dev = variance.sqrt();
    let threshold = 2.0 * std_dev;

    let clean: Vec<f64> = taps.iter().cloned().filter(|&x| (x - raw_mean).abs() <= threshold).collect();
    let clean_n = clean.len();
    if clean_n == 0 {
        return None;
    }
    let clean_mean = clean.iter().sum::<f64>() / clean_n as f64;
    let clean_var = clean.iter().map(|&x| (x - clean_mean).powi(2)).sum::<f64>() / clean_n as f64;
    let clean_std = clean_var.sqrt();

    Some((n, clean_n, clean_mean, clean_std, -clean_mean))
}

#[test]
fn test_calibration_statistical_oracle_comparison() {
    let mut rng_state: u64 = 0xCAFE_BABE_1337;
    let mut next_u32 = || -> u32 {
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rng_state >> 32) as u32
    };

    // Run 50 random calibration experiments and compare with oracle
    for exp in 0..50 {
        let count = 10 + (next_u32() % 30) as usize; // 10 to 39 taps
        let mut tap_errors = Vec::with_capacity(count);
        let base_offset = (next_u32() % 60) as f64 - 30.0; // -30ms to +30ms

        for i in 0..count {
            if i % 8 == 0 {
                // Outlier (+100ms to +300ms or -100ms to -300ms)
                let sign = if next_u32() % 2 == 0 { 1.0 } else { -1.0 };
                let outlier_magnitude = 150.0 + (next_u32() % 150) as f64;
                tap_errors.push(base_offset + sign * outlier_magnitude);
            } else {
                // Normal tap with ±2ms jitter
                let jitter = ((next_u32() % 40) as f64 - 20.0) / 10.0;
                tap_errors.push(base_offset + jitter);
            }
        }

        let mut wizard = CalibrationWizard::new();
        for (i, &err) in tap_errors.iter().enumerate() {
            let target_beat = i as f64 * 500.0;
            wizard.record_tap(target_beat, target_beat + err);
        }

        let wizard_res = wizard.compute_calibration().expect("Must produce calibration result");
        let (exp_raw_n, exp_clean_n, exp_mean, exp_std, exp_rec) =
            oracle_calibration(&tap_errors).expect("Oracle must produce result");

        assert_eq!(wizard_res.raw_tap_count, exp_raw_n, "Exp {}: raw count mismatch", exp);
        assert_eq!(wizard_res.clean_tap_count, exp_clean_n, "Exp {}: clean count mismatch", exp);
        assert_approx!(wizard_res.mean_offset_ms, exp_mean, 1e-6);
        assert_approx!(wizard_res.std_dev_ms, exp_std, 1e-6);
        assert_approx!(wizard_res.recommended_global_offset_ms, exp_rec, 1e-6);
    }
}

#[test]
fn test_calibration_zero_variance_uniform_taps() {
    let mut wizard = CalibrationWizard::new();
    // 10 taps with exact +25.0ms offset (zero variance)
    for i in 0..10 {
        let beat = i as f64 * 500.0;
        wizard.record_tap(beat, beat + 25.0);
    }

    let res = wizard.compute_calibration().expect("Must succeed on uniform taps");
    assert_eq!(res.raw_tap_count, 10);
    assert_eq!(res.clean_tap_count, 10, "All uniform taps must be retained");
    assert_eq!(res.mean_offset_ms, 25.0);
    assert_eq!(res.std_dev_ms, 0.0);
    assert_eq!(res.recommended_global_offset_ms, -25.0);

    // Standalone helper check
    let raw_offsets = vec![25.0; 10];
    assert_eq!(calculate_calibration_offset(&raw_offsets), 25.0);
}

#[test]
fn test_calibration_bilateral_and_asymmetric_extreme_outliers() {
    let mut wizard = CalibrationWizard::new();

    // 20 normal taps around +12.0ms (jitter ±0.2ms)
    for i in 0..20 {
        let beat = i as f64 * 500.0;
        let jitter = if i % 2 == 0 { 0.2 } else { -0.2 };
        wizard.record_tap(beat, beat + 12.0 + jitter);
    }

    // 2 extreme negative outliers (-250ms, -300ms)
    wizard.record_tap(10000.0, 10000.0 - 250.0);
    wizard.record_tap(10500.0, 10500.0 - 300.0);

    // 2 extreme positive outliers (+350ms, +400ms)
    wizard.record_tap(11000.0, 11000.0 + 350.0);
    wizard.record_tap(11500.0, 11500.0 + 400.0);

    let res = wizard.compute_calibration().expect("Calibration must succeed");
    assert_eq!(res.raw_tap_count, 24);
    assert_eq!(res.clean_tap_count, 20, "All 4 extreme bilateral outliers must be filtered out");
    assert_approx!(res.mean_offset_ms, 12.0, 0.1);
    assert_approx!(res.recommended_global_offset_ms, -12.0, 0.1);
}

#[test]
fn test_calibration_sample_size_thresholds_and_safety() {
    let mut wizard = CalibrationWizard::new();

    // n = 0
    assert_eq!(wizard.compute_calibration(), None);
    assert_eq!(calculate_calibration_offset(&[]), 0.0);

    // n = 1
    wizard.record_tap(0.0, 10.0);
    assert_eq!(wizard.compute_calibration(), None);

    // n = 2
    wizard.record_tap(500.0, 510.0);
    assert_eq!(wizard.compute_calibration(), None);

    // n = 3
    wizard.record_tap(1000.0, 1010.0);
    assert_eq!(wizard.compute_calibration(), None);

    // n = 4 (minimum threshold)
    wizard.record_tap(1500.0, 1510.0);
    let res = wizard.compute_calibration();
    assert!(res.is_some(), "Must succeed at minimum threshold n = 4");
    assert_eq!(res.unwrap().raw_tap_count, 4);

    // Reset wizard
    wizard.reset();
    assert_eq!(wizard.taps.len(), 0);
    assert_eq!(wizard.compute_calibration(), None);
}

#[test]
fn test_settings_screen_key_rebind_model() {
    let config = SettingsConfig::default();
    assert!(config.validate_keys());

    let mut screen = SettingsScreen::new(config);

    // Start rebind for 4K lane 0
    screen.start_key_rebind("4K", 0);
    assert_eq!(screen.awaiting_key_rebind, Some(("4K".to_string(), 0)));

    // Apply new key "A"
    let success = screen.apply_key_rebind("a");
    assert!(success);
    assert_eq!(screen.config.key_bindings_4k[0], "A");
    assert_eq!(screen.awaiting_key_rebind, None);
    assert!(screen.config.validate_keys());

    // Start rebind for 7K lane 3 (center key)
    screen.start_key_rebind("7K", 3);
    assert!(screen.apply_key_rebind("B"));
    assert_eq!(screen.config.key_bindings_7k[3], "B");

    // Out of bound rebind attempts
    screen.start_key_rebind("4K", 99);
    assert!(!screen.apply_key_rebind("Z"));
}

// ============================================================================
// 5. BINARY SEARCH VIEWPORT CULLING & HIGHWAY GEOMETRY ($O(\log N)$)
// ============================================================================

#[test]
fn test_cull_visible_notes_100k_notes_o_log_n_performance() {
    // Generate 100,000 notes spaced chronologically across 1,000,000ms
    let total_notes = 100_000;
    let mut notes = Vec::with_capacity(total_notes);
    for i in 0..total_notes {
        notes.push(Note {
            id: i as u64,
            lane: (i % 4) as u32,
            time_ms: i as f64 * 10.0, // 0.0ms, 10.0ms, 20.0ms, ...
            note_type: NoteType::Tap,
            sound_effect: None,
        });
    }

    // Query viewport window at current_time = 500,000.0ms, visible_window_ms = 2000.0ms
    // Window: [500,000 - 200ms .. 500,000 + 2000ms] = [499,800ms .. 502,000ms]
    let start_instant = std::time::Instant::now();
    let visible = cull_visible_notes(&notes, 500000.0, 2000.0);
    let elapsed = start_instant.elapsed();

    // Verify sub-millisecond execution time (binary search O(log N))
    assert!(
        elapsed.as_millis() < 5,
        "100,000 notes culling took too long: {:?} (expected <5ms for O(log N))",
        elapsed
    );

    // Expected notes: time_ms in [499,800 .. 502,000] -> indices 49,980 .. 50,200 (221 notes)
    assert_eq!(visible.len(), 221);
    assert_eq!(visible[0].time_ms, 499800.0);
    assert_eq!(visible.last().unwrap().time_ms, 502000.0);

    // All culled notes must be strictly within the visible boundaries
    for n in visible {
        assert!(n.time_ms >= 499800.0 && n.time_ms <= 502000.0);
    }
}

#[test]
fn test_cull_visible_notes_hold_notes_spanning_across_window() {
    let notes = vec![
        // Note 0: Tap at 500ms (too early)
        Note { id: 0, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None },
        // Note 1: Long Hold starting at 1000ms, duration 4000ms (end_time_ms = 5000ms)
        // Spans across window [2800ms .. 5000ms]!
        Note { id: 1, lane: 1, time_ms: 1000.0, note_type: NoteType::Hold { duration_ms: 4000.0 }, sound_effect: None },
        // Note 2: Tap at 3000ms (inside window)
        Note { id: 2, lane: 2, time_ms: 3000.0, note_type: NoteType::Tap, sound_effect: None },
        // Note 3: Tap at 4500ms (inside window)
        Note { id: 3, lane: 3, time_ms: 4500.0, note_type: NoteType::Tap, sound_effect: None },
        // Note 4: Tap at 6000ms (too late)
        Note { id: 4, lane: 0, time_ms: 6000.0, note_type: NoteType::Tap, sound_effect: None },
    ];

    // Current time = 3000.0ms, visible_window = 1500.0ms
    // Window: [3000 - 200 .. 3000 + 1500] = [2800.0ms .. 4500.0ms]
    let visible = cull_visible_notes(&notes, 3000.0, 1500.0);

    // Note 1 (Hold spanning across), Note 2, and Note 3 should be visible
    let visible_ids: HashSet<u64> = visible.iter().map(|n| n.id).collect();
    assert!(visible_ids.contains(&1), "Hold note spanning across window must be visible");
    assert!(visible_ids.contains(&2), "Note at 3000ms must be visible");
    assert!(visible_ids.contains(&3), "Note at 4500ms must be visible");
    assert!(!visible_ids.contains(&0), "Note at 500ms must be culled");
    assert!(!visible_ids.contains(&4), "Note at 6000ms must be culled");
}

#[test]
fn test_cull_visible_notes_hold_remains_visible_after_subsequent_tap_passes() {
    // Mirrors Wedding March chart_4k.json around id 29 (Hold) and id 30 (Tap),
    // where end_time_ms() is non-monotonic relative to time_ms ordering.
    let notes = vec![
        Note {
            id: 27,
            lane: 0,
            time_ms: 105.078125,
            note_type: NoteType::Hold { duration_ms: 1411.764705882353 },
            sound_effect: None,
        },
        Note {
            id: 29,
            lane: 3,
            time_ms: 1516.842830882353,
            note_type: NoteType::Hold { duration_ms: 1411.764705882353 },
            sound_effect: None,
        },
        Note {
            id: 30,
            lane: 1,
            time_ms: 2222.7251838235293,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        Note {
            id: 31,
            lane: 2,
            time_ms: 2928.607536764706,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        Note {
            id: 32,
            lane: 0,
            time_ms: 2928.607536764706,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        Note {
            id: 33,
            lane: 1,
            time_ms: 3634.4898897058824,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
    ];

    // After id 30 (2222.73ms) has passed the -200ms culling tail (current_time > 2422.73ms),
    // id 29 (ends at 2928.61ms) must still remain visible until 2928.61 + 200ms.
    for &t in &[2450.0, 2600.0, 2900.0, 3100.0] {
        let visible = cull_visible_notes(&notes, t, 1500.0);
        let visible_ids: HashSet<u64> = visible.iter().map(|n| n.id).collect();
        assert!(
            visible_ids.contains(&29),
            "Hold note 29 must remain visible at t={}ms even after tap note 30 passed",
            t
        );
        assert!(
            !visible_ids.contains(&30),
            "Passed tap note 30 should be culled at t={}ms",
            t
        );
    }

    // Once past id 29's end_time_ms + 200ms (~3128.61ms), id 29 should be culled.
    let visible_after = cull_visible_notes(&notes, 3200.0, 1500.0);
    let visible_ids_after: HashSet<u64> = visible_after.iter().map(|n| n.id).collect();
    assert!(
        !visible_ids_after.contains(&29),
        "Hold note 29 should be culled after its tail passes the culling window"
    );
}

#[test]
fn test_cull_visible_notes_boundary_and_empty_edge_cases() {
    // 1. Empty notes slice
    let empty_notes: Vec<Note> = Vec::new();
    assert_eq!(cull_visible_notes(&empty_notes, 1000.0, 2000.0).len(), 0);

    // 2. Single note chart
    let single_note = vec![Note {
        id: 42,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    }];

    // Window: [0..1000] at current_time = 200, window = 800 (start=0, end=1000)
    let vis_exact = cull_visible_notes(&single_note, 200.0, 800.0);
    assert_eq!(vis_exact.len(), 1);

    // Window before note: current_time = 0, window = 500 (end = 500 < 1000)
    let vis_before = cull_visible_notes(&single_note, 0.0, 500.0);
    assert_eq!(vis_before.len(), 0);

    // Window after note: current_time = 2000, window = 500 (start = 1800 > 1000)
    let vis_after = cull_visible_notes(&single_note, 2000.0, 500.0);
    assert_eq!(vis_after.len(), 0);
}

#[test]
fn test_highway_coordinate_projections_and_clamping() {
    let receptor_y = 600.0;
    let scroll_speed = 1.5; // effective speed

    // 1. Note exactly at current time -> y must equal receptor_y
    let y_now = calculate_note_y(1000.0, 1000.0, receptor_y, scroll_speed);
    assert_eq!(y_now, receptor_y);

    // 2. Note in future (time_ms = 1200ms, current_time = 1000ms, dt = +200ms)
    // y = 600 - (200 * 1.5) = 600 - 300 = 300.0 (above receptor)
    let y_future = calculate_note_y(1200.0, 1000.0, receptor_y, scroll_speed);
    assert_eq!(y_future, 300.0);

    // 3. Note in past (time_ms = 800ms, current_time = 1000ms, dt = -200ms)
    // y = 600 - (-200 * 1.5) = 600 + 300 = 900.0 (below receptor)
    let y_past = calculate_note_y(800.0, 1000.0, receptor_y, scroll_speed);
    assert_eq!(y_past, 900.0);

    // 4. HighwayLayout 4K & 7K geometry
    let layout_4k = HighwayLayout::new_4k(600.0, 800.0, 2.0);
    assert_eq!(layout_4k.lane_count, 4);
    assert_eq!(layout_4k.total_width(), 320.0); // 4 * 80px
    assert_eq!(layout_4k.effective_scroll_speed(), 2.0); // 1.0 * 2.0
    assert_eq!(layout_4k.lane_x(0, 100.0), 100.0);
    assert_eq!(layout_4k.lane_x(3, 100.0), 340.0);

    let layout_7k = HighwayLayout::new_7k(600.0, 800.0, 1.5);
    assert_eq!(layout_7k.lane_count, 7);
    assert_eq!(layout_7k.total_width(), 420.0); // 7 * 60px
    assert_eq!(layout_7k.effective_scroll_speed(), 1.5);

    // 5. Hold note prepare clamping while held
    let hold_note = Note {
        id: 1,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 2000.0 },
        sound_effect: None,
    };

    // Current time at 1500ms, note is held -> head_y must clamp to receptor_y
    let hold_render = layout_4k.prepare_hold_note(&hold_note, 1500.0, 0.0, true, 0.25);
    assert_eq!(hold_render.head_y, 600.0, "Held note head must be clamped to receptor_y");
    // tail is at 3000ms: y = 600 - ((3000 - 1500) * 2.0) = 600 - 3000 = -2400.0
    assert_eq!(hold_render.tail_y, -2400.0);

    // If not held and in the future:
    let hold_render_future = layout_4k.prepare_hold_note(&hold_note, 500.0, 0.0, false, 0.0);
    // head is at 1000ms: y = 600 - ((1000 - 500) * 2.0) = 600 - 1000 = -400.0
    assert_eq!(hold_render_future.head_y, -400.0);
}

#[test]
fn test_judgment_splash_animation_decay() {
    let mut splash = JudgmentSplashAnimation::new(Judgment::Marvelous, 5.0, 0, 1000.0);
    assert_eq!(splash.alpha, 1.0);
    assert_eq!(splash.scale, 1.2);

    // At 1150ms (halfway, elapsed = 150ms / 300ms = 0.5)
    let active = splash.update(1150.0);
    assert!(active);
    assert_approx!(splash.alpha, 0.5, 1e-4);
    assert_approx!(splash.scale, 1.1, 1e-4);

    // At 1300ms (completed, elapsed = 300ms)
    let finished = splash.update(1300.0);
    assert!(!finished);
    assert_eq!(splash.alpha, 0.0);
}

// ============================================================================
// 6. AUDIO WAVEFORM TRACK SLICING & CORNER CASES
// ============================================================================

#[test]
fn test_waveform_track_slicing_and_corner_cases() {
    use emmg::audio::buffer::AudioBuffer;
    use emmg::editor::waveform::WaveformTrack;

    // 1. Empty waveform track
    let empty_track = WaveformTrack::new();
    assert!(empty_track.is_empty());
    assert_eq!(empty_track.bins_in_range(0.0, 1000.0).len(), 0);
    assert_eq!(empty_track.bin_at(500.0), None);

    // 2. Generate waveform from 2000ms sine buffer with 10ms bins (200 bins)
    let buffer = AudioBuffer::generate_sine(440.0, 2000.0, 44100, 0.8);
    let track = WaveformTrack::from_audio_buffer(&buffer, 10.0);
    assert!(!track.is_empty());

    let data = track.data.as_ref().unwrap();
    assert_eq!(data.bins.len(), 200);
    assert_approx!(data.bin_duration_ms, 10.0, 1e-4);

    // All bins should have valid min/max in [-1.0, 1.0] and positive rms
    for bin in &data.bins {
        assert!(bin.min_l >= -1.0 && bin.min_l <= 1.0);
        assert!(bin.max_l >= -1.0 && bin.max_l <= 1.0);
        assert!(bin.min_r >= -1.0 && bin.min_r <= 1.0);
        assert!(bin.max_r >= -1.0 && bin.max_r <= 1.0);
        assert!(bin.min_l <= bin.max_l);
        assert!(bin.min_r <= bin.max_r);
        assert!(bin.peak >= 0.0 && bin.peak <= 1.0);
        assert!(bin.rms >= 0.0 && bin.rms <= 1.0);
    }

    // 3. Normal range query: [500.0 .. 1000.0] -> 50 bins (indices 50..100)
    let slice_normal = track.bins_in_range(500.0, 1000.0);
    assert_eq!(slice_normal.len(), 50);

    // 4. Inverted range: start_ms >= end_ms -> empty slice
    assert_eq!(track.bins_in_range(1000.0, 500.0).len(), 0);
    assert_eq!(track.bins_in_range(500.0, 500.0).len(), 0);

    // 5. Negative start range: [-500.0 .. 200.0] -> clamped to [0.0 .. 200.0] = 20 bins
    let slice_neg = track.bins_in_range(-500.0, 200.0);
    assert_eq!(slice_neg.len(), 20);

    // 6. Range beyond buffer duration: [1800.0 .. 5000.0] -> clamped to [180..200] = 20 bins
    let slice_overflow = track.bins_in_range(1800.0, 5000.0);
    assert_eq!(slice_overflow.len(), 20);

    // 7. Range completely beyond buffer: [3000.0 .. 4000.0] -> empty slice
    let slice_far = track.bins_in_range(3000.0, 4000.0);
    assert_eq!(slice_far.len(), 0);

    // 8. bin_at queries
    assert!(track.bin_at(-10.0).is_none());
    assert!(track.bin_at(0.0).is_some());
    assert!(track.bin_at(1999.0).is_some());
    assert!(track.bin_at(2001.0).is_none());
}

// ============================================================================
// 7. SETTINGS KEY CONFLICT & MALFORMED REBIND VALIDATION
// ============================================================================

#[test]
fn test_settings_key_conflict_and_validation() {
    let mut config = SettingsConfig::default();
    assert!(config.validate_keys());

    // Duplicate key in 4K: ["D", "D", "J", "K"] -> invalid
    config.key_bindings_4k[1] = "D".to_string();
    assert!(!config.validate_keys(), "Duplicate key in 4K must fail validation");

    // Fix 4K, duplicate key in 7K -> invalid
    config.key_bindings_4k[1] = "F".to_string();
    assert!(config.validate_keys());

    config.key_bindings_7k[0] = "D".to_string(); // Lane 0 = "D", Lane 1 = "D"
    assert!(!config.validate_keys(), "Duplicate key in 7K must fail validation");

    // SettingsScreen auto-uppercases lowercase inputs
    let mut screen = SettingsScreen::new(SettingsConfig::default());
    screen.start_key_rebind("4K", 0);
    assert!(screen.apply_key_rebind("z"));
    assert_eq!(screen.config.key_bindings_4k[0], "Z");
}

// ============================================================================
// 8. EDITOR SAVE/LOAD AND CORRUPTED FILE RECOVERY
// ============================================================================

#[test]
fn test_editor_save_load_and_corrupted_file_handling() {
    use tempfile::tempdir;

    let temp_dir = tempdir().expect("Failed to create temporary directory");
    let chart_path = temp_dir.path().join("test_editor_save.json");

    let original_chart = ChartBuilder::new_4k("Save Load Chart", 145.0)
        .add_timing_point(10000.0, 200.0, (3, 4), 1.3)
        .add_tap(0, 1000.0)
        .add_hold(1, 2000.0, 1500.0)
        .add_tap(2, 4000.0)
        .add_tap(3, 5000.0)
        .build();

    let editor = EditorModel::new(original_chart.clone());

    // 1. Save chart to disk
    editor.save_to_file(&chart_path).expect("Failed to save chart to disk");
    assert!(chart_path.exists());

    // 2. Load chart back from disk
    let loaded_editor = EditorModel::load_from_file(&chart_path).expect("Failed to load chart from disk");
    assert_eq!(loaded_editor.chart, original_chart);
    assert_eq!(loaded_editor.chart.metadata.title, "Save Load Chart");
    assert_eq!(loaded_editor.chart.notes.len(), 4);
    assert_eq!(loaded_editor.chart.timing_points.len(), 2);

    // 3. Try to load non-existent file -> returns error
    let missing_path = temp_dir.path().join("non_existent_chart.json");
    assert!(EditorModel::load_from_file(&missing_path).is_err());

    // 4. Try to load corrupted JSON file -> returns error
    let corrupt_path = temp_dir.path().join("corrupted_chart.json");
    std::fs::write(&corrupt_path, b"{ \"metadata\": { invalid json ...").unwrap();
    assert!(EditorModel::load_from_file(&corrupt_path).is_err());

    // 5. Try to load semantically invalid chart (e.g. negative BPM) -> returns error
    let mut invalid_chart = original_chart.clone();
    invalid_chart.metadata.bpm = -50.0;
    let invalid_path = temp_dir.path().join("invalid_bpm_chart.json");
    std::fs::write(&invalid_path, serde_json::to_string(&invalid_chart).unwrap()).unwrap();
    assert!(EditorModel::load_from_file(&invalid_path).is_err());
}
