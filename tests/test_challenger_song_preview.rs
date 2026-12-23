//! Adversarial QA / Challenger tests for the Song Select audio preview feature
//! and `AudioEngine` loop region support.
//!
//! Targets:
//! 1. Ultra-short loop regions (1 sample, sub-sample, 0.5ms, shorter than fade_ms * 2,
//!    and extreme playback rates where step > region_len).
//! 2. Malformed `LoopRegion` struct literals (NaN, Inf, negative values, end <= start,
//!    out-of-duration bounds, empty/1-frame songs).
//! 3. Seek-outside-loop recovery and non-zero audio offset wrap hygiene.
//! 4. Rapid song switching stress (>16 songs triggering PREVIEW_CACHE_CAPACITY eviction,
//!    interleaved valid/missing/corrupt/empty entries and stop/sync cycles).
//! 5. Sample-rate mismatch (8000Hz, 22050Hz, 48000Hz, 96000Hz WAVs vs 44100Hz headless engine)
//!    during loop wrapping.
//! 6. Same audio file with different `preview_start_ms` / `preview_duration_ms` across charts
//!    (must re-sync to the new loop window instead of skipping via audio path cache).

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use common::chart_builder::ChartBuilder;
use emmg::audio::{AudioBuffer, AudioEngine, LoopRegion};
use emmg::core::package::ContentId;
use emmg::ui::screens::song_select::{
    resolve_preview_region, SongLibraryEntry, SongPreviewController, SongSelectScreen,
    DEFAULT_PREVIEW_DELAY_MS, DEFAULT_PREVIEW_FADE_MS,
};

/// Writes a valid 16-bit stereo sine-wave WAV file at an arbitrary sample rate.
fn write_wav_with_sample_rate(path: &Path, sample_rate: u32, duration_ms: f64, freq_hz: f32) {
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

/// Builds a `SongLibraryEntry` for adversarial preview testing.
fn make_entry(
    package_id: &str,
    song_item_id: &str,
    chart_item_id: &str,
    title: &str,
    difficulty: (&str, u32),
    audio_file_path: PathBuf,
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
// 1. Ultra-Short Loop Regions & Extreme Playback Rates
// ============================================================================

#[test]
fn test_challenger_ultra_short_loop_regions_and_extreme_rates() {
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 2_000.0, 44_100, 0.8));
    let one_sample_ms = 1_000.0 / 44_100.0;

    let cases: &[(&str, LoopRegion, f64)] = &[
        // Exact 1-sample loop with fade_ms >> region_len
        (
            "1_sample_large_fade",
            LoopRegion::new(500.0, 500.0 + one_sample_ms, 250.0).unwrap(),
            1.0,
        ),
        // Exact 1-sample loop with zero fade
        (
            "1_sample_zero_fade",
            LoopRegion::new(500.0, 500.0 + one_sample_ms, 0.0).unwrap(),
            1.0,
        ),
        // Sub-sample loop (region_len < 1 frame)
        (
            "sub_sample_loop",
            LoopRegion::new(500.0, 500.0 + one_sample_ms * 0.25, 250.0).unwrap(),
            1.0,
        ),
        // 0.5ms loop with fade_ms * 2 (500ms) >> 0.5ms
        (
            "half_ms_large_fade",
            LoopRegion::new(250.0, 250.5, 250.0).unwrap(),
            1.0,
        ),
        // High playback rate (10x) where step (10 frames) >> region_len (1 frame)
        (
            "1_sample_rate_10x",
            LoopRegion::new(500.0, 500.0 + one_sample_ms, 100.0).unwrap(),
            10.0,
        ),
        // High playback rate (5x) with 0.05ms loop (~2.2 frames < step 5.0)
        (
            "tiny_loop_rate_5x",
            LoopRegion::new(100.0, 100.05, 50.0).unwrap(),
            5.0,
        ),
        // Very slow playback rate (0.05x) across 0.5ms loop
        (
            "half_ms_rate_0_05x",
            LoopRegion::new(100.0, 100.5, 10.0).unwrap(),
            0.05,
        ),
        // Loop starting at 0.0ms with 1-sample width
        (
            "zero_start_1_sample",
            LoopRegion::new(0.0, one_sample_ms, 250.0).unwrap(),
            4.0,
        ),
        // Loop ending at exact song duration with 0.5ms width
        (
            "end_boundary_half_ms",
            LoopRegion::new(1_999.5, 2_000.0, 250.0).unwrap(),
            2.0,
        ),
    ];

    for (label, region, rate) in cases {
        let engine = AudioEngine::new_headless();
        engine.step_headless(0.0);

        engine.load_song(Arc::clone(&song));
        engine.set_playback_rate(*rate);
        engine.set_loop_region(Some(*region));
        engine.seek(region.start_ms);
        engine.play();

        for step_idx in 0..20 {
            engine.step_headless(15.0);
            let cur = engine.current_time_ms();
            let raw = engine.raw_time_ms();

            assert!(
                cur.is_finite() && raw.is_finite(),
                "[{label}] step {step_idx}: non-finite time cur={cur}, raw={raw}"
            );
            assert!(
                engine.is_playing(),
                "[{label}] step {step_idx}: loop stopped unexpectedly"
            );
            assert!(
                cur >= region.start_ms - 1.5 && cur <= region.end_ms + 1.5,
                "[{label}] step {step_idx}: current_time_ms={cur} escaped [{}, {}]",
                region.start_ms,
                region.end_ms
            );
            assert!(
                raw >= region.start_ms - 1.5 && raw <= region.end_ms + 1.5,
                "[{label}] step {step_idx}: raw_time_ms={raw} escaped [{}, {}]",
                region.start_ms,
                region.end_ms
            );
        }
    }
}

