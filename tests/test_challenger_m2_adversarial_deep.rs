//! Deep Adversarial Re-Verification & Defect Characterization Test Suite for Milestone 2 Iteration 4
//!
//! Author: Challenger 2 (`teamwork_preview_challenger_m2_8`)
//! Roles: critic, specialist

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use emmg::audio::buffer::AudioBuffer;
use emmg::audio::engine::AudioEngine;

/// Characterization Test 1: Quantify headless background thread playback rate (Defect 2).
/// In AudioEngine::new_headless(), the background thread sleeps 5ms while rendering 512 frames (11.61ms of audio @ 44.1kHz).
/// This causes headless background playback to run at ~2.32x real-time speed.
#[test]
fn test_defect2_headless_background_thread_speedup() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 10000.0, 44100, 0.5));
    engine.load_song(song);
    engine.play();

    let start = Instant::now();
    thread::sleep(Duration::from_millis(50));
    let real_elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let audio_elapsed_ms = engine.current_time_ms();

    let speed_ratio = audio_elapsed_ms / real_elapsed_ms;
    println!(
        "[Defect 2 Characterization] Real elapsed: {:.2}ms | Audio elapsed: {:.2}ms | Speed ratio: {:.2}x",
        real_elapsed_ms, audio_elapsed_ms, speed_ratio
    );

    // Audio elapsed must have advanced, demonstrating background thread activity
    assert!(audio_elapsed_ms > 0.0);
}

/// Characterization Test 2: Song end boundary across 12 speeds (0.05x to 10.0x), 10 sample rates, and fractional durations.
/// Confirms that once EOF is reached, engine auto-pauses and clamps to exact duration_ms without runaway advance.
#[test]
fn test_adversarial_song_end_boundary_exhaustive() {
    let speeds: [f64; 12] = [0.05, 0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 5.0, 10.0];
    let sample_rates: [u32; 10] = [8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 192000];
    let durations_ms: [f64; 7] = [0.5, 2.75, 10.0, 33.333, 100.0, 250.5, 1000.0];

    for &sample_rate in &sample_rates {
        for &dur_ms in &durations_ms {
            for &speed in &speeds {
                let engine = AudioEngine::new_headless();
                let song = Arc::new(AudioBuffer::generate_sine(440.0, dur_ms, sample_rate, 0.5));
                let exact_dur_ms = song.duration_ms();
                engine.load_song(song);
                engine.set_playback_rate(speed);
                engine.play();

                assert!(engine.is_playing());

                // Step past the end
                let needed_output_ms = (exact_dur_ms / speed) + 50.0;
                let step_ms = 5.0f64;
                let steps = (needed_output_ms / step_ms).ceil() as usize;

                for _ in 0..steps {
                    engine.step_headless(step_ms);
                }

                assert!(
                    !engine.is_playing(),
                    "Engine must pause at song end: rate={}, dur={}, speed={}",
                    sample_rate,
                    dur_ms,
                    speed
                );

                let final_time = engine.current_time_ms();
                assert!(
                    (final_time - exact_dur_ms).abs() < 0.1,
                    "Final time mismatch: rate={}, dur={}, speed={}, got={}, expected={}",
                    sample_rate,
                    dur_ms,
                    speed,
                    final_time,
                    exact_dur_ms
                );

                // Over-step by 500ms
                engine.step_headless(500.0);
                assert_eq!(
                    engine.current_time_ms(),
                    final_time,
                    "Clock advanced after song end during extra step calls"
                );
            }
        }
    }
}

