//! Black-box acceptance and workflow tests for the simplified DAW chart editor.
//!
//! Exercises `emmg::editor::*`, `emmg::ui::*`, `emmg::core::*`, and `emmg::audio::*`
//! public interfaces headlessly without touching GPUI window loops.

use approx::assert_relative_eq;
use tempfile::tempdir;

use emmg::audio::buffer::AudioBuffer;
use emmg::core::chart::{Chart, Note, NoteType, SongMetadata, SoundEffect};
use emmg::core::mode::GameState;
use emmg::core::timing::TimingPoint;
use emmg::editor::{
    BatchCommand, DeleteNoteCommand, EditorCommand, EditorState, GridDivision, MoveNoteCommand,
    TestPlayBridge, UpdateChartMetadataCommand, WaveformTrack,
};
use emmg::ui::{
    EditorLayoutMetrics, EditorScreen, EditorTool, InspectorTab, LayoutRect, TimelineViewport,
};

fn build_test_chart(mode: &str, bpm: f64) -> Chart {
    Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "DAW Workflow Song".to_string(),
            artist: "Test Artist".to_string(),
            charter: "Test Charter".to_string(),
            source: None,
            bpm,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Hard".to_string(),
            difficulty_level: 11,
            mode: mode.to_string(),
        },
        timing_points: vec![TimingPoint {
            time_ms: 0.0,
            bpm,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }],
        notes: Vec::new(),
    }
}

