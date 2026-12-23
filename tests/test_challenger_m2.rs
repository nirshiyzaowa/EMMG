//! Concurrency Adversarial Test Suite for Milestone 2:
//! AudioClock Monotonic Monitored Seek and Stop Races, Rapid Seeking & Play/Stop Cycles.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use emmg::audio::clock::{AudioClock, AudioOffsetConfig};

#[test]
fn test_challenger_seek_backward_during_concurrent_reads() {
    for trial in 0..100 {
        let clock = Arc::new(AudioClock::new(48000));
        clock.resume();
        clock.advance_ms(5000.0); // Advance to 5000ms

        let stop = Arc::new(AtomicBool::new(false));
        let num_readers = 16;
        let mut reader_handles = Vec::new();

        for _ in 0..num_readers {
            let clock_clone = Arc::clone(&clock);
            let stop_clone = Arc::clone(&stop);
            reader_handles.push(thread::spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    let _ = clock_clone.current_time_ms();
                }
            }));
        }

        // Seek backward to 100ms
        clock.seek_to_ms(100.0);
        thread::sleep(Duration::from_millis(5));

        let t = clock.current_time_ms();
        stop.store(true, Ordering::Relaxed);

        for h in reader_handles {
            h.join().expect("Reader thread join failed");
        }

        assert!(
            t < 1000.0,
            "Trial {}: Seek backward to 100ms was overwritten by concurrent reader to {}",
            trial,
            t
        );
    }
}

#[test]
fn test_challenger_stop_during_concurrent_reads() {
    for trial in 0..100 {
        let clock = Arc::new(AudioClock::new(48000));
        clock.resume();
        clock.advance_ms(5000.0); // Advance to 5000ms

        let stop = Arc::new(AtomicBool::new(false));
        let num_readers = 16;
        let mut reader_handles = Vec::new();

        for _ in 0..num_readers {
            let clock_clone = Arc::clone(&clock);
            let stop_clone = Arc::clone(&stop);
            reader_handles.push(thread::spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    let _ = clock_clone.current_time_ms();
                }
            }));
        }

        // Stop clock (should reset to 0.0)
        clock.stop();
        thread::sleep(Duration::from_millis(5));

        let t = clock.current_time_ms();
        stop.store(true, Ordering::Relaxed);

        for h in reader_handles {
            h.join().expect("Reader thread join failed");
        }

        assert_eq!(
            t, 0.0,
            "Trial {}: Stop reset to 0.0 was overwritten by concurrent reader to {}",
            trial, t
        );
    }
}

#[test]
fn test_challenger_rapid_forward_backward_seeking_stress() {
    // Stress test: 50 trials of rapid alternating forward and backward seeks
    // with 16 reader threads and an audio callback thread advancing frames.
    let clock = Arc::new(AudioClock::new(48000));
    clock.resume();

    let stop = Arc::new(AtomicBool::new(false));
    let num_readers = 16;
    let mut reader_handles = Vec::new();

    // 16 readers constantly querying current_time_ms
    for _ in 0..num_readers {
        let clock_clone = Arc::clone(&clock);
        let stop_clone = Arc::clone(&stop);
        reader_handles.push(thread::spawn(move || {
            let mut read_count = 0;
            while !stop_clone.load(Ordering::Relaxed) {
                let t = clock_clone.current_time_ms();
                assert!(t >= 0.0, "current_time_ms returned negative: {}", t);
                read_count += 1;
            }
            read_count
        }));
    }

    // Audio callback thread advancing frames periodically (e.g. 512 frames every ~10ms)
    let clock_advance = Arc::clone(&clock);
    let stop_advance = Arc::clone(&stop);
    let advance_handle = thread::spawn(move || {
        while !stop_advance.load(Ordering::Relaxed) {
            clock_advance.advance_frames(512);
            thread::sleep(Duration::from_millis(2));
        }
    });

    // Writer thread performing rapid forward and backward seeks
    let seek_targets = [
        100.0, 5000.0, 50.0, 10000.0, 200.0, 8000.0, 10.0, 3000.0, 0.0, 6000.0,
    ];

    for _ in 0..5 {
        for &target in &seek_targets {
            clock.seek_to_ms(target);
            thread::sleep(Duration::from_millis(5));

            let current = clock.current_time_ms();
            // With audio advancing at ~512 frames (10.6ms) per 2ms, current time should be >= target and < target + 200ms
            assert!(
                current >= target - 1.0,
                "Seek to {} resulted in earlier time {}",
                target,
                current
            );
            assert!(
                current < target + 200.0,
                "Seek to {} was contaminated by stale future time {}",
                target,
                current
            );
        }
    }

    stop.store(true, Ordering::Relaxed);
    advance_handle.join().expect("Advance thread join failed");

    for h in reader_handles {
        let count = h.join().expect("Reader thread join failed");
        assert!(count > 0, "Reader thread performed zero reads");
    }
}

#[test]
fn test_challenger_rapid_stop_play_cycles_stress() {
    let clock = Arc::new(AudioClock::new(48000));
    let stop = Arc::new(AtomicBool::new(false));
    let num_readers = 16;
    let mut reader_handles = Vec::new();

    for _ in 0..num_readers {
        let clock_clone = Arc::clone(&clock);
        let stop_clone = Arc::clone(&stop);
        reader_handles.push(thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                let _ = clock_clone.current_time_ms();
            }
        }));
    }

    for cycle in 0..50 {
        // 1. Play & advance
        clock.resume();
        assert!(clock.is_playing());
        clock.advance_ms(100.0 * (cycle + 1) as f64);
        let t_play = clock.current_time_ms();
        assert!(t_play > 0.0, "Play time should be > 0.0, got {}", t_play);

        // 2. Pause & verify frozen
        clock.pause();
        assert!(!clock.is_playing());
        let t_pause1 = clock.current_time_ms();
        thread::sleep(Duration::from_millis(3));
        let t_pause2 = clock.current_time_ms();
        assert_eq!(
            t_pause1, t_pause2,
            "Paused clock time must remain frozen: {} vs {}",
            t_pause1, t_pause2
        );

        // 3. Stop & verify immediate reset to 0.0
        clock.stop();
        assert!(!clock.is_playing());
        let t_stop = clock.current_time_ms();
        assert_eq!(t_stop, 0.0, "Stopped clock must report 0.0, got {}", t_stop);
    }

    stop.store(true, Ordering::Relaxed);
    for h in reader_handles {
        h.join().expect("Reader thread join failed");
    }
}

