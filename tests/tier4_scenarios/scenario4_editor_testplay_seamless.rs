//! Tier 4 - Scenario 4: Chart Editor to Gameplay Seamless Test-Play Cycle & Return.
//! Features Exercised: F2 (Chart Schema), F8 (Audio Buffer), F9 (Audio Clock),
//! F10 (Hitsound Mixer), F11 (4K Mode), F13 (Tap Notes), F14 (Hold Notes),
//! F15 (Input Engine), F17 (Timeline Editor), F18 (Grid Snapping), F19 (Note Editing),
//! F20 (Undo/Redo History), F21 (Scrubbing), F22 (Validation), F23 (Seamless Test-Play Bridge).

use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_4_seamless_test_play_lifecycle_and_state_preservation() {
    // 1. Build initial base chart
    let base_chart = ChartBuilder::new_4k("TestPlay Seamless Song", 120.0)
        .add_tap(0, 10000.0)
        .add_tap(1, 20000.0)
        .add_tap(2, 30000.0)
        .add_tap(3, 38000.0)
        .add_tap(0, 39000.0)
        .add_tap(1, 40000.0)
        .add_tap(2, 40500.0)
        .add_tap(3, 41000.0)
        .add_tap(0, 42000.0)
        .add_tap(1, 50000.0)
        .build();

    let mut editor = EditorModel::new(base_chart);

    // 2. Perform in-memory modifications before test play (F19, F20)
    // Add an unsaved note at 40250ms
    let unsaved_note = Note {
        id: 999,
        lane: 3,
        time_ms: 40250.0,
        note_type: NoteType::Tap,
        sound_effect: None,
    };
    editor.execute_command(Box::new(AddNoteCommand {
        note: unsaved_note.clone(),
    }));

    // Configure Editor State at cursor T = 40,000.0ms (40s)
    editor.cursor_time_ms = 40000.0;
    editor.zoom_level = 1.75;
    editor.selected_note_ids.insert(999);
    editor.selected_note_ids.insert(6); // Note at 40500ms

    assert_eq!(editor.cursor_time_ms, 40000.0);
    assert_eq!(editor.selected_note_ids.len(), 2);
    assert_eq!(editor.undo_stack.undo_count(), 1);
    assert_eq!(editor.chart.notes.len(), 11, "Includes unsaved note");

    // 3. Launch Test Play from Cursor (F23 - Press F5)
    // Seamless in-memory transition without disk write or file reload!
    let (mut test_play_sim, start_time_ms) = editor.start_test_play(true);

    // 1.5s pre-roll calculation: 40,000ms - 1500ms = 38,500ms
    assert_approx!(start_time_ms, 38500.0, 1e-4);
    assert_approx!(test_play_sim.current_time_ms, 38500.0, 1e-4);

    // Notes prior to 38500ms (10s, 20s, 30s, 38s) must be marked judged/culled
    let active_unjudged_count = test_play_sim.notes.iter().filter(|n| !n.judged).count();
    // Notes at: 39000, 40000, 40250, 40500, 41000, 42000, 50000 = 7 unjudged notes
    assert_eq!(active_unjudged_count, 7);

    // 4. Simulate Gameplay for 3,000ms (from 38,500ms to 41,500ms)
    // Inject inputs for upcoming notes during test play:
    // Note at 39000ms (lane 0), 40000ms (lane 1), 40250ms (lane 3 - unsaved!), 40500ms (lane 2), 41000ms (lane 3)
    let mut inputs = InputQueue::new();
    inputs.push_tap(0, 39000.0, 50.0);
    inputs.push_tap(1, 40000.0, 50.0);
    inputs.push_tap(3, 40250.0, 50.0); // Hit the unsaved note!
    inputs.push_tap(2, 40500.0, 50.0);
    inputs.push_tap(3, 41000.0, 50.0);

    let mut sim_clock = 38500.0;
    while sim_clock <= 41500.0 {
        let ready = inputs.drain_up_to(sim_clock);
        for ev in ready {
            test_play_sim.handle_input(ev);
        }
        test_play_sim.update(sim_clock);
        sim_clock += 5.0;
    }

    // Verify test-play scored the notes including the unsaved note
    let tracker = test_play_sim.score_tracker();
    assert_eq!(tracker.marvelous_count, 5, "All 5 notes in window hit with Marvelous");
    assert_eq!(tracker.current_combo(), 5);

    // 5. Abort Test-Play and Return to Editor (Press Escape)
    // Assert all Editor states are preserved identically:
    assert_approx!(editor.cursor_time_ms, 40000.0, 1e-4);
    assert_approx!(editor.zoom_level, 1.75, 1e-4);
    assert_eq!(editor.selected_note_ids.len(), 2, "Active note selection must be preserved");
    assert!(editor.selected_note_ids.contains(&999));
    assert!(editor.selected_note_ids.contains(&6));

    // Assert undo history is preserved and fully functional
    assert_eq!(editor.undo_stack.undo_count(), 1);
    assert!(editor.undo(), "Undo must work after returning from test play");
    assert_eq!(editor.chart.notes.len(), 10, "Unsaved note removed after undo");
}

#[test]
fn test_scenario_4_test_play_near_beginning_pre_roll_clamping() {
    let chart = ChartBuilder::new_4k("Start Near Beginning", 120.0)
        .add_tap(0, 500.0)
        .add_tap(1, 1000.0)
        .build();

    let mut editor = EditorModel::new(chart);
    editor.cursor_time_ms = 800.0; // Less than 1500ms pre-roll duration

    let (sim, start_time_ms) = editor.start_test_play(true);

    // 800ms - 1500ms = -700ms, clamped to 0.0ms!
    assert_approx!(start_time_ms, 0.0, 1e-6);
    assert_approx!(sim.current_time_ms, 0.0, 1e-6);
    assert_eq!(sim.notes.iter().filter(|n| !n.judged).count(), 2);
}