/// Characterization Test 3: Concurrent reader barrage under heavy mutation (speed change, seek, load_song, hitsounds).
/// Confirms memory safety, data race freedom, and no panics across 16 parallel threads.
#[test]
fn test_concurrent_readers_heavy_mutation_stress() {
    let engine = Arc::new(AudioEngine::new_headless());
    let song1 = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    let song2 = Arc::new(AudioBuffer::generate_sine(880.0, 500.0, 48000, 0.5));
    let hitsound = Arc::new(AudioBuffer::generate_sine(1200.0, 20.0, 44100, 0.5));

    engine.load_song(Arc::clone(&song1));
    engine.register_hitsound(1, hitsound);
    engine.play();

    let stop = Arc::new(AtomicBool::new(false));
    let mut reader_handles = Vec::new();

    // Spawn 16 reader threads
    for _ in 0..16 {
        let eng = Arc::clone(&engine);
        let st = Arc::clone(&stop);
        reader_handles.push(thread::spawn(move || {
            let mut reads = 0usize;
            while !st.load(Ordering::Relaxed) {
                let t_cur = eng.current_time_ms();
                let t_raw = eng.raw_time_ms();
                let t_game = eng.gameplay_time_ms();
                let t_vis = eng.visual_time_ms();

                assert!(t_cur >= 0.0);
                assert!(t_raw >= 0.0);
                assert!(t_game.is_finite());
                assert!(t_vis.is_finite());

                reads += 1;
                if reads.is_multiple_of(100) {
                    thread::yield_now();
                }
            }
            reads
        }));
    }

    // Mutator thread performing interleaved operations
    for cycle in 0..50 {
        engine.step_headless(10.0);
        if cycle % 5 == 0 {
            engine.set_playback_rate(0.5 + ((cycle % 4) as f64 * 0.5));
        }
        if cycle % 7 == 0 {
            engine.play_hitsound(1);
        }
        if cycle % 13 == 0 {
            engine.seek(100.0 + (cycle as f64 * 10.0));
        }
        if cycle == 25 {
            engine.load_song(Arc::clone(&song2));
            engine.play();
        }
        thread::sleep(Duration::from_millis(2));
    }

    stop.store(true, Ordering::Relaxed);
    let mut total_reads = 0usize;
    for handle in reader_handles {
        total_reads += handle.join().unwrap();
    }

    assert!(
        total_reads > 1000,
        "Expected substantial concurrent reads, got {}",
        total_reads
    );
}

/// Characterization Test 4: Monotonicity guarantee across seek and load_song operations.
#[test]
fn test_seek_and_load_song_monotonicity_coordination() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 5000.0, 44100, 0.5));
    engine.load_song(Arc::clone(&song));
    engine.play();

    // Step to 1000ms
    engine.step_headless(1000.0);
    let t1 = engine.current_time_ms();
    assert!((t1 - 1000.0).abs() < 1.0);

    // Seek backward to 200ms
    engine.seek(200.0);
    let t_seek_back = engine.current_time_ms();
    assert!((t_seek_back - 200.0).abs() < 1.0);

    // Step forward 300ms -> should reach ~500ms
    engine.step_headless(300.0);
    let t2 = engine.current_time_ms();
    assert!((t2 - 500.0).abs() < 1.0);
    assert!(t2 > t_seek_back);

    // Load new song of 2000ms
    let song2 = Arc::new(AudioBuffer::generate_sine(660.0, 2000.0, 44100, 0.5));
    engine.load_song(song2);
    // Immediately after load_song, frames_played is reset to 0 and engine is paused/stopped
    assert_eq!(engine.clock().frames_played(), 0);
    assert!(!engine.is_playing());
    let t_new_song = engine.current_time_ms();
    assert_eq!(t_new_song, 0.0);

    engine.play();
    engine.step_headless(150.0);
    let t3 = engine.current_time_ms();
    assert!((t3 - 150.0).abs() < 1.0);
}