#[test]
fn test_challenger_empty_and_single_frame_song_with_loop_region() {
    // 0-frame empty buffer with valid loop region: must not panic or produce NaN
    let empty_song = Arc::new(AudioBuffer::empty(44_100));
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    engine.load_song(empty_song);
    engine.set_loop_region(Some(LoopRegion::new(0.0, 500.0, 50.0).unwrap()));
    engine.play();
    engine.step_headless(50.0);

    assert!(engine.current_time_ms().is_finite());
    assert!(engine.raw_time_ms().is_finite());
    assert!(
        !engine.is_playing(),
        "0-frame song cannot loop and should finish cleanly"
    );

    // 1-frame buffer with loop region exceeding duration
    let one_frame_song = Arc::new(AudioBuffer::new(vec![0.5, -0.5], 44_100).unwrap());
    let engine2 = AudioEngine::new_headless();
    engine2.step_headless(0.0);

    engine2.load_song(one_frame_song);
    engine2.set_loop_region(Some(LoopRegion::new(0.0, 500.0, 250.0).unwrap()));
    engine2.play();
    for _ in 0..10 {
        engine2.step_headless(10.0);
        let t = engine2.current_time_ms();
        assert!(t.is_finite(), "1-frame loop produced non-finite time {t}");
        assert!(engine2.is_playing(), "1-frame loop should stay playing");
        assert!((0.0..=1.0).contains(&t), "1-frame loop time escaped: {t}");
    }
}

// ============================================================================
// 2. Malformed LoopRegion Struct Literals & Out-of-Duration Bounds
// ============================================================================