#[test]
fn test_daw_tool_switching_hold_drag_forward_and_backward_with_undo_redo() {
    let mut screen = EditorScreen::new(EditorState::new(build_test_chart("4K", 120.0)));
    screen.set_grid_division(GridDivision::Quarter); // 500 ms per beat at 120 BPM
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    assert_eq!(screen.active_tool, EditorTool::Select);
    assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
    assert!(!screen.editor_state.is_dirty);

    // Switch to TapNote tool and place a tap note on lane 0 at 500 ms.
    screen.active_tool = EditorTool::TapNote;
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen.end_pointer_up(x_500, lane0_y, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_eq!(screen.editor_state.chart.notes[0].lane, 0);
    assert_relative_eq!(screen.editor_state.chart.notes[0].time_ms, 500.0, epsilon = 1e-6);
    assert!(!screen.editor_state.chart.notes[0].is_hold());
    assert!(screen.editor_state.is_dirty);

    // Switch to HoldNote tool and perform a forward drag [1000 ms -> 2000 ms] on lane 1.
    screen.active_tool = EditorTool::HoldNote;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);

    screen.begin_pointer_down(x_1000, lane1_y, &metrics, false);
    screen.update_pointer_move(x_2000, lane1_y, &metrics);
    screen.end_pointer_up(x_2000, lane1_y, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 2);
    let forward_hold = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 1)
        .expect("forward hold must be created");
    assert_relative_eq!(forward_hold.time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(forward_hold.duration_ms(), 1000.0, epsilon = 1e-6);

    // Perform a backward (right-to-left) Hold drag [2500 ms -> 1500 ms] on lane 2.
    let lane2_y = metrics.lane_rects[2].y + 10.0;
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    let x_2500 = screen.viewport.time_to_x(2500.0, metrics.lanes_rect.x);

    screen.begin_pointer_down(x_2500, lane2_y, &metrics, false);
    screen.update_pointer_move(x_1500, lane2_y, &metrics);
    screen.end_pointer_up(x_1500, lane2_y, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 3);
    let backward_hold = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 2)
        .expect("backward hold must be created");
    assert_relative_eq!(backward_hold.time_ms, 1500.0, epsilon = 1e-6);
    assert_relative_eq!(backward_hold.duration_ms(), 1000.0, epsilon = 1e-6);

    // Single-click with HoldNote tool creates a minimum-interval hold on lane 3 at 3000 ms.
    let lane3_y = metrics.lane_rects[3].y + 10.0;
    let x_3000 = screen.viewport.time_to_x(3000.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_3000, lane3_y, &metrics, false);
    screen.end_pointer_up(x_3000, lane3_y, &metrics);
    let click_hold = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 3)
        .expect("single-click hold must be created");
    assert_relative_eq!(click_hold.time_ms, 3000.0, epsilon = 1e-6);
    assert_relative_eq!(click_hold.duration_ms(), 500.0, epsilon = 1e-6);

    assert!(screen.editor_state.chart.validate().is_ok());

    // Undo and redo symmetry across all 4 created notes.
    for expected_len in [3, 2, 1, 0] {
        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.notes.len(), expected_len);
    }
    assert!(!screen.editor_state.undo());

    for expected_len in [1, 2, 3, 4] {
        assert!(screen.editor_state.redo());
        assert_eq!(screen.editor_state.chart.notes.len(), expected_len);
    }
    assert!(!screen.editor_state.redo());
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn test_daw_move_nudge_resize_hold_clamping_and_overlap_prevention() {
    let mut screen = EditorScreen::new(EditorState::new(build_test_chart("4K", 120.0)));
    screen.set_grid_division(GridDivision::Quarter); // 500 ms step
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    // Populate notes:
    // Lane 0: Tap at 500 ms
    // Lane 1: Hold [500, 1000] ms, Tap at 2000 ms
    // Lane 2: Tap at 1000 ms
    screen.active_tool = EditorTool::TapNote;
    screen.handle_canvas_click(0, 500.0);
    screen.handle_canvas_click(1, 2000.0);
    screen.handle_canvas_click(2, 1000.0);
    screen.active_tool = EditorTool::HoldNote;
    screen.handle_canvas_click(1, 500.0);
    assert_eq!(screen.editor_state.chart.notes.len(), 4);

    let lane0_tap_id = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 0)
        .unwrap()
        .id;
    let lane1_hold_id = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 1 && n.is_hold())
        .unwrap()
        .id;
    let lane2_tap_id = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 2)
        .unwrap()
        .id;

    // Attempting to move lane 0 tap inside lane 1 hold [500, 1000] must be rejected.
    screen.move_note(lane0_tap_id, 1, 500.0);
    let unchanged = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.id == lane0_tap_id)
        .unwrap();
    assert_eq!(unchanged.lane, 0);
    assert_relative_eq!(unchanged.time_ms, 500.0, epsilon = 1e-6);

    // Multi-select lane 0 tap (500 ms) and lane 2 tap (1000 ms), verify nudge rejection when one
    // note would collide with lane 1 hold or go out of bounds.
    screen.editor_state.select_note(lane0_tap_id);
    screen.editor_state.select_note(lane2_tap_id);
    assert_eq!(screen.nudge_selected_notes(0.0, 1), 0); // lane 0 -> lane 1 @ 500 overlaps hold
    assert_eq!(screen.nudge_selected_notes(0.0, -1), 0); // lane 0 -> -1 out of bounds
    assert_eq!(screen.nudge_selected_notes(-1000.0, 0), 0); // 500 - 1000 < 0.0 ms

    // Valid atomic nudge (+500 ms) shifts both selected notes cleanly, and undo restores both.
    assert_eq!(screen.nudge_selected_notes(500.0, 0), 2);
    assert_relative_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == lane0_tap_id)
            .unwrap()
            .time_ms,
        1000.0,
        epsilon = 1e-6
    );
    assert_relative_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == lane2_tap_id)
            .unwrap()
            .time_ms,
        1500.0,
        epsilon = 1e-6
    );
    assert!(screen.editor_state.undo());
    assert_relative_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == lane0_tap_id)
            .unwrap()
            .time_ms,
        500.0,
        epsilon = 1e-6
    );

    // Pointer-drag ResizeHold tail on lane 1 hold [500, 1000] past lane 1 tap @ 2000 ms -> clamps to 1500 ms duration.
    screen.editor_state.clear_selection();
    screen.active_tool = EditorTool::Select;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let x_3000 = screen.viewport.time_to_x(3000.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1000, lane1_y, &metrics, false);
    screen.update_pointer_move(x_3000, lane1_y, &metrics);
    screen.end_pointer_up(x_3000, lane1_y, &metrics);

    let resized_hold = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.id == lane1_hold_id)
        .unwrap();
    assert_relative_eq!(resized_hold.duration_ms(), 1500.0, epsilon = 1e-6);

    // Inspector hold duration nudge when already touching next note @ 2000 ms cannot grow further,
    // while shrinking by -500 ms reduces duration back to 1000 ms.
    screen.editor_state.clear_selection();
    screen.editor_state.select_note(lane1_hold_id);
    assert_eq!(screen.nudge_selected_hold_duration(500.0), 0);
    assert_eq!(screen.nudge_selected_hold_duration(-500.0), 1);
    assert_relative_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .find(|n| n.id == lane1_hold_id)
            .unwrap()
            .duration_ms(),
        1000.0,
        epsilon = 1e-6
    );
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn test_daw_erase_sweep_multiselect_batch_delete_and_note_hitsounds() {
    let mut screen = EditorScreen::new(EditorState::new(build_test_chart("4K", 120.0)));
    screen.set_grid_division(GridDivision::Quarter);
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    screen.active_tool = EditorTool::TapNote;
    screen.handle_canvas_click(0, 500.0);
    screen.handle_canvas_click(0, 1000.0);
    screen.handle_canvas_click(0, 1500.0);
    screen.handle_canvas_click(1, 500.0);
    assert_eq!(screen.editor_state.chart.notes.len(), 4);

    // Shift+Click multi-selects two notes on lane 0, then assigns clap hitsounds in one undoable batch.
    screen.active_tool = EditorTool::Select;
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);

    screen.begin_pointer_down(x_500, lane0_y, &metrics, true);
    screen.begin_pointer_down(x_1000, lane0_y, &metrics, true);
    assert_eq!(screen.editor_state.selected_note_ids.len(), 2);

    let clap = SoundEffect {
        sample: "clap.wav".to_string(),
        volume: 0.85,
    };
    assert_eq!(screen.set_selected_note_sound(Some(clap.clone())), 2);
    assert_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| n.sound_effect == Some(clap.clone()))
            .count(),
        2
    );
    assert!(screen.editor_state.undo());
    assert_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| n.sound_effect.is_some())
            .count(),
        0
    );
    assert!(screen.editor_state.redo());
    assert_eq!(
        screen
            .editor_state
            .chart
            .notes
            .iter()
            .filter(|n| n.sound_effect == Some(clap.clone()))
            .count(),
        2
    );

    // BatchCommand delete on selected notes, then undo and redo cleanly.
    assert_eq!(screen.delete_selected_notes(), 2);
    assert_eq!(screen.editor_state.chart.notes.len(), 2);
    assert!(screen.editor_state.selected_note_ids.is_empty());

    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.notes.len(), 4);
    assert!(screen.editor_state.redo());
    assert_eq!(screen.editor_state.chart.notes.len(), 2);

    // Undo batch delete so all 4 notes are back, then test Eraser click-delete and drag box-select.
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.notes.len(), 4);

    screen.active_tool = EditorTool::Eraser;
    // Left-drag in Eraser mode box-selects lane 0 notes [500..1500] and switches to Select mode without deleting.
    screen.begin_pointer_down(x_500 - 10.0, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1500 + 10.0, lane0_y, &metrics);
    screen.end_pointer_up(x_1500 + 10.0, lane0_y, &metrics);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert_eq!(screen.editor_state.chart.notes.len(), 4);
    assert_eq!(screen.editor_state.selected_note_ids.len(), 3);

    // Switch back to Eraser and single-click each lane 0 note to delete individually.
    screen.active_tool = EditorTool::Eraser;
    for x in [x_500, x_1000, x_1500] {
        screen.begin_pointer_down(x, lane0_y, &metrics, false);
        screen.end_pointer_up(x, lane0_y, &metrics);
    }
    assert_eq!(screen.active_tool, EditorTool::Eraser);
    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_eq!(screen.editor_state.chart.notes[0].lane, 1);

    // Individual eraser clicks produced 3 DeleteNoteCommands; undoing all 3 restores lane 0 notes.
    for expected in [2, 3, 4] {
        assert!(screen.editor_state.undo());
        assert_eq!(screen.editor_state.chart.notes.len(), expected);
    }

    // Verify public BatchCommand + MoveNoteCommand direct composition also preserves Undo/Redo symmetry.
    let id_to_move = screen.editor_state.chart.notes[0].id;
    let orig_lane = screen.editor_state.chart.notes[0].lane;
    let orig_time = screen.editor_state.chart.notes[0].time_ms;
    let batch = BatchCommand::new(
        "Direct Batch",
        vec![
            Box::new(MoveNoteCommand::new(
                id_to_move, orig_lane, 3, orig_time, 2500.0,
            )) as Box<dyn EditorCommand>,
            Box::new(DeleteNoteCommand::new(id_to_move)),
        ],
    );
    screen.editor_state.execute_command(Box::new(batch));
    assert_eq!(screen.editor_state.chart.notes.len(), 3);
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.notes.len(), 4);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn test_daw_timing_point_upsert_resort_delete_and_7k_to_4k_mode_guard() {
    let mut chart = build_test_chart("7K", 120.0);
    chart.notes.push(Note {
        id: 1,
        lane: 6,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 2,
        time_ms: 2000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.active_inspector_tab = InspectorTab::Timing;

    // 7K -> 4K must be blocked while note exists in lane 6 (via both try_set_mode & metadata update).
    assert!(!screen.try_set_mode("4K"));
    assert_eq!(screen.editor_state.chart.metadata.mode, "7K");

    let mut attempt_meta = screen.editor_state.chart.metadata.clone();
    attempt_meta.mode = "4K".to_string();
    assert!(!screen.update_chart_metadata_fields(attempt_meta));
    assert_eq!(screen.editor_state.chart.metadata.mode, "7K");

    // Delete lane 6 note, then switch 7K -> 4K and verify Undo restores 7K metadata cleanly.
    screen.editor_state.select_note(1);
    assert_eq!(screen.delete_selected_notes(), 1);
    assert!(screen.try_set_mode("4K"));
    assert_eq!(screen.editor_state.chart.metadata.mode, "4K");
    assert_eq!(screen.lane_count(), 4);
    assert!(screen.editor_state.chart.validate().is_ok());

    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.metadata.mode, "7K");
    assert_eq!(screen.lane_count(), 7);
    assert!(screen.editor_state.redo());
    assert_eq!(screen.editor_state.chart.metadata.mode, "4K");

    // Verify UpdateChartMetadataCommand restores optional old_notes snapshot on Undo.
    let old_meta = screen.editor_state.chart.metadata.clone();
    let mut renamed_meta = old_meta.clone();
    renamed_meta.title = "Renamed Snapshot".to_string();
    let saved_notes = screen.editor_state.chart.notes.clone();
    screen
        .editor_state
        .execute_command(Box::new(UpdateChartMetadataCommand {
            old_metadata: old_meta.clone(),
            new_metadata: renamed_meta.clone(),
            old_notes: Some(saved_notes.clone()),
        }));
    assert_eq!(screen.editor_state.chart.metadata.title, "Renamed Snapshot");
    screen.editor_state.chart.notes.clear();
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.metadata, old_meta);
    assert_eq!(screen.editor_state.chart.notes, saved_notes);

    // Timing point upsert: add at 2000.0 ms, update within < 1.0 ms (2000.4 ms), add at 5000.0 ms.
    screen.editor_state.cursor_time_ms = 2000.0;
    assert!(screen.upsert_timing_point_at_cursor(145.0, (3, 4), 1.1));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 2);

    screen.editor_state.cursor_time_ms = 2000.4;
    assert!(screen.upsert_timing_point_at_cursor(160.0, (4, 4), 1.2));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 2);
    assert_relative_eq!(
        screen.editor_state.chart.timing_points[1].bpm,
        160.0,
        epsilon = 1e-6
    );

    screen.editor_state.cursor_time_ms = 5000.0;
    assert!(screen.upsert_timing_point_at_cursor(190.0, (6, 8), 1.5));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 3);

    // Collision check (< 1.0 ms of index 1 at 2000.0 ms) must reject without mutating.
    let pre_collision = screen.editor_state.chart.timing_points.clone();
    assert!(!screen.update_timing_point_at(
        2,
        TimingPoint {
            time_ms: 2000.5,
            bpm: 175.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        }
    ));
    assert_eq!(screen.editor_state.chart.timing_points, pre_collision);

    // Moving index 2 (5000.0 ms) earlier than index 1 (to 1000.0 ms) re-sorts chronologically,
    // and Undo restores the exact pre-sort timing list.
    let moved_tp = TimingPoint {
        time_ms: 1000.0,
        bpm: 135.0,
        time_signature: (5, 4),
        scroll_speed: 1.25,
    };
    assert!(screen.update_timing_point_at(2, moved_tp.clone()));
    assert_relative_eq!(
        screen.editor_state.chart.timing_points[0].time_ms,
        0.0,
        epsilon = 1e-6
    );
    assert_eq!(screen.editor_state.chart.timing_points[1], moved_tp);
    assert_relative_eq!(
        screen.editor_state.chart.timing_points[2].time_ms,
        2000.0,
        epsilon = 1e-6
    );
    assert!(screen.editor_state.chart.validate().is_ok());

    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.timing_points, pre_collision);
    assert!(screen.editor_state.redo());
    assert_eq!(screen.editor_state.chart.timing_points[1], moved_tp);

    // Delete timing points down to 1, then verify the last remaining timing point cannot be deleted.
    assert!(screen.delete_timing_point_at(2));
    assert!(screen.delete_timing_point_at(1));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 1);
    assert!(!screen.delete_timing_point_at(0));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 1);

    // Undo deletions restores timing points cleanly.
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.timing_points.len(), 2);
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.timing_points.len(), 3);
}

