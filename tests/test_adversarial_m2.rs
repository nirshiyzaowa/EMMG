//! Tier 5 Adversarial and Stress Test Suite for Milestone 2 (EMMG Audio Subsystem).
//!
//! Covers:
//! 1. AudioClock Monotonicity under high concurrency (multi-threaded query stress).
//! 2. AudioClock 10,000 rapid seek operations forward and backward.
//! 3. AudioClock Rapid play/pause cycling in tight loops (<1ms intervals).
//! 4. AudioClock Long playback simulation (>1,000,000 frames) zero drift/overflow.
//! 5. AudioClock Extreme negative and positive latency offsets (-5000ms, +5000ms).
//! 6. AudioBuffer Random fractional seeking and sub-frame linear interpolation.
//! 7. AudioBuffer Waveform Min/Max and RMS energy computation on synthetic signals (silence, square, DC, noise, sine).
//! 8. AudioBuffer Boundary slicing (0 frames, negative time ranges, single-sample buffers, empty buffers).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use emmg::audio::buffer::{AudioBuffer, AudioBufferError};
use emmg::audio::clock::{AudioClock, AudioOffsetConfig};

// ============================================================================
// 1. AUDIOCLOCK HIGH CONCURRENCY & MONOTONICITY STRESS TESTS
// ============================================================================

#[test]
fn test_clock_concurrency_multi_threaded_monotonicity() {
    let clock = Arc::new(AudioClock::new(48000));
    clock.resume();

    let running = Arc::new(AtomicBool::new(true));
    let num_reader_threads = 8;
    let iterations_per_thread = 20_000;

    // Background thread advancing clock via audio callback simulation
    let clock_advance = Arc::clone(&clock);
    let running_advance = Arc::clone(&running);
    let advance_handle = thread::spawn(move || {
        while running_advance.load(Ordering::Relaxed) {
            clock_advance.advance_frames(64); // ~1.33ms chunk
            thread::yield_now();
        }
    });

    // Spawn concurrent reader threads
    let mut reader_handles = Vec::with_capacity(num_reader_threads);
    for _thread_id in 0..num_reader_threads {
        let clock_reader = Arc::clone(&clock);
        reader_handles.push(thread::spawn(move || {
            let mut prev_time = 0.0f64;
            for _ in 0..iterations_per_thread {
                let current = clock_reader.current_time_ms();
                let raw = clock_reader.raw_time_ms();
                let gameplay = clock_reader.gameplay_time_ms();
                let visual = clock_reader.visual_time_ms();

                // Monotonicity assertion for current_time_ms
                assert!(
                    current >= prev_time,
                    "Monotonicity violation on thread {}: prev={}, current={}",
                    _thread_id,
                    prev_time,
                    current
                );
                assert!(current >= 0.0, "Negative current time: {}", current);
                assert!(current.is_finite(), "Non-finite current time: {}", current);
                assert!(raw.is_finite(), "Non-finite raw time: {}", raw);
                assert!(gameplay.is_finite(), "Non-finite gameplay time: {}", gameplay);
                assert!(visual.is_finite(), "Non-finite visual time: {}", visual);

                prev_time = current;
            }
        }));
    }

    for h in reader_handles {
        h.join().expect("Reader thread panicked");
    }

    running.store(false, Ordering::Relaxed);
    advance_handle.join().expect("Advance thread panicked");

    assert!(clock.frames_played() > 0);
    assert!(clock.current_time_ms() > 0.0);
}