#[test]
fn test_challenger_malformed_loop_region_struct_literals_are_rejected() {
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1_000.0, 44_100, 0.5));

    let malformed_regions: &[(&str, LoopRegion)] = &[
        (
            "nan_start",
            LoopRegion {
                start_ms: f64::NAN,
                end_ms: 500.0,
                fade_ms: 10.0,
            },
        ),
        (
            "nan_end",
            LoopRegion {
                start_ms: 100.0,
                end_ms: f64::NAN,
                fade_ms: 10.0,
            },
        ),
        (
            "nan_fade",
            LoopRegion {
                start_ms: 100.0,
                end_ms: 500.0,
                fade_ms: f64::NAN,
            },
        ),
        (
            "inf_start",
            LoopRegion {
                start_ms: f64::INFINITY,
                end_ms: 500.0,
                fade_ms: 10.0,
            },
        ),
        (
            "inf_end",
            LoopRegion {
                start_ms: 100.0,
                end_ms: f64::INFINITY,
                fade_ms: 10.0,
            },
        ),
        (
            "inf_fade",
            LoopRegion {
                start_ms: 100.0,
                end_ms: 500.0,
                fade_ms: f64::INFINITY,
            },
        ),
        (
            "neg_inf_start",
            LoopRegion {
                start_ms: f64::NEG_INFINITY,
                end_ms: 500.0,
                fade_ms: 0.0,
            },
        ),
        (
            "negative_start",
            LoopRegion {
                start_ms: -50.0,
                end_ms: 500.0,
                fade_ms: 10.0,
            },
        ),
        (
            "negative_fade",
            LoopRegion {
                start_ms: 100.0,
                end_ms: 500.0,
                fade_ms: -1.0,
            },
        ),
        (
            "equal_bounds",
            LoopRegion {
                start_ms: 300.0,
                end_ms: 300.0,
                fade_ms: 10.0,
            },
        ),
        (
            "inverted_bounds",
            LoopRegion {
                start_ms: 600.0,
                end_ms: 200.0,
                fade_ms: 10.0,
            },
        ),
    ];

    for (label, bad_region) in malformed_regions {
        assert!(
            LoopRegion::new(bad_region.start_ms, bad_region.end_ms, bad_region.fade_ms).is_none(),
            "[{label}] LoopRegion::new must reject malformed input"
        );

        let engine = AudioEngine::new_headless();
        engine.step_headless(0.0);

        engine.load_song(Arc::clone(&song));
        // First set a valid loop, then overwrite with the malformed literal to ensure
        // the malformed command clears/disables looping rather than retaining stale state.
        engine.set_loop_region(Some(LoopRegion::new(100.0, 300.0, 10.0).unwrap()));
        engine.set_loop_region(Some(*bad_region));
        engine.seek(0.0);
        engine.play();

        engine.step_headless(600.0);
        let mid_t = engine.current_time_ms();
        assert!(
            mid_t.is_finite() && mid_t > 500.0,
            "[{label}] malformed loop should disable looping and advance past 500ms, got {mid_t}ms"
        );

        // Advancing past 1000ms must finish playback cleanly
        engine.step_headless(600.0);
        assert!(
            !engine.is_playing(),
            "[{label}] song should finish normally after malformed loop is rejected"
        );
        assert!(engine.current_time_ms().is_finite());
    }
}

#[test]
fn test_challenger_loop_region_exceeding_song_duration() {
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1_000.0, 44_100, 0.5));

    // Case A: end_ms > song.duration_ms() -> clamps end to song duration [600, 1000)
    let engine_a = AudioEngine::new_headless();
    engine_a.step_headless(0.0);
    engine_a.load_song(Arc::clone(&song));
    engine_a.set_loop_region(Some(LoopRegion {
        start_ms: 600.0,
        end_ms: 50_000.0,
        fade_ms: 50.0,
    }));
    engine_a.seek(600.0);
    engine_a.play();

    for step in 0..20 {
        engine_a.step_headless(75.0);
        let t = engine_a.current_time_ms();
        assert!(engine_a.is_playing(), "Case A step {step}: should keep looping");
        assert!(
            t.is_finite() && (599.0..=1_001.0).contains(&t),
            "Case A step {step}: clamped loop escaped [600, 1000]: {t}ms"
        );
    }

    // Case B: start_ms >= song.duration_ms() -> active_loop resolves to None, plays to end cleanly
    let engine_b = AudioEngine::new_headless();
    engine_b.step_headless(0.0);
    engine_b.load_song(Arc::clone(&song));
    engine_b.set_loop_region(Some(LoopRegion {
        start_ms: 2_000.0,
        end_ms: 3_000.0,
        fade_ms: 50.0,
    }));
    engine_b.seek(0.0);
    engine_b.play();

    engine_b.step_headless(1_200.0);
    assert!(engine_b.current_time_ms().is_finite());
    assert!(
        !engine_b.is_playing(),
        "Case B: loop region completely beyond song duration should fall back to non-looping finish"
    );
}

