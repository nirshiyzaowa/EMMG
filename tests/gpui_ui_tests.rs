//! Headless GPUI UI tests using `#[gpui::test]` and `VisualTestContext`.
//!
//! Exercises rendering, keyboard routing, screen transitions, gameplay HUD,
//! settings overlay, and DAW editor view across all modes and inspector tabs.

use emmg::core::chart::{Chart, Note, NoteType, SongMetadata, SoundEffect, TimingPoint};
use emmg::core::judgment::Judgment;
use emmg::core::mode::GameState;
use emmg::core::scoring::{ClearBadge, Grade, ScoreSummary};
use emmg::editor::grid::GridDivision;
use emmg::ui::app::{AppView, Screen};
use emmg::ui::canvas::JudgmentSplashAnimation;
use emmg::ui::editor_view::{
    fallback_empty_editor_state, handle_editor_key_down, probe_chart_source_path,
    request_exit_to_song_select, save_editor_chart, save_editor_chart_and_proceed,
    stop_editor_playback, toggle_editor_playback,
    PendingEditorAction,
};
use emmg::ui::screens::editor::{
    DragOperation, EditorLayoutMetrics, EditorTool, HoverTarget, InspectorTab,
};
use emmg::ui::screens::results::ResultsScreen;
use emmg::ui::screens::settings::SettingsTab;
use gpui::{
    point, px, size, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, TestAppContext,
    VisualTestContext,
};
use std::path::PathBuf;

fn key_down(key: &str, cmd_or_ctrl: bool, shift: bool) -> KeyDownEvent {
    let modifiers = Modifiers {
        platform: cmd_or_ctrl,
        control: cmd_or_ctrl,
        shift,
        ..Default::default()
    };
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: Some(key.to_string()),
        },
        is_held: false,
    }
}

fn key_up(key: &str) -> KeyUpEvent {
    KeyUpEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: None,
        },
    }
}

fn make_sample_results() -> ResultsScreen {
    let summary = ScoreSummary {
        score: 985_000,
        accuracy: 98.75,
        grade: Grade::S,
        badge: ClearBadge::FullCombo,
        max_combo: 120,
        total_notes: 120,
        marvelous_count: 100,
        great_count: 15,
        good_count: 5,
        bad_count: 0,
        miss_count: 0,
    };
    ResultsScreen::new(
        "Test Song",
        "Test Artist",
        "Hard",
        8,
        "jacket.png",
        summary,
        &[-4.0, 0.0, 2.5, 8.0, -10.0],
    )
}

