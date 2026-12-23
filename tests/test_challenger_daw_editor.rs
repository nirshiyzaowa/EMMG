//! Gate 2 empirical challenge & regression tests for the simplified DAW Chart Editor.

use std::collections::HashSet;

use approx::assert_relative_eq;

use emmg::core::chart::{Chart, Note, NoteType, SongMetadata, SoundEffect};
use emmg::core::timing::TimingPoint;
use emmg::editor::{EditorState, GridDivision};
use emmg::ui::screens::editor::BOX_SELECT_DRAG_THRESHOLD_PX;
use emmg::ui::{
    ClipboardNote, DragOperation, EditorLayoutMetrics, EditorScreen, EditorTool, InspectorTab,
    TimelineViewport,
};

fn build_chart(mode: &str, bpm: f64, time_signature: (u32, u32)) -> Chart {
    Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "Challenge Probe Song".to_string(),
            artist: "Challenger".to_string(),
            charter: "Challenger".to_string(),
            source: None,
            bpm,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Master".to_string(),
            difficulty_level: 15,
            mode: mode.to_string(),
        },
        timing_points: vec![TimingPoint {
            time_ms: 0.0,
            bpm,
            time_signature,
            scroll_speed: 1.0,
        }],
        notes: Vec::new(),
    }
}

#[test]
fn regression_step_cursor_by_grid_respects_all_divisions() {
    // At 120 BPM, 1 quarter beat = 500 ms.
    // Default division is 1/16 (step = 125 ms).
    let mut screen = EditorScreen::new(EditorState::new(build_chart("4K", 120.0, (4, 4))));
    assert_eq!(screen.editor_state.active_division, GridDivision::Sixteenth);

    screen.step_cursor_by_grid(1);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 125.0, epsilon = 1e-6);

    screen.step_cursor_by_grid(1);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 250.0, epsilon = 1e-6);

    // Stepping backward from 250 ms by 1/16 must land on 125 ms, not jump forward.
    screen.step_cursor_by_grid(-1);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 125.0, epsilon = 1e-6);

    // Whole-bar division (1/1 = 2000 ms at 120 BPM 4/4).
    screen.set_grid_division(GridDivision::Whole);
    screen.editor_state.cursor_time_ms = 2000.0;
    screen.step_cursor_by_grid(1);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 4000.0, epsilon = 1e-6);

    // Triplet Eighth (1/12 = 1/3 beat = 166.6667 ms at 120 BPM).
    screen.set_grid_division(GridDivision::TripletEighth);
    screen.editor_state.cursor_time_ms = 0.0;
    screen.step_cursor_by_grid(3);
    assert_relative_eq!(screen.editor_state.cursor_time_ms, 500.0, epsilon = 1e-4);
}

#[test]
fn regression_hit_test_selects_tap_touching_hold_tail() {
    // A Tap note placed right at a Hold note's end timestamp is valid per Chart::validate().
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    assert!(chart.validate().is_ok());

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let x_tap = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);

    // Clicking directly on the Tap note at 1000 ms must select the Tap note (id=2), not lock onto Hold 1's tail.
    screen.begin_pointer_down(x_tap, lane0_y, &metrics, false);
    assert!(
        screen.editor_state.selected_note_ids.contains(&2),
        "Expected Tap note #2 at hold end to be selectable, selected: {:?}",
        screen.editor_state.selected_note_ids
    );
}

