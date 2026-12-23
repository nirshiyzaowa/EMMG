//! Comprehensive unit and integration tests for `src/audio/engine.rs`.

use std::sync::Arc;
use std::time::Duration;
use emmg::audio::buffer::AudioBuffer;
use emmg::audio::engine::{AudioEngine, LoopRegion};

#[test]
fn test_audio_engine_headless_lifecycle() {
    let engine = AudioEngine::new_headless();
    assert!(engine.is_headless());
    assert!(!engine.is_playing());
    assert_eq!(engine.current_time_ms(), 0.0);

    // Create a 1-second 440Hz sine wave song
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.8));
    engine.load_song(Arc::clone(&song));

    // Play and step simulation
    engine.play();
    engine.step_headless(100.0); // Step 100ms
    assert!(engine.is_playing());
    assert!(engine.current_time_ms() >= 90.0);

    // Pause
    engine.pause();
    let paused_time = engine.current_time_ms();
    engine.step_headless(50.0);
    // Time should remain paused
    assert!((engine.current_time_ms() - paused_time).abs() < 1.0);

    // Seek
    engine.seek(500.0);
    engine.step_headless(10.0);
    assert!((engine.current_time_ms() - 500.0).abs() < 20.0);

    // Stop
    engine.stop();
    engine.step_headless(10.0);
    assert!(!engine.is_playing());
}

#[test]
fn test_audio_engine_hitsounds_and_volumes() {
    let engine = AudioEngine::new_headless();

    let hitsound = Arc::new(AudioBuffer::generate_sine(880.0, 50.0, 44100, 0.9));
    engine.register_hitsound(1, Arc::clone(&hitsound));

    // Volume adjustments
    engine.set_song_volume(0.8);
    engine.set_sfx_volume(0.9);
    engine.set_master_volume(1.0);

    // Trigger hitsound by ID
    engine.play_hitsound(1);
    engine.play_hitsound_ext(1, 0.5, -0.5);

    // Trigger hitsound by direct buffer
    engine.play_hitsound_buffer(Arc::clone(&hitsound), 0.7, 0.5);

    // Step simulation
    engine.step_headless(20.0);
}

#[test]
fn test_audio_engine_playback_rate_and_offsets() {
    let engine = AudioEngine::new_headless();

    engine.set_playback_rate(1.5);
    assert_eq!(engine.playback_rate(), 1.5);

    engine.set_playback_rate(0.75);
    assert_eq!(engine.playback_rate(), 0.75);

    engine.set_offsets(25.0, -5.0, 10.0);
    engine.set_hardware_latency_ms(12.0);

    let config = engine.clock().config();
    assert_eq!(config.user_global_offset_ms, 25.0);
    assert_eq!(config.song_offset_ms, -5.0);
    assert_eq!(config.visual_offset_ms, 10.0);
    assert_eq!(config.hw_output_latency_ms, 12.0);
}

#[test]
fn test_audio_engine_command_burst_safety() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 500.0, 44100, 0.5));

    // Burst 200 commands in rapid succession
    for i in 0..200 {
        if i % 4 == 0 {
            engine.load_song(Arc::clone(&song));
        } else if i % 4 == 1 {
            engine.play();
        } else if i % 4 == 2 {
            engine.seek(i as f64 * 2.0);
        } else {
            engine.pause();
        }
    }

    // Step to drain
    engine.step_headless(50.0);
    std::thread::sleep(Duration::from_millis(20));
}