#[gpui::test]
async fn test_gpui_title_song_select_gameplay_results_settings_flow(cx: &mut TestAppContext) {
    let songs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs");
    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // 1. Title screen navigation & render
    window
        .update(&mut visual_cx, |view, win, cx| {
            assert!(matches!(view.router.current_screen, Screen::Title));
            view.handle_key_down(&key_down("down", false, false), win, cx);
            assert_eq!(view.router.title_menu_index, 1);
            view.handle_key_down(&key_down("up", false, false), win, cx);
            assert_eq!(view.router.title_menu_index, 0);
            // Enter Song Select Play
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::SongSelectPlay(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // 2. SongSelectPlay navigation & Settings overlay
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("up", false, false), win, cx);
            view.handle_key_down(&key_down("s", false, false), win, cx);
            assert!(view.router.settings_overlay.is_some());
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // Settings overlay key controls (left/right hi-speed, rebind, escape)
    window
        .update(&mut visual_cx, |view, win, cx| {
            let initial_hi = view.router.settings.hi_speed;
            view.handle_key_down(&key_down("right", false, false), win, cx);
            assert!(view.router.settings.hi_speed >= initial_hi);
            view.handle_key_down(&key_down("left", false, false), win, cx);
            if let Some(ref mut overlay) = view.router.settings_overlay {
                overlay.start_key_rebind("4K", 0);
            }
            view.handle_key_down(&key_down("a", false, false), win, cx);
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            assert!(view.router.settings_overlay.is_none());
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // 3. Start Gameplay from SongSelectPlay
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::Gameplay(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // Gameplay input (key down / key up) + Pause modal + Resume + Restart + Exit
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("d", false, false), win, cx);
            view.handle_key_down(&key_down("f", false, false), win, cx);
            view.handle_key_up(&key_up("d"), win, cx);
            view.handle_key_up(&key_up("f"), win, cx);

            // Pause
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            if let Screen::Gameplay(ref screen) = view.router.current_screen {
                assert!(screen.is_paused);
            }
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, win, cx| {
            // Navigate pause modal and resume
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("up", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            if let Screen::Gameplay(ref screen) = view.router.current_screen {
                assert!(!screen.is_paused);
            }

            // Pause again and select Restart (index 1)
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            if let Screen::Gameplay(ref screen) = view.router.current_screen {
                assert!(!screen.is_paused);
            }

            // Pause and Exit to Song Select (index 3)
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::SongSelectPlay(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // 4. Results Screen rendering and navigation
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.router.goto_results(make_sample_results());
            cx.notify();
            let _ = win;
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::SongSelectPlay(_)));
            // Go back to Title
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::Title));
            // Navigate to SongSelectEditor
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::SongSelectEditor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();
}

#[gpui::test]
async fn test_gpui_daw_editor_render_and_interactions(cx: &mut TestAppContext) {
    let songs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs");
    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);

    // Open a song in the editor via SongSelectEditor
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.router.goto_song_select_editor();
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("up", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // Exercise tools, grid/waveform toggles, zoom, cursor movement, and inspector tabs
    window
        .update(&mut visual_cx, |view, win, cx| {
            for k in ["1", "2", "3", "4", "w", "w", "g", "g", "+", "-", "right", "left", "home"] {
                handle_editor_key_down(view, &key_down(k, false, false), win, cx);
            }
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                assert_eq!(screen.active_tool, EditorTool::Eraser);
                screen.active_tool = EditorTool::Select;
                screen.active_inspector_tab = InspectorTab::Select;
                if let Some(first_id) = screen.editor_state.chart.notes.first().map(|n| n.id) {
                    screen.editor_state.selected_note_ids.insert(first_id);
                }
            }
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Switch to Chart inspector tab and render
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.active_inspector_tab = InspectorTab::Chart;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Switch to Timing inspector tab and render
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.active_inspector_tab = InspectorTab::Timing;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Playback toggle, stop, undo/redo, unsaved modal, and test-play roundtrip
    window
        .update(&mut visual_cx, |view, win, cx| {
            toggle_editor_playback(view, cx);
            stop_editor_playback(view, cx);

            // Create a dirty edit via tool placement and test undo/redo
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.active_tool = EditorTool::TapNote;
                screen.handle_canvas_click(0, 1234.5);
                assert!(screen.editor_state.is_dirty);
            }
            handle_editor_key_down(view, &key_down("z", true, false), win, cx);
            handle_editor_key_down(view, &key_down("y", true, false), win, cx);

            // Trigger unsaved prompt and cancel with Escape
            request_exit_to_song_select(view, cx);
            if let Screen::Editor(ref screen) = view.router.current_screen {
                assert!(screen.unsaved_prompt_open);
            }
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, win, cx| {
            handle_editor_key_down(view, &key_down("escape", false, false), win, cx);
            if let Screen::Editor(ref screen) = view.router.current_screen {
                assert!(!screen.unsaved_prompt_open);
            }
            assert!(view.editor_pending_action.is_none());

            // Launch Test Play from editor and return
            view.launch_editor_test_play(true, cx);
            assert!(matches!(view.router.current_screen, Screen::Gameplay(_)));
            assert!(view.editor_return_context.is_some());
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, win, cx| {
            // Pause and exit back to Editor
            view.handle_key_down(&key_down("escape", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("down", false, false), win, cx);
            view.handle_key_down(&key_down("enter", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
}

#[gpui::test]
async fn test_gpui_editor_helpers_save_and_fallback(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();

    let chart_path = temp.path().join("chart_4k.json");
    let chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "SaveTest".to_string(),
            artist: "Artist".to_string(),
            charter: "Charter".to_string(),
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
        notes: vec![Note {
            id: 1,
            lane: 0,
            time_ms: 500.0,
            note_type: NoteType::Tap,
            sound_effect: None,
        }],
    };
    std::fs::write(&chart_path, serde_json::to_string_pretty(&chart).unwrap()).unwrap();

    // Test probe_chart_source_path & fallback_empty_editor_state
    let probed = probe_chart_source_path(temp.path(), &chart);
    assert_eq!(probed, Some(chart_path.clone()));
    let empty_editor = fallback_empty_editor_state("Fallback test".to_string());
    assert_eq!(empty_editor.status_message, "Fallback test");

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_path, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.editor_state.is_dirty = true;
            }
            let saved = save_editor_chart(view, false, cx);
            assert!(saved);
            view.editor_pending_action = Some(PendingEditorAction::ExitToSongSelect);
            view.editor_pending_action = None;
        })
        .unwrap();
    let _ = visual_cx.refresh();
}

#[gpui::test]
async fn test_gpui_7k_gameplay_holds_results_testplay_and_settings(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();

    let chart_7k = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "7K Test".to_string(),
            artist: "EMMG".to_string(),
            charter: "Tester".to_string(),
            source: Some("Test".to_string()),
            bpm: 180.0,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 5000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Master".to_string(),
            difficulty_level: 14,
            mode: "7K".to_string(),
        },
        timing_points: vec![
            TimingPoint {
                time_ms: 0.0,
                bpm: 180.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            },
            TimingPoint {
                time_ms: 2000.0,
                bpm: 200.0,
                time_signature: (3, 4),
                scroll_speed: 1.5,
            },
        ],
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
                lane: 3,
                time_ms: 600.0,
                note_type: NoteType::Hold { duration_ms: 600.0 },
                sound_effect: Some(SoundEffect {
                    sample: "clap.wav".to_string(),
                    volume: 0.8,
                }),
            },
            Note {
                id: 3,
                lane: 6,
                time_ms: 1500.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            },
        ],
    };

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);

    // Render 7K gameplay with held lanes and all judgment splashes
    window
        .update(&mut visual_cx, |view, _, cx| {
            view.router.goto_gameplay(chart_7k.clone());
            view.current_time_ms = 650.0;
            view.held_lanes.insert(0);
            view.held_lanes.insert(3);
            if let Screen::Gameplay(ref mut screen) = view.router.current_screen {
                screen.state.update(650.0);
                for (i, j) in [
                    Judgment::Marvelous,
                    Judgment::Great,
                    Judgment::Good,
                    Judgment::Bad,
                    Judgment::Miss,
                ]
                .into_iter()
                .enumerate()
                {
                    screen.splash_animations.push(JudgmentSplashAnimation::new(
                        j,
                        (i as f64 - 2.0) * 10.0,
                        i as u32,
                        640.0,
                    ));
                }
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // Test Settings overlay calibration & 7K rebind
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.router.open_settings_overlay();
            if let Some(ref mut settings) = view.router.settings_overlay {
                settings.wizard.record_tap(500.0, 512.0);
                settings.wizard.record_tap(1000.0, 1008.0);
                settings.wizard.record_tap(1500.0, 1510.0);
                let _ = settings.wizard.compute_calibration();
                settings.start_key_rebind("7K", 3);
            }
            view.handle_key_down(&key_down("space", false, false), win, cx);
            view.handle_key_down(&key_down("escape", false, false), win, cx);
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Render all Settings tabs (Gameplay, Audio, KeyBindings, Calibration)
    for tab in [
        SettingsTab::Gameplay,
        SettingsTab::Audio,
        SettingsTab::KeyBindings,
        SettingsTab::Calibration,
    ] {
        window
            .update(&mut visual_cx, |view, _, cx| {
                view.router.open_settings_overlay();
                if let Some(ref mut settings) = view.router.settings_overlay {
                    settings.active_tab = tab;
                    if tab == SettingsTab::KeyBindings {
                        settings.start_key_rebind("4K", 1);
                    }
                    if tab == SettingsTab::Calibration {
                        settings.wizard.record_tap(1000.0, 1015.0);
                        let _ = settings.wizard.compute_calibration();
                    }
                }
                cx.notify();
            })
            .unwrap();
        let _ = visual_cx.refresh();
    }
    window
        .update(&mut visual_cx, |view, _, cx| {
            view.router.close_settings_overlay();
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Test Results screen in Test-Play mode + restart via 'r'
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.open_chart_file_in_editor(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs/sample_song/chart_7k.json"),
                cx,
            );
            view.launch_editor_test_play(false, cx);
            view.router.goto_results(make_sample_results());
            cx.notify();
            let _ = win;
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("r", false, false), win, cx);
            assert!(matches!(view.router.current_screen, Screen::Gameplay(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
}

#[gpui::test]
async fn test_gpui_7k_editor_drag_overlays_and_grid_divisions(cx: &mut TestAppContext) {
    let songs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs");
    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);

    let chart_7k_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs/sample_song/chart_7k.json");

    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_7k_path, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Render with various GridDivisions, playback rates, and DragOperations
    for div in [
        GridDivision::Whole,
        GridDivision::Quarter,
        GridDivision::Eighth,
        GridDivision::Sixteenth,
        GridDivision::ThirtySecond,
        GridDivision::TripletEighth,
        GridDivision::Free,
    ] {
        window
            .update(&mut visual_cx, |view, _, cx| {
                if let Screen::Editor(ref mut screen) = view.router.current_screen {
                    screen.set_grid_division(div);
                    screen.cycle_playback_rate();
                    screen.show_waveform = false;
                    screen.show_beat_lines = false;
                    screen.inspector_open = false;
                }
                cx.notify();
            })
            .unwrap();
        let _ = visual_cx.refresh();
    }

    // Render with Hold note selected, multi-selection, drag overlays, and hover target
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.show_waveform = true;
                screen.show_beat_lines = true;
                screen.inspector_open = true;
                screen.active_inspector_tab = InspectorTab::Select;
                // Place a hold note and select multiple notes
                screen.active_tool = EditorTool::HoldNote;
                screen.handle_canvas_click(2, 2000.0);
                for n in screen.editor_state.chart.notes.iter().take(3) {
                    screen.editor_state.selected_note_ids.insert(n.id);
                }
                screen.hover_target = Some(HoverTarget {
                    lane: Some(0),
                    time_ms: 1000.0,
                    snapped_time_ms: 1000.0,
                    hovered_note_id: screen.editor_state.chart.notes.first().map(|n| n.id),
                    is_hold_tail_handle: false,
                });
                screen.active_drag = DragOperation::CreateHold {
                    lane: 1,
                    anchor_ms: 1000.0,
                    current_ms: 1500.0,
                };
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.active_inspector_tab = InspectorTab::Timing;
                screen.upsert_timing_point_at_cursor(140.0, (3, 4), 1.25);
                screen.active_drag = DragOperation::None;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
}

const TEST_WINDOW_W: f32 = 1280.0;
const TEST_WINDOW_H: f32 = 720.0;

/// Creates an empty 120 BPM 4K chart JSON file inside a temporary directory for deterministic editor tests.
fn write_empty_4k_chart(dir: &std::path::Path) -> PathBuf {
    let chart_path = dir.join("pointer_test_4k.json");
    let chart = Chart {
        schema_version: "1.0.0".to_string(),
        metadata: SongMetadata {
            title: "PtrTest".to_string(),
            artist: "Tester".to_string(),
            charter: "Tester".to_string(),
            source: None,
            bpm: 120.0,
            audio_file: "missing_audio.wav".to_string(),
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
        notes: vec![],
    };
    std::fs::write(&chart_path, serde_json::to_string_pretty(&chart).unwrap()).unwrap();
    chart_path
}

/// Computes `EditorLayoutMetrics` for the current editor screen at the window's viewport size.
fn current_editor_metrics(
    window: gpui::WindowHandle<AppView>,
    visual_cx: &mut VisualTestContext,
) -> EditorLayoutMetrics {
    window
        .update(visual_cx, |view, win, _| {
            let vp = win.viewport_size();
            let vp_w: f32 = vp.width.into();
            let vp_h: f32 = vp.height.into();
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            EditorLayoutMetrics::compute(
                vp_w,
                vp_h,
                screen.lane_count(),
                screen.inspector_open,
                screen.show_waveform,
            )
        })
        .unwrap()
}

/// Computes the exact pixel center of a given `(lane, time_ms)` in the active editor canvas.
fn canvas_point_for(
    window: gpui::WindowHandle<AppView>,
    visual_cx: &mut VisualTestContext,
    lane: usize,
    time_ms: f64,
) -> gpui::Point<gpui::Pixels> {
    window
        .update(visual_cx, |view, win, _| {
            let vp = win.viewport_size();
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            let metrics = EditorLayoutMetrics::compute(
                vp.width.into(),
                vp.height.into(),
                screen.lane_count(),
                screen.inspector_open,
                screen.show_waveform,
            );
            let x = screen.viewport.time_to_x(time_ms, metrics.lanes_rect.x);
            let lane_rect = &metrics.lane_rects[lane];
            let y = lane_rect.y + lane_rect.height * 0.5;
            point(px(x), px(y))
        })
        .unwrap()
}

/// Computes the exact pixel point on the beat ruler for a given `time_ms`.
fn ruler_point_for(
    window: gpui::WindowHandle<AppView>,
    visual_cx: &mut VisualTestContext,
    time_ms: f64,
) -> gpui::Point<gpui::Pixels> {
    window
        .update(visual_cx, |view, win, _| {
            let vp = win.viewport_size();
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            let metrics = EditorLayoutMetrics::compute(
                vp.width.into(),
                vp.height.into(),
                screen.lane_count(),
                screen.inspector_open,
                screen.show_waveform,
            );
            let x = screen.viewport.time_to_x(time_ms, metrics.ruler_rect.x);
            let y = metrics.ruler_rect.y + metrics.ruler_rect.height * 0.5;
            point(px(x), px(y))
        })
        .unwrap()
}

/// Returns the center point of the `idx`-th Tool Rail button (`0=Select, 1=Tap, 2=Hold, 3=Eraser`).
fn tool_rail_button_center(idx: usize) -> gpui::Point<gpui::Pixels> {
    // Header is 48px, tool rail has py_2 (8px), each button is 46px tall with gap_2 (8px), centered in 60px width.
    let x = EditorLayoutMetrics::TOOL_RAIL_WIDTH_PX * 0.5;
    let y = EditorLayoutMetrics::HEADER_HEIGHT_PX + 8.0 + (idx as f32) * (46.0 + 8.0) + 23.0;
    point(px(x), px(y))
}

/// Returns the center point of the `idx`-th Inspector tab (`0=Select, 1=Chart, 2=Timing`).
fn inspector_tab_center(metrics: &EditorLayoutMetrics, idx: usize) -> gpui::Point<gpui::Pixels> {
    let insp = metrics
        .inspector_rect
        .as_ref()
        .expect("inspector must be open");
    let inner_w = insp.width - 16.0 - 8.0;
    let tab_w = inner_w / 3.0;
    let x = insp.x + 8.0 + (idx as f32) * (tab_w + 4.0) + tab_w * 0.5;
    let y = insp.y + 18.0;
    point(px(x), px(y))
}

/// Helper to click a point with left mouse button and flush GPUI frame state.
fn click_at(visual_cx: &mut VisualTestContext, pos: gpui::Point<gpui::Pixels>) {
    visual_cx.simulate_click(pos, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();
}

/// Scans along a horizontal line `(x_start..=x_end)` in steps of `step_px` until `predicate` holds,
/// verifying that a real pointer click inside the expected region triggers the target control.
fn click_scan_x(
    window: gpui::WindowHandle<AppView>,
    visual_cx: &mut VisualTestContext,
    x_start: f32,
    x_end: f32,
    step_px: f32,
    y: f32,
    predicate: impl Fn(&AppView) -> bool,
) -> gpui::Point<gpui::Pixels> {
    let mut x = x_start;
    while x <= x_end {
        let p = point(px(x), px(y));
        click_at(visual_cx, p);
        let matched = window.update(visual_cx, |view, _, _| predicate(view)).unwrap();
        if matched {
            return p;
        }
        x += step_px;
    }
    panic!(
        "no clickable target satisfied predicate on y={} in x=[{}..={}]",
        y, x_start, x_end
    );
}

#[gpui::test]
async fn test_gpui_editor_canvas_pointer_tap_hold_select_move_resize_erase_and_scrub(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();
    let chart_path = write_empty_4k_chart(temp.path());

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.simulate_resize(size(px(TEST_WINDOW_W), px(TEST_WINDOW_H)));
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_path, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // 1. Switch to TapNote tool via real Tool Rail click and place a tap note at lane 0, 1000.0 ms.
    click_at(&mut visual_cx, tool_rail_button_center(1));
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_tool, EditorTool::TapNote);
        })
        .unwrap();

    let tap_pt = canvas_point_for(window, &mut visual_cx, 0, 1000.0);
    click_at(&mut visual_cx, tap_pt);

    let tap_note_id = window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(screen.editor_state.is_dirty);
            assert_eq!(screen.editor_state.chart.notes.len(), 1);
            let n = &screen.editor_state.chart.notes[0];
            assert_eq!(n.lane, 0);
            assert!((n.time_ms - 1000.0).abs() < 1e-3);
            assert_eq!(n.note_type, NoteType::Tap);
            n.id
        })
        .unwrap();

    // 2. Switch to HoldNote tool via Tool Rail click and drag-create a hold note on lane 1 (1500..2000 ms).
    click_at(&mut visual_cx, tool_rail_button_center(2));
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_tool, EditorTool::HoldNote);
        })
        .unwrap();

    let hold_start = canvas_point_for(window, &mut visual_cx, 1, 1500.0);
    let hold_end = canvas_point_for(window, &mut visual_cx, 1, 2000.0);
    visual_cx.simulate_mouse_down(hold_start, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_move(hold_end, Some(MouseButton::Left), Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_up(hold_end, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    let hold_note_id = window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_drag, DragOperation::None);
            assert_eq!(screen.editor_state.chart.notes.len(), 2);
            let hold = screen
                .editor_state
                .chart
                .notes
                .iter()
                .find(|n| n.id != tap_note_id)
                .expect("hold note should exist");
            assert_eq!(hold.lane, 1);
            assert!((hold.time_ms - 1500.0).abs() < 1e-3);
            assert_eq!(hold.note_type, NoteType::Hold { duration_ms: 500.0 });
            hold.id
        })
        .unwrap();

    // 3. Switch to Select tool via Tool Rail click, select the tap note, and drag-move it to (lane 2, 1250 ms).
    click_at(&mut visual_cx, tool_rail_button_center(0));
    click_at(&mut visual_cx, tap_pt);
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_tool, EditorTool::Select);
            assert!(screen.editor_state.selected_note_ids.contains(&tap_note_id));
        })
        .unwrap();

    let moved_pt = canvas_point_for(window, &mut visual_cx, 2, 1250.0);
    visual_cx.simulate_mouse_down(tap_pt, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_move(moved_pt, Some(MouseButton::Left), Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_up(moved_pt, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            let moved = screen
                .editor_state
                .chart
                .notes
                .iter()
                .find(|n| n.id == tap_note_id)
                .expect("moved tap note should exist");
            assert_eq!(moved.lane, 2);
            assert!((moved.time_ms - 1250.0).abs() < 1e-3);
        })
        .unwrap();

    // 4. Resize the hold note tail by dragging from 2000 ms to 2500 ms on lane 1.
    let hold_tail_orig = canvas_point_for(window, &mut visual_cx, 1, 2000.0);
    let hold_tail_new = canvas_point_for(window, &mut visual_cx, 1, 2500.0);
    visual_cx.simulate_mouse_down(hold_tail_orig, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_move(hold_tail_new, Some(MouseButton::Left), Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_up(hold_tail_new, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            let hold = screen
                .editor_state
                .chart
                .notes
                .iter()
                .find(|n| n.id == hold_note_id)
                .expect("hold note should exist");
            assert_eq!(hold.note_type, NoteType::Hold { duration_ms: 1000.0 });
        })
        .unwrap();

    // 5. Ruler scrub click & drag from 1000 ms to 2500 ms.
    let ruler_start = ruler_point_for(window, &mut visual_cx, 1000.0);
    let ruler_end = ruler_point_for(window, &mut visual_cx, 2500.0);
    visual_cx.simulate_mouse_down(ruler_start, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_drag, DragOperation::ScrubRuler);
            assert!((screen.editor_state.cursor_time_ms - 1000.0).abs() < 25.0);
        })
        .unwrap();

    visual_cx.simulate_mouse_move(ruler_end, Some(MouseButton::Left), Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_up(ruler_end, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_drag, DragOperation::None);
            assert!((screen.editor_state.cursor_time_ms - 2500.0).abs() < 25.0);
        })
        .unwrap();

    // 6. Switch to Eraser tool via Tool Rail click:
    //    - Dragging box-selects both notes and switches to Select mode without deleting them.
    //    - Switching back to Eraser and clicking each note deletes them individually.
    click_at(&mut visual_cx, tool_rail_button_center(3));
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_tool, EditorTool::Eraser);
        })
        .unwrap();

    let box_a = canvas_point_for(window, &mut visual_cx, 1, 1100.0);
    let box_b = canvas_point_for(window, &mut visual_cx, 2, 1600.0);
    visual_cx.simulate_mouse_down(box_a, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_move(box_b, Some(MouseButton::Left), Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.simulate_mouse_up(box_b, MouseButton::Left, Modifiers::default());
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_drag, DragOperation::None);
            assert_eq!(screen.active_tool, EditorTool::Select);
            assert_eq!(screen.editor_state.chart.notes.len(), 2);
            assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
            assert!(screen.editor_state.selected_note_ids.contains(&tap_note_id));
            assert!(screen.editor_state.selected_note_ids.contains(&hold_note_id));
        })
        .unwrap();

    // Switch back to Eraser and click each note individually to delete them.
    click_at(&mut visual_cx, tool_rail_button_center(3));
    let erase_tap = canvas_point_for(window, &mut visual_cx, 2, 1250.0);
    let erase_hold = canvas_point_for(window, &mut visual_cx, 1, 1500.0);
    click_at(&mut visual_cx, erase_tap);
    click_at(&mut visual_cx, erase_hold);

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.active_drag, DragOperation::None);
            assert_eq!(screen.active_tool, EditorTool::Eraser);
            assert_eq!(screen.editor_state.chart.notes.len(), 0);
        })
        .unwrap();
}