// ============================================================================
// 3. Seek Outside Active Loop & Non-Zero Offsets Across Wrap
// ============================================================================

#[test]
fn test_challenger_seek_outside_loop_and_nonzero_offsets_wrap() {
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 3_000.0, 44_100, 0.5));
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let region = LoopRegion::new(800.0, 1_200.0, 30.0).unwrap();
    engine.load_song(Arc::clone(&song));
    engine.set_loop_region(Some(region));
    engine.play();

    // Seek BEFORE loop start -> must snap into [800, 1200) on next render slice
    engine.seek(100.0);
    engine.step_headless(20.0);
    let t_after_before_seek = engine.raw_time_ms();
    assert!(
        (799.0..=1_201.0).contains(&t_after_before_seek),
        "Seek before loop start did not snap into loop window: {t_after_before_seek}ms"
    );

    // Seek AFTER loop end -> must wrap into [800, 1200) on next render slice
    engine.seek(2_500.0);
    engine.step_headless(20.0);
    let t_after_past_seek = engine.raw_time_ms();
    assert!(
        (799.0..=1_201.0).contains(&t_after_past_seek),
        "Seek past loop end did not wrap into loop window: {t_after_past_seek}ms"
    );

    // Seek with NaN / negative / Infinity while loop is active -> must remain finite & in-window
    for bad_seek in [f64::NAN, -500.0, f64::INFINITY, f64::NEG_INFINITY] {
        engine.seek(bad_seek);
        engine.step_headless(20.0);
        let raw = engine.raw_time_ms();
        let cur = engine.current_time_ms();
        assert!(
            raw.is_finite() && cur.is_finite(),
            "Bad seek {bad_seek} produced non-finite clock: raw={raw}, cur={cur}"
        );
        assert!(
            (799.0..=1_201.0).contains(&raw),
            "Bad seek {bad_seek} escaped loop window: raw={raw}ms"
        );
    }

    // Non-zero global offset (+40ms) across multiple wraps: monotonic barrier must not pin clock at 1240ms
    engine.set_offsets(40.0, 0.0, 0.0);
    engine.seek(region.start_ms);
    let mut saw_wrap = false;
    let mut prev = engine.current_time_ms();
    for _ in 0..25 {
        engine.step_headless(50.0);
        let cur = engine.current_time_ms();
        assert!(
            cur.is_finite() && (835.0..=1_245.0).contains(&cur),
            "Offset clock escaped [840, 1240]: {cur}ms"
        );
        if cur + 100.0 < prev {
            saw_wrap = true;
        }
        prev = cur;
    }
    assert!(saw_wrap, "Expected offset clock to wrap back cleanly");
}

// ============================================================================
// 4. Rapid Song Switching Stress & Cache Eviction (>16 Songs)
// ============================================================================