#[test]
fn probe_extreme_layout_resizes_and_degenerate_inputs() {
    let valid_sizes = [
        (960.0_f32, 600.0_f32),
        (960.0, 900.0),
        (1024.0, 600.0),
        (1280.0, 720.0),
        (1440.0, 900.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
    ];

    for (w, h) in valid_sizes {
        for lanes in [4_usize, 7_usize] {
            for insp in [true, false] {
                for wf in [true, false] {
                    let m = EditorLayoutMetrics::compute(w, h, lanes, insp, wf);
                    m.validate_invariants().unwrap_or_else(|e| {
                        panic!("Failed at {}x{} lanes={} insp={} wf={}: {}", w, h, lanes, insp, wf, e);
                    });
                }
            }
        }
    }

    // Degenerate / non-finite window sizes must not panic and must fail validation cleanly.
    for (w, h) in [(-100.0_f32, 600.0), (960.0, 0.0), (f32::NAN, 600.0), (f32::INFINITY, 600.0)] {
        let m = EditorLayoutMetrics::compute(w, h, 4, true, true);
        assert!(m.validate_invariants().is_err());
    }
}

#[test]
fn probe_extreme_bpm_fractional_beats_and_mixed_meter_formatting() {
    // Low BPM (30.0) and High BPM (360.0) with 6/8 meter transition.
    let mut chart = build_chart("7K", 30.0, (4, 4));
    chart.timing_points.push(TimingPoint {
        time_ms: 8000.0, // 1 bar of 4/4 at 30 BPM = 8000 ms
        bpm: 360.0,
        time_signature: (6, 8),
        scroll_speed: 1.5,
    });
    chart.timing_points.push(TimingPoint {
        time_ms: 9000.0, // 6/8 at 360 BPM: 8th note = 83.3333 ms, 1 bar = 500 ms -> 1000 ms = 2 bars
        bpm: 137.5,
        time_signature: (3, 4),
        scroll_speed: 1.0,
    });
    assert!(chart.validate().is_ok());

    let screen = EditorScreen::new(EditorState::new(chart));
    assert_eq!(screen.format_musical_position(-50.0), "1:1.0");
    assert_eq!(screen.format_musical_position(0.0), "1:1.0");
    assert_eq!(screen.format_musical_position(8000.0), "2:1.0");
    assert_eq!(screen.format_musical_position(9000.0), "4:1.0");
    assert_eq!(EditorScreen::format_time_mm_ss_ms(-250.0), "00:00.000");
    assert_eq!(EditorScreen::format_time_mm_ss_ms(f64::NAN), "00:00.000");
}

#[test]
fn probe_out_of_bounds_pointer_drags_and_viewport_zoom_stress() {
    let mut screen = EditorScreen::new(EditorState::new(build_chart("7K", 180.0, (4, 4))));
    screen.set_grid_division(GridDivision::Sixteenth);
    let metrics = EditorLayoutMetrics::compute(960.0, 600.0, 7, true, true);

    // Extreme zoom cycles + zoom_around_x clamping.
    for _ in 0..50 {
        screen.adjust_zoom(0.5);
    }
    assert_relative_eq!(screen.viewport.zoom_level, TimelineViewport::MAX_ZOOM_LEVEL, epsilon = 1e-6);
    for _ in 0..50 {
        screen.adjust_zoom(-0.5);
    }
    assert_relative_eq!(screen.viewport.zoom_level, TimelineViewport::MIN_ZOOM_LEVEL, epsilon = 1e-6);

    screen.viewport.zoom_around_x(f32::NAN, 300.0, metrics.lanes_rect.x);
    assert!(screen.viewport.zoom_level.is_finite());
    assert!(screen.viewport.scroll_start_ms.is_finite());

    // Backward Hold drag ending far left (negative time, out of canvas bounds).
    screen.active_tool = EditorTool::HoldNote;
    let lane6_y = metrics.lane_rects[6].y + 5.0;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1000, lane6_y, &metrics, false);
    screen.update_pointer_move(-500.0, -200.0, &metrics);
    screen.end_pointer_up(-500.0, -200.0, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_eq!(screen.editor_state.chart.notes[0].lane, 6);
    assert_relative_eq!(screen.editor_state.chart.notes[0].time_ms, 0.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.notes[0].duration_ms() >= 50.0);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Dragging pointer outside canvas in Select mode must not move note out of lane bounds.
    let note_id = screen.editor_state.chart.notes[0].id;
    screen.active_tool = EditorTool::Select;
    let x_head = screen.viewport.time_to_x(0.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_head, lane6_y, &metrics, false);
    screen.update_pointer_move(x_head + 100.0, metrics.status_bar.y + 5.0, &metrics);
    screen.end_pointer_up(x_head + 100.0, metrics.status_bar.y + 5.0, &metrics);
    assert!(screen.editor_state.chart.validate().is_ok());
    assert!(screen.editor_state.chart.notes.iter().any(|n| n.id == note_id && n.lane == 6));
}

#[test]
fn probe_rapid_undo_redo_and_concurrent_nudge_collisions() {
    let mut screen = EditorScreen::new(EditorState::new(build_chart("4K", 120.0, (4, 4))));
    screen.set_grid_division(GridDivision::Quarter);
    screen.active_tool = EditorTool::TapNote;

    // Rapidly place 100 notes across 4 lanes, undo all 100, redo all 100.
    for i in 0..100 {
        let lane = (i % 4) as u32;
        let time_ms = (i / 4) as f64 * 500.0;
        screen.handle_canvas_click(lane, time_ms);
    }
    assert_eq!(screen.editor_state.chart.notes.len(), 100);
    assert!(screen.editor_state.chart.validate().is_ok());

    for _ in 0..100 {
        assert!(screen.editor_state.undo());
    }
    assert!(screen.editor_state.chart.notes.is_empty());
    assert!(!screen.editor_state.undo());

    for _ in 0..100 {
        assert!(screen.editor_state.redo());
    }
    assert_eq!(screen.editor_state.chart.notes.len(), 100);
    assert!(!screen.editor_state.redo());

    // Select two notes in lane 0 (0ms and 500ms) and one blocker in lane 0 at 1500ms.
    let ids_lane0: Vec<u64> = screen
        .editor_state
        .chart
        .notes
        .iter()
        .filter(|n| n.lane == 0 && n.time_ms <= 500.0)
        .map(|n| n.id)
        .collect();
    assert_eq!(ids_lane0.len(), 2);
    for id in &ids_lane0 {
        screen.editor_state.select_note(*id);
    }

    // Nudging +1000ms would put the 500ms note onto the unselected 1500ms note -> must atomically reject both.
    assert_eq!(screen.nudge_selected_notes(1000.0, 0), 0);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Timing point delete / invalid update edge cases.
    assert!(!screen.delete_timing_point_at(0));
    assert!(!screen.upsert_timing_point_at_cursor(-120.0, (4, 4), 1.0));
    assert!(!screen.upsert_timing_point_at_cursor(120.0, (0, 4), 1.0));
    assert!(!screen.upsert_timing_point_at_cursor(120.0, (4, 4), 0.0));
    assert_eq!(screen.editor_state.chart.timing_points.len(), 1);
}

#[test]
fn probe_box_select_drag_out_and_return_to_start_blocks_tap_and_erase() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 1000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane0_y = metrics.lane_rects[0].y + 12.0;
    let lane1_y = metrics.lane_rects[1].y + 12.0;

    // TapNote: drag out past threshold then return to exact start point -> must NOT place tap note.
    screen.active_tool = EditorTool::TapNote;
    screen.active_inspector_tab = InspectorTab::Chart;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    let prev_undo = screen.editor_state.undo_stack.undo_count();
    screen.begin_pointer_down(x_500, lane1_y, &metrics, false);
    screen.update_pointer_move(x_500 + BOX_SELECT_DRAG_THRESHOLD_PX + 20.0, lane1_y, &metrics);
    screen.update_pointer_move(x_500, lane1_y, &metrics);
    screen.end_pointer_up(x_500, lane1_y, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
    assert_eq!(screen.active_drag, DragOperation::None);

    // Eraser: start directly on note #1, drag out past threshold then return -> must NOT erase note #1.
    screen.active_tool = EditorTool::Eraser;
    screen.active_inspector_tab = InspectorTab::Timing;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let prev_undo = screen.editor_state.undo_stack.undo_count();
    screen.begin_pointer_down(x_1000, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1000, lane0_y + BOX_SELECT_DRAG_THRESHOLD_PX + 25.0, &metrics);
    screen.update_pointer_move(x_1000, lane0_y, &metrics);
    screen.end_pointer_up(x_1000, lane0_y, &metrics);

    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
    assert!(screen.editor_state.selected_note_ids.contains(&1));
}

#[test]
fn probe_box_select_threshold_exact_boundary() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane0_y = metrics.lane_rects[0].y + 15.0;
    let lane1_y = metrics.lane_rects[1].y + 15.0;
    let lane2_y = metrics.lane_rects[2].y + 15.0;

    // Just below threshold (dx = 4.99): TapNote still places a note and keeps TapNote tool.
    screen.active_tool = EditorTool::TapNote;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1000, lane1_y, &metrics, false);
    screen.update_pointer_move(x_1000 + (BOX_SELECT_DRAG_THRESHOLD_PX - 0.01), lane1_y, &metrics);
    assert!(matches!(
        screen.active_drag,
        DragOperation::BoxSelect { has_dragged: false, .. }
    ));
    screen.end_pointer_up(x_1000 + (BOX_SELECT_DRAG_THRESHOLD_PX - 0.01), lane1_y, &metrics);
    assert_eq!(screen.active_tool, EditorTool::TapNote);
    assert_eq!(screen.editor_state.chart.notes.len(), 2);

    // Diagonal just below threshold (3.0, 3.9 -> hypot ~= 4.92 < 5.0): Eraser still erases hit note.
    screen.active_tool = EditorTool::Eraser;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen.update_pointer_move(x_500 + 3.0, lane0_y + 3.9, &metrics);
    screen.end_pointer_up(x_500 + 3.0, lane0_y + 3.9, &metrics);
    assert_eq!(screen.active_tool, EditorTool::Eraser);
    assert_eq!(screen.editor_state.chart.notes.len(), 1);

    // Exactly at threshold via 3-4-5 triangle (hypot == 5.0) without intermediate move:
    // TapNote must box-select and switch to Select without placing a note.
    screen.active_tool = EditorTool::TapNote;
    screen.active_inspector_tab = InspectorTab::Chart;
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1500, lane2_y, &metrics, false);
    screen.end_pointer_up(x_1500 + 3.0, lane2_y + 4.0, &metrics);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
    assert_eq!(screen.editor_state.chart.notes.len(), 1);

    // Select single click (< threshold) on empty space with Shift preserves selection; without Shift clears it.
    let remaining_id = screen.editor_state.chart.notes[0].id;
    screen.editor_state.select_note(remaining_id);
    screen.begin_pointer_down(x_1500, lane2_y, &metrics, true);
    screen.end_pointer_up(x_1500 + 2.0, lane2_y + 2.0, &metrics);
    assert!(screen.editor_state.selected_note_ids.contains(&remaining_id));

    screen.begin_pointer_down(x_1500, lane2_y, &metrics, false);
    screen.end_pointer_up(x_1500 + 2.0, lane2_y + 2.0, &metrics);
    assert!(screen.editor_state.selected_note_ids.is_empty());
}