#[test]
fn test_clock_concurrency_race_condition_fuzzing() {
    let clock = Arc::new(AudioClock::new(44100));
    clock.resume();

    let running = Arc::new(AtomicBool::new(true));

    // 4 Mutator threads performing random operations
    let mut mutator_handles = Vec::new();
    for thread_idx in 0..4 {
        let clock_clone = Arc::clone(&clock);
        let running_clone = Arc::clone(&running);
        mutator_handles.push(thread::spawn(move || {
            let mut lcg = 0x123456789ABCDEF0u64.wrapping_add(thread_idx as u64 * 9999);
            for _ in 0..5_000 {
                if !running_clone.load(Ordering::Relaxed) {
                    break;
                }
                lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
                let op = (lcg >> 32) % 6;

                match op {
                    0 => clock_clone.advance_frames(((lcg >> 16) % 512) as usize),
                    1 => clock_clone.advance_ms(((lcg >> 16) % 50) as f64),
                    2 => {
                        let target_ms = ((lcg >> 16) % 100_000) as f64;
                        clock_clone.seek_to_ms(target_ms);
                    }
                    3 => {
                        let rate = 0.5 + (((lcg >> 16) % 150) as f64 / 100.0); // 0.5x .. 2.0x
                        clock_clone.set_playback_rate(rate);
                    }
                    4 => {
                        let u = ((lcg >> 16) % 200) as f64 - 100.0;
                        let s = ((lcg >> 20) % 200) as f64 - 100.0;
                        let v = ((lcg >> 24) % 200) as f64 - 100.0;
                        clock_clone.set_offsets(u, s, v);
                    }
                    _ => {
                        if lcg.is_multiple_of(2) {
                            clock_clone.pause();
                        } else {
                            clock_clone.resume();
                        }
                    }
                }
            }
        }));
    }

    // 4 Reader threads continuously querying time
    let mut reader_handles = Vec::new();
    for _ in 0..4 {
        let clock_clone = Arc::clone(&clock);
        let running_clone = Arc::clone(&running);
        reader_handles.push(thread::spawn(move || {
            while running_clone.load(Ordering::Relaxed) {
                let cur = clock_clone.current_time_ms();
                let raw = clock_clone.raw_time_ms();
                assert!(cur >= 0.0 && cur.is_finite());
                assert!(raw.is_finite());
            }
        }));
    }

    for h in mutator_handles {
        h.join().expect("Mutator thread panicked");
    }

    running.store(false, Ordering::Relaxed);
    for h in reader_handles {
        h.join().expect("Reader thread panicked");
    }
}

// ============================================================================
// 2. AUDIOCLOCK 10,000 RAPID SEEK OPERATIONS
// ============================================================================

#[test]
fn test_clock_10000_rapid_seeks_forward_and_backward() {
    let clock = AudioClock::new(48000);
    clock.resume();

    let mut lcg: u64 = 0x00C0_FFEE_DEAD_BEEF;

    for i in 0..10_000 {
        lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
        let mode = (lcg >> 48) % 5;

        let target_ms = match mode {
            0 => 0.0,                                      // Exact zero seek
            1 => ((lcg >> 16) % 1_000_000) as f64,         // Normal range 0..1000s
            2 => ((lcg >> 16) % 10_000_000) as f64,        // Extreme forward range up to 10,000s
            3 => -(((lcg >> 16) % 50_000) as f64),         // Negative seek (should clamp to 0.0)
            _ => ((lcg >> 16) % 1000) as f64 * 0.001,      // Sub-millisecond fractional seeks
        };

        clock.seek_to_ms(target_ms);

        let expected_clamped = target_ms.max(0.0);
        let actual_time = clock.current_time_ms();

        assert!(
            (actual_time - expected_clamped).abs() < 1.0,
            "Seek iteration {}: target={}, expected={}, actual={}",
            i,
            target_ms,
            expected_clamped,
            actual_time
        );

        // Advance small step and verify monotonic forward progression from seek location
        clock.advance_ms(5.0);
        let advanced_time = clock.current_time_ms();
        assert!(
            advanced_time >= actual_time,
            "Advancing after seek went backward: before={}, after={}",
            actual_time,
            advanced_time
        );
    }
}

#[test]
fn test_clock_seek_state_transitions() {
    let clock = AudioClock::new(44100);

    // 1. Seek while stopped
    clock.seek_to_ms(1500.0);
    assert_eq!(clock.frames_played(), 66150);
    assert!((clock.current_time_ms() - 1500.0).abs() < 1e-4);

    // 2. Play from seek position
    clock.play();
    assert!(clock.is_playing());
    clock.advance_ms(500.0);
    assert!((clock.current_time_ms() - 2000.0).abs() < 1.0);

    // 3. Seek while playing
    clock.seek(5000.0);
    assert!(clock.is_playing());
    assert!((clock.current_time_ms() - 5000.0).abs() < 1.0);

    // 4. Seek while paused
    clock.pause();
    assert!(!clock.is_playing());
    clock.seek(300.0);
    assert!(!clock.is_playing());
    assert!((clock.current_time_ms() - 300.0).abs() < 1e-4);

    // Advancing while paused must not change time
    clock.advance_ms(200.0);
    assert!((clock.current_time_ms() - 300.0).abs() < 1e-4);

    // Resuming continues from 300ms
    clock.resume();
    assert!(clock.is_playing());
    clock.advance_ms(100.0);
    assert!((clock.current_time_ms() - 400.0).abs() < 1.0);
}

