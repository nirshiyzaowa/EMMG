//! Empirical Challenger 2 Re-Verification Test Suite for Milestone 2 Iteration 3:
//! Song End Boundary Precision, Variable Playback Speeds, and Multi-Rate Clock Advancement.
//!
//! Author: Challenger 2 (`teamwork_preview_challenger_m2_6`)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use emmg::audio::buffer::AudioBuffer;
use emmg::audio::engine::AudioEngine;

#[test]
fn test_song_end_boundary_speeds_and_step_sizes() {
    let speeds = [0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 5.0];
    let step_sizes_ms = [0.5, 1.0, 5.0, 10.0, 23.3, 50.0, 100.0, 250.0, 1000.0, 5000.0];
    let song_durations_ms = [50.0, 200.0, 1000.0, 2500.0];

    for &duration_ms in &song_durations_ms {
        for &speed in &speeds {
            for &step_ms in &step_sizes_ms {
                let engine = AudioEngine::new_headless();
                let song = Arc::new(AudioBuffer::generate_sine(440.0, duration_ms, 44100, 0.5));
                engine.load_song(song);
                engine.set_playback_rate(speed);
                engine.play();

                assert!(engine.is_playing());

                // Calculate required output duration to finish song: (duration_ms / speed)
                let output_time_needed_ms = duration_ms / speed;
                // Step until slightly past completion
                let total_steps = ((output_time_needed_ms / step_ms).ceil() as usize) + 3;

                for _ in 0..total_steps {
                    engine.step_headless(step_ms);
                }

                // Verify engine auto-paused
                assert!(
                    !engine.is_playing(),
                    "Engine should be paused at song end (duration={}ms, speed={}x, step={}ms)",
                    duration_ms,
                    speed,
                    step_ms
                );

                let reported_time = engine.current_time_ms();
                let tolerance_ms = 1.0; // Sub-millisecond to 1ms tolerance
                assert!(
                    (reported_time - duration_ms).abs() <= tolerance_ms,
                    "Song end time mismatch: duration={}ms, speed={}x, step={}ms -> reported={}ms (expected {}ms)",
                    duration_ms,
                    speed,
                    step_ms,
                    reported_time,
                    duration_ms
                );

                // Step further and ensure clock does NOT advance past duration_ms
                engine.step_headless(500.0);
                assert!(!engine.is_playing());
                let post_step_time = engine.current_time_ms();
                assert_eq!(
                    post_step_time, reported_time,
                    "Clock advanced after song was already finished!"
                );
            }
        }
    }
}

#[test]
fn test_song_end_boundary_multi_sample_rates() {
    let sample_rates = [8000, 11025, 22050, 44100, 48000, 88200, 96000, 192000];
    let speeds = [0.5, 1.0, 2.0];
    let duration_ms = 1500.0;

    for &song_rate in &sample_rates {
        for &speed in &speeds {
            let engine = AudioEngine::new_headless(); // 44.1kHz engine
            let song = Arc::new(AudioBuffer::generate_sine(440.0, duration_ms, song_rate, 0.5));
            engine.load_song(song);
            engine.set_playback_rate(speed);
            engine.play();

            // Step enough output buffer time to finish the song
            let output_needed = (duration_ms / speed) + 200.0;
            let step_size = 50.0;
            let steps = (output_needed / step_size).ceil() as usize;

            for _ in 0..steps {
                engine.step_headless(step_size);
            }

            assert!(!engine.is_playing());
            let final_time = engine.current_time_ms();

            // The duration in song samples should be precisely captured
            assert!(
                (final_time - duration_ms).abs() < 1.0,
                "Sample rate {} Hz at speed {}x deviated: got {} ms, expected {} ms",
                song_rate,
                speed,
                final_time,
                duration_ms
            );
        }
    }
}