#[gpui::test]
async fn test_gpui_editor_toolbar_subbar_and_track_header_pointer_clicks(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();
    let chart_path = write_empty_4k_chart(temp.path());

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.simulate_resize(size(px(TEST_WINDOW_W), px(TEST_WINDOW_H)));
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_path, cx);
            assert!(matches!(view.router.current_screen, Screen::Editor(_)));
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // 1. Track Header BGM Mute button (`ed_btn_mute`) inside the 64px audio track header.
    let metrics = current_editor_metrics(window, &mut visual_cx);
    let wave_rect = metrics
        .waveform_rect
        .as_ref()
        .expect("waveform should be shown by default");
    let mute_x = metrics.track_headers.x + metrics.track_headers.width * 0.5;
    let mute_y = wave_rect.y + wave_rect.height * 0.68;
    click_at(&mut visual_cx, point(px(mute_x), px(mute_y)));
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref e) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(e.bgm_muted, "clicking ed_btn_mute should mute BGM");
        })
        .unwrap();
    click_at(&mut visual_cx, point(px(mute_x), px(mute_y)));
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref e) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(!e.bgm_muted, "clicking ed_btn_mute again should unmute BGM");
        })
        .unwrap();

    // 2. Timeline Subbar controls (`ed_div_*`, `ed_div_tri`, `ed_zoom_out`, `ed_zoom_in`, toggle chips).
    let subbar_y = metrics.timeline_subbar.y + metrics.timeline_subbar.height * 0.5;
    let subbar_left = metrics.timeline_subbar.x;
    let subbar_right = metrics.timeline_subbar.x + metrics.timeline_subbar.width;

    // Click grid division `1/8` (`ed_div`, 3) and Triplet (`ed_div_tri`).
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_left + 12.0,
        subbar_left + 320.0,
        14.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.active_division == GridDivision::Eighth),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_left + 180.0,
        subbar_left + 360.0,
        14.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.active_division == GridDivision::TripletEighth),
    );

    // Click Zoom Out (`ed_zoom_out`) and Zoom In (`ed_zoom_in`).
    let initial_zoom = window
        .update(&mut visual_cx, |v, _, _| match v.router.current_screen {
            Screen::Editor(ref e) => e.viewport.zoom_level,
            _ => panic!("expected Screen::Editor"),
        })
        .unwrap();
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 340.0,
        subbar_right - 180.0,
        10.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.viewport.zoom_level < initial_zoom),
    );
    let zoomed_out = window
        .update(&mut visual_cx, |v, _, _| match v.router.current_screen {
            Screen::Editor(ref e) => e.viewport.zoom_level,
            _ => panic!("expected Screen::Editor"),
        })
        .unwrap();
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 300.0,
        subbar_right - 140.0,
        10.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.viewport.zoom_level > zoomed_out),
    );

    // Click toggle chips: Wave (`ed_tog_wave`), Grid (`ed_tog_grid`), SFX (`ed_tog_sfx`), Follow (`ed_tog_follow`).
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 220.0,
        subbar_right - 10.0,
        14.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.show_waveform),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 180.0,
        subbar_right - 10.0,
        14.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.show_beat_lines),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 130.0,
        subbar_right - 10.0,
        14.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.sfx_enabled),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        subbar_right - 70.0,
        subbar_right - 6.0,
        12.0,
        subbar_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.follow_playhead),
    );

    // 3. Header Bar controls (`ed_btn_play_pause`, `ed_btn_stop`, `ed_btn_home`, `ed_btn_rate`, `ed_btn_bpm`, `ed_btn_undo`, `ed_btn_redo`, `ed_btn_inspector`, `ed_btn_test`).
    let header_y = EditorLayoutMetrics::HEADER_HEIGHT_PX * 0.5;

    // Play/Pause (`ed_btn_play_pause`) then Stop (`ed_btn_stop`).
    let play_btn = click_scan_x(
        window,
        &mut visual_cx,
        380.0,
        620.0,
        12.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.is_playing),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        f32::from(play_btn.x) + 12.0,
        f32::from(play_btn.x) + 60.0,
        8.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.editor_state.is_playing),
    );

    // Home (`ed_btn_home`): move cursor away from 0, then click Home to jump back to 0.0 ms.
    window
        .update(&mut visual_cx, |v, _, cx| {
            if let Screen::Editor(ref mut e) = v.router.current_screen {
                e.editor_state.cursor_time_ms = 2000.0;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
    click_scan_x(
        window,
        &mut visual_cx,
        f32::from(play_btn.x) - 56.0,
        f32::from(play_btn.x) - 10.0,
        8.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.cursor_time_ms == 0.0),
    );

    // Rate (`ed_btn_rate`) and BPM (`ed_btn_bpm`).
    click_scan_x(
        window,
        &mut visual_cx,
        680.0,
        920.0,
        14.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if (e.editor_state.playback_rate - 1.0).abs() > 1e-3),
    );
    click_scan_x(
        window,
        &mut visual_cx,
        600.0,
        840.0,
        14.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.active_inspector_tab == InspectorTab::Timing),
    );

    // Place a note so Undo (`ed_btn_undo`) and Redo (`ed_btn_redo`) have an active command.
    window
        .update(&mut visual_cx, |v, _, cx| {
            if let Screen::Editor(ref mut e) = v.router.current_screen {
                e.active_tool = EditorTool::TapNote;
                e.handle_canvas_click(0, 500.0);
                assert_eq!(e.editor_state.chart.notes.len(), 1);
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    let undo_btn = click_scan_x(
        window,
        &mut visual_cx,
        1020.0,
        1160.0,
        12.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.chart.notes.is_empty()),
    );
    let redo_btn = click_scan_x(
        window,
        &mut visual_cx,
        f32::from(undo_btn.x) + 24.0,
        1200.0,
        12.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.chart.notes.len() == 1),
    );

    // Toggle Inspector (`ed_btn_inspector`) off and back on.
    let insp_btn = click_scan_x(
        window,
        &mut visual_cx,
        f32::from(redo_btn.x) + 20.0,
        1235.0,
        12.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Editor(ref e) if !e.inspector_open),
    );
    click_at(&mut visual_cx, insp_btn);
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(e.inspector_open);
        })
        .unwrap();

    // Launch Test Play (`ed_btn_test`).
    click_scan_x(
        window,
        &mut visual_cx,
        1215.0,
        1274.0,
        10.0,
        header_y,
        |v| matches!(v.router.current_screen, Screen::Gameplay(_)) && v.editor_return_context.is_some(),
    );
}