// ============================================================================
// 3. AUDIOCLOCK RAPID PLAY/PAUSE CYCLING (<1ms intervals)
// ============================================================================

#[test]
fn test_clock_rapid_play_pause_cycling_5000_loops() {
    let clock = AudioClock::new(48000);
    clock.resume();

    let mut expected_accumulated_ms = 0.0f64;

    for i in 0..5_000 {
        // Step 1: Play state advance
        let step_ms = 0.5 + ((i % 10) as f64 * 0.1); // 0.5ms to 1.4ms
        clock.advance_ms(step_ms);
        expected_accumulated_ms += step_ms;

        // Step 2: Pause
        clock.pause();
        assert!(!clock.is_playing());
        let t_paused = clock.current_time_ms();

        assert!(
            (t_paused - expected_accumulated_ms).abs() < 1.0,
            "Drift at pause iter {}: expected={}, actual={}",
            i,
            expected_accumulated_ms,
            t_paused
        );

        // Step 3: Advance while paused (must be ignored)
        clock.advance_ms(10.0);
        assert!(
            (clock.current_time_ms() - t_paused).abs() < 1e-5,
            "Time advanced during pause at iter {}",
            i
        );

        // Step 4: Resume
        clock.resume();
        assert!(clock.is_playing());
    }

    assert!(
        (clock.current_time_ms() - expected_accumulated_ms).abs() < 1.0,
        "Total drift after 5000 cycles exceeds 1ms tolerance"
    );
}

// ============================================================================
// 4. AUDIOCLOCK LONG PLAYBACK SIMULATION (>1,000,000 FRAMES)
// ============================================================================

#[test]
fn test_clock_long_playback_10_million_frames() {
    let sample_rate = 48000;
    let clock = AudioClock::new(sample_rate);
    clock.resume();

    let target_frames = 10_000_000u64; // ~208.33 seconds
    let buffer_chunk_size = 512usize;
    let total_steps = target_frames / buffer_chunk_size as u64;
    let remainder = target_frames % buffer_chunk_size as u64;

    for step in 0..total_steps {
        clock.advance_frames(buffer_chunk_size);
        if step % 5000 == 0 {
            let played = clock.frames_played();
            let expected_ms = (played as f64 * 1000.0) / sample_rate as f64;
            let raw_ms = clock.raw_time_ms();
            assert!(
                (raw_ms - expected_ms).abs() < 1.0,
                "Float drift at step {}: expected={}, raw={}",
                step,
                expected_ms,
                raw_ms
            );
        }
    }
    if remainder > 0 {
        clock.advance_frames(remainder as usize);
    }

    assert_eq!(clock.frames_played(), target_frames);
    let expected_final_ms = (target_frames as f64 * 1000.0) / sample_rate as f64;
    assert!((clock.raw_time_ms() - expected_final_ms).abs() < 1.0);
    assert!((clock.current_time_ms() - expected_final_ms).abs() < 1.0);
}

#[test]
fn test_clock_ultra_long_playback_multi_sample_rates() {
    let sample_rates = [22050, 44100, 48000, 96000, 192000];
    let frames_to_simulate = 50_000_000u64; // ~17 to ~37 minutes depending on rate

    for &rate in &sample_rates {
        let clock = AudioClock::new(rate);
        clock.resume();

        // Advance in 100,000 frame chunks
        let chunk = 100_000usize;
        let num_chunks = (frames_to_simulate / chunk as u64) as usize;

        for _ in 0..num_chunks {
            clock.advance_frames(chunk);
        }

        assert_eq!(clock.frames_played(), frames_to_simulate);
        let expected_ms = (frames_to_simulate as f64 * 1000.0) / rate as f64;
        let actual_ms = clock.raw_time_ms();

        assert!(
            (actual_ms - expected_ms).abs() < 1e-3,
            "Rate {} Hz drift: expected={}, actual={}",
            rate,
            expected_ms,
            actual_ms
        );
        assert!(!actual_ms.is_nan());
        assert!(!actual_ms.is_infinite());
    }
}

// ============================================================================
// 5. AUDIOCLOCK EXTREME LATENCY OFFSETS (-5000ms, +5000ms)
// ============================================================================

