//! Property-based invariant tests for EMMG core and editor domains.
//!
//! Covers four invariant domains using `proptest` (default 256 cases per property):
//! 1. Timing conversion reversibility & strict monotonicity (`TimingMap`)
//! 2. Judgment evaluation symmetry & `ScoreTracker` bounds
//! 3. Arbitrary editor command sequence undo/redo state restoration
//! 4. Chart validation acceptance of valid 4K/7K charts and rejection of injected violations

use emmg::core::chart::{Chart, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect};
use emmg::core::judgment::{evaluate_hit, Judgment, JudgmentEngine, TimingWindows};
use emmg::core::scoring::{ClearBadge, Grade, ScoreTracker};
use emmg::core::timing::{TimingMap, TimingPoint};
use emmg::editor::command::{
    AddNoteCommand, AddTimingPointCommand, DeleteNoteCommand, MoveNoteCommand, ResizeHoldCommand,
};
use emmg::editor::state::EditorState;
use proptest::prelude::*;

// ============================================================================
// Shared Generators / Strategies
// ============================================================================

/// Generates a strictly chronologically increasing list of valid `TimingPoint`s.
fn timing_points_strategy(min_len: usize, max_len: usize) -> impl Strategy<Value = Vec<TimingPoint>> {
    (
        -5_000.0f64..5_000.0,
        prop::collection::vec(
            (
                10.0f64..30_000.0, // Positive delta_ms from previous point
                20.0f64..999.0,    // Positive finite BPM
                1u32..=12,         // Time signature numerator
                prop_oneof![Just(2u32), Just(4u32), Just(8u32), Just(16u32)],
                0.1f64..10.0,      // Scroll speed
            ),
            min_len..=max_len,
        ),
    )
        .prop_map(|(start_ms, specs)| {
            let mut points = Vec::with_capacity(specs.len());
            let mut current_ms = start_ms;
            for (idx, (delta_ms, bpm, num, den, scroll_speed)) in specs.into_iter().enumerate() {
                if idx > 0 {
                    current_ms += delta_ms;
                }
                points.push(TimingPoint {
                    time_ms: current_ms,
                    bpm,
                    time_signature: (num, den),
                    scroll_speed,
                });
            }
            points
        })
}

/// Generates a `Judgment` variant uniformly.
fn judgment_strategy() -> impl Strategy<Value = Judgment> {
    prop_oneof![
        Just(Judgment::Marvelous),
        Just(Judgment::Great),
        Just(Judgment::Good),
        Just(Judgment::Bad),
        Just(Judgment::Miss),
    ]
}

/// Builds default valid `SongMetadata` for the given mode and BPM.
fn make_metadata(mode: &str, bpm: f64) -> SongMetadata {
    SongMetadata {
        title: "Proptest Song".to_string(),
        artist: "Proptest Artist".to_string(),
        charter: "Proptest Charter".to_string(),
        source: None,
        bpm,
        audio_file: "audio.wav".to_string(),
        jacket_file: "jacket.png".to_string(),
        preview_start_ms: 0.0,
        preview_duration_ms: 10_000.0,
        song_offset_ms: 0.0,
        difficulty_name: "Normal".to_string(),
        difficulty_level: 8,
        mode: mode.to_string(),
    }
}

/// Descriptor for generating a single valid non-overlapping note in a lane.
#[derive(Debug, Clone)]
struct NoteSpec {
    gap_ms: f64,
    is_hold: bool,
    hold_duration_ms: f64,
    sound_volume: Option<f32>,
}

fn note_spec_strategy() -> impl Strategy<Value = NoteSpec> {
    (
        1.0f64..1_500.0,
        any::<bool>(),
        0.0f64..2_000.0,
        prop::option::of(0.0f32..=1.0),
    )
        .prop_map(
            |(gap_ms, is_hold, hold_duration_ms, sound_volume)| NoteSpec {
                gap_ms,
                is_hold,
                hold_duration_ms,
                sound_volume,
            },
        )
}

