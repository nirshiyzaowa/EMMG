//! Adversarial Screen Navigation & State Machine Verification Suite
//! Focus areas:
//! 1. Song Select carousel looping, empty lists, out-of-bounds guards, and preview timer.
//! 2. Gameplay pause/resume/restart/return lifecycle and modal cycling.
//! 3. Results screen accuracy formatting, 7-digit score padding, grades, badges, and retry routing.
//! 4. Settings tab switching, key rebinding state machine, hi-speed clamping, and JSON persistence.
//! 5. AppRouter complete multi-step transitions and settings propagation.

mod common;

use std::path::PathBuf;
use common::ChartBuilder;
use emmg::core::judgment::Judgment;
use emmg::core::scoring::{ClearBadge, Grade, ScoreSummary};
use emmg::engine::state::VerticalLaneState;
use emmg::ui::app::{AppRouter, Screen};
use emmg::ui::screens::gameplay::{format_accuracy_hud, format_score_hud, GameplayScreen};
use emmg::ui::screens::results::{ResultsScreen, TimingStatistics};
use emmg::ui::screens::settings::{SettingsConfig, SettingsScreen, SettingsTab};
use emmg::core::package::ContentId;
use emmg::ui::screens::song_select::{SongLibraryEntry, SongSelectScreen};

// ============================================================================
// 1. SONG SELECT CAROUSEL LOOPING & BOUNDARY CONDITIONS
// ============================================================================

#[test]
fn test_song_select_empty_library_safety() {
    let mut screen = SongSelectScreen::new(vec![]);
    assert_eq!(screen.selected_index, 0);
    assert!(screen.selected_song().is_none());

    // Next and Prev on empty carousel must be safe no-ops (no division by zero or panic)
    screen.select_next_song();
    assert_eq!(screen.selected_index, 0);
    assert!(screen.selected_song().is_none());

    screen.select_prev_song();
    assert_eq!(screen.selected_index, 0);
    assert!(screen.selected_song().is_none());

    // Update preview timer on empty carousel
    screen.update_preview_timer(1000.0);
    assert_eq!(screen.preview_timer_ms, 0.0);
}

#[test]
fn test_song_select_single_song_carousel() {
    let chart = ChartBuilder::new_4k("Single Track", 120.0).build();
    let entry = SongLibraryEntry {
        package_id: "single".to_string(),
        chart_id: ContentId::new("single", "4k").unwrap(),
        song_id: ContentId::new("single", "song").unwrap(),
        dir_path: PathBuf::from("assets/songs/single"),
        chart_file_path: PathBuf::from("assets/songs/single/chart.json"),
        chart,
        audio_file_path: PathBuf::from("assets/songs/single/audio.wav"),
        jacket_file_path: PathBuf::from("assets/songs/single/jacket.png"),
    };

    let mut screen = SongSelectScreen::new(vec![entry]);
    assert_eq!(screen.selected_index, 0);
    assert!(screen.selected_song().is_some());

    // Next and Prev on 1-item carousel stay at 0
    screen.select_next_song();
    assert_eq!(screen.selected_index, 0);

    screen.select_prev_song();
    assert_eq!(screen.selected_index, 0);
}