#[test]
fn probe_box_select_all_four_quadrant_directions() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    // Notes inside target region: lanes 1..=2, times 1000..=2000.
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 1, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 3, lane: 2, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 4, lane: 1, time_ms: 2000.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 5, lane: 3, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 6, lane: 1, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 7, lane: 2, time_ms: 2500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    let left_x = screen.viewport.time_to_x(900.0, metrics.lanes_rect.x);
    let right_x = screen.viewport.time_to_x(2100.0, metrics.lanes_rect.x);
    let top_y = metrics.lane_rects[1].y + 10.0;
    let bottom_y = metrics.lane_rects[2].y + metrics.lane_rects[2].height - 10.0;

    let expected: Vec<u64> = vec![2, 3, 4];
    let drags = [
        ("TL->BR", (left_x, top_y), (right_x, bottom_y)),
        ("BR->TL", (right_x, bottom_y), (left_x, top_y)),
        ("BL->TR", (left_x, bottom_y), (right_x, top_y)),
        ("TR->BL", (right_x, top_y), (left_x, bottom_y)),
    ];

    for (label, (sx, sy), (ex, ey)) in drags {
        screen.active_tool = EditorTool::Select;
        screen.editor_state.clear_selection();
        screen.begin_pointer_down(sx, sy, &metrics, false);
        screen.update_pointer_move(ex, ey, &metrics);
        screen.end_pointer_up(ex, ey, &metrics);

        let mut got: Vec<u64> = screen.editor_state.selected_note_ids.iter().copied().collect();
        got.sort_unstable();
        assert_eq!(got, expected, "Quadrant drag {} mismatch", label);
    }
}

#[test]
fn probe_box_select_hold_note_partial_intersections() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 10,
        lane: 1,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 1000.0 },
        sound_effect: None,
    });
    let mut screen = EditorScreen::new(EditorState::new(chart));
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;

    let cases = [
        ("head-only", 800.0, 1100.0, lane1_y, lane1_y + 12.0, true),
        ("tail-only", 2200.0, 1900.0, lane1_y, lane1_y + 12.0, true),
        ("middle-only", 1400.0, 1600.0, lane1_y, lane1_y + 12.0, true),
        ("outside-left", 500.0, 990.0, lane1_y, lane1_y + 12.0, false),
        ("outside-right", 2500.0, 2010.0, lane1_y, lane1_y + 12.0, false),
        ("adjacent-lane-above", 1000.0, 2000.0, lane0_y, lane0_y + 12.0, false),
        ("adjacent-lane-below", 1000.0, 2000.0, lane2_y, lane2_y + 12.0, false),
    ];

    for (label, t0, t1, y0, y1, should_select) in cases {
        // Use TapNote so pressing on the hold body in middle-only still tests BoxSelect
        // rather than Select's MoveNote hit-test.
        screen.active_tool = EditorTool::TapNote;
        screen.editor_state.clear_selection();
        let x0 = screen.viewport.time_to_x(t0, metrics.lanes_rect.x);
        let x1 = screen.viewport.time_to_x(t1, metrics.lanes_rect.x);
        screen.begin_pointer_down(x0, y0, &metrics, false);
        screen.update_pointer_move(x1, y1, &metrics);
        screen.end_pointer_up(x1, y1, &metrics);
        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(
            screen.editor_state.selected_note_ids.contains(&10),
            should_select,
            "Hold partial intersection case '{}' failed",
            label
        );
    }
}

#[test]
fn probe_box_select_out_of_bounds_releases_and_non_finite_coords() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 200.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 3, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let start_x = screen.viewport.time_to_x(800.0, metrics.lanes_rect.x);
    let lane1_y = metrics.lane_rects[1].y + 15.0;

    // Release into negative x/y (above header and left of window) -> selects note #1 (lane 0, 200ms).
    screen.active_tool = EditorTool::TapNote;
    screen.begin_pointer_down(start_x, lane1_y, &metrics, false);
    screen.update_pointer_move(-200.0, -100.0, &metrics);
    screen.end_pointer_up(-200.0, -100.0, &metrics);
    assert_eq!(screen.active_drag, DragOperation::None);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert!(screen.editor_state.selected_note_ids.contains(&1));
    assert!(!screen.editor_state.selected_note_ids.contains(&2));
    assert_eq!(screen.editor_state.chart.notes.len(), 2);

    // Release into inspector & status bar (beyond right and bottom of lanes) -> selects note #2 (lane 3, 1500ms).
    let insp = metrics.inspector_rect.expect("inspector open");
    screen.active_tool = EditorTool::Eraser;
    screen.begin_pointer_down(start_x, lane1_y, &metrics, false);
    screen.update_pointer_move(insp.x + 50.0, metrics.status_bar.y + 10.0, &metrics);
    screen.end_pointer_up(insp.x + 50.0, metrics.status_bar.y + 10.0, &metrics);
    assert_eq!(screen.active_drag, DragOperation::None);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert!(screen.editor_state.selected_note_ids.contains(&2));
    assert_eq!(screen.editor_state.chart.notes.len(), 2);

    // Release into ruler (above lane 0) -> selects note #1.
    screen.active_tool = EditorTool::Select;
    screen.begin_pointer_down(start_x, lane1_y, &metrics, false);
    screen.update_pointer_move(metrics.ruler_rect.x + 5.0, metrics.ruler_rect.y + 5.0, &metrics);
    screen.end_pointer_up(metrics.ruler_rect.x + 5.0, metrics.ruler_rect.y + 5.0, &metrics);
    assert_eq!(screen.active_drag, DragOperation::None);
    assert!(screen.editor_state.selected_note_ids.contains(&1));

    // Non-finite pointer inputs must never panic or corrupt chart state.
    for (bad_x, bad_y) in [
        (f32::NAN, f32::NAN),
        (f32::INFINITY, lane1_y),
        (f32::NEG_INFINITY, f32::INFINITY),
    ] {
        screen.begin_pointer_down(bad_x, bad_y, &metrics, false);
        assert_eq!(screen.active_drag, DragOperation::None);

        screen.active_tool = EditorTool::Select;
        screen.begin_pointer_down(start_x, lane1_y, &metrics, false);
        screen.update_pointer_move(bad_x, bad_y, &metrics);
        screen.end_pointer_up(bad_x, bad_y, &metrics);
        assert_eq!(screen.active_drag, DragOperation::None);
        assert!(screen.editor_state.chart.validate().is_ok());
    }
}