#[test]
fn test_challenger_rapid_switching_cache_eviction_and_interleaved_stop() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let mut entries = Vec::new();

    // 20 valid WAV files (> PREVIEW_CACHE_CAPACITY = 16) + 2 missing + 2 corrupt
    for i in 0..20usize {
        let wav_path = temp.path().join(format!("track_{i:02}.wav"));
        write_wav_with_sample_rate(&wav_path, 44_100, 1_500.0, 220.0 + (i as f32) * 20.0);
        let start = (i as f64) * 30.0;
        entries.push(make_entry(
            "stress_pkg",
            &format!("song_{i:02}"),
            &format!("chart_{i:02}"),
            &format!("Stress Track {i:02}"),
            ("Normal", 5),
            wav_path,
            (start, 400.0),
        ));
    }

    // Missing audio entries
    for i in 0..2usize {
        entries.push(make_entry(
            "stress_pkg",
            &format!("missing_{i}"),
            &format!("missing_c_{i}"),
            &format!("Missing {i}"),
            ("Normal", 1),
            temp.path().join(format!("nonexistent_{i}.wav")),
            (0.0, 500.0),
        ));
    }

    // Corrupt audio entries
    for i in 0..2usize {
        let corrupt_path = temp.path().join(format!("corrupt_{i}.wav"));
        std::fs::write(&corrupt_path, b"RIFF\x00\x00\x00\x00CORRUPT_DATA")
            .expect("write corrupt wav");
        entries.push(make_entry(
            "stress_pkg",
            &format!("corrupt_{i}"),
            &format!("corrupt_c_{i}"),
            &format!("Corrupt {i}"),
            ("Normal", 1),
            corrupt_path,
            (0.0, 500.0),
        ));
    }

    let mut screen = SongSelectScreen::new(entries);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    // Pre-contaminate playback rate (simulating returning from Editor at 2.5x speed)
    engine.set_playback_rate(2.5);

    // Cycle through all 24 entries twice (48 switches), forcing cache eviction & reload
    let total = screen.songs.len();
    let mut now = Instant::now();
    for round in 0..2 {
        for idx in 0..total {
            screen.select_index(idx);

            // Immediately upon switching: previous preview stops and fresh 1,000 ms delay begins
            let started_immediately = controller.sync_for_screen_at(&mut screen, &engine, now);
            assert!(
                !started_immediately,
                "Round {round} idx {idx}: must not start immediately before dwell delay"
            );
            assert!(controller.is_pending_delay());
            assert!(!screen.preview_is_playing);
            assert!(!engine.is_playing());
            assert!(controller.active_region().is_none());

            // Advance 1,000 ms to trigger playback
            now += Duration::from_millis(1_000);
            let playing = controller.sync_for_screen_at(&mut screen, &engine, now);
            engine.step_headless(20.0);

            let expect_valid = idx < 20;
            assert_eq!(
                playing, expect_valid,
                "Round {round} idx {idx}: unexpected playing state"
            );
            assert!(!controller.is_pending_delay());
            assert_eq!(screen.preview_is_playing, expect_valid);
            assert_eq!(engine.is_playing(), expect_valid);

            if expect_valid {
                assert_eq!(
                    engine.playback_rate(),
                    1.0,
                    "Preview must normalize playback rate to 1.0"
                );
                let expected_start = (idx as f64) * 30.0;
                let region = controller.active_region().expect("active region for valid song");
                assert_eq!(region.start_ms, expected_start);
                assert_eq!(region.end_ms, expected_start + 400.0);
                let t = engine.current_time_ms();
                assert!(
                    t.is_finite() && (expected_start - 1.0..=expected_start + 401.0).contains(&t),
                    "Round {round} idx {idx}: time {t}ms escaped [{expected_start}, {}]",
                    expected_start + 400.0
                );
            } else {
                assert!(controller.active_region().is_none());
            }

            // Interleave stop/re-sync on every 5th iteration
            if idx % 5 == 0 {
                controller.stop(&engine);
                engine.step_headless(5.0);
                assert!(!controller.is_active());
                assert!(!controller.is_pending_delay());
                assert!(controller.active_region().is_none());
                assert!(!engine.is_playing());

                // Re-sync requires a fresh 1,000 ms dwell delay
                assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
                assert!(controller.is_pending_delay());
                now += Duration::from_millis(1_000);
                let resumed = controller.sync_for_screen_at(&mut screen, &engine, now);
                engine.step_headless(15.0);
                assert_eq!(resumed, expect_valid);
                assert_eq!(engine.is_playing(), expect_valid);
            }
        }
    }

    // Revisit song 0 after cache was evicted and verify clean reload & looping
    screen.select_index(0);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    for _ in 0..10 {
        engine.step_headless(60.0);
        let t = engine.current_time_ms();
        assert!(engine.is_playing());
        assert!(
            t.is_finite() && (0.0..=401.0).contains(&t),
            "Post-eviction reload of track 0 escaped [0, 400]: {t}ms"
        );
    }

    controller.stop(&engine);
    engine.step_headless(5.0);
    assert!(!engine.is_playing());
}

// ============================================================================
// 5. Sample-Rate Mismatch During Loop Wrapping
// ============================================================================

