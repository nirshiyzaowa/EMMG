//! Headless integration tests for the Song Select audio preview feature.
//!
//! Verifies `resolve_preview_region` boundary handling, `SongPreviewController` +
//! `SongSelectScreen` + `AudioEngine::new_headless()` end-to-end lifecycle with real
//! temporary WAV files generated via `hound`, 1,000 ms dwell delay, per-track restart
//! (including across same-song difficulties), timer cancellation on rapid switching,
//! error recovery, and `SongSelectScreen::select_index` state transitions.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};
use common::chart_builder::ChartBuilder;
use emmg::audio::{AudioEngine, LoopRegion};
use emmg::core::package::{
    ChartManifestEntry, ContentId, PackageManifest, PackageMetadata, SongManifestEntry,
    PACKAGE_MANIFEST_FILENAME,
};
use emmg::ui::screens::song_select::{
    resolve_preview_region, LibraryScanner, SongLibraryEntry, SongPreviewController,
    SongSelectScreen, DEFAULT_PREVIEW_DELAY_MS, DEFAULT_PREVIEW_FADE_MS,
    DEFAULT_PREVIEW_FALLBACK_DURATION_MS,
};

/// Writes a valid 16-bit stereo 44.1kHz sine-wave WAV file using `hound`.
fn write_test_wav(path: &Path, duration_ms: f64, freq_hz: f32) {
    let sample_rate = 44_100u32;
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let total_frames = ((duration_ms / 1000.0) * sample_rate as f64).round() as usize;
    let mut writer = hound::WavWriter::create(path, spec).expect("create test WAV writer");
    for frame in 0..total_frames {
        let t = frame as f32 / sample_rate as f32;
        let sample = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.4;
        let pcm = (sample * i16::MAX as f32) as i16;
        writer.write_sample(pcm).expect("write left sample");
        writer.write_sample(pcm).expect("write right sample");
    }
    writer.finalize().expect("finalize test WAV");
}

/// Builds a `SongLibraryEntry` pointing at a specific audio file with explicit preview bounds.
fn make_entry(
    package_id: &str,
    song_item_id: &str,
    chart_item_id: &str,
    title: &str,
    difficulty: (&str, u32),
    audio_file_path: std::path::PathBuf,
    preview_window: (f64, f64),
) -> SongLibraryEntry {
    let (difficulty_name, difficulty_level) = difficulty;
    let (preview_start_ms, preview_duration_ms) = preview_window;
    let chart = ChartBuilder::new_4k(title, 140.0)
        .with_difficulty(difficulty_name, difficulty_level)
        .with_preview(preview_start_ms, preview_duration_ms)
        .add_tap(0, 1000.0)
        .build();

    let dir_path = audio_file_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();

    SongLibraryEntry {
        package_id: package_id.to_string(),
        chart_id: ContentId::new(package_id, chart_item_id).expect("valid chart content id"),
        song_id: ContentId::new(package_id, song_item_id).expect("valid song content id"),
        chart_file_path: dir_path.join(format!("{chart_item_id}.json")),
        jacket_file_path: dir_path.join("jacket.png"),
        dir_path,
        chart,
        audio_file_path,
    }
}

// ============================================================================
// 1. resolve_preview_region Boundary Cases
// ============================================================================