#[test]
fn probe_box_select_empty_box_and_shift_additive_in_tap_and_eraser() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    let mut screen = EditorScreen::new(EditorState::new(chart));
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane3_y = metrics.lane_rects[3].y + 10.0;
    let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
    let x_2500 = screen.viewport.time_to_x(2500.0, metrics.lanes_rect.x);

    for (tool, tab) in [
        (EditorTool::TapNote, InspectorTab::Timing),
        (EditorTool::Eraser, InspectorTab::Chart),
    ] {
        // Empty box without Shift: clears selection, switches to Select + Select tab, no chart mutation.
        screen.editor_state.select_note(1);
        screen.active_tool = tool;
        screen.active_inspector_tab = tab;
        screen.begin_pointer_down(x_2000, lane3_y, &metrics, false);
        screen.update_pointer_move(x_2500, lane3_y + 15.0, &metrics);
        screen.end_pointer_up(x_2500, lane3_y + 15.0, &metrics);

        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
        assert!(screen.editor_state.selected_note_ids.is_empty());
        assert_eq!(screen.editor_state.chart.notes.len(), 1);

        // Empty box WITH Shift: preserves existing selection, switches to Select + Select tab.
        screen.editor_state.select_note(1);
        screen.active_tool = tool;
        screen.active_inspector_tab = tab;
        screen.begin_pointer_down(x_2000, lane3_y, &metrics, true);
        screen.update_pointer_move(x_2500, lane3_y + 15.0, &metrics);
        screen.end_pointer_up(x_2500, lane3_y + 15.0, &metrics);

        assert_eq!(screen.active_tool, EditorTool::Select);
        assert_eq!(screen.active_inspector_tab, InspectorTab::Select);
        assert!(screen.editor_state.selected_note_ids.contains(&1));
        assert_eq!(screen.editor_state.chart.notes.len(), 1);
    }
}

#[test]
fn probe_box_select_mid_drag_pan_zoom_negative_lead_in_and_hold_exclusion() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 0.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 3, lane: 1, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 4, lane: 1, time_ms: 2500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;

    // 1. Box entirely within negative lead-in [-140, -10] selects nothing (not even note at 0.0 ms).
    assert!(screen.viewport.scroll_start_ms <= -150.0);
    let x_neg140 = screen.viewport.time_to_x(-140.0, metrics.lanes_rect.x);
    let x_neg10 = screen.viewport.time_to_x(-10.0, metrics.lanes_rect.x);
    screen.active_tool = EditorTool::Select;
    screen.begin_pointer_down(x_neg140, lane0_y, &metrics, false);
    screen.update_pointer_move(x_neg10, lane0_y + 10.0, &metrics);
    screen.end_pointer_up(x_neg10, lane0_y + 10.0, &metrics);
    assert!(screen.editor_state.selected_note_ids.is_empty());

    // 2. Box starting in negative lead-in (-100 ms) to +600 ms selects notes #1 (0 ms) and #2 (500 ms).
    let x_neg100 = screen.viewport.time_to_x(-100.0, metrics.lanes_rect.x);
    let x_600 = screen.viewport.time_to_x(600.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_neg100, lane0_y, &metrics, false);
    screen.update_pointer_move(x_600, lane0_y + 10.0, &metrics);
    screen.end_pointer_up(x_600, lane0_y + 10.0, &metrics);
    assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
    assert!(screen.editor_state.selected_note_ids.contains(&1));
    assert!(screen.editor_state.selected_note_ids.contains(&2));

    // 3. Mid-drag viewport pan + zoom: anchor at 400 ms, pan +1000 ms & zoom 2.0x, release at 2000 ms.
    screen.editor_state.clear_selection();
    let x_400 = screen.viewport.time_to_x(400.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_400, lane0_y, &metrics, false);
    screen.update_pointer_move(x_400 + 20.0, lane1_y, &metrics);
    screen.viewport.pan_by_ms(1000.0);
    screen.viewport.zoom_around_x(2.0, metrics.lanes_rect.x + 200.0, metrics.lanes_rect.x);
    let x_2000_after = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
    screen.update_pointer_move(x_2000_after, lane1_y, &metrics);
    screen.end_pointer_up(x_2000_after, lane1_y, &metrics);

    let mut got: Vec<u64> = screen.editor_state.selected_note_ids.iter().copied().collect();
    got.sort_unstable();
    assert_eq!(got, vec![2, 3], "Mid-drag pan+zoom box selection must preserve start_time_ms anchor");

    // 4. HoldNote drag must NOT box-select or switch tool/tab even over existing notes.
    screen.editor_state.clear_selection();
    screen.active_tool = EditorTool::HoldNote;
    screen.active_inspector_tab = InspectorTab::Timing;
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    let x_2000 = screen.viewport.time_to_x(2000.0, metrics.lanes_rect.x);
    assert!(metrics.lanes_rect.contains(x_1500, lane2_y));
    screen.begin_pointer_down(x_1500, lane2_y, &metrics, false);
    screen.update_pointer_move(x_2000, lane0_y, &metrics);
    assert!(matches!(screen.active_drag, DragOperation::CreateHold { .. }));
    screen.end_pointer_up(x_2000, lane0_y, &metrics);
    assert_eq!(screen.active_tool, EditorTool::HoldNote);
    assert_eq!(screen.active_inspector_tab, InspectorTab::Timing);
    assert!(screen.editor_state.selected_note_ids.is_empty());
    assert_eq!(screen.editor_state.chart.notes.len(), 5);
}

fn find_note(screen: &EditorScreen, id: u64) -> &Note {
    screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("Expected note #{} to exist", id))
}