#[test]
fn test_loop_region_validation() {
    // Valid regions
    assert_eq!(
        LoopRegion::new(0.0, 1000.0, 0.0),
        Some(LoopRegion {
            start_ms: 0.0,
            end_ms: 1000.0,
            fade_ms: 0.0,
        })
    );
    assert_eq!(
        LoopRegion::new(500.0, 2500.0, 250.0),
        Some(LoopRegion {
            start_ms: 500.0,
            end_ms: 2500.0,
            fade_ms: 250.0,
        })
    );
    // Fade larger than half the region is still accepted by LoopRegion::new (clamped during rendering)
    assert!(LoopRegion::new(100.0, 200.0, 500.0).is_some());

    // Negative start or fade
    assert_eq!(LoopRegion::new(-1.0, 1000.0, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, 1000.0, -0.5), None);

    // Non-increasing bounds (end <= start)
    assert_eq!(LoopRegion::new(500.0, 500.0, 0.0), None);
    assert_eq!(LoopRegion::new(1000.0, 500.0, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, 0.0, 0.0), None);

    // Non-finite inputs
    assert_eq!(LoopRegion::new(f64::NAN, 1000.0, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, f64::NAN, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, 1000.0, f64::NAN), None);
    assert_eq!(LoopRegion::new(f64::INFINITY, 1000.0, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, f64::INFINITY, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, 1000.0, f64::INFINITY), None);
    assert_eq!(LoopRegion::new(f64::NEG_INFINITY, 1000.0, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, f64::NEG_INFINITY, 0.0), None);
    assert_eq!(LoopRegion::new(0.0, 1000.0, f64::NEG_INFINITY), None);
}

#[test]
fn test_audio_engine_loop_region_wraps_within_window() {
    let engine = AudioEngine::new_headless();
    // Pause background thread auto-stepping for deterministic manual stepping
    engine.step_headless(0.0);

    let song = Arc::new(AudioBuffer::generate_sine(440.0, 2000.0, 44100, 0.5));
    let region = LoopRegion::new(500.0, 1000.0, 50.0).expect("valid loop region");

    engine.load_song(Arc::clone(&song));
    engine.set_loop_region(Some(region));
    engine.seek(region.start_ms);
    engine.play();

    // Step through 2500ms (5 full loop cycles of 500ms)
    let mut wrap_count = 0usize;
    let mut prev_time = engine.current_time_ms();
    for _ in 0..50 {
        engine.step_headless(50.0);
        let t = engine.current_time_ms();
        assert!(
            engine.is_playing(),
            "Engine must stay playing while looping (t={t})"
        );
        assert!(
            (region.start_ms - 1.0..region.end_ms + 1.0).contains(&t),
            "Playback time {t}ms escaped loop window [{}, {})",
            region.start_ms,
            region.end_ms
        );
        if t + 100.0 < prev_time {
            wrap_count += 1;
        }
        prev_time = t;
    }

    assert!(
        wrap_count >= 4,
        "Expected at least 4 loop wraps over 2500ms of a 500ms loop, observed {wrap_count}"
    );

    // Seeking before loop_start snaps back into the loop window on next render
    engine.seek(0.0);
    engine.step_headless(20.0);
    let snapped_time = engine.current_time_ms();
    assert!(
        (region.start_ms - 1.0..region.end_ms + 1.0).contains(&snapped_time),
        "Expected playback to snap into loop window, got {snapped_time}ms"
    );

    // Clearing the loop region allows playback to continue past end_ms and finish
    engine.set_loop_region(None);
    engine.seek(900.0);
    engine.step_headless(250.0);
    assert!(
        engine.current_time_ms() > 1100.0,
        "Playback should advance past former loop end after clearing loop region, got {}ms",
        engine.current_time_ms()
    );
    engine.step_headless(1200.0);
    assert!(
        !engine.is_playing(),
        "Non-looping song should finish playback after reaching song duration"
    );
}

