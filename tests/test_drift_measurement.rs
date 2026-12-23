//! Empirical Challenger 2 Re-Verification and Defect Characterization Test Suite.
//!
//! Author: Challenger 2 (`teamwork_preview_challenger_m2_6`)

use std::sync::Arc;
use emmg::audio::buffer::AudioBuffer;
use emmg::audio::engine::AudioEngine;

#[test]
fn test_measure_clock_drift_across_playback_speeds() {
    let speeds = [0.1, 0.3, 0.6, 0.7, 0.8, 0.85, 0.9, 1.1, 1.15, 1.3, 1.7];
    let buffer_sizes = [64, 128, 256, 512];

    for &speed in &speeds {
        for &buf_size in &buffer_sizes {
            let engine = AudioEngine::new_headless();
            let duration_ms = 5000.0; // 5 second song
            let song = Arc::new(AudioBuffer::generate_sine(440.0, duration_ms, 44100, 0.5));
            engine.load_song(song);
            engine.set_playback_rate(speed);
            engine.play();

            // Calculate output frames for 1 second of audio output
            // Step in chunks of `buf_size` frames
            let frames_per_step = buf_size;
            let step_ms = (frames_per_step as f64 / 44100.0) * 1000.0;
            let num_steps = 44100 / frames_per_step;

            for _ in 0..num_steps {
                engine.step_headless(step_ms);
            }

            let total_stepped_ms = (num_steps * frames_per_step) as f64 / 44100.0 * 1000.0;
            let reported_ms = engine.current_time_ms();
            let expected_ms = total_stepped_ms * speed;
            let drift_ms = (reported_ms - expected_ms).abs();

            println!(
                "Speed {:>4}x | Buffer {:>4} frames | Reported: {:>8.3} ms | Expected: {:>8.3} ms | Drift: {:>6.3} ms",
                speed, buf_size, reported_ms, expected_ms, drift_ms
            );
            assert!(drift_ms < 0.1, "Drift too high: {} ms", drift_ms);
        }
    }
}