#[test]
fn test_clock_extreme_latency_offsets_negative_and_positive() {
    let clock = AudioClock::new(44100);
    clock.resume();

    // Extreme negative offsets: Global -5000ms, Song -5000ms, Visual +5000ms, HW +5000ms
    // effective_time formula: raw + user + song - visual
    clock.set_config(AudioOffsetConfig {
        user_global_offset_ms: -5000.0,
        song_offset_ms: -5000.0,
        visual_offset_ms: 5000.0,
        hw_output_latency_ms: 5000.0,
    });

    clock.advance_ms(1000.0); // raw = 1000ms

    // current_time_ms must be clamped to >= 0.0
    assert_eq!(clock.current_time_ms(), 0.0);

    // raw - hw + user + song = 1000 - 5000 - 5000 - 5000 = -14000
    assert!((clock.gameplay_time_ms() - (-14000.0)).abs() < 1.0);
    // gameplay + visual = -14000 + 5000 = -9000
    assert!((clock.visual_time_ms() - (-9000.0)).abs() < 1.0);

    // Advance beyond total negative offset (16,000ms)
    clock.advance_ms(15000.0); // raw = 16000ms
    // raw + user + song - visual = 16000 - 5000 - 5000 - 5000 = 1000ms
    assert!((clock.current_time_ms() - 1000.0).abs() < 1.0);

    // Extreme positive offsets: Global +5000ms, Song +5000ms, Visual -5000ms, HW 0ms
    clock.set_config(AudioOffsetConfig {
        user_global_offset_ms: 5000.0,
        song_offset_ms: 5000.0,
        visual_offset_ms: -5000.0,
        hw_output_latency_ms: 0.0,
    });

    clock.seek_to_ms(1000.0); // raw = 1000ms
    // effective = 1000 + 5000 + 5000 - (-5000) = 16000ms
    assert!((clock.current_time_ms() - 16000.0).abs() < 1.0);
    // gameplay = raw - 0 + 5000 + 5000 = 11000ms
    assert!((clock.gameplay_time_ms() - 11000.0).abs() < 1.0);
    // visual = gameplay + (-5000) = 6000ms
    assert!((clock.visual_time_ms() - 6000.0).abs() < 1.0);
}

// ============================================================================
// 6. AUDIOBUFFER FRACTIONAL SEEKING & SUB-FRAME INTERPOLATION
// ============================================================================

#[test]
fn test_buffer_fractional_seeking_linear_ramp() {
    let num_frames = 1000;
    let sample_rate = 1000; // 1 frame = 1 ms
    let mut samples = Vec::with_capacity(num_frames * 2);

    for i in 0..num_frames {
        let val = (i as f32) / (num_frames as f32);
        samples.push(val);
        samples.push(val);
    }

    let buffer = AudioBuffer::new(samples, sample_rate).expect("Valid ramp buffer");

    // Test 1,000 pseudo-random fractional points
    let mut lcg: u64 = 0xFEED_FACE_CAFE;
    for _ in 0..1000 {
        lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
        let frac_frame = ((lcg >> 16) % 998_000) as f64 / 1000.0; // 0.000 .. 998.000

        let (left, right) = buffer.get_frame_interpolated(frac_frame);
        let expected = (frac_frame as f32) / (num_frames as f32);

        assert!(
            (left - expected).abs() < 1e-4,
            "Left ramp mismatch at frame {}: got {}, expected {}",
            frac_frame,
            left,
            expected
        );
        assert!(
            (right - expected).abs() < 1e-4,
            "Right ramp mismatch at frame {}: got {}, expected {}",
            frac_frame,
            right,
            expected
        );

        let ms_interp = buffer.sample_at_ms_interpolated(frac_frame).unwrap();
        assert!((ms_interp[0] - expected).abs() < 1e-4);
        assert!((ms_interp[1] - expected).abs() < 1e-4);
    }
}