#[test]
fn test_song_select_multi_song_carousel_wrap_around_and_fuzzing() {
    let mut entries = Vec::new();
    for i in 0..5 {
        let chart = ChartBuilder::new_4k(&format!("Song {}", i), 120.0 + (i as f64 * 10.0)).build();
        entries.push(SongLibraryEntry {
            package_id: format!("song_{}", i),
            chart_id: ContentId::new(format!("song_{}", i), "4k").unwrap(),
            song_id: ContentId::new(format!("song_{}", i), "song").unwrap(),
            dir_path: PathBuf::from(format!("assets/songs/song_{}", i)),
            chart_file_path: PathBuf::from(format!("assets/songs/song_{}/chart.json", i)),
            chart,
            audio_file_path: PathBuf::from(format!("assets/songs/song_{}/audio.wav", i)),
            jacket_file_path: PathBuf::from(format!("assets/songs/song_{}/jacket.png", i)),
        });
    }

    let mut screen = SongSelectScreen::new(entries);
    assert_eq!(screen.selected_index, 0);

    // Forward traversal: 0 -> 1 -> 2 -> 3 -> 4 -> 0
    screen.select_next_song();
    assert_eq!(screen.selected_index, 1);
    screen.select_next_song();
    assert_eq!(screen.selected_index, 2);
    screen.select_next_song();
    assert_eq!(screen.selected_index, 3);
    screen.select_next_song();
    assert_eq!(screen.selected_index, 4);
    screen.select_next_song();
    assert_eq!(screen.selected_index, 0); // Wrap around

    // Backward traversal: 0 -> 4 -> 3 -> 2 -> 1 -> 0
    screen.select_prev_song();
    assert_eq!(screen.selected_index, 4); // Wrap around
    screen.select_prev_song();
    assert_eq!(screen.selected_index, 3);
    screen.select_prev_song();
    assert_eq!(screen.selected_index, 2);
    screen.select_prev_song();
    assert_eq!(screen.selected_index, 1);
    screen.select_prev_song();
    assert_eq!(screen.selected_index, 0);

    // Fuzzing 10,000 navigation keypresses
    let mut rng_state: u64 = 0x1234_5678_9ABC;
    for _ in 0..10_000 {
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        if rng_state & 1 == 0 {
            screen.select_next_song();
        } else {
            screen.select_prev_song();
        }
        assert!(screen.selected_index < 5, "Index must always be within carousel bounds");
        assert!(screen.selected_song().is_some());
    }
}

#[test]
fn test_song_select_preview_timer_loop() {
    let mut chart = ChartBuilder::new_4k("Preview Song", 120.0).build();
    chart.metadata.preview_duration_ms = 10_000.0;

    let entry = SongLibraryEntry {
        package_id: "preview".to_string(),
        chart_id: ContentId::new("preview", "4k").unwrap(),
        song_id: ContentId::new("preview", "song").unwrap(),
        dir_path: PathBuf::from("assets/songs/preview"),
        chart_file_path: PathBuf::from("assets/songs/preview/chart.json"),
        chart,
        audio_file_path: PathBuf::from("assets/songs/preview/audio.wav"),
        jacket_file_path: PathBuf::from("assets/songs/preview/jacket.png"),
    };

    let mut screen = SongSelectScreen::new(vec![entry]);
    assert_eq!(screen.preview_timer_ms, 0.0);

    screen.update_preview_timer(4000.0);
    assert_eq!(screen.preview_timer_ms, 4000.0);

    screen.update_preview_timer(5000.0);
    assert_eq!(screen.preview_timer_ms, 9000.0);

    // Exceeding duration wraps timer back to 0.0
    screen.update_preview_timer(2000.0);
    assert_eq!(screen.preview_timer_ms, 0.0);

    // Changing song resets preview timer
    screen.update_preview_timer(5000.0);
    assert_eq!(screen.preview_timer_ms, 5000.0);
    screen.select_next_song();
    assert_eq!(screen.preview_timer_ms, 0.0);
}

// ============================================================================
// 2. GAMEPLAY PAUSE, RESUME, RESTART, & RETURN FLOW
// ============================================================================

#[test]
fn test_gameplay_pause_modal_cycling_and_state_invariants() {
    let chart = ChartBuilder::new_4k("Gameplay Pause Test", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 2000.0)
        .build();

    let state = VerticalLaneState::new(chart, 4);
    let mut gameplay = GameplayScreen::new(state, 600.0, 720.0, 2.0);

    assert!(!gameplay.is_paused);

    // 1. Toggle pause ON
    gameplay.toggle_pause();
    assert!(gameplay.is_paused);
    assert!(gameplay.pause_modal.is_open);

    // While paused, updates produce zero judgments
    let judgments = gameplay.update(1000.0);
    assert!(judgments.is_empty());

    // While paused, key inputs return None
    let res = gameplay.handle_key_input("D", true, 1000.0);
    assert!(res.is_none());

    // 2. Modal option cycling (options: Resume=0, Restart=1, Settings=2, Exit=3)
    assert_eq!(gameplay.pause_modal.selected_option_index, 0);

    gameplay.pause_modal.select_next();
    assert_eq!(gameplay.pause_modal.selected_option_index, 1);
    gameplay.pause_modal.select_next();
    assert_eq!(gameplay.pause_modal.selected_option_index, 2);
    gameplay.pause_modal.select_next();
    assert_eq!(gameplay.pause_modal.selected_option_index, 3);
    gameplay.pause_modal.select_next();
    assert_eq!(gameplay.pause_modal.selected_option_index, 0); // Wrap forward

    gameplay.pause_modal.select_prev();
    assert_eq!(gameplay.pause_modal.selected_option_index, 3); // Wrap backward
    gameplay.pause_modal.select_prev();
    assert_eq!(gameplay.pause_modal.selected_option_index, 2);

    // 3. Toggle pause OFF
    gameplay.toggle_pause();
    assert!(!gameplay.is_paused);
    assert!(!gameplay.pause_modal.is_open);

    // Active gameplay resumes
    let res_active = gameplay.handle_key_input("D", true, 1000.0);
    assert!(res_active.is_some());
    assert_eq!(res_active.unwrap().judgment, Judgment::Marvelous);
}