#[test]
fn probe_multi_note_drag_7k_lane_clamping_middle_anchor_and_out_of_bounds() {
    let mut chart = build_chart("7K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 1, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 2, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 3, lane: 4, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter); // 500ms step
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 7, true, true);

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);
    screen.editor_state.select_note(3);

    // 1. Grab middle note (#2 at lane 2, 1000ms) and drag far above ruler (y = -200.0).
    // Raw delta_lane = 0 - 2 = -2, but min_lane = 1 so clamped_delta_lane must be -1 -> lanes (0, 1, 3).
    let lane2_y = metrics.lane_rects[2].y + 10.0;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1000, lane2_y, &metrics, false);
    screen.update_pointer_move(x_1500, -200.0, &metrics);
    match &screen.active_drag {
        DragOperation::MoveNote {
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            assert_eq!(*current_delta_lane, -1);
            assert_relative_eq!(*current_delta_ms, 500.0, epsilon = 1e-6);
        }
        other => panic!("Expected MoveNote drag, got {:?}", other),
    }
    screen.end_pointer_up(x_1500, -200.0, &metrics);

    assert_eq!(find_note(&screen, 1).lane, 0);
    assert_eq!(find_note(&screen, 2).lane, 1);
    assert_eq!(find_note(&screen, 3).lane, 3);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 3).time_ms, 2000.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 2. Grab middle note (#2, now at lane 1, 1500ms) and drag far below status bar.
    // Raw delta_lane = 6 - 1 = +5, but max_lane = 3 so clamped_delta_lane must be +3 -> lanes (3, 4, 6).
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let far_below_y = metrics.status_bar.bottom() + 200.0;
    screen.begin_pointer_down(x_1500, lane1_y, &metrics, false);
    screen.update_pointer_move(x_1500, far_below_y, &metrics);
    match &screen.active_drag {
        DragOperation::MoveNote {
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            assert_eq!(*current_delta_lane, 3);
            assert_relative_eq!(*current_delta_ms, 0.0, epsilon = 1e-6);
        }
        other => panic!("Expected MoveNote drag, got {:?}", other),
    }
    screen.end_pointer_up(x_1500, far_below_y, &metrics);

    assert_eq!(find_note(&screen, 1).lane, 3);
    assert_eq!(find_note(&screen, 2).lane, 4);
    assert_eq!(find_note(&screen, 3).lane, 6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 3. Full 7K span (lane 0 + lane 6 selected): lane delta clamps to 0 while time delta still applies.
    screen.active_tool = EditorTool::TapNote;
    screen.handle_canvas_click(0, 500.0);
    let id_lane0 = screen
        .editor_state
        .chart
        .notes
        .iter()
        .find(|n| n.lane == 0)
        .unwrap()
        .id;
    screen.active_tool = EditorTool::Select;
    screen.editor_state.clear_selection();
    screen.editor_state.select_note(id_lane0);
    screen.editor_state.select_note(3); // lane 6 @ 2000ms

    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1000, far_below_y, &metrics);
    match &screen.active_drag {
        DragOperation::MoveNote {
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            assert_eq!(*current_delta_lane, 0);
            assert_relative_eq!(*current_delta_ms, 500.0, epsilon = 1e-6);
        }
        other => panic!("Expected MoveNote drag, got {:?}", other),
    }
    screen.end_pointer_up(x_1000, far_below_y, &metrics);

    assert_eq!(find_note(&screen, id_lane0).lane, 0);
    assert_eq!(find_note(&screen, 3).lane, 6);
    assert_relative_eq!(find_note(&screen, id_lane0).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 3).time_ms, 2500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_multi_note_drag_mixed_tap_hold_overlap_rejection_and_duration_preservation() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    // Selected: Tap #1 (lane 0, 500ms) + Hold #2 (lane 1, 500ms, dur 500ms).
    // Unselected blocker: Tap #3 (lane 2, 1250ms).
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note {
        id: 2,
        lane: 1,
        time_ms: 500.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    });
    chart.notes.push(Note { id: 3, lane: 2, time_ms: 1250.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter); // 500ms step
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);

    // 1. Drag (+1 lane, +500ms): Tap #1 -> (lane 1, 1000ms) [clear], Hold #2 -> (lane 2, 1000..1500ms) [collides with #3 @ 1250ms].
    // Must atomically reject: NEITHER note moves and undo count is unchanged.
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let prev_undo = screen.editor_state.undo_stack.undo_count();

    screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1000, lane1_y, &metrics);
    screen.end_pointer_up(x_1000, lane1_y, &metrics);

    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert_eq!(find_note(&screen, 1).lane, 0);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 500.0, epsilon = 1e-6);
    assert_eq!(find_note(&screen, 2).lane, 1);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 2. Grab Hold #2 by its body (at 700ms, pointer_offset_ms = 200ms) and drag (+1 lane, +0ms)
    // so Hold #2 lands at lane 2 [500..1000ms] (before blocker #3 @ 1250ms) and Tap #1 -> lane 1 @ 500ms.
    let x_700 = screen.viewport.time_to_x(700.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_700, lane1_y, &metrics, false);
    screen.update_pointer_move(x_700, lane2_y, &metrics);
    screen.end_pointer_up(x_700, lane2_y, &metrics);

    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo + 1);
    assert_eq!(find_note(&screen, 1).lane, 1);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 500.0, epsilon = 1e-6);
    assert_eq!(find_note(&screen, 2).lane, 2);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 3. Drag forward by +250ms (Eighth grid) so Hold #2 ends at exactly 1250ms touching unselected Tap #3.
    screen.set_grid_division(GridDivision::Eighth); // 250ms step
    let x_950 = screen.viewport.time_to_x(950.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_700, lane2_y, &metrics, false);
    screen.update_pointer_move(x_950, lane2_y, &metrics);
    screen.end_pointer_up(x_950, lane2_y, &metrics);

    assert_relative_eq!(find_note(&screen, 1).time_ms, 750.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 750.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_multi_note_drag_self_swap_horizontal_vertical_and_hold_tap() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane0_y = metrics.lane_rects[0].y + 10.0;
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);

    // 1. Horizontal forward self-swap: #1 (500->1000, onto #2's old slot) and #2 (1000->1500).
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1000, lane0_y, &metrics);
    screen.end_pointer_up(x_1000, lane0_y, &metrics);

    assert_relative_eq!(find_note(&screen, 1).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 2. Horizontal backward self-swap: grab #2 (1500->1000, onto #1's slot) and #1 (1000->500).
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1500, lane0_y, &metrics, false);
    screen.update_pointer_move(x_1000, lane0_y, &metrics);
    screen.end_pointer_up(x_1000, lane0_y, &metrics);

    assert_relative_eq!(find_note(&screen, 1).time_ms, 500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1000.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 3. Vertical self-swap across adjacent lanes: notes at (lane 1, 500ms) and (lane 2, 500ms) dragged down +1 lane.
    let mut chart2 = build_chart("4K", 120.0, (4, 4));
    chart2.notes.push(Note { id: 10, lane: 1, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart2.notes.push(Note { id: 11, lane: 2, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    let mut screen2 = EditorScreen::new(EditorState::new(chart2));
    screen2.set_grid_division(GridDivision::Quarter);
    screen2.active_tool = EditorTool::Select;
    screen2.editor_state.select_note(10);
    screen2.editor_state.select_note(11);

    screen2.begin_pointer_down(x_500, lane1_y, &metrics, false);
    screen2.update_pointer_move(x_500, lane2_y, &metrics);
    screen2.end_pointer_up(x_500, lane2_y, &metrics);

    assert_eq!(find_note(&screen2, 10).lane, 2);
    assert_eq!(find_note(&screen2, 11).lane, 3);
    assert!(screen2.editor_state.chart.validate().is_ok());

    // 4. Same-lane Hold + Tap self-swap: Hold (lane 0, 500..1000ms) + Tap (lane 0, 1000ms) dragged +500ms.
    let mut chart3 = build_chart("4K", 120.0, (4, 4));
    chart3.notes.push(Note {
        id: 20,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    });
    chart3.notes.push(Note { id: 21, lane: 0, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None });
    let mut screen3 = EditorScreen::new(EditorState::new(chart3));
    screen3.set_grid_division(GridDivision::Quarter);
    screen3.active_tool = EditorTool::Select;
    screen3.editor_state.select_note(20);
    screen3.editor_state.select_note(21);

    screen3.begin_pointer_down(x_500, lane0_y, &metrics, false);
    screen3.update_pointer_move(x_1000, lane0_y, &metrics);
    screen3.end_pointer_up(x_1000, lane0_y, &metrics);

    assert_relative_eq!(find_note(&screen3, 20).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen3, 20).duration_ms(), 500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen3, 21).time_ms, 1500.0, epsilon = 1e-6);
    assert!(screen3.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_multi_note_drag_time_clamping_near_zero_with_later_anchor() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 0, time_ms: 250.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 1, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter); // 500ms step
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);

    // 1. Grab later note #2 (1500ms) and drag far left (x = -300.0, past 0ms).
    // Earliest note #1 is at 250ms, so delta_ms must clamp to -250ms -> #1 @ 0ms, #2 @ 1250ms.
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1500, lane1_y, &metrics, false);
    screen.update_pointer_move(-300.0, lane1_y, &metrics);
    match &screen.active_drag {
        DragOperation::MoveNote {
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            assert_eq!(*current_delta_lane, 0);
            assert_relative_eq!(*current_delta_ms, -250.0, epsilon = 1e-6);
        }
        other => panic!("Expected MoveNote drag, got {:?}", other),
    }
    screen.end_pointer_up(-300.0, lane1_y, &metrics);

    assert_relative_eq!(find_note(&screen, 1).time_ms, 0.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1250.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // 2. Now earliest note #1 is at 0.0ms: dragging #2 left AND down +1 lane must clamp delta_ms to 0.0
    // while still moving both notes down +1 lane.
    let x_1250 = screen.viewport.time_to_x(1250.0, metrics.lanes_rect.x);
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    screen.begin_pointer_down(x_1250, lane1_y, &metrics, false);
    screen.update_pointer_move(x_500, lane2_y, &metrics);
    match &screen.active_drag {
        DragOperation::MoveNote {
            current_delta_lane,
            current_delta_ms,
            ..
        } => {
            assert_eq!(*current_delta_lane, 1);
            assert_relative_eq!(*current_delta_ms, 0.0, epsilon = 1e-6);
        }
        other => panic!("Expected MoveNote drag, got {:?}", other),
    }
    screen.end_pointer_up(x_500, lane2_y, &metrics);

    assert_eq!(find_note(&screen, 1).lane, 1);
    assert_eq!(find_note(&screen, 2).lane, 2);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 0.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1250.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_multi_note_drag_non_finite_coordinates_move_and_up() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 1, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note { id: 2, lane: 2, time_ms: 1000.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 4, true, true);
    let lane1_y = metrics.lane_rects[1].y + 10.0;
    let lane2_y = metrics.lane_rects[2].y + 10.0;
    let x_500 = screen.viewport.time_to_x(500.0, metrics.lanes_rect.x);
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);

    let bad_coords = [
        (f32::NAN, lane2_y),
        (x_1000, f32::NAN),
        (f32::INFINITY, f32::NEG_INFINITY),
        (f32::NEG_INFINITY, f32::INFINITY),
    ];

    for (bad_x, bad_y) in bad_coords {
        let prev_undo = screen.editor_state.undo_stack.undo_count();
        screen.begin_pointer_down(x_500, lane1_y, &metrics, false);
        // Move to a valid preview position first (+1 lane, +500ms).
        screen.update_pointer_move(x_1000, lane2_y, &metrics);
        // Feed non-finite coordinates to update_pointer_move: must ignore and preserve valid deltas.
        screen.update_pointer_move(bad_x, bad_y, &metrics);
        match &screen.active_drag {
            DragOperation::MoveNote {
                current_delta_lane,
                current_delta_ms,
                ..
            } => {
                assert_eq!(*current_delta_lane, 1);
                assert!(current_delta_ms.is_finite());
                assert_relative_eq!(*current_delta_ms, 500.0, epsilon = 1e-6);
            }
            other => panic!("Expected MoveNote drag to remain active, got {:?}", other),
        }

        // Release with non-finite coordinates: must cancel cleanly without mutating chart or undo stack.
        screen.end_pointer_up(bad_x, bad_y, &metrics);
        assert_eq!(screen.active_drag, DragOperation::None);
        assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
        assert_eq!(find_note(&screen, 1).lane, 1);
        assert_relative_eq!(find_note(&screen, 1).time_ms, 500.0, epsilon = 1e-6);
        assert_eq!(find_note(&screen, 2).lane, 2);
        assert_relative_eq!(find_note(&screen, 2).time_ms, 1000.0, epsilon = 1e-6);
        assert!(screen.editor_state.chart.validate().is_ok());
    }
}

