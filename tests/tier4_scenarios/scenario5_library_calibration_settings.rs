//! Tier 4 - Scenario 5: Song Library Scanning, Audio Offset Calibration Wizard, & Settings Persistence.
//! Features Exercised: F1 (Strict Permissive Licensing), F7 (Audio Decoder),
//! F8 (In-Memory Audio Buffer), F9 (Audio Clock Monotonicity & Offsets),
//! F25 (Song Library & Select Navigation), F28 (Settings & Offset Calibration).

use tempfile::tempdir;

use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_5_song_library_scanning() {
    let temp_dir = tempdir().expect("Failed to create temporary song library directory");
    let root = temp_dir.path();

    // 1. Create Song A (Valid 4K Song)
    let song_a_dir = root.join("song_a");
    std::fs::create_dir(&song_a_dir).unwrap();
    let chart_a = ChartBuilder::new_4k("Song Alpha", 130.0)
        .artist("Artist Alpha")
        .add_tap(0, 1000.0)
        .build();
    std::fs::write(
        song_a_dir.join("chart.json"),
        serde_json::to_string_pretty(&chart_a).unwrap(),
    ).unwrap();
    std::fs::write(song_a_dir.join("audio.wav"), b"RIFF dummy wav data").unwrap();
    std::fs::write(song_a_dir.join("jacket.png"), b"PNG dummy jacket data").unwrap();

    // 2. Create Song B (Valid 7K Song)
    let song_b_dir = root.join("song_b");
    std::fs::create_dir(&song_b_dir).unwrap();
    let chart_b = ChartBuilder::new_7k("Song Beta", 160.0)
        .artist("Artist Beta")
        .add_tap(0, 1000.0)
        .build();
    std::fs::write(
        song_b_dir.join("chart.json"),
        serde_json::to_string_pretty(&chart_b).unwrap(),
    ).unwrap();
    std::fs::write(song_b_dir.join("audio.wav"), b"RIFF dummy wav data").unwrap();
    std::fs::write(song_b_dir.join("jacket.png"), b"PNG dummy jacket data").unwrap();

    // 3. Create Corrupted Song (Invalid JSON)
    let song_corrupt_dir = root.join("song_corrupt");
    std::fs::create_dir(&song_corrupt_dir).unwrap();
    std::fs::write(
        song_corrupt_dir.join("chart.json"),
        b"{ \"schema_version\": \"1.0.0\", invalid json ...",
    ).unwrap();

    // 4. Create Empty directory
    let empty_dir = root.join("empty_folder");
    std::fs::create_dir(&empty_dir).unwrap();

    // 5. Scan library
    let entries = LibraryScanner::scan_directory(root);
    assert_eq!(entries.len(), 2, "Must find exactly the 2 valid songs and ignore corrupted/empty directories");

    assert_eq!(entries[0].chart.metadata.title, "Song Alpha");
    assert_eq!(entries[0].chart.metadata.mode, "4K");
    assert!(entries[0].audio_file_path.exists());
    assert!(entries[0].jacket_file_path.exists());

    assert_eq!(entries[1].chart.metadata.title, "Song Beta");
    assert_eq!(entries[1].chart.metadata.mode, "7K");
    assert!(entries[1].audio_file_path.exists());
    assert!(entries[1].jacket_file_path.exists());
}

#[test]
fn test_scenario_5_audio_offset_calibration_wizard_and_outlier_filtering() {
    let mut wizard = CalibrationWizard::new();

    // Metronome clicks at 120 BPM: beats at 500ms intervals (0, 500, 1000, 1500, ...)
    // Feed 24 synthetic tap timestamps with constant +30.0ms timing error
    // (with slight random normal variance between +29.5ms and +30.5ms)
    for i in 1..=24 {
        let beat_time = i as f64 * 500.0;
        let slight_jitter = if i % 2 == 0 { 0.4 } else { -0.3 };
        let tap_time = beat_time + 30.0 + slight_jitter;
        wizard.record_tap(beat_time, tap_time);
    }

    // Feed 2 extreme outlier taps at +150.0ms (>2 sigma deviation from +30ms)
    wizard.record_tap(13000.0, 13000.0 + 150.0);
    wizard.record_tap(14000.0, 14000.0 + 150.0);

    // Compute calibration with statistical outlier filtering
    let calib_result = wizard.compute_calibration().expect("Calibration must succeed");

    assert_eq!(calib_result.raw_tap_count, 26);
    assert_eq!(calib_result.clean_tap_count, 24, "The 2 extreme outliers must be discarded");

    // Mean offset must be +30.0ms ± 0.5ms
    assert_approx!(calib_result.mean_offset_ms, 30.0, 0.5);

    // Recommended global audio offset must be -30.0ms ± 0.5ms (negative to shift audio earlier)
    assert_approx!(calib_result.recommended_global_offset_ms, -30.0, 0.5);
}

#[test]
fn test_scenario_5_settings_persistence_and_audio_clock_offset_integration() {
    let temp_dir = tempdir().expect("Failed to create temporary settings directory");
    let settings_file = temp_dir.path().join("user_settings.json");

    // 1. Create and customize settings
    let settings = SettingsConfig {
        key_bindings_4k: vec![
            "A".to_string(),
            "S".to_string(),
            "K".to_string(),
            "L".to_string(),
        ],
        global_audio_offset_ms: -30.0,
        master_volume: 0.85,
        hitsound_volume: 0.90,
        hi_speed: 2.5,
        ..Default::default()
    };

    // 2. Persist to disk
    settings.save_to_file(&settings_file).expect("Failed to save settings file");
    assert!(settings_file.exists());

    // 3. Reload from disk into a fresh instance
    let loaded_settings = SettingsConfig::load_from_file(&settings_file).expect("Failed to reload settings");

    assert_eq!(loaded_settings, settings, "Reloaded settings must match saved settings");
    assert_eq!(loaded_settings.key_bindings_4k, vec!["A", "S", "K", "L"]);
    assert_approx!(loaded_settings.global_audio_offset_ms, -30.0, 1e-4);
    assert_approx!(loaded_settings.master_volume, 0.85, 1e-4);
    assert_approx!(loaded_settings.hitsound_volume, 0.90, 1e-4);
    assert_approx!(loaded_settings.hi_speed, 2.5, 1e-4);

    // 4. Instantiate MockAudioClock with the loaded offset and verify compensation (F9)
    let mut clock = MockAudioClock::new(44100);
    clock.set_offsets(loaded_settings.global_audio_offset_ms, 0.0, 0.0);
    clock.resume();

    // Advance 500ms
    clock.advance_ms(500.0);
    // Effective monotonic time: 500ms + (-30ms) = 470ms
    assert_approx!(clock.current_time_ms(), 470.0, 1e-4);
}