#[gpui::test]
async fn test_gpui_editor_inspector_and_unsaved_modal_pointer_clicks(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();
    let chart_path = write_empty_4k_chart(temp.path());

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.simulate_resize(size(px(TEST_WINDOW_W), px(TEST_WINDOW_H)));
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_path, cx);
            if let Screen::Editor(ref mut e) = view.router.current_screen {
                e.active_tool = EditorTool::TapNote;
                e.handle_canvas_click(0, 1000.0);
                let id = e.editor_state.chart.notes[0].id;
                e.editor_state.selected_note_ids.insert(id);
                e.active_tool = EditorTool::Select;
                e.active_inspector_tab = InspectorTab::Select;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    let metrics = current_editor_metrics(window, &mut visual_cx);
    let insp = metrics
        .inspector_rect
        .expect("inspector should be open");

    // 1. Switch Inspector tabs via real pointer clicks: Chart -> Timing -> Select.
    click_at(&mut visual_cx, inspector_tab_center(&metrics, 1));
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(e.active_inspector_tab, InspectorTab::Chart);
        })
        .unwrap();

    // Chart tab: click 7K (`ed_mode_7k`), then 4K (`ed_mode_4k`), then Validate Chart (`ed_btn_validate`).
    let mut switched_7k = false;
    for y in (150..240).step_by(12) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.72), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.lane_count() == 7)
            })
            .unwrap()
        {
            switched_7k = true;
            // Click 4K on the left half of the same row.
            click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.28), px(y as f32)));
            break;
        }
    }
    assert!(switched_7k, "clicking ed_mode_7k should switch chart to 7K");
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(e.lane_count(), 4, "clicking ed_mode_4k should restore 4K");
        })
        .unwrap();

    // Click Validate Chart button in Chart tab.
    let mut validated = false;
    for y in (360..540).step_by(14) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.5), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.status_message.starts_with("Chart valid"))
            })
            .unwrap()
        {
            validated = true;
            break;
        }
    }
    assert!(validated, "clicking ed_btn_validate should validate the chart");

    // 2. Timing tab: click tab 2, move cursor to 2000 ms, click `ed_tp_upsert`.
    click_at(&mut visual_cx, inspector_tab_center(&metrics, 2));
    window
        .update(&mut visual_cx, |v, _, cx| {
            let Screen::Editor(ref mut e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(e.active_inspector_tab, InspectorTab::Timing);
            e.editor_state.cursor_time_ms = 2000.0;
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    let mut upserted_tp = false;
    for y in (130..240).step_by(12) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.5), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.chart.timing_points.len() == 2)
            })
            .unwrap()
        {
            upserted_tp = true;
            break;
        }
    }
    assert!(upserted_tp, "clicking ed_tp_upsert should add a timing point at cursor");

    // 3. Select tab: click tab 0, then click `+ Lane` (`ed_sel_lane_inc`) and `Delete Note` (`ed_sel_del`).
    click_at(&mut visual_cx, inspector_tab_center(&metrics, 0));
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(e.active_inspector_tab, InspectorTab::Select);
        })
        .unwrap();

    let mut nudged_lane = false;
    for y in (130..220).step_by(12) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width - 36.0), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.chart.notes.first().map(|n| n.lane) == Some(1))
            })
            .unwrap()
        {
            nudged_lane = true;
            break;
        }
    }
    assert!(nudged_lane, "clicking ed_sel_lane_inc should move selected note from lane 0 to lane 1");

    let mut deleted_note = false;
    for y in (280..440).step_by(14) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.5), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.editor_state.chart.notes.is_empty())
            })
            .unwrap()
        {
            deleted_note = true;
            break;
        }
    }
    assert!(deleted_note, "clicking ed_sel_del should delete the selected note");

    // 4. Unsaved Changes Modal: click `← Songs` (`ed_btn_songs`) while dirty -> modal opens.
    click_at(&mut visual_cx, point(px(34.0), px(EditorLayoutMetrics::HEADER_HEIGHT_PX * 0.5)));
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(e.unsaved_prompt_open, "clicking ed_btn_songs while dirty should open unsaved modal");
            assert_eq!(e.active_tool, EditorTool::Select);
        })
        .unwrap();

    // Background clicks (e.g., Tool Rail TapNote) must be blocked while modal is open.
    click_at(&mut visual_cx, tool_rail_button_center(1));
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(
                e.active_tool,
                EditorTool::Select,
                "unsaved modal backdrop must block background tool rail clicks"
            );
        })
        .unwrap();

    // Click Cancel (`ed_modal_cancel`) in the bottom row of the centered 420px modal.
    let mut cancelled = false;
    for y in (360..440).step_by(10) {
        for x in (580..680).step_by(14) {
            click_at(&mut visual_cx, point(px(x as f32), px(y as f32)));
            if window
                .update(&mut visual_cx, |v, _, _| {
                    matches!(v.router.current_screen, Screen::Editor(ref e) if !e.unsaved_prompt_open)
                })
                .unwrap()
            {
                cancelled = true;
                break;
            }
        }
        if cancelled {
            break;
        }
    }
    assert!(cancelled, "clicking ed_modal_cancel should close the modal and remain in Editor");

    // Re-open Unsaved Modal and click Discard (`ed_modal_discard`) -> returns to SongSelectEditor.
    click_at(&mut visual_cx, point(px(34.0), px(EditorLayoutMetrics::HEADER_HEIGHT_PX * 0.5)));
    window
        .update(&mut visual_cx, |v, _, _| {
            let Screen::Editor(ref e) = v.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(e.unsaved_prompt_open);
        })
        .unwrap();

    let mut discarded = false;
    for y in (360..440).step_by(10) {
        for x in (660..750).step_by(14) {
            click_at(&mut visual_cx, point(px(x as f32), px(y as f32)));
            if window
                .update(&mut visual_cx, |v, _, _| {
                    matches!(v.router.current_screen, Screen::SongSelectEditor(_))
                })
                .unwrap()
            {
                discarded = true;
                break;
            }
        }
        if discarded {
            break;
        }
    }
    assert!(
        discarded,
        "clicking ed_modal_discard should discard changes and navigate to SongSelectEditor"
    );
}