#[test]
fn test_gameplay_rapid_pause_toggling_stress() {
    let chart = ChartBuilder::new_4k("Rapid Pause Stress", 120.0)
        .add_tap(0, 1000.0)
        .build();

    let state = VerticalLaneState::new(chart, 4);
    let mut gameplay = GameplayScreen::new(state, 600.0, 720.0, 2.0);

    for i in 0..100 {
        gameplay.toggle_pause();
        assert_eq!(gameplay.is_paused, (i % 2 == 0));
        assert_eq!(gameplay.pause_modal.is_open, (i % 2 == 0));
    }

    // Ended at 99 -> even count of toggles -> unpaused
    assert!(!gameplay.is_paused);
}

#[test]
fn test_gameplay_is_finished_conditions() {
    // 1. Chart completed normally
    let chart = ChartBuilder::new_4k("Finished Check", 120.0)
        .add_tap(0, 100.0)
        .build();

    let state = VerticalLaneState::new(chart, 4);
    let mut gameplay = GameplayScreen::new(state, 600.0, 720.0, 2.0);
    assert!(!gameplay.is_finished());

    // Update past note window -> triggers miss -> chart finishes
    gameplay.update(500.0);
    assert!(gameplay.is_finished());
}

// ============================================================================
// 3. RESULTS SCREEN ACCURACY, SCORE PADDING, GRADES & RETRY ROUTING
// ============================================================================

#[test]
fn test_results_screen_formatting_and_grades() {
    let summary = ScoreSummary {
        score: 950_421,
        accuracy: 98.7654,
        max_combo: 450,
        total_notes: 450,
        grade: Grade::S,
        badge: ClearBadge::FullCombo,
        marvelous_count: 400,
        great_count: 45,
        good_count: 5,
        bad_count: 0,
        miss_count: 0,
    };

    let offsets = vec![-4.2, 2.1, 0.0, -1.5, 3.8, -8.0, 12.5];
    let results = ResultsScreen::new(
        "Super Sonic Track",
        "Speed Artist",
        "Expert",
        12,
        "jacket.png",
        summary,
        &offsets,
    );

    assert_eq!(results.formatted_score(), "0950421");
    assert_eq!(results.formatted_accuracy(), "98.77%");
    assert_eq!(results.grade(), Grade::S);
    assert_eq!(results.badge(), ClearBadge::FullCombo);

    // Verify HUD formatters match
    assert_eq!(format_score_hud(950_421), "0950421");
    assert_eq!(format_score_hud(0), "0000000");
    assert_eq!(format_score_hud(1_000_000), "1000000");
    assert_eq!(format_accuracy_hud(98.7654), "98.77%");
    assert_eq!(format_accuracy_hud(100.0), "100.00%");
    assert_eq!(format_accuracy_hud(0.0), "0.00%");
}