#[test]
fn test_daw_layout_metrics_invariants_across_resolutions_and_toggles() {
    let resolutions = [
        (960.0_f32, 600.0_f32),
        (1280.0_f32, 720.0_f32),
        (1440.0_f32, 900.0_f32),
        (1920.0_f32, 1080.0_f32),
    ];

    for (w, h) in resolutions {
        for lanes in [4_usize, 7_usize] {
            for inspector_open in [true, false] {
                for show_waveform in [true, false] {
                    let metrics = EditorLayoutMetrics::compute(
                        w,
                        h,
                        lanes,
                        inspector_open,
                        show_waveform,
                    );
                    metrics.validate_invariants().unwrap_or_else(|err| {
                        panic!(
                            "Invariant violation at {}x{} lanes={} inspector={} waveform={}: {}",
                            w, h, lanes, inspector_open, show_waveform, err
                        )
                    });

                    assert_eq!(metrics.lane_rects.len(), lanes);
                    assert_eq!(metrics.inspector_rect.is_some(), inspector_open);
                    assert_eq!(metrics.waveform_rect.is_some(), show_waveform);

                    // Every lane center y must resolve back to its exact lane index.
                    for (idx, lane_rect) in metrics.lane_rects.iter().enumerate() {
                        let center_y = lane_rect.y + lane_rect.height * 0.5;
                        assert_eq!(metrics.lane_at_y(center_y), Some(idx as u32));
                    }
                    assert_eq!(metrics.lane_at_y(metrics.ruler_rect.y + 5.0), None);
                    assert_eq!(metrics.lane_at_y(metrics.status_bar.y + 5.0), None);
                }
            }
        }
    }

    // Verify exact minimum 960x600 budgets when inspector and waveform are visible.
    let min_open = EditorLayoutMetrics::compute(960.0, 600.0, 4, true, true);
    assert_relative_eq!(min_open.timeline_subbar.width, 652.0, epsilon = 1e-4);
    assert_relative_eq!(min_open.ruler_rect.width, 564.0, epsilon = 1e-4);
    assert_relative_eq!(min_open.lanes_rect.height, 400.0, epsilon = 1e-4);

    // Verify LayoutRect containment/intersection helpers and degenerate window rejection.
    let r1 = LayoutRect::new(10.0, 10.0, 20.0, 20.0);
    let r2 = LayoutRect::new(30.0, 10.0, 20.0, 20.0);
    assert!(r1.contains(10.0, 10.0));
    assert!(!r1.contains(30.0, 10.0));
    assert!(!r1.intersects(&r2));

    let degenerate = EditorLayoutMetrics::compute(0.0, 0.0, 4, true, true);
    assert!(degenerate.validate_invariants().is_err());
}