#[test]
fn test_buffer_fractional_seeking_boundary_conditions() {
    let samples = vec![0.1, 0.2, 0.5, 0.6, 0.9, 1.0]; // 3 frames
    let buffer = AudioBuffer::new(samples, 1000).unwrap();

    // Exact integer frames
    assert_eq!(buffer.get_frame(0), Some([0.1, 0.2]));
    assert_eq!(buffer.get_frame(1), Some([0.5, 0.6]));
    assert_eq!(buffer.get_frame(2), Some([0.9, 1.0]));
    assert_eq!(buffer.get_frame(3), None);

    // Sub-frame at frame 0.5: linear between [0.1, 0.2] and [0.5, 0.6] -> [0.3, 0.4]
    let (l05, r05) = buffer.get_frame_interpolated(0.5);
    assert!((l05 - 0.3).abs() < 1e-5);
    assert!((r05 - 0.4).abs() < 1e-5);

    // Sub-frame at frame 1.5: linear between [0.5, 0.6] and [0.9, 1.0] -> [0.7, 0.8]
    let (l15, r15) = buffer.get_frame_interpolated(1.5);
    assert!((l15 - 0.7).abs() < 1e-5);
    assert!((r15 - 0.8).abs() < 1e-5);

    // Boundary at total_frames - 1.0 (frame 2.0)
    let (l20, r20) = buffer.get_frame_interpolated(2.0);
    assert!((l20 - 0.9).abs() < 1e-5);
    assert!((r20 - 1.0).abs() < 1e-5);

    // Past end (frame >= 3.0) -> returns (0.0, 0.0) / None
    assert_eq!(buffer.get_frame_interpolated(3.0), (0.0, 0.0));
    assert_eq!(buffer.get_frame_interpolated(10.0), (0.0, 0.0));
    assert!(buffer.sample_at_ms_interpolated(3.0).is_none());

    // Negative frame queries
    assert_eq!(buffer.get_frame_interpolated(-0.5), (0.0, 0.0));
    assert!(buffer.sample_at_ms_interpolated(-0.1).is_none());
}

// ============================================================================
// 7. AUDIOBUFFER WAVEFORM MIN/MAX & RMS ENERGY COMPUTATION
// ============================================================================

#[test]
fn test_buffer_waveform_silence_signal() {
    let silence = AudioBuffer::generate_silence(500.0, 48000); // 0.5s duration
    let waveform = silence.compute_waveform_bins(50);

    assert_eq!(waveform.bins.len(), 50);
    for bin in &waveform.bins {
        assert_eq!(bin.min_l, 0.0);
        assert_eq!(bin.max_l, 0.0);
        assert_eq!(bin.rms_l, 0.0);
        assert_eq!(bin.min_r, 0.0);
        assert_eq!(bin.max_r, 0.0);
        assert_eq!(bin.rms_r, 0.0);
        assert_eq!(bin.peak, 0.0);
        assert_eq!(bin.rms, 0.0);
    }

    // 10 bins per second on 0.5s duration -> 5 bins
    let peaks = silence.compute_waveform_peaks(10);
    assert_eq!(peaks.len(), 5);
    for &(min, max) in &peaks {
        assert_eq!(min, 0.0);
        assert_eq!(max, 0.0);
    }

    let rms = silence.compute_rms_peaks(10);
    assert_eq!(rms.len(), 5);
    for &val in &rms {
        assert_eq!(val, 0.0);
    }
}

#[test]
fn test_buffer_waveform_full_scale_square_wave() {
    let num_frames = 4800; // 100ms at 48000Hz
    let mut samples = Vec::with_capacity(num_frames * 2);

    for i in 0..num_frames {
        let val = if (i % 2) == 0 { 1.0f32 } else { -1.0f32 };
        samples.push(val);
        samples.push(val);
    }

    let buffer = AudioBuffer::new(samples, 48000).unwrap();
    let waveform = buffer.compute_waveform_bins(10);

    assert_eq!(waveform.bins.len(), 10);
    for bin in &waveform.bins {
        assert_eq!(bin.min_l, -1.0);
        assert_eq!(bin.max_l, 1.0);
        assert_eq!(bin.min_r, -1.0);
        assert_eq!(bin.max_r, 1.0);
        assert_eq!(bin.peak, 1.0);
        // RMS of full-scale square wave (+1/-1) is exactly 1.0
        assert!((bin.rms_l - 1.0).abs() < 1e-4);
        assert!((bin.rms_r - 1.0).abs() < 1e-4);
        assert!((bin.rms - 1.0).abs() < 1e-4);
    }

    let peaks = buffer.compute_waveform_peaks(100);
    for &(min, max) in &peaks {
        assert_eq!(min, -1.0);
        assert_eq!(max, 1.0);
    }

    let rms = buffer.compute_rms_peaks(100);
    for &val in &rms {
        assert!((val - 1.0).abs() < 1e-4);
    }
}