#[test]
fn test_resolve_preview_region_normal_range() {
    let region = resolve_preview_region(2_000.0, 5_000.0, 30_000.0);
    assert_eq!(
        region,
        Some(LoopRegion {
            start_ms: 2_000.0,
            end_ms: 7_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
}

#[test]
fn test_resolve_preview_region_start_at_or_beyond_song_duration_falls_back_to_zero() {
    // preview_start_ms == song_duration_ms -> falls back to 0.0
    let at_end = resolve_preview_region(10_000.0, 3_000.0, 10_000.0);
    assert_eq!(
        at_end,
        Some(LoopRegion {
            start_ms: 0.0,
            end_ms: 3_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );

    // preview_start_ms > song_duration_ms -> falls back to 0.0
    let past_end = resolve_preview_region(25_000.0, 4_000.0, 10_000.0);
    assert_eq!(
        past_end,
        Some(LoopRegion {
            start_ms: 0.0,
            end_ms: 4_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );

    // preview_start_ms > song_duration_ms and duration also exceeds song -> [0.0, song_duration_ms)
    let past_end_and_long = resolve_preview_region(25_000.0, 50_000.0, 10_000.0);
    assert_eq!(
        past_end_and_long,
        Some(LoopRegion {
            start_ms: 0.0,
            end_ms: 10_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
}

#[test]
fn test_resolve_preview_region_clamps_end_to_song_duration() {
    let clamped = resolve_preview_region(8_000.0, 5_000.0, 10_000.0);
    assert_eq!(
        clamped,
        Some(LoopRegion {
            start_ms: 8_000.0,
            end_ms: 10_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
}

#[test]
fn test_resolve_preview_region_non_positive_nan_and_inf_inputs() {
    // Non-positive or non-finite song_duration_ms always yields None
    assert_eq!(resolve_preview_region(0.0, 5_000.0, 0.0), None);
    assert_eq!(resolve_preview_region(0.0, 5_000.0, -1_000.0), None);
    assert_eq!(resolve_preview_region(0.0, 5_000.0, f64::NAN), None);
    assert_eq!(resolve_preview_region(0.0, 5_000.0, f64::INFINITY), None);
    assert_eq!(resolve_preview_region(0.0, 5_000.0, f64::NEG_INFINITY), None);

    // Negative / NaN / Inf preview_start_ms falls back to 0.0
    for bad_start in [-500.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let region = resolve_preview_region(bad_start, 3_000.0, 12_000.0);
        assert_eq!(
            region,
            Some(LoopRegion {
                start_ms: 0.0,
                end_ms: 3_000.0,
                fade_ms: DEFAULT_PREVIEW_FADE_MS,
            }),
            "Failed for bad preview_start_ms={bad_start}"
        );
    }

    // Zero / negative / NaN / Inf preview_duration_ms falls back to DEFAULT_PREVIEW_FALLBACK_DURATION_MS
    for bad_dur in [0.0, -100.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let region = resolve_preview_region(1_000.0, bad_dur, 25_000.0);
        assert_eq!(
            region,
            Some(LoopRegion {
                start_ms: 1_000.0,
                end_ms: 1_000.0 + DEFAULT_PREVIEW_FALLBACK_DURATION_MS,
                fade_ms: DEFAULT_PREVIEW_FADE_MS,
            }),
            "Failed for bad preview_duration_ms={bad_dur}"
        );

        // Fallback duration is still clamped to song_duration_ms on shorter songs
        let clamped = resolve_preview_region(1_000.0, bad_dur, 4_000.0);
        assert_eq!(
            clamped,
            Some(LoopRegion {
                start_ms: 1_000.0,
                end_ms: 4_000.0,
                fade_ms: DEFAULT_PREVIEW_FADE_MS,
            }),
            "Failed clamping fallback duration for preview_duration_ms={bad_dur}"
        );
    }
}

// ============================================================================
// 2. End-to-End SongPreviewController + SongSelectScreen + AudioEngine Flow
// ============================================================================

#[test]
fn test_song_preview_starts_on_selection_from_package_manifest() {
    let temp = tempfile::tempdir().expect("create temp library");
    let pkg_dir = temp.path().join("pkg_alpha");
    std::fs::create_dir_all(&pkg_dir).expect("create package dir");

    let audio_path = pkg_dir.join("track.wav");
    write_test_wav(&audio_path, 3_000.0, 440.0);

    let chart = ChartBuilder::new_4k("Alpha Groove", 150.0)
        .with_audio_file("track.wav")
        .with_preview(500.0, 1_000.0)
        .add_tap(0, 1_000.0)
        .build();
    std::fs::write(
        pkg_dir.join("normal.json"),
        serde_json::to_string_pretty(&chart).expect("serialize chart"),
    )
    .expect("write chart.json");

    let manifest = PackageManifest {
        package: PackageMetadata {
            id: "pkg_alpha".to_string(),
            name: Some("Alpha Pack".to_string()),
            version: Some("1.0.0".to_string()),
            author: Some("Tester".to_string()),
            description: None,
        },
        songs: vec![SongManifestEntry {
            id: "alpha".to_string(),
            title: "Alpha Groove".to_string(),
            artist: "Test Artist".to_string(),
            source: None,
            bpm: Some(150.0),
            audio: "track.wav".to_string(),
            jacket: None,
            preview_start_ms: Some(500.0),
            preview_duration_ms: Some(1_000.0),
            song_offset_ms: Some(0.0),
        }],
        charts: vec![ChartManifestEntry {
            id: "normal".to_string(),
            song: "alpha".to_string(),
            file: "normal.json".to_string(),
            charter: Some("Tester".to_string()),
            difficulty_name: Some("Normal".to_string()),
            difficulty_level: Some(6),
            mode: Some("4K".to_string()),
            jacket: None,
        }],
    };
    std::fs::write(
        pkg_dir.join(PACKAGE_MANIFEST_FILENAME),
        manifest.to_toml_string().expect("serialize package.toml"),
    )
    .expect("write package.toml");

    let entries = LibraryScanner::scan_directory(temp.path());
    assert_eq!(entries.len(), 1);

    let mut screen = SongSelectScreen::new(entries);
    let mut controller = SongPreviewController::new();
    assert_eq!(controller.delay_ms(), DEFAULT_PREVIEW_DELAY_MS);
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let t0 = Instant::now();

    // Selecting a track does not start audio immediately; it enters pending dwell delay
    let started_at_0 = controller.sync_for_screen_at(&mut screen, &engine, t0);
    assert!(!started_at_0);
    assert!(controller.is_active());
    assert!(controller.is_pending_delay());
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());
    assert!(controller.active_region().is_none());

    // Just before 1,000 ms (999 ms): still pending, no playback
    let started_at_999 =
        controller.sync_for_screen_at(&mut screen, &engine, t0 + Duration::from_millis(999));
    assert!(!started_at_999);
    assert!(controller.is_pending_delay());
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());
    assert!(controller.active_region().is_none());

    // At 1,000 ms dwell: playback starts from preview_start_ms (500.0)
    let started =
        controller.sync_for_screen_at(&mut screen, &engine, t0 + Duration::from_millis(1_000));
    assert!(started);
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(controller.is_active());
    assert!(engine.is_playing());
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 500.0,
            end_ms: 1_500.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    assert!((engine.current_time_ms() - 500.0).abs() < 1.0);

    // Step across multiple loop wraps to verify real WAV audio loops cleanly in [500, 1500)
    for _ in 0..30 {
        engine.step_headless(100.0);
        let t = engine.current_time_ms();
        assert!(engine.is_playing());
        assert!(
            (499.0..1_501.0).contains(&t),
            "Preview time {t}ms escaped expected region [500.0, 1500.0)"
        );
    }
}

#[test]
fn test_song_preview_restarts_with_delay_across_same_song_difficulties() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let shared_wav = temp.path().join("shared.wav");
    write_test_wav(&shared_wav, 3_000.0, 523.25);

    let normal_entry = make_entry(
        "pack_shared",
        "song_a",
        "normal",
        "Shared Track",
        ("Normal", 4),
        shared_wav.clone(),
        (400.0, 900.0),
    );
    let hard_entry = make_entry(
        "pack_shared",
        "song_a",
        "hard",
        "Shared Track",
        ("Hard", 9),
        shared_wav,
        (400.0, 900.0),
    );

    let mut screen = SongSelectScreen::new(vec![normal_entry, hard_entry]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let t0 = Instant::now();
    // Select Normal chart -> pending until 1,000 ms
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t0));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // After 1,000 ms dwell -> starts playing Normal chart
    let t1 = t0 + Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, t1));
    assert!(!controller.is_pending_delay());
    let expected_region = Some(LoopRegion {
        start_ms: 400.0,
        end_ms: 1_300.0,
        fade_ms: DEFAULT_PREVIEW_FADE_MS,
    });
    assert_eq!(controller.active_region(), expected_region);

    // Advance playback 250ms into the preview window (~650ms)
    engine.step_headless(250.0);
    let time_before_switch = engine.current_time_ms();
    assert!(
        (630.0..670.0).contains(&time_before_switch),
        "Expected playback around 650ms before difficulty switch, got {time_before_switch}ms"
    );

    // Switch to Hard chart (different chart_id, same audio path & identical preview window)
    screen.select_next_song();
    assert_eq!(screen.selected_index, 1);

    let t_switch = t1 + Duration::from_millis(250);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_switch));
    // Previous preview must stop immediately and enter a fresh 1,000 ms dwell delay
    assert!(!engine.is_playing());
    assert!(!screen.preview_is_playing);
    assert!(controller.is_pending_delay());
    assert!(controller.active_region().is_none());

    // At +999 ms on Hard chart: still pending, no playback
    assert!(!controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(999)
    ));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());
    assert!(!screen.preview_is_playing);

    // At +1,000 ms on Hard chart: starts playing from preview_start_ms (400.0), NOT 650ms
    assert!(controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(1_000)
    ));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    assert_eq!(controller.active_region(), expected_region);

    engine.step_headless(20.0);
    let time_after_restart = engine.current_time_ms();
    assert!(
        (405.0..440.0).contains(&time_after_restart),
        "Expected restart from preview_start_ms (~420ms after 20ms step), got {time_after_restart}ms (previous was {time_before_switch}ms)"
    );
}

#[test]
fn test_song_preview_switching_to_different_song_updates_region_and_loads_new_track() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let wav_a = temp.path().join("song_a.wav");
    let wav_b = temp.path().join("song_b.wav");
    write_test_wav(&wav_a, 2_000.0, 440.0);
    write_test_wav(&wav_b, 3_000.0, 880.0);

    let entry_a = make_entry(
        "pack_a",
        "song_a",
        "chart_a",
        "Song A",
        ("Normal", 5),
        wav_a,
        (200.0, 500.0),
    );
    let entry_b = make_entry(
        "pack_b",
        "song_b",
        "chart_b",
        "Song B",
        ("Hard", 8),
        wav_b,
        (1_000.0, 800.0),
    );

    let mut screen = SongSelectScreen::new(vec![entry_a, entry_b]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let t0 = Instant::now();
    // Select Song A -> pending, then plays after 1,000 ms
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t0));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    let t_a_start = t0 + Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, t_a_start));
    assert!(!controller.is_pending_delay());
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 200.0,
            end_ms: 700.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    engine.step_headless(150.0);
    assert!((200.0..700.0).contains(&engine.current_time_ms()));

    // Switch to Song B -> immediately stops Song A and starts fresh 1,000 ms delay
    screen.select_index(1);
    let t_switch = t_a_start + Duration::from_millis(150);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_switch));
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());
    assert!(controller.is_pending_delay());
    assert!(controller.active_region().is_none());

    // After 500 ms on Song B -> still pending
    assert!(!controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(500)
    ));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // After 1,000 ms on Song B -> starts playing Song B in [1000, 1800)
    assert!(controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(1_000)
    ));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 1_000.0,
            end_ms: 1_800.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );

    // Step and verify playback now starts/loops inside Song B's window [1000, 1800)
    engine.step_headless(100.0);
    let t = engine.current_time_ms();
    assert!(
        (1_050.0..1_150.0).contains(&t),
        "Expected Song B playback near 1100ms, got {t}ms"
    );
    for _ in 0..12 {
        engine.step_headless(100.0);
        let loop_t = engine.current_time_ms();
        assert!(
            (999.0..1_801.0).contains(&loop_t),
            "Song B preview time {loop_t}ms escaped [1000.0, 1800.0)"
        );
    }
}