#[test]
fn test_challenger_sample_rate_mismatch_loop_wrapping() {
    let temp = tempfile::tempdir().expect("create temp dir");

    // Headless engine runs at 44100Hz; test mismatched WAV sample rates
    let sample_rates: &[u32] = &[8_000, 22_050, 48_000, 96_000];

    for &sr in sample_rates {
        let wav_path = temp.path().join(format!("sr_{sr}.wav"));
        write_wav_with_sample_rate(&wav_path, sr, 2_500.0, 440.0);

        let entry = make_entry(
            "sr_pkg",
            &format!("song_{sr}"),
            &format!("chart_{sr}"),
            &format!("SR {sr}Hz"),
            ("Normal", 5),
            wav_path,
            (400.0, 500.0), // Loop window [400.0, 900.0)
        );

        let mut screen = SongSelectScreen::new(vec![entry]);
        let mut controller = SongPreviewController::new();
        let engine = AudioEngine::new_headless();
        engine.step_headless(0.0);

        let t0 = Instant::now();
        assert!(!controller.sync_for_screen_at(&mut screen, &engine, t0));
        assert!(controller.is_pending_delay());
        assert!(
            controller.sync_for_screen_at(&mut screen, &engine, t0 + Duration::from_millis(1_000)),
            "Failed to start preview for {sr}Hz WAV after 1,000 ms dwell"
        );
        assert_eq!(
            controller.active_region(),
            Some(LoopRegion {
                start_ms: 400.0,
                end_ms: 900.0,
                fade_ms: DEFAULT_PREVIEW_FADE_MS,
            })
        );

        // Step 200ms first -> should be near 600ms regardless of WAV sample rate
        engine.step_headless(200.0);
        let t_200 = engine.current_time_ms();
        assert!(
            (580.0..=620.0).contains(&t_200),
            "SR {sr}Hz: after 200ms step from 400ms expected ~600ms, got {t_200}ms (rate drift!)"
        );

        // Step across 3+ full 500ms loop cycles (1800ms total in 50ms steps)
        let mut wraps = 0usize;
        let mut prev_t = t_200;
        for step_idx in 0..36 {
            engine.step_headless(50.0);
            let t = engine.current_time_ms();
            let raw = engine.raw_time_ms();

            assert!(
                engine.is_playing(),
                "SR {sr}Hz step {step_idx}: stopped playing unexpectedly"
            );
            assert!(
                t.is_finite() && raw.is_finite(),
                "SR {sr}Hz step {step_idx}: non-finite time"
            );
            assert!(
                (398.0..=902.0).contains(&t),
                "SR {sr}Hz step {step_idx}: current_time_ms={t}ms escaped [400, 900)"
            );
            assert!(
                (398.0..=902.0).contains(&raw),
                "SR {sr}Hz step {step_idx}: raw_time_ms={raw}ms escaped [400, 900)"
            );

            if t + 150.0 < prev_t {
                wraps += 1;
            }
            prev_t = t;
        }

        assert!(
            wraps >= 3,
            "SR {sr}Hz: expected at least 3 loop wraps over 1800ms (500ms window), observed {wraps}"
        );
    }
}

// ============================================================================
// 6. Same Audio File With Different Preview Timestamps Across Charts
// ============================================================================