#[test]
fn test_buffer_waveform_dc_offset_signal_adversarial() {
    let num_frames = 2000;
    let dc_val = 0.65f32;
    let samples = vec![dc_val; num_frames * 2];

    let buffer = AudioBuffer::new(samples, 44100).unwrap();
    let waveform = buffer.compute_waveform_bins(20);

    for bin in &waveform.bins {
        // True physical invariant: in a purely DC +0.65 signal, the minimum sample is +0.65 (not 0.0)
        assert_eq!(
            bin.min_l, dc_val,
            "DC min_l should be {}, but got {} (faulty 0.0 init)",
            dc_val, bin.min_l
        );
        assert_eq!(bin.max_l, dc_val);
        assert!((bin.peak - dc_val).abs() < 1e-5);
        assert!((bin.rms - dc_val).abs() < 1e-5);
    }
}

#[test]
fn test_buffer_waveform_pure_sine_wave_rms_accuracy() {
    let amp = 0.8f32;
    let sine = AudioBuffer::generate_sine(1000.0, 1000.0, 48000, amp);
    let waveform = sine.compute_waveform_bins(50);

    // Theoretical RMS of sine with amplitude A is A / sqrt(2)
    let expected_rms = amp / (2.0f32).sqrt();

    for bin in &waveform.bins {
        assert!(bin.peak <= amp + 1e-4);
        assert!(
            (bin.rms - expected_rms).abs() < 0.05,
            "RMS bin mismatch: got {}, expected {}",
            bin.rms,
            expected_rms
        );
    }
}

#[test]
fn test_buffer_waveform_uniform_white_noise() {
    let num_frames = 48000; // 1 second
    let mut samples = Vec::with_capacity(num_frames * 2);
    let mut lcg: u64 = 0x9876543210FEDCBA;

    for _ in 0..num_frames {
        lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
        let rand_l = (((lcg >> 32) as u32 as f64 / u32::MAX as f64) * 2.0 - 1.0) as f32; // [-1.0, 1.0]
        lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
        let rand_r = (((lcg >> 32) as u32 as f64 / u32::MAX as f64) * 2.0 - 1.0) as f32; // [-1.0, 1.0]

        samples.push(rand_l);
        samples.push(rand_r);
    }

    let buffer = AudioBuffer::new(samples, 48000).unwrap();
    let waveform = buffer.compute_waveform_bins(10);

    // Theoretical RMS of uniform noise in [-1, 1] is 1 / sqrt(3) ~= 0.57735
    let expected_rms = 1.0f32 / (3.0f32).sqrt();

    for bin in &waveform.bins {
        assert!(bin.peak > 0.95);
        assert!(
            (bin.rms - expected_rms).abs() < 0.05,
            "Noise RMS mismatch: got {}, expected {}",
            bin.rms,
            expected_rms
        );
    }
}

// ============================================================================
// 8. AUDIOBUFFER BOUNDARY SLICING & EDGE CASES
// ============================================================================

#[test]
fn test_buffer_boundary_slicing_zero_frames() {
    let sine = AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5);

    // Slice 0 frames at start
    let slice0 = sine.slice_frames(0, 0).expect("Zero-frame slice at 0");
    assert_eq!(slice0.total_frames(), 0);
    assert_eq!(slice0.duration_ms(), 0.0);

    // Slice 0 frames at midpoint
    let slice_mid = sine.slice_frames(22050, 0).expect("Zero-frame slice at mid");
    assert_eq!(slice_mid.total_frames(), 0);

    // Slice 0 frames at exact end boundary
    let slice_end = sine.slice_frames(44100, 0).expect("Zero-frame slice at end");
    assert_eq!(slice_end.total_frames(), 0);

    // Slice ms with identical start and end
    let slice_ms_zero = sine.slice_ms(500.0, 500.0).expect("Zero-ms slice");
    assert_eq!(slice_ms_zero.total_frames(), 0);
}