#[test]
fn test_song_preview_switching_before_delay_cancels_previous_and_resets_timer() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let wav_a = temp.path().join("track_a.wav");
    let wav_b = temp.path().join("track_b.wav");
    write_test_wav(&wav_a, 2_500.0, 440.0);
    write_test_wav(&wav_b, 2_500.0, 660.0);

    let entry_a = make_entry(
        "pack_cancel",
        "song_a",
        "chart_a",
        "Track A",
        ("Normal", 4),
        wav_a,
        (200.0, 600.0),
    );
    let entry_b = make_entry(
        "pack_cancel",
        "song_b",
        "chart_b",
        "Track B",
        ("Hard", 8),
        wav_b,
        (900.0, 700.0),
    );

    let mut screen = SongSelectScreen::new(vec![entry_a, entry_b]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let t0 = Instant::now();
    // Select Track A at t0
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t0));
    assert!(controller.is_pending_delay());
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());

    // At t0 + 600 ms: Track A still pending
    let t_switch = t0 + Duration::from_millis(600);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_switch));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // Switch to Track B at t0 + 600 ms -> cancels Track A and starts fresh 1,000 ms timer
    screen.select_index(1);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_switch));
    assert!(controller.is_pending_delay());
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());
    assert!(controller.active_region().is_none());

    // At t0 + 1,000 ms (1,000 ms since Track A was selected, but only 400 ms on Track B):
    // Track A MUST NOT play and Track B must still be pending!
    assert!(!controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t0 + Duration::from_millis(1_000)
    ));
    assert!(controller.is_pending_delay());
    assert!(!screen.preview_is_playing);
    assert!(!engine.is_playing());
    assert!(controller.active_region().is_none());

    // At t_switch + 999 ms: Track B still pending
    assert!(!controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(999)
    ));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // At t_switch + 1,000 ms: Track B starts playing from its own preview_start_ms (900.0)
    assert!(controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(1_000)
    ));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 900.0,
            end_ms: 1_600.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    assert!((engine.current_time_ms() - 900.0).abs() < 1.0);
}