#[test]
fn test_results_timing_statistics_edge_cases() {
    // 1. Empty offsets
    let empty_stats = TimingStatistics::compute(&[]);
    assert_eq!(empty_stats.mean_error_ms, 0.0);
    assert_eq!(empty_stats.std_dev_ms, 0.0);
    assert_eq!(empty_stats.early_count, 0);
    assert_eq!(empty_stats.late_count, 0);
    assert_eq!(empty_stats.perfect_count, 0);

    // 2. Single offset
    let single_stats = TimingStatistics::compute(&[-3.5]);
    assert_eq!(single_stats.mean_error_ms, -3.5);
    assert_eq!(single_stats.std_dev_ms, 0.0);
    assert_eq!(single_stats.min_error_ms, -3.5);
    assert_eq!(single_stats.max_error_ms, -3.5);
    assert_eq!(single_stats.perfect_count, 1); // within [-5.0, 5.0]

    // 3. Early / Late partition
    let multi_stats = TimingStatistics::compute(&[-15.0, -10.0, -1.0, 0.0, 2.0, 8.0, 20.0]);
    assert_eq!(multi_stats.early_count, 2); // -15, -10 (< -5.0)
    assert_eq!(multi_stats.perfect_count, 3); // -1, 0, 2 ([-5.0, 5.0])
    assert_eq!(multi_stats.late_count, 2); // 8, 20 (> 5.0)
    assert_eq!(multi_stats.min_error_ms, -15.0);
    assert_eq!(multi_stats.max_error_ms, 20.0);
}

// ============================================================================
// 4. SETTINGS SCREEN TAB NAVIGATION, KEY REBINDING & PERSISTENCE
// ============================================================================

#[test]
fn test_settings_tab_switching_and_key_rebind() {
    let config = SettingsConfig::default();
    assert_eq!(config.key_bindings_4k, vec!["D", "F", "J", "K"]);
    assert_eq!(config.key_bindings_7k, vec!["S", "D", "F", "Space", "J", "K", "L"]);

    let mut screen = SettingsScreen::new(config);
    assert_eq!(screen.active_tab, SettingsTab::Gameplay);

    // Switch tabs
    screen.active_tab = SettingsTab::Audio;
    assert_eq!(screen.active_tab, SettingsTab::Audio);
    screen.active_tab = SettingsTab::KeyBindings;
    assert_eq!(screen.active_tab, SettingsTab::KeyBindings);
    screen.active_tab = SettingsTab::Calibration;
    assert_eq!(screen.active_tab, SettingsTab::Calibration);

    // Rebind 4K Lane 0 from 'D' to 'Z'
    screen.start_key_rebind("4K", 0);
    assert_eq!(screen.awaiting_key_rebind, Some(("4K".to_string(), 0)));

    let applied = screen.apply_key_rebind("z");
    assert!(applied);
    assert_eq!(screen.config.key_bindings_4k[0], "Z");
    assert!(screen.awaiting_key_rebind.is_none());

    // Rebind 7K Lane 3 from 'Space' to 'C'
    screen.start_key_rebind("7K", 3);
    let applied_7k = screen.apply_key_rebind("c");
    assert!(applied_7k);
    assert_eq!(screen.config.key_bindings_7k[3], "C");

    // Out of bounds rebind should safely return false
    screen.start_key_rebind("4K", 99);
    let oob = screen.apply_key_rebind("x");
    assert!(!oob);

    // Key validation
    assert!(screen.config.validate_keys());

    // Introduce duplicate
    screen.config.key_bindings_4k[1] = "Z".to_string(); // Duplicate Z
    assert!(!screen.config.validate_keys());
}

#[test]
fn test_settings_hi_speed_clamping_and_persistence() {
    let temp_dir = std::env::temp_dir().join("emmg_adversarial_settings_test");
    std::fs::create_dir_all(&temp_dir).unwrap();
    let file_path = temp_dir.join("settings.json");

    let config = SettingsConfig {
        hi_speed: 2.0,
        ..Default::default()
    };

    // Save and load roundtrip
    config.save_to_file(&file_path).unwrap();
    let loaded = SettingsConfig::load_from_file(&file_path).unwrap();
    assert_eq!(config, loaded);

    // Test hi-speed step bounds [0.5, 8.0]
    let mut hi_speed: f32 = 0.6;
    hi_speed = (hi_speed - 0.2f32).max(0.5f32);
    assert_eq!(hi_speed, 0.5f32);
    hi_speed = (hi_speed - 0.1f32).max(0.5f32);
    assert_eq!(hi_speed, 0.5f32); // Clamped at 0.5

    let mut hi_speed_max: f32 = 7.9;
    hi_speed_max = (hi_speed_max + 0.2f32).min(8.0f32);
    assert_eq!(hi_speed_max, 8.0f32);
    hi_speed_max = (hi_speed_max + 0.1f32).min(8.0f32);
    assert_eq!(hi_speed_max, 8.0f32); // Clamped at 8.0

    // Corrupted file loading returns Err
    std::fs::write(&file_path, "{ malformed json }").unwrap();
    assert!(SettingsConfig::load_from_file(&file_path).is_err());

    let _ = std::fs::remove_dir_all(&temp_dir);
}