#[test]
fn test_timeline_viewport_lead_in_zoom_auto_follow_hitsounds_and_musical_formatting() {
    let mut vp = TimelineViewport::default();
    assert_relative_eq!(vp.scroll_start_ms, -150.0, epsilon = 1e-9);

    let origin_x = 148.0_f32;
    for t in [-150.0, 0.0, 461.5, 3250.0, 24000.0] {
        let x = vp.time_to_x(t, origin_x);
        let roundtrip = vp.x_to_time(x, origin_x);
        assert_relative_eq!(roundtrip, t, epsilon = 1e-3);
    }

    // Panning clamps cleanly at -250.0 ms lead-in floor.
    vp.pan_by_ms(-5000.0);
    assert_relative_eq!(vp.scroll_start_ms, -250.0, epsilon = 1e-9);
    vp.pan_by_px(160.0); // +1000 ms at 1.0x (160 px/sec)
    assert_relative_eq!(vp.scroll_start_ms, 750.0, epsilon = 1e-3);
    vp.pan_by_px(-5000.0);
    assert_relative_eq!(vp.scroll_start_ms, -250.0, epsilon = 1e-9);

    // Zoom around anchor preserves timestamp under anchor_x.
    vp.scroll_start_ms = 1000.0;
    let anchor_x = 468.0_f32;
    let anchor_time_before = vp.x_to_time(anchor_x, origin_x);
    vp.zoom_around_x(2.0, anchor_x, origin_x);
    let anchor_time_after = vp.x_to_time(anchor_x, origin_x);
    assert_relative_eq!(anchor_time_before, anchor_time_after, epsilon = 1e-3);

    // Zoom clamping bounds [0.25, 4.0].
    vp.zoom_around_x(99.0, anchor_x, origin_x);
    assert_relative_eq!(vp.zoom_level, 4.0, epsilon = 1e-6);
    vp.zoom_around_x(0.01, anchor_x, origin_x);
    assert_relative_eq!(vp.zoom_level, 0.25, epsilon = 1e-6);

    // Auto-follow scrolling keeps cursor inside viewport.
    vp = TimelineViewport::new(1.0);
    let width = 564.0_f32;
    let vis = vp.visible_duration_ms(width);
    let target_cursor = vp.scroll_start_ms + vis * 0.92;
    vp.ensure_cursor_visible(target_cursor, width);
    assert!(vp.scroll_start_ms > -150.0);
    assert!(target_cursor >= vp.scroll_start_ms && target_cursor <= vp.scroll_start_ms + vis);

    // Multi-BPM + mixed meter musical position formatting and hitsound scrub-burst guard.
    let mut chart = build_test_chart("4K", 120.0);
    chart.timing_points.push(TimingPoint {
        time_ms: 2000.0, // Bar 2 in 4/4 @ 120 BPM (500ms/beat -> 2000ms = 4 beats = 1 bar)
        bpm: 150.0,
        time_signature: (3, 4),
        scroll_speed: 1.0,
    });
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 1,
        time_ms: 525.0,
        note_type: NoteType::Tap,
        sound_effect: Some(SoundEffect {
            sample: "clap.wav".to_string(),
            volume: 1.0,
        }),
    });
    chart.notes.push(Note {
        id: 3,
        lane: 2,
        time_ms: 540.0,
        note_type: NoteType::Tap,
        sound_effect: Some(SoundEffect {
            sample: "clap.wav".to_string(),
            volume: 0.0,
        }),
    });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    assert_eq!(EditorScreen::format_time_mm_ss_ms(0.0), "00:00.000");
    assert_eq!(EditorScreen::format_time_mm_ss_ms(65432.0), "01:05.432");
    assert_eq!(screen.format_musical_position(0.0), "1:1.0");
    assert_eq!(screen.format_musical_position(500.0), "1:2.0");
    assert_eq!(screen.format_musical_position(2000.0), "2:1.0");
    assert_eq!(screen.format_musical_position(2400.0), "2:2.0");

    // Hitsounds trigger only for continuous forward windows (< 250 ms) and skip 0-volume notes.
    assert_eq!(screen.collect_hitsounds_in_window(490.0, 550.0), vec![0, 1]);
    assert!(screen.collect_hitsounds_in_window(550.0, 490.0).is_empty());
    assert!(screen.collect_hitsounds_in_window(0.0, 600.0).is_empty());
    screen.sfx_enabled = false;
    assert!(screen.collect_hitsounds_in_window(490.0, 550.0).is_empty());

    // Playback transport, grid stepping, and triplet/fine division cycling.
    screen.editor_state.cursor_time_ms = 1000.0;
    assert!(screen.toggle_playback());
    screen.editor_state.cursor_time_ms = 2400.0;
    screen.stop_playback();
    assert!(!screen.editor_state.is_playing);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 1000.0, epsilon = 1e-6);
    screen.stop_playback();
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 0.0, epsilon = 1e-6);

    assert_relative_eq!(screen.cycle_playback_rate(), 0.75, epsilon = 1e-5);
    assert_relative_eq!(screen.cycle_playback_rate(), 0.5, epsilon = 1e-5);
    assert_relative_eq!(screen.cycle_playback_rate(), 1.0, epsilon = 1e-5);

    screen.set_grid_division(GridDivision::Quarter);
    screen.step_cursor_by_grid(2);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 1000.0, epsilon = 1e-6);

    screen.cycle_triplet_or_fine_division();
    assert_eq!(
        screen.editor_state.active_division,
        GridDivision::TripletEighth
    );
    screen.cycle_triplet_or_fine_division();
    assert_eq!(
        screen.editor_state.active_division,
        GridDivision::Triplet16th
    );
    screen.cycle_triplet_or_fine_division();
    assert_eq!(
        screen.editor_state.active_division,
        GridDivision::Triplet32nd
    );
    screen.cycle_triplet_or_fine_division();
    assert_eq!(screen.editor_state.active_division, GridDivision::SixtyFourth);
}