#[test]
fn test_song_preview_with_custom_and_invalid_delay_ms() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let wav = temp.path().join("custom_delay.wav");
    write_test_wav(&wav, 2_000.0, 440.0);

    let entry = make_entry(
        "pack_delay",
        "song",
        "chart",
        "Delay Track",
        ("Normal", 5),
        wav,
        (300.0, 600.0),
    );

    // Zero delay starts immediately on the first sync
    let mut screen = SongSelectScreen::new(vec![entry.clone()]);
    let mut zero_delay = SongPreviewController::with_delay_ms(0.0);
    assert_eq!(zero_delay.delay_ms(), 0.0);
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let t0 = Instant::now();
    assert!(zero_delay.sync_for_screen_at(&mut screen, &engine, t0));
    assert!(!zero_delay.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    zero_delay.stop(&engine);

    // Custom 250 ms delay waits exactly 250 ms
    let mut custom = SongPreviewController::with_delay_ms(250.0);
    assert_eq!(custom.delay_ms(), 250.0);
    assert!(!custom.sync_for_screen_at(&mut screen, &engine, t0));
    assert!(custom.is_pending_delay());
    assert!(!custom.sync_for_screen_at(&mut screen, &engine, t0 + Duration::from_millis(249)));
    assert!(custom.is_pending_delay());
    assert!(custom.sync_for_screen_at(&mut screen, &engine, t0 + Duration::from_millis(250)));
    assert!(!custom.is_pending_delay());
    assert!(engine.is_playing());
    custom.stop(&engine);

    // Negative / non-finite delays fall back to DEFAULT_PREVIEW_DELAY_MS
    for bad_delay in [-1.0, -500.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let ctrl = SongPreviewController::with_delay_ms(bad_delay);
        assert_eq!(
            ctrl.delay_ms(),
            DEFAULT_PREVIEW_DELAY_MS,
            "Invalid delay {bad_delay} should fall back to DEFAULT_PREVIEW_DELAY_MS"
        );
    }
}