/// Generates a structurally and semantically valid 4K or 7K `Chart`.
fn valid_chart_strategy(
    min_timing_points: usize,
    min_notes_per_first_lane: usize,
) -> impl Strategy<Value = Chart> {
    (
        any::<bool>(),
        timing_points_strategy(min_timing_points, 6),
        prop::collection::vec(note_spec_strategy(), min_notes_per_first_lane..=8),
        prop::collection::vec(prop::collection::vec(note_spec_strategy(), 0..=6), 6),
    )
        .prop_map(|(is_7k, timing_points, lane0_specs, other_lane_specs)| {
            let mode = if is_7k { "7K" } else { "4K" };
            let lane_count = if is_7k { 7usize } else { 4usize };
            let base_bpm = timing_points[0].bpm;

            let mut notes = Vec::new();
            let mut next_id = 1u64;

            for lane in 0..lane_count {
                let specs = if lane == 0 {
                    &lane0_specs
                } else {
                    &other_lane_specs[lane - 1]
                };

                let mut cursor_ms = 0.0f64;
                for spec in specs {
                    cursor_ms += spec.gap_ms;
                    let note_type = if spec.is_hold {
                        NoteType::Hold {
                            duration_ms: spec.hold_duration_ms,
                        }
                    } else {
                        NoteType::Tap
                    };
                    let sound_effect = spec.sound_volume.map(|volume| SoundEffect {
                        sample: "hit.wav".to_string(),
                        volume,
                    });
                    let note = Note {
                        id: next_id,
                        lane: lane as u32,
                        time_ms: cursor_ms,
                        note_type,
                        sound_effect,
                    };
                    next_id += 1;
                    cursor_ms = note.end_time_ms();
                    notes.push(note);
                }
            }

            Chart {
                schema_version: "1.0.0".to_string(),
                metadata: make_metadata(mode, base_bpm),
                timing_points,
                notes,
            }
        })
}

/// Abstract editor action generated by proptest and lowered to a valid `EditorCommand`.
#[derive(Debug, Clone)]
enum EditorAction {
    AddNote {
        lane: u32,
        time_slot: u32,
        is_hold: bool,
        hold_duration_slots: u32,
    },
    MoveNote {
        note_pick: usize,
        new_lane: u32,
        new_time_slot: u32,
    },
    ResizeHold {
        note_pick: usize,
        new_duration_slots: u32,
    },
    DeleteNote {
        note_pick: usize,
    },
    AddTimingPoint {
        time_slot: u32,
        bpm: f64,
    },
}

fn editor_action_strategy() -> impl Strategy<Value = EditorAction> {
    prop_oneof![
        (0u32..4, 1u32..500, any::<bool>(), 1u32..20).prop_map(
            |(lane, time_slot, is_hold, hold_duration_slots)| EditorAction::AddNote {
                lane,
                time_slot,
                is_hold,
                hold_duration_slots,
            }
        ),
        (0usize..64, 0u32..4, 1u32..500).prop_map(|(note_pick, new_lane, new_time_slot)| {
            EditorAction::MoveNote {
                note_pick,
                new_lane,
                new_time_slot,
            }
        }),
        (0usize..64, 1u32..20).prop_map(|(note_pick, new_duration_slots)| {
            EditorAction::ResizeHold {
                note_pick,
                new_duration_slots,
            }
        }),
        (0usize..64).prop_map(|note_pick| EditorAction::DeleteNote { note_pick }),
        (1u32..500, 40.0f64..300.0).prop_map(|(time_slot, bpm)| EditorAction::AddTimingPoint {
            time_slot,
            bpm,
        }),
    ]
}

// ============================================================================
// Domain 1: Timing Conversion Reversibility & Monotonicity
// ============================================================================

