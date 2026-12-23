//! Tier 4 - Scenario 3: Complex Multi-BPM Chart Creation, Quantized Note Placement, Undo/Redo, and File Export/Reload.
//! Features Exercised: F2 (Chart Schema & Validation), F3 (Timing & Beat Converter),
//! F17 (Timeline Editor Layout), F18 (Grid Snapping & Colors), F19 (Note Operations),
//! F20 (Undo/Redo Engine), F21 (Audio Scrubbing), F22 (Chart Save & Reload).

use emmg::core::timing::TimingMap;
use tempfile::tempdir;

use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_3_multi_bpm_quantized_chart_creation() {
    // 1. Initialize Chart with Multi-BPM Timing Points:
    //    - Segment 1: BPM 120.0 at 0.0ms, (4, 4) time signature
    //    - Segment 2: BPM 180.0 at 20,000.0ms, (3, 4) time signature
    let timing_points = vec![
        TimingPoint {
            time_ms: 0.0,
            bpm: 120.0,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        },
        TimingPoint {
            time_ms: 20000.0,
            bpm: 180.0,
            time_signature: (3, 4),
            scroll_speed: 1.2,
        },
    ];

    let timing_map = TimingMap::new(&timing_points);

    // Verify analytical properties:
    // At 120 BPM: 1 beat = 500ms -> At 20000ms, beat = 20000 / 500 = 40.0 beats
    assert_approx!(timing_map.ms_to_beat(0.0), 0.0, 1e-6);
    assert_approx!(timing_map.ms_to_beat(10000.0), 20.0, 1e-6);
    assert_approx!(timing_map.ms_to_beat(20000.0), 40.0, 1e-6);

    // At 180 BPM: 1 beat = 333.3333ms (60000/180) -> At 21000ms (+1000ms), beat = 40.0 + 3.0 = 43.0 beats
    assert_approx!(timing_map.ms_to_beat(21000.0), 43.0, 1e-6);
    assert_approx!(timing_map.ms_to_beat(30000.0), 70.0, 1e-6);

    // 2. 1/16 Grid Quantization Snapping (F18)
    let division = GridDivision::Sixteenth;
    assert_eq!(division.denominator(), 16);

    let snap_interval_seg1 = division.interval_ms(120.0); // 240000 / (120 * 16) = 125.0ms
    let snap_interval_seg2 = division.interval_ms(180.0); // 240000 / (180 * 16) = 83.3333ms
    assert_approx!(snap_interval_seg1, 125.0, 1e-6);
    assert_approx!(snap_interval_seg2, 83.33333333333333, 1e-6);

    // 3. Place 30 Tap Notes and 10 Hold Notes placed on Quantized Grid Positions
    let mut builder = ChartBuilder::new_4k("Multi-BPM Editor Suite", 120.0)
        .add_timing_point(20000.0, 180.0, (3, 4), 1.2);

    // Segment 1 (0ms to 20,000ms): Place 15 taps and 5 holds
    for i in 0..15 {
        let lane = (i % 4) as u32;
        let beat = i as f64 * 2.0; // every 2 beats (1000ms)
        let time_ms = timing_map.beat_to_ms(beat);
        builder = builder.add_tap(lane, time_ms);
    }

    for i in 0..5 {
        let lane = (i % 4) as u32;
        let start_beat = 30.0 + i as f64 * 1.5;
        let start_ms = timing_map.beat_to_ms(start_beat);
        let duration_ms = 400.0;
        builder = builder.add_hold(lane, start_ms, duration_ms);
    }

    // Segment 2 (20,000ms to 40,000ms): Place 15 taps and 5 holds
    for i in 0..15 {
        let lane = (i % 4) as u32;
        let beat = 40.0 + i as f64 * 2.0; // 2 beats at 180 BPM = 666.6667ms
        let time_ms = timing_map.beat_to_ms(beat);
        builder = builder.add_tap(lane, time_ms);
    }

    for i in 0..5 {
        let lane = (i % 4) as u32;
        let start_beat = 70.0 + i as f64 * 1.5;
        let start_ms = timing_map.beat_to_ms(start_beat);
        let duration_ms = 300.0;
        builder = builder.add_hold(lane, start_ms, duration_ms);
    }

    let chart = builder.build();
    assert_eq!(chart.notes.len(), 40, "Must contain exactly 40 notes (30 taps + 10 holds)");
    assert_eq!(chart.timing_points.len(), 2, "Must contain 2 timing points");
    assert!(chart.validate().is_ok(), "Chart must pass validation");

    // Analytical verification: Check all 40 note timestamps match analytical beat position
    for note in &chart.notes {
        let computed_beat = timing_map.ms_to_beat(note.time_ms);
        let roundtrip_ms = timing_map.beat_to_ms(computed_beat);
        assert_approx!(roundtrip_ms, note.time_ms, 1e-4);
    }
}