#[test]
fn probe_multi_note_drag_atomic_undo_redo_and_selection_preservation() {
    let mut chart = build_chart("7K", 120.0, (4, 4));
    chart.notes.push(Note { id: 1, lane: 1, time_ms: 500.0, note_type: NoteType::Tap, sound_effect: None });
    chart.notes.push(Note {
        id: 2,
        lane: 3,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 750.0 },
        sound_effect: None,
    });
    chart.notes.push(Note { id: 3, lane: 5, time_ms: 1500.0, note_type: NoteType::Tap, sound_effect: None });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    screen.active_tool = EditorTool::Select;
    let metrics = EditorLayoutMetrics::compute(1280.0, 720.0, 7, true, true);

    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);
    screen.editor_state.select_note(3);

    let lane3_y = metrics.lane_rects[3].y + 10.0;
    let lane4_y = metrics.lane_rects[4].y + 10.0;
    let x_1000 = screen.viewport.time_to_x(1000.0, metrics.lanes_rect.x);
    let x_1500 = screen.viewport.time_to_x(1500.0, metrics.lanes_rect.x);

    let prev_undo = screen.editor_state.undo_stack.undo_count();
    screen.begin_pointer_down(x_1000, lane3_y, &metrics, false);
    screen.update_pointer_move(x_1500, lane4_y, &metrics);
    screen.end_pointer_up(x_1500, lane4_y, &metrics);

    // Exactly one atomic undo entry added; selection preserved.
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo + 1);
    assert_eq!(screen.editor_state.selected_note_ids.len(), 3);
    assert_eq!(find_note(&screen, 1).lane, 2);
    assert_eq!(find_note(&screen, 2).lane, 4);
    assert_eq!(find_note(&screen, 3).lane, 6);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 750.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 3).time_ms, 2000.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Single Undo restores all 3 notes atomically.
    assert!(screen.editor_state.undo());
    assert_eq!(find_note(&screen, 1).lane, 1);
    assert_eq!(find_note(&screen, 2).lane, 3);
    assert_eq!(find_note(&screen, 3).lane, 5);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 750.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 3).time_ms, 1500.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Single Redo re-applies all 3 notes atomically.
    assert!(screen.editor_state.redo());
    assert_eq!(find_note(&screen, 1).lane, 2);
    assert_eq!(find_note(&screen, 2).lane, 4);
    assert_eq!(find_note(&screen, 3).lane, 6);
    assert_relative_eq!(find_note(&screen, 1).time_ms, 1000.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).time_ms, 1500.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 2).duration_ms(), 750.0, epsilon = 1e-6);
    assert_relative_eq!(find_note(&screen, 3).time_ms, 2000.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_copy_and_cut_empty_or_stale_selection_preserve_clipboard_and_undo_stack() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 2,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);
    assert_eq!(screen.copy_selected_notes(), 2);
    let expected_clipboard = screen.clipboard.clone();

    // Mark saved so we can also verify dirty-flag immutability on no-op copy/cut.
    screen.editor_state.mark_saved();
    let prev_undo = screen.editor_state.undo_stack.undo_count();
    let prev_redo = screen.editor_state.undo_stack.redo_count();

    // Empty selection: copy and cut must not overwrite clipboard or touch UndoStack/is_dirty.
    screen.editor_state.clear_selection();
    assert_eq!(screen.copy_selected_notes(), 0);
    assert_eq!(screen.clipboard, expected_clipboard);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert_eq!(screen.editor_state.undo_stack.redo_count(), prev_redo);
    assert!(!screen.editor_state.is_dirty);

    assert_eq!(screen.cut_selected_notes(), 0);
    assert_eq!(screen.clipboard, expected_clipboard);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert_eq!(screen.editor_state.undo_stack.redo_count(), prev_redo);
    assert!(!screen.editor_state.is_dirty);
    assert_eq!(screen.editor_state.chart.notes.len(), 2);

    // Stale/non-existent selected ID: copy and cut must still be no-ops.
    screen.editor_state.select_note(99_999);
    assert_eq!(screen.copy_selected_notes(), 0);
    assert_eq!(screen.cut_selected_notes(), 0);
    assert_eq!(screen.clipboard, expected_clipboard);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo);
    assert!(!screen.editor_state.is_dirty);
    assert_eq!(screen.editor_state.chart.notes.len(), 2);
}