#[gpui::test]
async fn test_gpui_app_view_title_and_settings_pointer_clicks(cx: &mut TestAppContext) {
    let songs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/songs");
    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.simulate_resize(size(px(TEST_WINDOW_W), px(TEST_WINDOW_H)));
    let _ = visual_cx.refresh();
    visual_cx.run_until_parked();

    // 1. Title screen: click "PLAY" menu item (centered horizontally at x = 640).
    let mut entered_play = false;
    let mut play_y = 0.0f32;
    for y in (240..420).step_by(16) {
        click_at(&mut visual_cx, point(px(TEST_WINDOW_W * 0.5), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::SongSelectPlay(_))
            })
            .unwrap()
        {
            entered_play = true;
            play_y = y as f32;
            break;
        }
    }
    assert!(entered_play, "clicking Title PLAY button should enter SongSelectPlay");

    // 2. Return to Title and click "CHART EDITOR" (52px button + 12px gap = +64px below PLAY).
    window
        .update(&mut visual_cx, |v, _, cx| {
            v.router.goto_title();
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
    click_at(&mut visual_cx, point(px(TEST_WINDOW_W * 0.5), px(play_y + 64.0)));
    window
        .update(&mut visual_cx, |v, _, _| {
            assert!(
                matches!(v.router.current_screen, Screen::SongSelectEditor(_)),
                "clicking Title CHART EDITOR button should enter SongSelectEditor"
            );
        })
        .unwrap();

    // 3. Return to Title and click "SETTINGS" (+128px below PLAY).
    window
        .update(&mut visual_cx, |v, _, cx| {
            v.router.goto_title();
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();
    click_at(&mut visual_cx, point(px(TEST_WINDOW_W * 0.5), px(play_y + 128.0)));
    window
        .update(&mut visual_cx, |v, _, _| {
            assert!(
                v.router.settings_overlay.is_some(),
                "clicking Title SETTINGS button should open settings overlay"
            );
        })
        .unwrap();

    // 4. Settings overlay: click AUDIO, KEY BINDINGS, CALIBRATION, and GAMEPLAY tabs, then close button (`✕ ESC`).
    // Note: `settings_panel` is vertically centered and its height adapts per tab, so scan the upper panel band.
    for (target_tab, x_min, x_max) in [
        (SettingsTab::Audio, 400usize, 520usize),
        (SettingsTab::KeyBindings, 500, 680),
        (SettingsTab::Calibration, 620, 820),
        (SettingsTab::Gameplay, 320, 440),
    ] {
        let mut switched = false;
        for y in (80..320).step_by(16) {
            for x in (x_min..=x_max).step_by(24) {
                click_at(&mut visual_cx, point(px(x as f32), px(y as f32)));
                if window
                    .update(&mut visual_cx, |v, _, _| {
                        v.router
                            .settings_overlay
                            .as_ref()
                            .map(|s| s.active_tab == target_tab)
                            .unwrap_or(false)
                    })
                    .unwrap()
                {
                    switched = true;
                    break;
                }
            }
            if switched {
                break;
            }
        }
        assert!(
            switched,
            "clicking Settings {:?} tab should switch active_tab",
            target_tab
        );
    }

    // Click the top-right close button (`✕ ESC`) inside the 680px centered settings panel.
    let mut closed = false;
    for y in (60..280).step_by(14) {
        click_at(&mut visual_cx, point(px(920.0), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| v.router.settings_overlay.is_none())
            .unwrap()
        {
            closed = true;
            break;
        }
    }
    assert!(closed, "clicking Settings close button should close settings overlay");
}

#[gpui::test]
async fn test_gpui_editor_copy_cut_paste_shortcuts(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();
    let chart_path = write_empty_4k_chart(temp.path());

    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.simulate_resize(size(px(TEST_WINDOW_W), px(TEST_WINDOW_H)));
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, cx| {
            view.open_chart_file_in_editor(&chart_path, cx);
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.set_grid_division(emmg::editor::GridDivision::Quarter);
                screen.active_tool = EditorTool::TapNote;
                screen.handle_canvas_click(0, 500.0);
                screen.handle_canvas_click(1, 1000.0);
                for n in screen.editor_state.chart.notes.clone() {
                    screen.editor_state.select_note(n.id);
                }
            }
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Cmd/Ctrl+C copies the 2 selected notes, then moving cursor to 2000ms and Cmd/Ctrl+V pastes them.
    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("c", true, false), win, cx);
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                assert_eq!(screen.clipboard.len(), 2);
                screen.editor_state.cursor_time_ms = 2000.0;
            }
            view.handle_key_down(&key_down("v", true, false), win, cx);
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, win, cx| {
            {
                let Screen::Editor(ref screen) = view.router.current_screen else {
                    panic!("expected Screen::Editor");
                };
                assert_eq!(screen.editor_state.chart.notes.len(), 4);
                assert_eq!(screen.editor_state.selected_note_ids.len(), 2);
                assert_eq!(screen.active_tool, EditorTool::Select);
            }
            // Cmd/Ctrl+X cuts the 2 pasted notes, then Cmd/Ctrl+Z restores them.
            view.handle_key_down(&key_down("x", true, false), win, cx);
            {
                let Screen::Editor(ref screen) = view.router.current_screen else {
                    panic!("expected Screen::Editor");
                };
                assert_eq!(screen.editor_state.chart.notes.len(), 2);
                assert_eq!(screen.clipboard.len(), 2);
            }
            view.handle_key_down(&key_down("z", true, false), win, cx);
            {
                let Screen::Editor(ref screen) = view.router.current_screen else {
                    panic!("expected Screen::Editor");
                };
                assert_eq!(screen.editor_state.chart.notes.len(), 4);
            }
        })
        .unwrap();
    let _ = visual_cx.refresh();

    // Clear clipboard, re-select the first 2 notes (lanes 0 & 1), click Copy button in the
    // Select inspector, then hover mouse at (lane 2, 3000ms) and press Cmd/Ctrl+V so the
    // top-left copied note lands at mouse position.
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.clipboard.clear();
                screen.editor_state.clear_selection();
                let first_two: Vec<u64> = screen
                    .editor_state
                    .chart
                    .notes
                    .iter()
                    .filter(|n| n.time_ms <= 1000.0)
                    .map(|n| n.id)
                    .collect();
                assert_eq!(first_two.len(), 2);
                for id in first_two {
                    screen.editor_state.select_note(id);
                }
                screen.active_inspector_tab = InspectorTab::Select;
            }
            cx.notify();
        })
        .unwrap();
    let _ = visual_cx.refresh();

    let metrics = current_editor_metrics(window, &mut visual_cx);
    let insp = metrics.inspector_rect.expect("inspector should be open");
    let mut copied_via_inspector = false;
    for y in (120..360).step_by(12) {
        click_at(&mut visual_cx, point(px(insp.x + insp.width * 0.25), px(y as f32)));
        if window
            .update(&mut visual_cx, |v, _, _| {
                matches!(v.router.current_screen, Screen::Editor(ref e) if e.clipboard.len() == 2)
            })
            .unwrap()
        {
            copied_via_inspector = true;
            break;
        }
    }
    assert!(
        copied_via_inspector,
        "clicking Copy in the Select inspector should copy selected notes"
    );

    let hover_pt = canvas_point_for(window, &mut visual_cx, 2, 3000.0);
    visual_cx.simulate_mouse_move(hover_pt, None, Modifiers::default());
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, win, cx| {
            view.handle_key_down(&key_down("v", true, false), win, cx);
        })
        .unwrap();
    let _ = visual_cx.refresh();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert_eq!(screen.editor_state.chart.notes.len(), 6);
            let pasted: Vec<_> = screen
                .editor_state
                .chart
                .notes
                .iter()
                .filter(|n| screen.editor_state.selected_note_ids.contains(&n.id))
                .collect();
            assert_eq!(pasted.len(), 2);
            assert!(pasted
                .iter()
                .any(|n| n.lane == 2 && (n.time_ms - 3000.0).abs() < 1e-3));
            assert!(pasted
                .iter()
                .any(|n| n.lane == 3 && (n.time_ms - 3500.0).abs() < 1e-3));
        })
        .unwrap();
}