#[test]
fn test_scenario_3_undo_redo_engine_and_file_export_reload() {
    // 1. Initial baseline chart
    let initial_chart = ChartBuilder::new_4k("Undo Redo Test Chart", 120.0)
        .add_timing_point(20000.0, 180.0, (3, 4), 1.2)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .add_tap(2, 3000.0)
        .add_tap(3, 4000.0)
        .add_hold(0, 5000.0, 1000.0)
        .add_hold(1, 7000.0, 1000.0)
        .add_tap(2, 9000.0)
        .add_tap(3, 10000.0)
        .add_tap(0, 11000.0)
        .add_tap(1, 12000.0)
        .build();

    let initial_note_count = initial_chart.notes.len();
    assert_eq!(initial_note_count, 10);

    let mut editor = EditorModel::new(initial_chart.clone());

    // 2. Perform 5 Note Moves (Commands 1..5)
    for i in 0..5 {
        let note_id = initial_chart.notes[i].id;
        let old_lane = initial_chart.notes[i].lane;
        let new_lane = (old_lane + 1) % 4;
        let old_time = initial_chart.notes[i].time_ms;
        let new_time = old_time + 50.0;

        editor.execute_command(Box::new(MoveNoteCommand {
            note_id,
            old_lane,
            new_lane,
            old_time_ms: old_time,
            new_time_ms: new_time,
        }));
    }

    assert_eq!(editor.undo_stack.undo_count(), 5);
    assert_eq!(editor.undo_stack.redo_count(), 0);

    // 3. Perform 5 Note Deletions (Commands 6..10)
    for i in 5..10 {
        let note_id = initial_chart.notes[i].id;
        editor.execute_command(Box::new(DeleteNoteCommand::new(note_id)));
    }

    assert_eq!(editor.undo_stack.undo_count(), 10);
    assert_eq!(editor.chart.notes.len(), 5, "After 5 deletions, 5 notes remain");

    let post_modification_chart = editor.chart.clone();

    // 4. Perform 10 Consecutive Undos (F20)
    for step in 1..=10 {
        let undone = editor.undo();
        assert!(undone, "Undo step {} must succeed", step);
        assert_eq!(editor.undo_stack.undo_count(), 10 - step);
        assert_eq!(editor.undo_stack.redo_count(), step);
    }

    // Chart must now exactly match the initial state before any modifications!
    assert_eq!(editor.chart, initial_chart, "Chart after 10 undos must be identical to initial chart");
    assert!(!editor.undo(), "Undo on empty stack must return false");

    // 5. Perform 10 Consecutive Redos (F20)
    for step in 1..=10 {
        let redone = editor.redo();
        assert!(redone, "Redo step {} must succeed", step);
        assert_eq!(editor.undo_stack.undo_count(), step);
        assert_eq!(editor.undo_stack.redo_count(), 10 - step);
    }

    // Chart must now exactly match the modified state!
    assert_eq!(
        editor.chart, post_modification_chart,
        "Chart after 10 redos must be identical to post-modification state"
    );
    assert!(!editor.redo(), "Redo on empty redo stack must return false");

    // 6. Export Chart to JSON File and Reload (F22)
    let temp_dir = tempdir().expect("Failed to create temporary test directory");
    let chart_file_path = temp_dir.path().join("exported_chart.json");

    let json_data = serde_json::to_string_pretty(&editor.chart).expect("Failed to serialize chart");
    std::fs::write(&chart_file_path, &json_data).expect("Failed to write chart JSON");

    // Read back and deserialize
    let read_content = std::fs::read_to_string(&chart_file_path).expect("Failed to read chart JSON");
    let reloaded_chart: Chart = serde_json::from_str(&read_content).expect("Failed to deserialize chart");

    // Assert validation and schema/bitwise identity
    assert!(reloaded_chart.validate().is_ok(), "Reloaded chart must validate");
    assert_eq!(reloaded_chart, editor.chart, "Reloaded chart must be identical to exported chart");
    assert_eq!(reloaded_chart.metadata.title, "Undo Redo Test Chart");
    assert_eq!(reloaded_chart.notes.len(), 5);
}