#[test]
fn test_challenger_high_concurrency_32_readers_hammering() {
    let clock = Arc::new(AudioClock::new(48000));
    let stop = Arc::new(AtomicBool::new(false));
    let num_readers = 32;
    let mut handles = Vec::new();

    // 32 readers
    for _ in 0..num_readers {
        let clock_clone = Arc::clone(&clock);
        let stop_clone = Arc::clone(&stop);
        handles.push(thread::spawn(move || {
            let mut total_reads = 0;
            while !stop_clone.load(Ordering::Relaxed) {
                let _ = clock_clone.current_time_ms();
                let _ = clock_clone.gameplay_time_ms();
                let _ = clock_clone.visual_time_ms();
                total_reads += 3;
            }
            total_reads
        }));
    }

    // 4 concurrent mutating threads: seeking, pausing, resuming, setting offsets
    for writer_id in 0..4 {
        let clock_clone = Arc::clone(&clock);
        let stop_clone = Arc::clone(&stop);
        handles.push(thread::spawn(move || {
            let mut it = 0;
            while !stop_clone.load(Ordering::Relaxed) && it < 100 {
                match writer_id % 4 {
                    0 => clock_clone.seek_to_ms((it * 50) as f64),
                    1 => {
                        clock_clone.resume();
                        clock_clone.advance_frames(256);
                    }
                    2 => clock_clone.pause(),
                    3 => clock_clone.set_offsets(10.0, -5.0, 15.0),
                    _ => unreachable!(),
                }
                it += 1;
                thread::sleep(Duration::from_micros(200));
            }
            it
        }));
    }

    thread::sleep(Duration::from_millis(50));
    stop.store(true, Ordering::Relaxed);

    for h in handles {
        h.join().expect("Hammering thread join failed");
    }
}

#[test]
fn test_challenger_monotonicity_under_continuous_playback() {
    let clock = Arc::new(AudioClock::new(48000));
    clock.resume();

    let stop = Arc::new(AtomicBool::new(false));
    let num_readers = 16;
    let mut reader_handles = Vec::new();

    for _ in 0..num_readers {
        let clock_clone = Arc::clone(&clock);
        let stop_clone = Arc::clone(&stop);
        reader_handles.push(thread::spawn(move || {
            let mut prev_time = 0.0;
            let mut violations = 0;
            while !stop_clone.load(Ordering::Relaxed) {
                let cur = clock_clone.current_time_ms();
                if cur < prev_time {
                    violations += 1;
                }
                prev_time = cur;
            }
            violations
        }));
    }

    // Advance playback steadily
    for _ in 0..100 {
        clock.advance_ms(5.0);
        thread::sleep(Duration::from_millis(1));
    }

    stop.store(true, Ordering::Relaxed);

    for h in reader_handles {
        let violations = h.join().expect("Reader join failed");
        assert_eq!(
            violations, 0,
            "Monotonicity violations detected during continuous playback!"
        );
    }
}

#[test]
fn test_challenger_negative_and_extreme_seeks() {
    let clock = AudioClock::new(44100);

    // Initial stopped state: seek clamps negative to 0.0, transitions to Paused
    clock.seek_to_ms(-500.0);
    assert_eq!(clock.current_time_ms(), 0.0);

    // Extreme seek while paused
    clock.seek_to_ms(1_000_000_000.0);
    assert!((clock.current_time_ms() - 1_000_000_000.0).abs() < 1e-5);

    // Seek back to 0.0
    clock.seek(0.0);
    assert_eq!(clock.current_time_ms(), 0.0);

    // Resume playing and seek negative: should clamp to 0.0 and advance with real time
    clock.resume();
    clock.seek_to_ms(-100.0);
    let t_play = clock.current_time_ms();
    assert!((0.0..10.0).contains(&t_play));
}

#[test]
fn test_challenger_offset_mutation_during_playback() {
    let clock = Arc::new(AudioClock::new(48000));
    clock.set_config(AudioOffsetConfig {
        user_global_offset_ms: 20.0,
        song_offset_ms: 10.0,
        visual_offset_ms: 5.0,
        hw_output_latency_ms: 15.0,
    });
    clock.resume();
    clock.advance_ms(1000.0);

    let stop = Arc::new(AtomicBool::new(false));
    let clock_reader = Arc::clone(&clock);
    let stop_reader = Arc::clone(&stop);

    let reader_handle = thread::spawn(move || {
        while !stop_reader.load(Ordering::Relaxed) {
            let t = clock_reader.current_time_ms();
            let g = clock_reader.gameplay_time_ms();
            let v = clock_reader.visual_time_ms();
            assert!(t.is_finite() && g.is_finite() && v.is_finite());
        }
    });

    // Mutate offsets dynamically
    for i in 0..50 {
        let offset = (i as f64) * 2.0 - 50.0;
        clock.set_offsets(offset, 0.0, 0.0);
        thread::sleep(Duration::from_millis(1));
    }

    stop.store(true, Ordering::Relaxed);
    reader_handle.join().expect("Reader join failed");
}