#[test]
fn test_song_preview_missing_or_corrupt_audio_stops_previous_preview() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let valid_wav = temp.path().join("valid.wav");
    write_test_wav(&valid_wav, 2_000.0, 440.0);

    let missing_wav = temp.path().join("does_not_exist.wav");

    let corrupt_wav = temp.path().join("corrupt.wav");
    std::fs::write(&corrupt_wav, b"NOT_A_VALID_WAV_HEADER_OR_AUDIO_PAYLOAD")
        .expect("write corrupt wav");

    let valid_entry = make_entry(
        "pack_valid",
        "valid",
        "chart",
        "Valid Song",
        ("Normal", 5),
        valid_wav,
        (250.0, 750.0),
    );
    let missing_entry = make_entry(
        "pack_missing",
        "missing",
        "chart",
        "Missing Audio Song",
        ("Normal", 5),
        missing_wav,
        (0.0, 1_000.0),
    );
    let corrupt_entry = make_entry(
        "pack_corrupt",
        "corrupt",
        "chart",
        "Corrupt Audio Song",
        ("Normal", 5),
        corrupt_wav,
        (0.0, 1_000.0),
    );

    let mut screen = SongSelectScreen::new(vec![valid_entry, missing_entry, corrupt_entry]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let mut now = Instant::now();

    // Start playing valid preview after 1,000 ms dwell
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_pending_delay());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    assert!(controller.active_region().is_some());

    // Switch to missing audio chart -> must immediately stop previous audio and enter delay
    screen.select_index(1);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    engine.step_headless(10.0);
    assert!(!screen.preview_is_playing);
    assert!(controller.is_pending_delay());
    assert!(controller.active_region().is_none());
    assert!(!engine.is_playing());

    // After 1,000 ms dwell on missing audio -> fails cleanly without playback
    now += Duration::from_millis(1_000);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    engine.step_headless(10.0);
    assert!(!screen.preview_is_playing);
    assert!(!controller.is_pending_delay());
    assert!(controller.active_region().is_none());
    assert!(!engine.is_playing());

    // Recover by switching back to valid song and dwelling 1,000 ms
    screen.select_index(0);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_pending_delay());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());

    // Switch to corrupt audio chart -> immediately stops previous audio, then fails cleanly after dwell
    screen.select_index(2);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!screen.preview_is_playing);
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    now += Duration::from_millis(1_000);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    engine.step_headless(10.0);
    assert!(!screen.preview_is_playing);
    assert!(!controller.is_pending_delay());
    assert!(controller.active_region().is_none());
    assert!(!engine.is_playing());
}