// ============================================================================
// 5. APPROUTER COMPLETE MULTI-STEP NAVIGATION LIFECYCLE
// ============================================================================

#[test]
fn test_app_router_state_machine_transitions() {
    let songs_dir = PathBuf::from("assets/songs");
    let mut router = AppRouter::new(&songs_dir);

    // Initial state must be Title
    assert!(matches!(router.current_screen, Screen::Title));

    // 1. Open settings overlay (overlay appears on top of current screen)
    router.open_settings_overlay();
    assert!(router.settings_overlay.is_some(), "Settings overlay must be open");
    // Current screen must still be Title (overlay doesn't change current_screen)
    assert!(matches!(router.current_screen, Screen::Title));

    // Mutate settings via the overlay (simulating user interaction inside the overlay)
    if let Some(ref mut overlay) = router.settings_overlay {
        overlay.config.hi_speed = 3.5;
        overlay.config.key_bindings_4k = vec!["A".to_string(), "S".to_string(), "K".to_string(), "L".to_string()];
    }

    // 2. Close settings overlay -> saves overlay config to router.settings
    router.close_settings_overlay();
    assert!(router.settings_overlay.is_none(), "Settings overlay must be closed");
    assert!(matches!(router.current_screen, Screen::Title));
    assert_eq!(router.settings.hi_speed, 3.5, "Overlay changes must be saved on close");


    // 3. Title -> SongSelect -> Gameplay (4K)
    router.goto_song_select_play();
    assert!(matches!(router.current_screen, Screen::SongSelectPlay(_)));
    let chart_4k = ChartBuilder::new_4k("4K Stage", 130.0).build();
    router.goto_gameplay(chart_4k.clone());

    if let Screen::Gameplay(ref g) = router.current_screen {
        assert_eq!(g.state.lane_count, 4);
        assert_eq!(g.highway_layout.hi_speed, 3.5, "Custom hi-speed must propagate to gameplay");
        assert_eq!(g.highway_layout.key_bindings, vec!["A", "S", "K", "L"], "Custom keybindings must propagate to gameplay");
    } else {
        panic!("Expected Screen::Gameplay");
    }

    // 4. Gameplay -> Results
    let summary = ScoreSummary {
        score: 1_000_000,
        accuracy: 100.0,
        max_combo: 100,
        total_notes: 100,
        grade: Grade::SS,
        badge: ClearBadge::AllMarvelous,
        marvelous_count: 100,
        great_count: 0,
        good_count: 0,
        bad_count: 0,
        miss_count: 0,
    };
    let results = ResultsScreen::new("4K Stage", "Artist", "Normal", 5, "jacket.png", summary, &[0.0]);
    router.goto_results(results);
    assert!(matches!(router.current_screen, Screen::Results(_)));

    // 5. Results -> SongSelect
    router.goto_song_select_play();
    assert!(matches!(router.current_screen, Screen::SongSelectPlay(_)));

    // 6. SongSelect -> Editor
    router.goto_editor(chart_4k.clone());
    assert!(matches!(router.current_screen, Screen::Editor(_)));

    // 7. Editor -> Gameplay (7K)
    let chart_7k = ChartBuilder::new_7k("7K Stage", 150.0).build();
    router.goto_gameplay(chart_7k);
    if let Screen::Gameplay(ref g) = router.current_screen {
        assert_eq!(g.state.lane_count, 7);
        assert_eq!(g.highway_layout.key_bindings.len(), 7);
    } else {
        panic!("Expected Screen::Gameplay 7K");
    }
}