#[test]
fn test_buffer_boundary_slicing_single_sample_buffer() {
    let single_frame = vec![0.75f32, -0.75f32];
    let buffer = AudioBuffer::new(single_frame, 44100).expect("Single-frame buffer");

    assert_eq!(buffer.total_frames(), 1);
    assert_eq!(buffer.total_samples(), 2);
    assert!((buffer.duration_ms() - (1000.0 / 44100.0)).abs() < 1e-5);

    assert_eq!(buffer.get_frame(0), Some([0.75, -0.75]));
    assert_eq!(buffer.get_frame(1), None);

    // Slice single frame
    let slice = buffer.slice_frames(0, 1).expect("Slice single frame");
    assert_eq!(slice.total_frames(), 1);
    assert_eq!(slice.samples(), &[0.75, -0.75]);

    // Out-of-bounds slice
    assert!(matches!(
        buffer.slice_frames(0, 2).unwrap_err(),
        AudioBufferError::SliceOutOfBounds { .. }
    ));
    assert!(matches!(
        buffer.slice_frames(1, 1).unwrap_err(),
        AudioBufferError::SliceOutOfBounds { .. }
    ));

    // Waveform calculation on single frame
    let waveform = buffer.compute_waveform_bins(5);
    assert_eq!(waveform.bins.len(), 1); // Capped to total_frames (1)
    assert_eq!(waveform.bins[0].max_l, 0.75);
    assert_eq!(waveform.bins[0].min_r, -0.75);
}

#[test]
fn test_buffer_boundary_slicing_negative_and_invalid_time_ranges() {
    let buffer = AudioBuffer::generate_silence(1000.0, 48000);

    // start_ms > end_ms
    assert!(matches!(
        buffer.slice_ms(800.0, 200.0).unwrap_err(),
        AudioBufferError::InvalidTimeRange { .. }
    ));

    // Negative start_ms (ms_to_frame clamps to 0)
    let slice_neg = buffer.slice_ms(-500.0, 200.0).expect("Negative start clamped");
    assert_eq!(slice_neg.total_frames(), 9600); // 200ms = 9600 frames at 48kHz

    // End time beyond total duration (ms_to_frame clamps to total_frames)
    let slice_beyond = buffer.slice_ms(800.0, 5000.0).expect("Beyond end clamped");
    assert_eq!(slice_beyond.total_frames(), 9600); // 800ms..1000ms = 200ms = 9600 frames
}

#[test]
fn test_buffer_empty_buffer_complete_safety() {
    let empty = AudioBuffer::empty(48000);

    assert_eq!(empty.total_frames(), 0);
    assert_eq!(empty.total_samples(), 0);
    assert_eq!(empty.duration_ms(), 0.0);
    assert_eq!(empty.duration_secs(), 0.0);
    assert_eq!(empty.get_frame(0), None);
    assert_eq!(empty.sample_at_ms_interpolated(0.0), None);
    assert_eq!(empty.get_frame_interpolated(0.0), (0.0, 0.0));
    assert_eq!(empty.get_interleaved_slice(0, 0), Some(&[][..]));
    assert_eq!(empty.get_interleaved_slice(0, 1), None);

    let bins = empty.compute_waveform_bins(100);
    assert!(bins.bins.is_empty());
    assert_eq!(bins.total_duration_ms, 0.0);

    let res_bins = empty.compute_waveform_by_resolution(5.0);
    assert!(res_bins.bins.is_empty());

    let peaks = empty.compute_waveform_peaks(10);
    assert!(peaks.is_empty());

    let rms = empty.compute_rms_peaks(10);
    assert!(rms.is_empty());

    let slice0 = empty.slice_frames(0, 0).expect("Empty slice 0");
    assert_eq!(slice0.total_frames(), 0);

    assert!(matches!(
        empty.slice_frames(0, 1).unwrap_err(),
        AudioBufferError::SliceOutOfBounds { .. }
    ));
}

#[test]
fn test_buffer_non_finite_sample_sanitization() {
    let dirty_samples = vec![
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        150.0,
        -99.0,
        0.5,
    ];

    let buffer = AudioBuffer::new(dirty_samples, 44100).unwrap();
    let sanitized = buffer.samples();

    assert_eq!(sanitized[0], 0.0); // NaN -> 0.0
    assert_eq!(sanitized[1], 0.0); // Inf -> 0.0 (is_finite() is false for infinity!)
    assert_eq!(sanitized[2], 0.0); // -Inf -> 0.0
    assert_eq!(sanitized[3], 1.0); // 150.0 -> clamped to 1.0
    assert_eq!(sanitized[4], -1.0); // -99.0 -> clamped to -1.0
    assert_eq!(sanitized[5], 0.5); // 0.5 preserved
}