#[test]
fn probe_paste_empty_clipboard_negative_and_non_finite_timestamps() {
    let mut screen = EditorScreen::new(EditorState::new(build_chart("4K", 120.0, (4, 4))));
    screen.set_grid_division(GridDivision::Quarter);
    screen.active_tool = EditorTool::TapNote;

    // Empty clipboard must reject cleanly without mutating chart, undo stack, or active tool.
    assert_eq!(screen.paste_notes_at_cursor(), 0);
    assert_eq!(screen.paste_notes_at(1000.0), 0);
    assert!(screen.editor_state.chart.notes.is_empty());
    assert_eq!(screen.editor_state.undo_stack.undo_count(), 0);
    assert_eq!(screen.active_tool, EditorTool::TapNote);

    // Seed clipboard with one valid Tap note.
    screen.clipboard.push(ClipboardNote {
        lane: 1,
        offset_ms: 0.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });

    // Non-finite base_time_ms passed to paste_notes_at must be rejected cleanly.
    for bad_base in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(screen.paste_notes_at(bad_base), 0);
        assert!(screen.editor_state.chart.notes.is_empty());
        assert_eq!(screen.editor_state.undo_stack.undo_count(), 0);
    }

    // Negative base_time_ms clamps to 0.0 and produces a valid note.
    assert_eq!(screen.paste_notes_at(-500.0), 1);
    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert_relative_eq!(screen.editor_state.chart.notes[0].time_ms, 0.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Undo so 0.0ms is free again, then probe negative and non-finite cursor_time_ms.
    assert!(screen.editor_state.undo());
    assert!(screen.editor_state.chart.notes.is_empty());

    screen.editor_state.cursor_time_ms = -250.0;
    assert_eq!(screen.paste_notes_at_cursor(), 1);
    assert_relative_eq!(screen.editor_state.chart.notes[0].time_ms, 0.0, epsilon = 1e-6);
    assert!(screen.editor_state.chart.validate().is_ok());

    // With 0.0ms occupied, non-finite cursor_time_ms must not panic or corrupt chart.
    for bad_cursor in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        screen.editor_state.cursor_time_ms = bad_cursor;
        let _ = screen.paste_notes_at_cursor();
        assert!(screen.editor_state.chart.validate().is_ok());
        assert!(screen
            .editor_state
            .chart
            .notes
            .iter()
            .all(|n| n.time_ms.is_finite() && n.time_ms >= 0.0));
    }
}

#[test]
fn probe_paste_partial_overlap_skips_conflicts_and_single_undo_reverts() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    // Source pattern to copy (at 0ms, 250ms, 500ms).
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 0.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 1,
        time_ms: 250.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 3,
        lane: 2,
        time_ms: 500.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    // Existing blocker at destination: lane 1 @ 2400ms overlaps pasted Hold [2250ms, 2750ms).
    chart.notes.push(Note {
        id: 4,
        lane: 1,
        time_ms: 2400.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    assert!(chart.validate().is_ok());

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);
    screen.editor_state.select_note(3);
    assert_eq!(screen.copy_selected_notes(), 3);

    let prev_undo = screen.editor_state.undo_stack.undo_count();
    let pasted = screen.paste_notes_at(2000.0);
    assert_eq!(pasted, 2, "Expected 2 valid notes pasted and 1 overlapping Hold skipped");
    assert_eq!(screen.editor_state.chart.notes.len(), 6);
    assert_eq!(screen.editor_state.undo_stack.undo_count(), prev_undo + 1);
    assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
    assert_eq!(screen.active_tool, EditorTool::Select);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Verify exact pasted positions (lane 0 @ 2000ms and lane 2 @ 2500ms).
    assert!(screen
        .editor_state
        .chart
        .notes
        .iter()
        .any(|n| n.lane == 0 && (n.time_ms - 2000.0).abs() < 1e-6));
    assert!(screen
        .editor_state
        .chart
        .notes
        .iter()
        .any(|n| n.lane == 2 && (n.time_ms - 2500.0).abs() < 1e-6));

    // Single Undo removes both pasted notes atomically; single Redo restores both.
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.notes.len(), 4);
    assert!(screen.editor_state.chart.validate().is_ok());

    assert!(screen.editor_state.redo());
    assert_eq!(screen.editor_state.chart.notes.len(), 6);
    assert!(screen.editor_state.chart.validate().is_ok());
}