proptest! {
    #[test]
    fn prop_timing_map_single_and_multi_bpm_monotonicity(
        timing_points in timing_points_strategy(1, 10),
        b1 in -500.0f64..5_000.0,
        delta_b in 1e-4f64..500.0,
        t1 in -20_000.0f64..200_000.0,
        delta_t in 1e-3f64..20_000.0,
    ) {
        let map = TimingMap::new(&timing_points);

        let b2 = b1 + delta_b;
        let ms1 = map.beat_to_ms(b1);
        let ms2 = map.beat_to_ms(b2);
        prop_assert!(
            ms1.is_finite() && ms2.is_finite(),
            "beat_to_ms returned non-finite value: ms1={ms1}, ms2={ms2}"
        );
        prop_assert!(
            ms2 > ms1,
            "beat_to_ms must be strictly increasing: b1={b1} -> {ms1}, b2={b2} -> {ms2}"
        );

        let t2 = t1 + delta_t;
        let beat1 = map.ms_to_beat(t1);
        let beat2 = map.ms_to_beat(t2);
        prop_assert!(
            beat1.is_finite() && beat2.is_finite(),
            "ms_to_beat returned non-finite value: beat1={beat1}, beat2={beat2}"
        );
        prop_assert!(
            beat2 > beat1,
            "ms_to_beat must be strictly increasing: t1={t1} -> {beat1}, t2={t2} -> {beat2}"
        );
    }

    #[test]
    fn prop_timing_map_roundtrip_reversibility(
        timing_points in timing_points_strategy(1, 10),
        beat in -500.0f64..5_000.0,
        time_ms in -20_000.0f64..200_000.0,
    ) {
        let map = TimingMap::new(&timing_points);

        // beat -> ms -> beat roundtrip
        let computed_ms = map.beat_to_ms(beat);
        let roundtrip_beat = map.ms_to_beat(computed_ms);
        let beat_tol = 1e-6 * (1.0 + beat.abs());
        prop_assert!(
            (beat - roundtrip_beat).abs() <= beat_tol,
            "ms_to_beat(beat_to_ms({beat})) = {roundtrip_beat} (via {computed_ms}ms), tol={beat_tol}"
        );

        // ms -> beat -> ms roundtrip
        let computed_beat = map.ms_to_beat(time_ms);
        let roundtrip_ms = map.beat_to_ms(computed_beat);
        let ms_tol = 1e-5 * (1.0 + time_ms.abs());
        prop_assert!(
            (time_ms - roundtrip_ms).abs() <= ms_tol,
            "beat_to_ms(ms_to_beat({time_ms})) = {roundtrip_ms} (via {computed_beat} beats), tol={ms_tol}"
        );
    }
}

// ============================================================================
// Domain 2: Judgment Symmetry & Scoring Bounds
// ============================================================================

proptest! {
    #[test]
    fn prop_standard_timing_windows_symmetric_and_monotonic(
        delta in 0.0f64..1_000.0,
        extra in 0.0f64..500.0,
    ) {
        let windows = TimingWindows::standard();
        prop_assert!(windows.is_valid());
        let engine = JudgmentEngine::new(windows);

        let early = engine.evaluate_offset(-delta);
        let late = engine.evaluate_offset(delta);
        prop_assert_eq!(
            early,
            late,
            "Judgment evaluation must be symmetric for delta={}",
            delta
        );
        prop_assert_eq!(evaluate_hit(-delta), evaluate_hit(delta));
        prop_assert_eq!(evaluate_hit(delta), late);

        // Larger absolute timing deviation can never yield a strictly better judgment.
        let worse = engine.evaluate_offset(delta + extra);
        prop_assert!(
            late <= worse,
            "Expected judgment at {delta}ms ({late:?}) to be <= judgment at {}ms ({worse:?})",
            delta + extra
        );
    }

    #[test]
    fn prop_score_tracker_bounds_for_arbitrary_judgments(
        judgments in prop::collection::vec(judgment_strategy(), 1..=500),
    ) {
        let total_notes = judgments.len() as u32;
        let mut tracker = ScoreTracker::new(total_notes);

        for judgment in &judgments {
            tracker.record_judgment_type(*judgment);

            let score = tracker.current_score();
            let acc = tracker.accuracy_percentage();
            let cur_combo = tracker.current_combo();
            let max_combo = tracker.max_combo();

            prop_assert!(score <= 1_000_000, "score exceeded 1_000_000: {score}");
            prop_assert!(
                acc.is_finite() && (0.0..=100.0).contains(&acc),
                "accuracy out of [0.0, 100.0]: {acc}"
            );
            prop_assert!(
                max_combo <= total_notes,
                "max_combo ({max_combo}) exceeded total_notes ({total_notes})"
            );
            prop_assert!(
                cur_combo <= max_combo,
                "current_combo ({cur_combo}) exceeded max_combo ({max_combo})"
            );
        }

        let summary = tracker.summary();
        prop_assert_eq!(
            summary.marvelous_count
                + summary.great_count
                + summary.good_count
                + summary.bad_count
                + summary.miss_count,
            total_notes
        );
        prop_assert!(summary.score <= 1_000_000);
        prop_assert!((0.0..=100.0).contains(&summary.accuracy));
        prop_assert!(summary.max_combo <= total_notes);
    }

    #[test]
    fn prop_score_tracker_all_marvelous_yields_perfect_score(
        total_notes in 1u32..=1_000,
    ) {
        let mut tracker = ScoreTracker::new(total_notes);
        for _ in 0..total_notes {
            tracker.record_judgment_type(Judgment::Marvelous);
        }

        prop_assert_eq!(tracker.current_score(), 1_000_000);
        prop_assert!((tracker.accuracy_percentage() - 100.0).abs() < 1e-12);
        prop_assert_eq!(tracker.final_grade(), Grade::SS);
        prop_assert_eq!(tracker.clear_badge(), ClearBadge::AllMarvelous);
        prop_assert_eq!(tracker.current_combo(), total_notes);
        prop_assert_eq!(tracker.max_combo(), total_notes);
    }
}