#[test]
fn test_daw_waveform_save_reload_roundtrip_and_test_play_bridge() {
    let temp = tempdir().expect("create temp dir");
    let chart_path = temp.path().join("daw_chart.json");

    // Generate synthetic audio and attach waveform track.
    let audio = AudioBuffer::generate_sine(440.0, 4000.0, 44100, 0.5);
    let waveform = WaveformTrack::from_audio_buffer(&audio, 10.0);
    assert!(!waveform.is_empty());
    assert!(!waveform.bins_in_range(0.0, 2000.0).is_empty());

    let state = EditorState::new(build_test_chart("4K", 120.0)).with_waveform(waveform);
    let mut screen = EditorScreen::new(state);
    screen.set_grid_division(GridDivision::Eighth);
    screen.active_tool = EditorTool::TapNote;
    screen.handle_canvas_click(0, 1000.0);
    screen.handle_canvas_click(2, 2500.0);
    assert!(screen.editor_state.is_dirty);

    // Save to disk and clear dirty state.
    screen
        .editor_state
        .save_to_file(&chart_path)
        .expect("save chart json");
    screen.editor_state.mark_saved();
    assert!(!screen.editor_state.is_dirty);

    // Launch TestPlayBridge from cursor at 2500 ms (expects 1500 ms pre-roll -> 1000 ms start).
    screen.editor_state.cursor_time_ms = 2500.0;
    let bridge = TestPlayBridge::launch_from_cursor(screen.editor_state.cursor_time_ms);
    assert_relative_eq!(bridge.start_time_ms(), 1000.0, epsilon = 1e-6);

    let (mut sim_state, start_ms) = screen.editor_state.start_test_play(true);
    assert_relative_eq!(start_ms, 1000.0, epsilon = 1e-6);
    sim_state.update(2500.0);
    // Editor state, undo stack, and cursor must remain completely untouched after test play.
    assert_eq!(screen.editor_state.chart.notes.len(), 2);
    assert!(screen.editor_state.undo_stack.can_undo());
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 2500.0, epsilon = 1e-6);

    // Reload from disk and reset transient view state cleanly.
    let reloaded_state = EditorState::load_from_file(&chart_path).expect("reload saved chart");
    assert_eq!(reloaded_state.source_path.as_deref(), Some(chart_path.as_path()));
    assert_eq!(reloaded_state.chart, screen.editor_state.chart);

    screen.editor_state = reloaded_state;
    screen.viewport.pan_by_ms(1200.0);
    screen.unsaved_prompt_open = true;
    screen.reset_transient_view_state();
    assert!(!screen.unsaved_prompt_open);
    assert_relative_eq!(
        screen.viewport.scroll_start_ms,
        TimelineViewport::DEFAULT_SCROLL_START_MS,
        epsilon = 1e-9
    );
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 0.0, epsilon = 1e-9);
    assert!(screen.editor_state.selected_note_ids.is_empty());
}