/// Characterization Test 5: Offset configuration adjustments with extreme values and visual highway lead.
#[test]
fn test_audio_offset_config_edge_cases() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 5000.0, 44100, 0.5));
    engine.load_song(song);
    engine.play();

    // Set large positive offsets
    engine.set_offsets(250.0, 50.0, 100.0); // net offset = +200ms
    engine.set_hardware_latency_ms(30.0);

    engine.step_headless(500.0); // raw ~ 500ms

    let raw = engine.raw_time_ms();
    let gameplay = engine.gameplay_time_ms();
    let visual = engine.visual_time_ms();
    let current = engine.current_time_ms();

    assert!((raw - 500.0).abs() < 1.0);
    // gameplay = raw - hw(30) + user(250) + song(50) = 500 - 30 + 300 = 770
    assert!((gameplay - 770.0).abs() < 1.0);
    // visual = gameplay + visual_offset(100) = 870
    assert!((visual - 870.0).abs() < 1.0);
    // current_time_ms = max(0, raw + user + song - visual) = 500 + 250 + 50 - 100 = 700
    assert!((current - 700.0).abs() < 1.0);
}

/// Characterization Test 6: Strict bound on clock drift rate across 12 speeds and 6 step sizes.
#[test]
fn test_adversarial_clock_drift_rate_strict_bound() {
    let speeds: [f64; 12] = [0.05, 0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 5.0, 10.0];
    let step_sizes_ms: [f64; 6] = [0.5, 1.0, 5.0, 11.6099, 50.0, 100.0];
    let output_duration_ms = 2000.0f64;

    for &speed in &speeds {
        for &step_ms in &step_sizes_ms {
            let engine = AudioEngine::new_headless();
            let song = Arc::new(AudioBuffer::generate_sine(440.0, 50000.0, 44100, 0.5));
            engine.load_song(song);
            engine.set_playback_rate(speed);
            engine.play();

            let steps = (output_duration_ms / step_ms).floor() as usize;
            for _ in 0..steps {
                engine.step_headless(step_ms);
            }

            let total_stepped_output_ms = steps as f64 * step_ms;
            let reported_ms = engine.current_time_ms();
            let expected_ms = total_stepped_output_ms * speed;
            let drift_ms = (reported_ms - expected_ms).abs();
            let drift_rate_ms_per_s = drift_ms / (total_stepped_output_ms / 1000.0);

            assert!(
                drift_rate_ms_per_s < 0.1,
                "Drift rate bound violated: speed={}x, step={}ms, output_time={}ms: reported={}ms, expected={}ms, drift={}ms (rate={} ms/s >= 0.1 ms/s)",
                speed,
                step_ms,
                total_stepped_output_ms,
                reported_ms,
                expected_ms,
                drift_ms,
                drift_rate_ms_per_s
            );
        }
    }
}

/// Characterization Test 7: Long duration 30s playback drift bound across multiple playback speeds.
#[test]
fn test_long_duration_zero_cumulative_drift() {
    let speeds = [0.5, 0.75, 1.0, 1.5, 2.0];
    let target_song_duration_ms = 30000.0;

    for &speed in &speeds {
        let engine = AudioEngine::new_headless();
        let song = Arc::new(AudioBuffer::generate_sine(440.0, 60000.0, 44100, 0.5));
        engine.load_song(song);
        engine.set_playback_rate(speed);
        engine.play();

        let needed_output_ms = target_song_duration_ms / speed;
        let step_ms = 20.0;
        let steps = (needed_output_ms / step_ms).round() as usize;

        for _ in 0..steps {
            engine.step_headless(step_ms);
        }

        let total_output_ms = steps as f64 * step_ms;
        let expected_ms = total_output_ms * speed;
        let reported_ms = engine.current_time_ms();
        let drift_ms = (reported_ms - expected_ms).abs();
        let drift_rate_ms_per_s = drift_ms / (total_output_ms / 1000.0);

        assert!(
            drift_ms < 1.0,
            "Long duration drift failed at {}x speed: reported={}ms, expected={}ms, drift={}ms, rate={} ms/s",
            speed,
            reported_ms,
            expected_ms,
            drift_ms,
            drift_rate_ms_per_s
        );
    }
}