// ============================================================================
// Domain 3: Undo/Redo Arbitrary Command Sequence Restoration
// ============================================================================

/// Returns true if no existing note in `chart` has the exact same timestamp `time_ms`.
/// Keeping timestamps distinct guarantees `sort_by(time_ms)` in editor commands has a
/// unique canonical ordering across undo/redo cycles.
fn timestamp_is_distinct(chart: &Chart, time_ms: f64, ignore_note_id: Option<u64>) -> bool {
    chart
        .notes
        .iter()
        .all(|n| Some(n.id) == ignore_note_id || (n.time_ms - time_ms).abs() > 1e-6)
}

proptest! {
    #[test]
    fn prop_editor_undo_redo_arbitrary_command_sequence_restores_exact_chart(
        actions in prop::collection::vec(editor_action_strategy(), 1..=40),
    ) {
        let initial_chart = Chart {
            schema_version: "1.0.0".to_string(),
            metadata: make_metadata("4K", 120.0),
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
                    time_ms: 500.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                },
                Note {
                    id: 2,
                    lane: 1,
                    time_ms: 1_000.0,
                    note_type: NoteType::Hold { duration_ms: 500.0 },
                    sound_effect: None,
                },
            ],
        };
        prop_assert!(initial_chart.validate().is_ok());

        let mut state = EditorState::new(initial_chart.clone());
        let mut next_note_id = 100u64;
        let mut executed_count = 0usize;

        for action in actions {
            match action {
                EditorAction::AddNote {
                    lane,
                    time_slot,
                    is_hold,
                    hold_duration_slots,
                } => {
                    // Use 250ms slots to keep timestamps clean and well-separated.
                    let start_ms = f64::from(time_slot) * 250.0;
                    let duration_ms = if is_hold {
                        f64::from(hold_duration_slots) * 100.0
                    } else {
                        0.0
                    };
                    if state.can_place_note(lane, start_ms, duration_ms, None)
                        && timestamp_is_distinct(&state.chart, start_ms, None)
                    {
                        let note = Note {
                            id: next_note_id,
                            lane,
                            time_ms: start_ms,
                            note_type: if is_hold {
                                NoteType::Hold { duration_ms }
                            } else {
                                NoteType::Tap
                            },
                            sound_effect: None,
                        };
                        next_note_id += 1;
                        state.execute_command(Box::new(AddNoteCommand::new(note)));
                        executed_count += 1;
                    }
                }
                EditorAction::MoveNote {
                    note_pick,
                    new_lane,
                    new_time_slot,
                } => {
                    if !state.chart.notes.is_empty() {
                        let idx = note_pick % state.chart.notes.len();
                        let target = state.chart.notes[idx].clone();
                        let new_time_ms = f64::from(new_time_slot) * 250.0;
                        let dur = target.duration_ms();
                        if state.can_place_note(new_lane, new_time_ms, dur, Some(target.id))
                            && timestamp_is_distinct(&state.chart, new_time_ms, Some(target.id))
                        {
                            state.execute_command(Box::new(MoveNoteCommand::new(
                                target.id,
                                target.lane,
                                new_lane,
                                target.time_ms,
                                new_time_ms,
                            )));
                            executed_count += 1;
                        }
                    }
                }
                EditorAction::ResizeHold {
                    note_pick,
                    new_duration_slots,
                } => {
                    let holds: Vec<Note> = state
                        .chart
                        .notes
                        .iter()
                        .filter(|n| n.is_hold())
                        .cloned()
                        .collect();
                    if !holds.is_empty() {
                        let target = &holds[note_pick % holds.len()];
                        let new_dur = f64::from(new_duration_slots) * 100.0;
                        if state.can_place_note(target.lane, target.time_ms, new_dur, Some(target.id))
                        {
                            state.execute_command(Box::new(ResizeHoldCommand::new(
                                target.id,
                                target.duration_ms(),
                                new_dur,
                            )));
                            executed_count += 1;
                        }
                    }
                }
                EditorAction::DeleteNote { note_pick } => {
                    if !state.chart.notes.is_empty() {
                        let idx = note_pick % state.chart.notes.len();
                        let note_id = state.chart.notes[idx].id;
                        state.execute_command(Box::new(DeleteNoteCommand::new(note_id)));
                        executed_count += 1;
                    }
                }
                EditorAction::AddTimingPoint { time_slot, bpm } => {
                    let tp_ms = f64::from(time_slot) * 500.0;
                    // Ensure strict separation from existing timing points (AddTimingPointCommand::undo
                    // removes points within 1e-4 ms).
                    let collision = state
                        .chart
                        .timing_points
                        .iter()
                        .any(|tp| (tp.time_ms - tp_ms).abs() < 1.0);
                    if !collision {
                        state.execute_command(Box::new(AddTimingPointCommand::new(TimingPoint {
                            time_ms: tp_ms,
                            bpm,
                            time_signature: (4, 4),
                            scroll_speed: 1.0,
                        })));
                        executed_count += 1;
                    }
                }
            }
        }

        prop_assert_eq!(state.undo_stack.undo_count(), executed_count);
        prop_assert!(state.chart.validate().is_ok());

        let final_chart = state.chart.clone();

        // Undo all K executed commands and verify exact restoration of initial Chart.
        for step in 0..executed_count {
            prop_assert!(
                state.undo(),
                "Expected undo step {step} of {executed_count} to succeed"
            );
        }
        prop_assert!(!state.undo(), "Undo stack should be empty after K undos");
        prop_assert_eq!(&state.chart.notes, &initial_chart.notes);
        prop_assert_eq!(&state.chart.timing_points, &initial_chart.timing_points);
        prop_assert_eq!(&state.chart, &initial_chart);

        // Redo all K commands and verify exact restoration of final Chart.
        for step in 0..executed_count {
            prop_assert!(
                state.redo(),
                "Expected redo step {step} of {executed_count} to succeed"
            );
        }
        prop_assert!(!state.redo(), "Redo stack should be empty after K redos");
        prop_assert_eq!(&state.chart.notes, &final_chart.notes);
        prop_assert_eq!(&state.chart.timing_points, &final_chart.timing_points);
        prop_assert_eq!(&state.chart, &final_chart);
    }
}