#[test]
fn test_challenger_same_audio_file_different_preview_windows_resyncs() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let shared_wav = temp.path().join("shared_multi_preview.wav");
    write_wav_with_sample_rate(&shared_wav, 44_100, 4_000.0, 440.0);

    // Chart A: [200, 800)
    let chart_a = make_entry(
        "multi_pkg",
        "shared_song",
        "chart_a",
        "Shared Audio",
        ("Easy", 3),
        shared_wav.clone(),
        (200.0, 600.0),
    );
    // Chart B: same audio file, DIFFERENT start & duration [1500, 2200)
    let chart_b = make_entry(
        "multi_pkg",
        "shared_song",
        "chart_b",
        "Shared Audio",
        ("Normal", 6),
        shared_wav.clone(),
        (1_500.0, 700.0),
    );
    // Chart C: same audio file, SAME start as B, DIFFERENT duration [1500, 1900)
    let chart_c = make_entry(
        "multi_pkg",
        "shared_song",
        "chart_c",
        "Shared Audio",
        ("Hard", 9),
        shared_wav,
        (1_500.0, 400.0),
    );

    let mut screen = SongSelectScreen::new(vec![chart_a, chart_b, chart_c]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);
    let mut now = Instant::now();

    // Select Chart A -> pending, then plays [200, 800) after 1,000 ms
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_pending_delay());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 200.0,
            end_ms: 800.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    engine.step_headless(150.0);
    let t_a = engine.current_time_ms();
    assert!(
        (330.0..=370.0).contains(&t_a),
        "Chart A expected ~350ms, got {t_a}ms"
    );

    // Switch to Chart B -> immediately stops Chart A, waits 1,000 ms, then plays [1500, 2200)
    screen.select_index(1);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!engine.is_playing());
    assert!(!screen.preview_is_playing);
    assert!(controller.is_pending_delay());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 1_500.0,
            end_ms: 2_200.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    engine.step_headless(100.0);
    let t_b = engine.current_time_ms();
    assert!(
        (1_580.0..=1_620.0).contains(&t_b),
        "Chart B must re-sync to ~1600ms (start 1500 + 100), got {t_b}ms"
    );

    // Switch to Chart C (same audio, same start, different duration) -> stops, waits 1,000 ms, plays [1500, 1900)
    screen.select_index(2);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!engine.is_playing());
    assert!(controller.is_pending_delay());
    now += Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 1_500.0,
            end_ms: 1_900.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    // Verify it loops inside [1500, 1900) and never enters [1905, 2200]
    for step_idx in 0..15 {
        engine.step_headless(50.0);
        let t_c = engine.current_time_ms();
        assert!(
            (1_499.0..=1_901.0).contains(&t_c),
            "Chart C step {step_idx}: time {t_c}ms escaped narrower window [1500, 1900)"
        );
    }
}

// ============================================================================
// 8. Dwell Delay Cancellation & Per-Track Restart Adversarial Edge Cases
// ============================================================================

