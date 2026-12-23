//! Comprehensive unit and integration tests for `src/audio/clock.rs`.

use std::sync::Arc;
use emmg::audio::clock::AudioClock;

#[test]
fn test_audio_clock_monotonic_advancing() {
    let clock = AudioClock::new(44100);
    clock.resume();
    assert!(clock.is_playing());

    let t0 = clock.current_time_ms();
    clock.advance_ms(16.67);
    let t1 = clock.current_time_ms();
    clock.advance_ms(16.67);
    let t2 = clock.current_time_ms();

    assert!(t1 >= t0);
    assert!(t2 >= t1);
    assert_eq!(clock.frames_played(), 1470);
}

#[test]
fn test_audio_clock_advance_frames_callback_sync() {
    let clock = AudioClock::new(48000);
    clock.resume();

    clock.advance_frames(480); // 10ms
    assert_eq!(clock.frames_played(), 480);
    assert!((clock.raw_time_ms() - 10.0).abs() < 1.0);
}

#[test]
fn test_audio_clock_pause_resume_freeze() {
    let clock = AudioClock::new(44100);
    clock.resume();
    clock.advance_ms(500.0);

    clock.pause();
    assert!(!clock.is_playing());
    let t_pause = clock.current_time_ms();

    // Advancing while paused has no effect
    clock.advance_ms(200.0);
    assert!((clock.current_time_ms() - t_pause).abs() < 1e-4);

    clock.resume();
    assert!(clock.is_playing());
    clock.advance_ms(100.0);
    assert!((clock.current_time_ms() - (t_pause + 100.0)).abs() < 1.0);
}

#[test]
fn test_audio_clock_seek_and_stop() {
    let clock = AudioClock::new(44100);
    clock.resume();

    clock.seek_to_ms(5000.0);
    assert!((clock.current_time_ms() - 5000.0).abs() < 1.0);
    assert_eq!(clock.frames_played(), 220500);

    // Backward seek resets monotonic baseline cleanly
    clock.seek_to_ms(500.0);
    assert!((clock.current_time_ms() - 500.0).abs() < 1.0);
    assert_eq!(clock.frames_played(), 22050);

    clock.stop();
    assert!(!clock.is_playing());
    assert_eq!(clock.frames_played(), 0);
    assert_eq!(clock.current_time_ms(), 0.0);
}

#[test]
fn test_audio_clock_multi_tier_offsets() {
    let clock = AudioClock::new(44100);
    clock.resume();
    clock.set_offsets(30.0, -10.0, 5.0); // Global +30, Song -10, Visual +5 -> Net +15ms
    clock.set_hardware_latency_ms(10.0);

    clock.advance_ms(500.0);

    // raw_time = 500ms
    assert!((clock.raw_time_ms() - 500.0).abs() < 1e-3);

    // gameplay_time = raw - hw + user + song = 500 - 10 + 30 - 10 = 510ms
    assert!((clock.gameplay_time_ms() - 510.0).abs() < 1e-3);

    // visual_time = gameplay + visual = 510 + 5 = 515ms
    assert!((clock.visual_time_ms() - 515.0).abs() < 1e-3);

    // current_time_ms = raw + user + song - visual = 500 + 30 - 10 - 5 = 515ms
    assert!((clock.current_time_ms() - 515.0).abs() < 1e-3);

    let config = clock.config();
    assert_eq!(config.user_global_offset_ms, 30.0);
    assert_eq!(config.song_offset_ms, -10.0);
    assert_eq!(config.visual_offset_ms, 5.0);
    assert_eq!(config.hw_output_latency_ms, 10.0);
}

#[test]
fn test_audio_clock_playback_rate_scaling() {
    let clock = AudioClock::new(44100);
    clock.set_playback_rate(0.5);
    assert_eq!(clock.playback_rate(), 0.5);

    clock.set_playback_rate(2.0);
    assert_eq!(clock.playback_rate(), 2.0);
}

#[test]
fn test_audio_clock_thread_safety() {
    let clock = Arc::new(AudioClock::new(44100));
    clock.resume();

    let mut handles = Vec::new();
    for _ in 0..4 {
        let clock_clone = Arc::clone(&clock);
        handles.push(std::thread::spawn(move || {
            for _ in 0..1000 {
                clock_clone.advance_frames(10);
                let _ = clock_clone.current_time_ms();
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(clock.frames_played(), 40000);
}