// ============================================================================
// Domain 4: Chart Validation Invariants
// ============================================================================

proptest! {
    #[test]
    fn prop_valid_4k_and_7k_charts_always_validate(
        chart in valid_chart_strategy(1, 0),
    ) {
        prop_assert!(
            chart.validate().is_ok(),
            "Validly constructed {} chart failed validation: {:?}",
            chart.metadata.mode,
            chart.validate()
        );
    }

    #[test]
    fn prop_duplicate_note_id_always_fails_validation(
        mut chart in valid_chart_strategy(1, 2),
        src_pick in 0usize..64,
        dst_offset in 1usize..64,
    ) {
        let n = chart.notes.len();
        prop_assume!(n >= 2);
        let src_idx = src_pick % n;
        let dst_idx = (src_idx + 1 + (dst_offset % (n - 1))) % n;

        let dup_id = chart.notes[src_idx].id;
        chart.notes[dst_idx].id = dup_id;

        prop_assert!(
            matches!(chart.validate(), Err(ChartValidationError::DuplicateNoteId(id)) if id == dup_id),
            "Expected DuplicateNoteId({dup_id}), got {:?}",
            chart.validate()
        );
    }

    #[test]
    fn prop_out_of_bounds_lane_always_fails_validation(
        mut chart in valid_chart_strategy(1, 1),
        note_pick in 0usize..64,
        excess_lane in 0u32..100,
    ) {
        let lane_count = if chart.metadata.mode == "7K" { 7u32 } else { 4u32 };
        let idx = note_pick % chart.notes.len();
        let bad_lane = lane_count + excess_lane;
        chart.notes[idx].lane = bad_lane;

        prop_assert!(
            matches!(
                chart.validate(),
                Err(ChartValidationError::InvalidLaneIndex { lane, .. }) if lane == bad_lane
            ),
            "Expected InvalidLaneIndex for lane {bad_lane}, got {:?}",
            chart.validate()
        );
    }

    #[test]
    fn prop_negative_hold_duration_always_fails_validation(
        mut chart in valid_chart_strategy(1, 1),
        note_pick in 0usize..64,
        neg_duration in -10_000.0f64..-1e-6,
    ) {
        let idx = note_pick % chart.notes.len();
        let note_id = chart.notes[idx].id;
        chart.notes[idx].note_type = NoteType::Hold {
            duration_ms: neg_duration,
        };

        prop_assert!(
            matches!(
                chart.validate(),
                Err(ChartValidationError::InvalidNoteDuration { note_id: id, .. }) if id == note_id
            ),
            "Expected InvalidNoteDuration for note {note_id}, got {:?}",
            chart.validate()
        );
    }

    #[test]
    fn prop_non_positive_bpm_always_fails_validation(
        chart in valid_chart_strategy(1, 0),
        tp_pick in 0usize..16,
        bad_bpm in prop_oneof![
            -1_000.0f64..=0.0,
            Just(f64::NAN),
            Just(f64::INFINITY),
            Just(f64::NEG_INFINITY),
        ],
    ) {
        // Inject into a timing point.
        let mut chart_tp = chart.clone();
        let tp_idx = tp_pick % chart_tp.timing_points.len();
        chart_tp.timing_points[tp_idx].bpm = bad_bpm;
        prop_assert!(
            matches!(chart_tp.validate(), Err(ChartValidationError::InvalidBpm(_))),
            "Expected InvalidBpm on timing point for bpm={bad_bpm}, got {:?}",
            chart_tp.validate()
        );

        // Inject into chart metadata.
        let mut chart_meta = chart;
        chart_meta.metadata.bpm = bad_bpm;
        prop_assert!(
            matches!(chart_meta.validate(), Err(ChartValidationError::InvalidBpm(_))),
            "Expected InvalidBpm on metadata for bpm={bad_bpm}, got {:?}",
            chart_meta.validate()
        );
    }

    #[test]
    fn prop_unsorted_timing_points_always_fails_validation(
        mut chart in valid_chart_strategy(2, 0),
        tp_pick in 0usize..16,
        backshift_ms in 0.0f64..10_000.0,
    ) {
        let len = chart.timing_points.len();
        prop_assume!(len >= 2);
        let idx = 1 + (tp_pick % (len - 1));
        let prev_time = chart.timing_points[idx - 1].time_ms;
        // Equal or strictly earlier timestamp violates strictly increasing order.
        chart.timing_points[idx].time_ms = prev_time - backshift_ms;

        prop_assert!(
            matches!(
                chart.validate(),
                Err(ChartValidationError::UnsortedTimingPoints { .. })
            ),
            "Expected UnsortedTimingPoints at idx {idx}, got {:?}",
            chart.validate()
        );
    }
}