#[test]
fn test_challenger_dwell_delay_rapid_scroll_never_triggers_intermediate_tracks() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let mut entries = Vec::new();

    for i in 0..10usize {
        let wav_path = temp.path().join(format!("scroll_{i}.wav"));
        write_wav_with_sample_rate(&wav_path, 44_100, 2_000.0, 300.0 + (i as f32) * 35.0);
        entries.push(make_entry(
            "scroll_pkg",
            &format!("song_{i}"),
            &format!("chart_{i}"),
            &format!("Scroll Track {i}"),
            ("Normal", 5),
            wav_path,
            ((i as f64) * 100.0, 500.0),
        ));
    }

    let mut screen = SongSelectScreen::new(entries);
    let mut controller = SongPreviewController::new();
    assert_eq!(controller.delay_ms(), DEFAULT_PREVIEW_DELAY_MS);
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let mut now = Instant::now();
    // Scroll across all 10 tracks, spending only 250 ms on each (total 2,500 ms > 1,000 ms,
    // but no single track dwells for 1,000 ms)
    for idx in 0..10usize {
        screen.select_index(idx);
        assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
        assert!(controller.is_pending_delay());
        assert!(!screen.preview_is_playing);
        assert!(!engine.is_playing());
        assert!(controller.active_region().is_none());

        now += Duration::from_millis(250);
        assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
        assert!(controller.is_pending_delay());
        assert!(!screen.preview_is_playing);
        assert!(!engine.is_playing());
        assert!(controller.active_region().is_none());
    }

    // Track 9 has now dwelled for 250 ms; after another 749 ms (999 ms total) it is still pending
    now += Duration::from_millis(749);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // At 1,000 ms on Track 9, ONLY Track 9 starts playing from its preview_start_ms (900.0)
    now += Duration::from_millis(1);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, now));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    assert_eq!(
        controller.active_region(),
        Some(LoopRegion {
            start_ms: 900.0,
            end_ms: 1_400.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );
    assert!((engine.current_time_ms() - 900.0).abs() < 1.0);
}

#[test]
fn test_challenger_same_audio_identical_window_different_chart_id_restarts_from_start() {
    let temp = tempfile::tempdir().expect("create temp dir");
    let shared_wav = temp.path().join("identical_window.wav");
    write_wav_with_sample_rate(&shared_wav, 44_100, 3_000.0, 440.0);

    let chart_easy = make_entry(
        "same_pkg",
        "same_song",
        "easy",
        "Identical Audio",
        ("Easy", 3),
        shared_wav.clone(),
        (500.0, 1_000.0),
    );
    let chart_master = make_entry(
        "same_pkg",
        "same_song",
        "master",
        "Identical Audio",
        ("Master", 12),
        shared_wav,
        (500.0, 1_000.0),
    );

    let mut screen = SongSelectScreen::new(vec![chart_easy, chart_master]);
    let mut controller = SongPreviewController::new();
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let base = Instant::now();
    let t_select = base + Duration::from_millis(500);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_select));
    // Non-monotonic timestamp (earlier than selected_since) must stay safely pending via saturating_duration_since
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, base));
    assert!(controller.is_pending_delay());
    assert!(!engine.is_playing());

    // Dwell 1,000 ms on Easy chart -> starts at 500.0 ms
    let t_play = t_select + Duration::from_millis(1_000);
    assert!(controller.sync_for_screen_at(&mut screen, &engine, t_play));
    assert!(engine.is_playing());
    engine.step_headless(400.0);
    let mid_time = engine.current_time_ms();
    assert!(
        (880.0..=920.0).contains(&mid_time),
        "Expected mid-playback near 900ms, got {mid_time}ms"
    );

    // Switch to Master chart (different chart_id, same audio file & identical [500, 1500) window)
    screen.select_index(1);
    let t_switch = t_play + Duration::from_millis(400);
    assert!(!controller.sync_for_screen_at(&mut screen, &engine, t_switch));
    assert!(!engine.is_playing());
    assert!(!screen.preview_is_playing);
    assert!(controller.is_pending_delay());
    assert!(controller.active_region().is_none());

    // Wait fresh 1,000 ms -> restarts at 500.0 ms (NOT continuing from ~900 ms)
    assert!(controller.sync_for_screen_at(
        &mut screen,
        &engine,
        t_switch + Duration::from_millis(1_000)
    ));
    assert!(!controller.is_pending_delay());
    assert!(screen.preview_is_playing);
    assert!(engine.is_playing());
    engine.step_headless(20.0);
    let restarted_time = engine.current_time_ms();
    assert!(
        (505.0..=540.0).contains(&restarted_time),
        "Expected restart near 520ms after switching chart_id, got {restarted_time}ms (was {mid_time}ms)"
    );
}

// ============================================================================
// 7. resolve_preview_region Floating-Point Boundary Cases
// ============================================================================

#[test]
fn test_challenger_resolve_preview_region_extreme_float_boundaries() {
    // Huge preview_duration_ms that would overflow start_ms + duration_ms to +inf
    let overflow_sum = resolve_preview_region(1_000.0, f64::MAX, 10_000.0);
    assert_eq!(
        overflow_sum,
        Some(LoopRegion {
            start_ms: 1_000.0,
            end_ms: 10_000.0,
            fade_ms: DEFAULT_PREVIEW_FADE_MS,
        })
    );

    // Sub-ULP preview_duration_ms at large start_ms (start_ms + duration_ms == start_ms):
    // must safely return None rather than constructing an invalid zero-length LoopRegion.
    let sub_ulp = resolve_preview_region(10_000.0, 1e-16, 20_000.0);
    if let Some(region) = sub_ulp {
        assert!(
            region.end_ms > region.start_ms,
            "Resolved LoopRegion must always satisfy end_ms > start_ms"
        );
    }

    // Negative zero start_ms (-0.0 >= 0.0 is true in IEEE 754) -> valid region starting at 0.0
    let neg_zero = resolve_preview_region(-0.0, 5_000.0, 10_000.0);
    assert!(neg_zero.is_some());
    let r = neg_zero.unwrap();
    assert_eq!(r.start_ms, 0.0);
    assert_eq!(r.end_ms, 5_000.0);
}