#[test]
fn test_audio_clock_stays_within_loop_window_across_wraps() {
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let song = Arc::new(AudioBuffer::generate_sine(440.0, 2000.0, 44100, 0.5));
    let region = LoopRegion::new(300.0, 600.0, 25.0).expect("valid loop region");
    let clock = engine.clock();

    engine.load_song(Arc::clone(&song));
    engine.set_loop_region(Some(region));
    engine.seek(region.start_ms);
    engine.play();

    let mut wraps = 0usize;
    let mut prev_clock_ms = clock.current_time_ms();

    // Step in 25ms increments across 1200ms (4 full 300ms cycles)
    for step_idx in 0..48 {
        engine.step_headless(25.0);
        let clock_ms = clock.current_time_ms();
        let raw_ms = engine.raw_time_ms();

        assert!(
            (region.start_ms - 1.0..region.end_ms + 1.0).contains(&clock_ms),
            "Step {step_idx}: AudioClock current_time_ms {clock_ms} escaped [{}, {})",
            region.start_ms,
            region.end_ms
        );
        assert!(
            (region.start_ms - 1.0..region.end_ms + 1.0).contains(&raw_ms),
            "Step {step_idx}: AudioClock raw_time_ms {raw_ms} escaped [{}, {})",
            region.start_ms,
            region.end_ms
        );

        if clock_ms + 100.0 < prev_clock_ms {
            wraps += 1;
        }
        prev_clock_ms = clock_ms;
    }

    assert!(
        wraps >= 3,
        "Expected at least 3 AudioClock wraps across 1200ms, observed {wraps}"
    );
}

#[test]
fn test_loop_region_cleared_on_load_song() {
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let song_a = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    let song_b = Arc::new(AudioBuffer::generate_sine(660.0, 1000.0, 44100, 0.5));
    let region = LoopRegion::new(200.0, 400.0, 20.0).expect("valid loop region");

    engine.load_song(Arc::clone(&song_a));
    engine.set_loop_region(Some(region));
    engine.seek(region.start_ms);
    engine.play();
    engine.step_headless(300.0);
    assert!(engine.current_time_ms() < region.end_ms + 1.0);

    // Loading a new song must clear the previous loop region
    engine.load_song(Arc::clone(&song_b));
    engine.play();
    engine.step_headless(600.0);
    assert!(
        engine.current_time_ms() > 550.0,
        "Expected load_song to clear loop region and advance past 400ms, got {}ms",
        engine.current_time_ms()
    );

    // Stepping past duration finishes playback normally
    engine.step_headless(600.0);
    assert!(!engine.is_playing());
}

#[test]
fn test_loop_region_cleared_on_stop() {
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    let region = LoopRegion::new(200.0, 400.0, 20.0).expect("valid loop region");

    engine.load_song(Arc::clone(&song));
    engine.set_loop_region(Some(region));
    engine.seek(region.start_ms);
    engine.play();
    engine.step_headless(300.0);
    assert!(engine.is_playing());

    // Stop must reset time and clear the loop region
    engine.stop();
    engine.step_headless(10.0);
    assert!(!engine.is_playing());
    assert_eq!(engine.current_time_ms(), 0.0);

    // Playing again without setting a loop region should advance past 400ms and end at 1000ms
    engine.play();
    engine.step_headless(600.0);
    assert!(
        engine.current_time_ms() > 550.0,
        "Expected stop to clear loop region and advance past 400ms, got {}ms",
        engine.current_time_ms()
    );
    engine.step_headless(600.0);
    assert!(!engine.is_playing());
}

#[test]
fn test_loop_region_cleared_on_unload_song() {
    let engine = AudioEngine::new_headless();
    engine.step_headless(0.0);

    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    let region = LoopRegion::new(200.0, 400.0, 20.0).expect("valid loop region");

    engine.load_song(Arc::clone(&song));
    engine.set_loop_region(Some(region));
    engine.seek(region.start_ms);
    engine.play();
    engine.step_headless(250.0);
    assert!(engine.is_playing());

    // Unload must stop playback, reset clock, and clear the loop region
    engine.unload_song();
    engine.step_headless(10.0);
    assert!(!engine.is_playing());
    assert_eq!(engine.current_time_ms(), 0.0);

    // Re-loading the song and playing must not retain the cleared loop region
    engine.load_song(Arc::clone(&song));
    engine.play();
    engine.step_headless(600.0);
    assert!(
        engine.current_time_ms() > 550.0,
        "Expected unload_song to clear loop region and advance past 400ms, got {}ms",
        engine.current_time_ms()
    );
}