#[test]
fn test_song_preview_empty_library_and_explicit_stop_cleanup() {
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);
    let mut now = Instant::now();

    // Empty library safety
    let mut empty_screen = SongSelectScreen::new(Vec::new());
    let mut controller = SongPreviewController::new();
    assert!(!controller.sync_for_screen_at(&mut empty_screen, &engine, now));
    assert!(!empty_screen.preview_is_playing);
    assert!(!controller.is_active());
    assert!(!controller.is_pending_delay());
    assert!(controller.active_region().is_none());
    assert!(!engine.is_playing());

    // Explicit stop() during pending delay and after active preview cleans up engine & controller
    let temp = tempfile::tempdir().expect("create temp dir");
    let wav = temp.path().join("cleanup.wav");
    write_test_wav(&wav, 2_000.0, 440.0);

    let entry = make_entry(
        "pack_cleanup",
        "song",
        "chart",
        "Cleanup Song",
        ("Normal", 5),
        wav,
        (300.0, 700.0),
    );
    let mut screen = SongSelectScreen::new(vec![entry]);

    // Stop while pending delay
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_active());
    assert!(controller.is_pending_delay());
    controller.stop(&engine);
    assert!(!controller.is_active());
    assert!(!controller.is_pending_delay());
    assert!(!engine.is_playing());

    // Start preview after 1,000 ms dwell, then stop
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    engine.step_headless(100.0);
    assert!(controller.is_active());
    assert!(!controller.is_pending_delay());
    assert!(controller.active_region().is_some());
    assert!(engine.is_playing());

    controller.stop(&engine);
    engine.step_headless(10.0);
    assert!(!controller.is_active());
    assert!(!controller.is_pending_delay());
    assert!(controller.active_region().is_none());
    assert!(!engine.is_playing());
    assert_eq!(engine.current_time_ms(), 0.0);

    // Calling stop() again is a safe idempotent no-op
    controller.stop(&engine);
    assert!(!controller.is_active());
    assert!(!controller.is_pending_delay());
    assert!(!engine.is_playing());
}

// ============================================================================
// 3. SongSelectScreen::select_index Behavior
// ============================================================================

#[test]
fn test_song_select_screen_select_index_resets_timer_and_guards_bounds() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let wav = temp.path().join("song.wav");

    let entry_0 = make_entry("pkg", "s0", "c0", "Song 0", ("Easy", 2), wav.clone(), (0.0, 5_000.0));
    let entry_1 = make_entry("pkg", "s1", "c1", "Song 1", ("Normal", 5), wav.clone(), (0.0, 5_000.0));
    let entry_2 = make_entry("pkg", "s2", "c2", "Song 2", ("Hard", 8), wav, (0.0, 5_000.0));

    let mut screen = SongSelectScreen::new(vec![entry_0, entry_1, entry_2]);
    assert_eq!(screen.selected_index, 0);
    assert_eq!(screen.preview_timer_ms, 0.0);

    // Advance preview timer, then select a different valid index -> resets timer to 0.0
    screen.update_preview_timer(420.0);
    assert_eq!(screen.preview_timer_ms, 420.0);
    screen.select_index(2);
    assert_eq!(screen.selected_index, 2);
    assert_eq!(screen.preview_timer_ms, 0.0);

    // Advance timer, then select the already-selected index -> no-op (timer preserved)
    screen.update_preview_timer(315.0);
    screen.select_index(2);
    assert_eq!(screen.selected_index, 2);
    assert_eq!(screen.preview_timer_ms, 315.0);

    // Out-of-bounds index -> no-op (selection and timer preserved)
    screen.select_index(3);
    assert_eq!(screen.selected_index, 2);
    assert_eq!(screen.preview_timer_ms, 315.0);

    screen.select_index(usize::MAX);
    assert_eq!(screen.selected_index, 2);
    assert_eq!(screen.preview_timer_ms, 315.0);

    // Empty screen safety
    let mut empty = SongSelectScreen::new(Vec::new());
    empty.select_index(0);
    assert_eq!(empty.selected_index, 0);
    assert!(empty.selected_song().is_none());
}