#[gpui::test]
async fn test_gpui_editor_native_save_as_and_cancel(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let songs_dir = temp.path().join("songs");
    std::fs::create_dir_all(&songs_dir).unwrap();

    let save_target = temp.path().join("saved_via_gpui.json");
    let window = cx.add_window(|_, cx| AppView::new(songs_dir, cx));
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);

    window
        .update(&mut visual_cx, |view, _, cx| {
            let chart = Chart {
                schema_version: "1.0.0".to_string(),
                metadata: SongMetadata {
                    title: "GPUI Native Save".to_string(),
                    artist: "Artist".to_string(),
                    charter: "Charter".to_string(),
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
                notes: vec![Note {
                    id: 1,
                    lane: 0,
                    time_ms: 500.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                }],
            };
            view.router.goto_editor(chart);
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.editor_state.is_dirty = true;
            }
            // Trigger async GPUI native Save As dialog.
            let immediate = save_editor_chart(view, true, cx);
            assert!(!immediate, "Save As should open an async GPUI save dialog");
        })
        .unwrap();

    let target_clone = save_target.clone();
    visual_cx.simulate_new_path_selection(move |_dir| Some(target_clone));
    visual_cx.run_until_parked();

    assert!(save_target.exists(), "Chart file must be written to selected GPUI save path");
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(!screen.editor_state.is_dirty);
            assert_eq!(screen.editor_state.source_path.as_deref(), Some(save_target.as_path()));
            assert!(screen.status_message.contains("saved_via_gpui.json"));
        })
        .unwrap();

    // Verify cancelling a Save As prompt leaves state intact and does not panic.
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.editor_state.is_dirty = true;
            }
            let immediate = save_editor_chart(view, true, cx);
            assert!(!immediate);
        })
        .unwrap();

    visual_cx.simulate_new_path_selection(|_dir| None);
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(screen.editor_state.is_dirty, "Cancelling Save As must preserve dirty state");
            assert!(!view.file_dialog_in_flight);
        })
        .unwrap();

    // Verify stale Save As callback is ignored if user navigates away while dialog is open.
    let stale_target = temp.path().join("should_not_be_written.json");
    window
        .update(&mut visual_cx, |view, _, cx| {
            let immediate = save_editor_chart(view, true, cx);
            assert!(!immediate);
            assert!(view.file_dialog_in_flight);
            // Concurrent Save As while a dialog is already in flight must be ignored.
            assert!(!save_editor_chart(view, true, cx));
            // Navigate away from the editor before the dialog completes.
            view.router.goto_title();
        })
        .unwrap();

    let stale_clone = stale_target.clone();
    visual_cx.simulate_new_path_selection(move |_dir| Some(stale_clone));
    visual_cx.run_until_parked();

    assert!(
        !stale_target.exists(),
        "Stale Save As callback must not write after leaving Screen::Editor"
    );
    window
        .update(&mut visual_cx, |view, _, _| {
            assert!(matches!(view.router.current_screen, Screen::Title));
            assert!(!view.file_dialog_in_flight);
        })
        .unwrap();

    // Verify Save As re-validates chart on async completion if chart became invalid while dialog was open.
    let invalid_target = temp.path().join("invalid_chart.json");
    window
        .update(&mut visual_cx, |view, _, cx| {
            let chart = Chart {
                schema_version: "1.0.0".to_string(),
                metadata: SongMetadata {
                    title: "Revalidate Test".to_string(),
                    artist: "Artist".to_string(),
                    charter: "Charter".to_string(),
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
                notes: vec![Note {
                    id: 1,
                    lane: 0,
                    time_ms: 500.0,
                    note_type: NoteType::Tap,
                    sound_effect: None,
                }],
            };
            view.router.goto_editor(chart);
            assert!(!save_editor_chart(view, true, cx));
            // Corrupt chart while dialog is open (negative BPM fails Chart::validate).
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.editor_state.chart.timing_points[0].bpm = -10.0;
            }
        })
        .unwrap();

    let invalid_clone = invalid_target.clone();
    visual_cx.simulate_new_path_selection(move |_dir| Some(invalid_clone));
    visual_cx.run_until_parked();

    assert!(
        !invalid_target.exists(),
        "Save As must re-validate and refuse to write a chart that became invalid"
    );
    window
        .update(&mut visual_cx, |view, _, _| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("expected Screen::Editor");
            };
            assert!(screen.status_message.starts_with("Cannot save invalid chart:"));
            assert!(!view.file_dialog_in_flight);
        })
        .unwrap();

    // Verify Unsaved Changes "Save & Proceed" with source_path == None:
    // 1) Cancelling save dialog dismisses modal and stays in Editor.
    // 2) Confirming save path writes chart and executes pending ExitToSongSelect.
    let proceed_target = temp.path().join("save_and_proceed.json");
    window
        .update(&mut visual_cx, |view, _, cx| {
            if let Screen::Editor(ref mut screen) = view.router.current_screen {
                screen.editor_state.chart.timing_points[0].bpm = 120.0;
                screen.editor_state.source_path = None;
                screen.editor_state.is_dirty = true;
            }
            request_exit_to_song_select(view, cx);
            assert_eq!(
                view.editor_pending_action,
                Some(PendingEditorAction::ExitToSongSelect)
            );
            save_editor_chart_and_proceed(view, cx);
            assert!(view.file_dialog_in_flight);
        })
        .unwrap();

    visual_cx.simulate_new_path_selection(|_dir| None);
    visual_cx.run_until_parked();

    window
        .update(&mut visual_cx, |view, _, cx| {
            let Screen::Editor(ref screen) = view.router.current_screen else {
                panic!("Cancelling Save & Proceed must keep user in Screen::Editor");
            };
            assert!(!screen.unsaved_prompt_open);
            assert_eq!(view.editor_pending_action, None);
            assert!(!view.file_dialog_in_flight);

            // Re-open Unsaved Changes modal and confirm save path.
            request_exit_to_song_select(view, cx);
            save_editor_chart_and_proceed(view, cx);
        })
        .unwrap();

    let proceed_clone = proceed_target.clone();
    visual_cx.simulate_new_path_selection(move |_dir| Some(proceed_clone));
    visual_cx.run_until_parked();

    assert!(
        proceed_target.exists(),
        "Save & Proceed must write chart before executing pending exit action"
    );
    window
        .update(&mut visual_cx, |view, _, _| {
            assert!(
                matches!(view.router.current_screen, Screen::SongSelectEditor(_)),
                "Save & Proceed must navigate to SongSelectEditor after async save completes"
            );
            assert!(!view.file_dialog_in_flight);
        })
        .unwrap();
}
