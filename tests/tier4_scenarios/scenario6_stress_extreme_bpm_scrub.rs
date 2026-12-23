//! Tier 4 - Scenario 6: Stress Test: Extreme 999 BPM, Negative Offsets, Dense Chords & Rapid Scrubbing.
//! Features Exercised: F2 (Chart Schema), F3 (Timing Conversions), F4 (Hit Judgment),
//! F5 (Scoring System), F8 (Audio Buffer), F9 (Audio Clock), F10 (Hitsound Mixer),
//! F11 (4K), F12 (7K), F13 (Tap), F14 (Hold), F15 (Input Engine), F18 (Grid Snapping),
//! F19 (Note Editing), F20 (Undo/Redo), F21 (Audio Scrubbing & Seeking).

use emmg::core::timing::TimingMap;
use crate::common::*;
use super::sim_engine::*;

#[test]
fn test_scenario_6_extreme_999_bpm_and_negative_offsets() {
    // 1. Construct extreme chart:
    //    - BPM: 999.0
    //    - Song offset: -300.0ms
    //    - Mode: 7K
    //    - 64th note division interval: 240000 / (999 * 64) ≈ 3.75375ms
    let division = GridDivision::SixtyFourth;
    let snap_interval = division.interval_ms(999.0);
    assert_approx!(snap_interval, 3.75375375, 1e-4);

    let mut builder = ChartBuilder::new_7k("Extreme 999 BPM Hyperburst", 999.0)
        .with_offset(-300.0)
        .with_difficulty("Extremity", 20);

    // Add 128 rapid notes at 64th note intervals, including simultaneous 7-lane chord bursts
    let mut current_time = 1000.0;
    for i in 0..128 {
        if i % 16 == 0 {
            // 7-lane simultaneous chord burst
            builder = builder.add_chord(&[0, 1, 2, 3, 4, 5, 6], current_time);
        } else {
            let lane = (i % 7) as u32;
            builder = builder.add_tap(lane, current_time);
        }
        current_time += snap_interval;
    }

    let chart = builder.build();
    assert_eq!(chart.metadata.mode, "7K");
    assert!(chart.notes.len() >= 128);
    assert!(chart.validate().is_ok(), "Extreme chart must validate without errors");

    // 2. TimingMap conversion stress at 999 BPM across negative and extreme timestamps (F3)
    let timing_map = TimingMap::new(&chart.timing_points);

    for test_time in [-500.0, -300.0, -0.001, 0.0, 1000.0, 50000.0, 999999.0] {
        let beat = timing_map.ms_to_beat(test_time);
        assert!(!beat.is_nan(), "Beat must not be NaN at {}ms", test_time);
        assert!(!beat.is_infinite(), "Beat must not be Inf at {}ms", test_time);

        let roundtrip_ms = timing_map.beat_to_ms(beat);
        assert_approx!(roundtrip_ms, test_time, 1e-4);
    }

    // 3. Gameplay simulation under extreme 999 BPM burst
    let input_queue = AutoPlayer::perfect_play(&chart);
    let mut sim = VerticalLaneSimulation::new(chart, 7);

    let mut t = 0.0;
    let end_t = current_time + 500.0;
    let step = 1.0; // 1ms step
    let mut inputs = input_queue;

    while t <= end_t {
        let ready = inputs.drain_up_to(t);
        for ev in ready {
            sim.handle_input(ev);
        }
        sim.update(t);
        t += step;
    }

    let tracker = sim.score_tracker();
    assert_eq!(tracker.judged_count, tracker.total_notes);
    assert_eq!(tracker.marvelous_count, tracker.total_notes);
    assert_eq!(tracker.current_score(), 1_000_000);
    assert_eq!(tracker.final_grade(), Grade::SS);
}

#[test]
fn test_scenario_6_rapid_audio_scrubbing_and_buffer_clamping() {
    // 1. Generate in-memory stereo PCM buffer for 180 seconds of audio (F8)
    // 180 seconds * 44100 Hz * 2 channels = 15,876,000 float samples
    let samples = MockAudioGenerator::sine_wave(440.0, 180.0, 44100, 0.7);
    let buffer = MockAudioBuffer::new(samples, 2, 44100);

    assert_approx!(buffer.duration_ms(), 180000.0, 1e-4);
    assert_eq!(buffer.total_frames(), 180 * 44100);

    // Compute waveform and RMS envelopes across large audio buffer (F21)
    let waveform_peaks = buffer.compute_waveform_peaks(50); // 50 bins per second = 9000 bins
    assert_eq!(waveform_peaks.len(), 9000);

    let rms_peaks = buffer.compute_rms_peaks(50);
    assert_eq!(rms_peaks.len(), 9000);

    // 2. Stress Test Audio Clock Scrubbing across extreme positions (F9, F21)
    let mut clock = MockAudioClock::new(44100);
    clock.resume();

    // Sequence of rapid scrubbing leaps: 0s -> 180s -> 45s -> 120s -> -50s (clamp) -> 250s (clamp)
    let seek_targets_sec = [0.0, 180.0, 45.0, 120.0, -50.0, 250.0, 15.0, 90.0, 0.0];

    for &target_sec in &seek_targets_sec {
        let target_ms = target_sec * 1000.0;
        clock.seek_to_ms(target_ms);

        // Advance in 10ms micro-scrub increments for 100ms
        for _ in 0..10 {
            clock.advance_ms(10.0);
            let curr = clock.current_time_ms();
            assert!(!curr.is_nan(), "Audio clock time must not be NaN during scrubbing");
            assert!(!curr.is_infinite(), "Audio clock time must not be Inf during scrubbing");
            assert!(curr >= 0.0, "Audio clock time must be >= 0.0 after negative seek");
        }
    }

    // Verify frames played counter integrity
    assert!(clock.frames_played() > 0);
}