#[test]
fn probe_paste_malformed_adversarial_clipboard_entries() {
    let mut screen = EditorScreen::new(EditorState::new(build_chart("4K", 120.0, (4, 4))));

    screen.clipboard = vec![
        // Non-finite offsets -> must be skipped.
        ClipboardNote {
            lane: 0,
            offset_ms: f64::NAN,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: f64::INFINITY,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: f64::NEG_INFINITY,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        // Invalid Hold durations -> must be skipped.
        ClipboardNote {
            lane: 0,
            offset_ms: 100.0,
            note_type: NoteType::Hold { duration_ms: 0.0 },
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: 200.0,
            note_type: NoteType::Hold { duration_ms: -250.0 },
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: 300.0,
            note_type: NoteType::Hold { duration_ms: f64::NAN },
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: 400.0,
            note_type: NoteType::Hold {
                duration_ms: f64::INFINITY,
            },
            sound_effect: None,
        },
        // Out-of-bounds lanes for 4K -> must be skipped.
        ClipboardNote {
            lane: 4,
            offset_ms: 0.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: u32::MAX,
            offset_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        // Invalid sound_effect volumes -> must not produce an invalid chart.
        ClipboardNote {
            lane: 3,
            offset_ms: 0.0,
            note_type: NoteType::Tap,
            sound_effect: Some(SoundEffect {
                sample: "nan.wav".to_string(),
                volume: f32::NAN,
            }),
        },
        ClipboardNote {
            lane: 3,
            offset_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: Some(SoundEffect {
                sample: "neg.wav".to_string(),
                volume: -0.5,
            }),
        },
        ClipboardNote {
            lane: 3,
            offset_ms: 1000.0,
            note_type: NoteType::Tap,
            sound_effect: Some(SoundEffect {
                sample: "loud.wav".to_string(),
                volume: 2.0,
            }),
        },
        // Duplicate/overlapping entries within clipboard itself:
        // 1) Valid Tap on lane 0 @ +0ms, followed by exact duplicate (must skip duplicate).
        ClipboardNote {
            lane: 0,
            offset_ms: 0.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: 0,
            offset_ms: 0.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        // 2) Valid Hold on lane 1 @ [0, 500), overlapping Tap @ +250ms (skip), touching Tap @ +500ms (accept).
        ClipboardNote {
            lane: 1,
            offset_ms: 0.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        },
        ClipboardNote {
            lane: 1,
            offset_ms: 250.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: 1,
            offset_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        // 3) Out-of-order overlap: Tap on lane 2 @ +250ms (accept), followed by Hold @ [0, 500) (skip).
        ClipboardNote {
            lane: 2,
            offset_ms: 250.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        },
        ClipboardNote {
            lane: 2,
            offset_ms: 0.0,
            note_type: NoteType::Hold { duration_ms: 500.0 },
            sound_effect: None,
        },
    ];

    let pasted = screen.paste_notes_at(1000.0);
    assert!(pasted >= 4, "Expected valid non-overlapping clipboard entries to paste");
    assert!(
        screen.editor_state.chart.validate().is_ok(),
        "Chart must remain valid after pasting adversarial clipboard: {:?}",
        screen.editor_state.chart.validate()
    );
}

#[test]
fn probe_sequential_pastes_unique_ids_and_undo_redo_interleaving() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    chart.notes.push(Note {
        id: 1,
        lane: 0,
        time_ms: 0.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    });
    chart.notes.push(Note {
        id: 2,
        lane: 3,
        time_ms: 250.0,
        note_type: NoteType::Hold { duration_ms: 250.0 },
        sound_effect: None,
    });

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    screen.editor_state.select_note(1);
    screen.editor_state.select_note(2);
    assert_eq!(screen.copy_selected_notes(), 2);

    let assert_invariants = |screen: &EditorScreen| {
        let ids: HashSet<u64> = screen.editor_state.chart.notes.iter().map(|n| n.id).collect();
        assert_eq!(
            ids.len(),
            screen.editor_state.chart.notes.len(),
            "All note IDs must be strictly unique"
        );
        assert!(
            screen.editor_state.chart.validate().is_ok(),
            "Chart validation failed: {:?}",
            screen.editor_state.chart.validate()
        );
    };

    // Five sequential pastes at distinct cursor positions.
    for step in 1..=5 {
        screen.editor_state.cursor_time_ms = step as f64 * 1000.0;
        assert_eq!(screen.paste_notes_at_cursor(), 2);
        assert_eq!(screen.editor_state.chart.notes.len(), 2 + step * 2);
        assert_invariants(&screen);
    }

    // Interleave Undo / Redo / new Paste.
    assert!(screen.editor_state.undo()); // back to 4 pastes (10 notes)
    assert_invariants(&screen);
    assert!(screen.editor_state.undo()); // back to 3 pastes (8 notes)
    assert_invariants(&screen);
    assert!(screen.editor_state.redo()); // forward to 4 pastes (10 notes)
    assert_invariants(&screen);

    // Paste at a new cursor position (truncates redo branch, allocates strictly fresh IDs).
    screen.editor_state.cursor_time_ms = 6000.0;
    assert_eq!(screen.paste_notes_at_cursor(), 2);
    assert_eq!(screen.editor_state.chart.notes.len(), 12);
    assert!(!screen.editor_state.redo());
    assert_invariants(&screen);

    // Undo all 5 paste commands back to the original 2 notes, then redo all 5.
    for _ in 0..5 {
        assert!(screen.editor_state.undo());
        assert_invariants(&screen);
    }
    assert_eq!(screen.editor_state.chart.notes.len(), 2);
    assert!(!screen.editor_state.undo());

    for _ in 0..5 {
        assert!(screen.editor_state.redo());
        assert_invariants(&screen);
    }
    assert_eq!(screen.editor_state.chart.notes.len(), 12);
    assert!(!screen.editor_state.redo());
}

#[test]
fn probe_cut_undo_restores_originals_and_preserves_clipboard_for_paste() {
    let mut chart = build_chart("4K", 120.0, (4, 4));
    let snare = SoundEffect {
        sample: "snare.wav".to_string(),
        volume: 0.8,
    };
    let orig_1 = Note {
        id: 10,
        lane: 0,
        time_ms: 500.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    let orig_2 = Note {
        id: 20,
        lane: 2,
        time_ms: 1000.0,
        note_type: NoteType::Hold { duration_ms: 500.0 },
        sound_effect: Some(snare.clone()),
    };
    let untouched = Note {
        id: 30,
        lane: 3,
        time_ms: 2000.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    chart.notes.push(orig_1.clone());
    chart.notes.push(orig_2.clone());
    chart.notes.push(untouched.clone());

    let mut screen = EditorScreen::new(EditorState::new(chart));
    screen.set_grid_division(GridDivision::Quarter);
    screen.editor_state.select_note(10);
    screen.editor_state.select_note(20);

    // Cut 2 selected notes.
    assert_eq!(screen.cut_selected_notes(), 2);
    assert_eq!(screen.editor_state.chart.notes.len(), 1);
    assert!(screen.editor_state.selected_note_ids.is_empty());
    assert_eq!(screen.clipboard.len(), 2);
    let clipboard_after_cut = screen.clipboard.clone();

    // Undo restores original notes with exact IDs and payloads while keeping clipboard intact.
    assert!(screen.editor_state.undo());
    assert_eq!(screen.editor_state.chart.notes.len(), 3);
    assert_eq!(find_note(&screen, 10), &orig_1);
    assert_eq!(find_note(&screen, 20), &orig_2);
    assert_eq!(find_note(&screen, 30), &untouched);
    assert_eq!(screen.clipboard, clipboard_after_cut);
    assert!(screen.editor_state.chart.validate().is_ok());

    // Subsequent Paste uses the preserved clipboard and assigns strictly new unique IDs.
    screen.editor_state.cursor_time_ms = 4000.0;
    assert_eq!(screen.paste_notes_at_cursor(), 2);
    assert_eq!(screen.editor_state.chart.notes.len(), 5);
    assert!(screen.editor_state.chart.validate().is_ok());

    let pasted_ids: Vec<u64> = screen.editor_state.selected_note_ids.iter().copied().collect();
    assert_eq!(pasted_ids.len(), 2);
    for id in &pasted_ids {
        assert!(*id != 10 && *id != 20 && *id != 30);
    }
    assert!(screen.editor_state.chart.notes.iter().any(|n| {
        pasted_ids.contains(&n.id)
            && n.lane == 0
            && (n.time_ms - 4000.0).abs() < 1e-6
            && n.note_type == NoteType::Tap
    }));
    assert!(screen.editor_state.chart.notes.iter().any(|n| {
        pasted_ids.contains(&n.id)
            && n.lane == 2
            && (n.time_ms - 4500.0).abs() < 1e-6
            && n.note_type == NoteType::Hold { duration_ms: 500.0 }
            && n.sound_effect == Some(snare.clone())
    }));
}