#[test]
fn test_seek_near_end_and_boundary_crossing() {
    let engine = AudioEngine::new_headless();
    let duration_ms = 5000.0;
    let song = Arc::new(AudioBuffer::generate_sine(440.0, duration_ms, 44100, 0.5));
    engine.load_song(song);

    // 1. Seek to duration - 10ms
    engine.seek(4990.0);
    engine.play();
    assert!(engine.is_playing());
    engine.step_headless(50.0); // 50ms is more than enough for remaining 10ms
    assert!(!engine.is_playing());
    assert!((engine.current_time_ms() - duration_ms).abs() < 0.5);

    // 2. Seek to exact duration (5000.0ms)
    engine.seek(5000.0);
    engine.play();
    engine.step_headless(10.0);
    assert!(!engine.is_playing());
    assert!((engine.current_time_ms() - duration_ms).abs() < 0.5);

    // 3. Seek past duration (6000.0ms) -> should clamp to duration_ms
    engine.seek(6000.0);
    engine.play();
    engine.step_headless(10.0);
    assert!(!engine.is_playing());
    assert!((engine.current_time_ms() - duration_ms).abs() < 0.5);

    // 4. Seek backward to 1000.0ms and replay
    engine.seek(1000.0);
    engine.play();
    assert!(engine.is_playing());
    engine.step_headless(200.0);
    assert!(engine.is_playing());
    let t = engine.current_time_ms();
    assert!((t - 1200.0).abs() < 1.0);
}

#[test]
fn test_concurrent_reads_during_song_end_transition() {
    for trial in 0..20 {
        let engine = Arc::new(AudioEngine::new_headless());
        let duration_ms = 200.0;
        let song = Arc::new(AudioBuffer::generate_sine(440.0, duration_ms, 44100, 0.5));
        engine.load_song(song);
        engine.set_playback_rate(2.0); // finishes in 100ms
        engine.play();

        let stop = Arc::new(AtomicBool::new(false));
        let mut readers = Vec::new();

        // 8 reader threads polling current_time_ms and is_playing
        for _ in 0..8 {
            let eng_clone = Arc::clone(&engine);
            let stop_clone = Arc::clone(&stop);
            readers.push(thread::spawn(move || {
                let mut prev = 0.0f64;
                while !stop_clone.load(Ordering::Relaxed) {
                    let cur = eng_clone.current_time_ms();
                    assert!(
                        cur >= prev || !eng_clone.is_playing(),
                        "Monotonicity violation during playback: prev={}, cur={}",
                        prev,
                        cur
                    );
                    assert!(
                        cur <= duration_ms + 1.0,
                        "Time exceeded duration: cur={}, duration={}",
                        cur,
                        duration_ms
                    );
                    prev = cur;
                }
            }));
        }

        // Advance in small slices to cross the boundary while readers are active
        for _ in 0..30 {
            engine.step_headless(5.0);
            thread::sleep(Duration::from_millis(1));
        }

        stop.store(true, Ordering::Relaxed);
        for r in readers {
            r.join().unwrap();
        }

        assert!(!engine.is_playing(), "Trial {}: Engine should be paused", trial);
        let final_time = engine.current_time_ms();
        assert!(
            (final_time - duration_ms).abs() < 1.0,
            "Trial {}: Final time was {} (expected {})",
            trial,
            final_time,
            duration_ms
        );
    }
}

#[test]
fn test_short_song_single_frame_and_sub_millisecond_songs() {
    let engine = AudioEngine::new_headless();

    // 1 frame song at 44100Hz = 0.0226757ms
    let single_frame_buf = Arc::new(AudioBuffer::new(vec![0.5, -0.5], 44100).unwrap());
    let song_dur_ms = single_frame_buf.duration_ms();
    engine.load_song(single_frame_buf);
    engine.play();

    engine.step_headless(10.0); // 10ms output render
    assert!(!engine.is_playing());
    let cur = engine.current_time_ms();
    assert!(
        (cur - song_dur_ms).abs() < 0.1,
        "Single frame song duration mismatch: got {}, expected {}",
        cur,
        song_dur_ms
    );
}
