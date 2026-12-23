//! Self-tests for Milestone TM0: Common Test Harness & Test Infrastructure.

mod common;

use common::*;

#[test]
fn test_chart_builder_4k_basic() {
    let chart = ChartBuilder::new_4k("Test 4K Song", 130.0)
        .artist("Artist 1")
        .charter("Charter 1")
        .with_offset(50.0)
        .with_difficulty("Hard", 8)
        .add_tap(0, 1000.0)
        .add_tap(1, 1500.0)
        .add_hold(2, 2000.0, 1000.0)
        .build();

    assert_eq!(chart.metadata.title, "Test 4K Song");
    assert_eq!(chart.metadata.artist, "Artist 1");
    assert_eq!(chart.metadata.bpm, 130.0);
    assert_eq!(chart.metadata.mode, "4K");
    assert_eq!(chart.metadata.song_offset_ms, 50.0);
    assert_eq!(chart.metadata.difficulty_name, "Hard");
    assert_eq!(chart.metadata.difficulty_level, 8);
    assert_eq!(chart.notes.len(), 3);
    assert_eq!(chart.notes[0].lane, 0);
    assert_eq!(chart.notes[0].time_ms, 1000.0);
    assert_eq!(chart.notes[2].note_type, NoteType::Hold { duration_ms: 1000.0 });
    assert!(chart.validate().is_ok());
}

#[test]
fn test_chart_builder_7k_chords_and_streams() {
    let chart = ChartBuilder::new_7k("Test 7K Chords", 150.0)
        .add_chord(&[0, 2, 4, 6], 1000.0)
        .add_stream(&[0, 1, 2, 3, 4, 5, 6], 2000.0, 100.0, 7)
        .build();

    assert_eq!(chart.metadata.mode, "7K");
    // 4 notes in chord + 7 notes in stream = 11 notes
    assert_eq!(chart.notes.len(), 11);
    assert!(chart.validate().is_ok());
}

#[test]
fn test_chart_builder_beat_to_ms_conversion() {
    let builder = ChartBuilder::new_4k("Beat Test", 120.0)
        .add_timing_point(2000.0, 60.0, (4, 4), 1.0); // at 2000ms, beat = 2000 / (60000/120) = 4.0 beats

    // At 120 BPM, 1 beat = 500ms
    assert_approx!(builder.beat_to_ms(0.0), 0.0, 1e-4);
    assert_approx!(builder.beat_to_ms(2.0), 1000.0, 1e-4);
    assert_approx!(builder.beat_to_ms(4.0), 2000.0, 1e-4);

    // After 2000ms at 60 BPM, 1 beat = 1000ms
    assert_approx!(builder.beat_to_ms(5.0), 3000.0, 1e-4);
    assert_approx!(builder.beat_to_ms(6.0), 4000.0, 1e-4);

    let chart = builder
        .tap_beat(0, 1.0) // 500ms
        .hold_beat(1, 4.0, 2.0) // 2000ms to 4000ms (duration 2000ms)
        .build();

    assert_eq!(chart.notes.len(), 2);
    assert_approx!(chart.notes[0].time_ms, 500.0, 1e-4);
    assert_approx!(chart.notes[1].time_ms, 2000.0, 1e-4);
    assert_eq!(chart.notes[1].note_type, NoteType::Hold { duration_ms: 2000.0 });
    assert!(chart.validate().is_ok());
}

#[test]
fn test_chart_builder_sfx_cues() {
    let chart = ChartBuilder::new_4k("SFX Test", 120.0)
        .add_tap_with_sfx(0, 1000.0, "clap.wav", 0.8)
        .add_hold_with_sfx(1, 2000.0, 1000.0, "laser.wav", 0.5)
        .build();

    assert_eq!(chart.notes[0].sound_effect.as_ref().unwrap().sample, "clap.wav");
    assert_approx!(chart.notes[0].sound_effect.as_ref().unwrap().volume, 0.8, 1e-4);
    assert_eq!(chart.notes[1].sound_effect.as_ref().unwrap().sample, "laser.wav");
    assert_approx!(chart.notes[1].sound_effect.as_ref().unwrap().volume, 0.5, 1e-4);
}

#[test]
fn test_chart_builder_temp_song_dir_creation() {
    let builder = ChartBuilder::new_4k("Temp Song Test", 140.0)
        .add_tap(0, 500.0)
        .add_tap(1, 1000.0);

    let temp_song = builder.create_temp_song_dir(1.0);
    assert!(temp_song.chart_path.exists());
    assert!(temp_song.audio_path.exists());
    assert!(temp_song.jacket_path.exists());

    // Verify chart.json contents
    let json_content = std::fs::read_to_string(&temp_song.chart_path).unwrap();
    let loaded_chart: Chart = serde_json::from_str(&json_content).unwrap();
    assert_eq!(loaded_chart.metadata.title, "Temp Song Test");
    assert_eq!(loaded_chart.notes.len(), 2);

    // Verify WAV audio header
    let reader = hound::WavReader::open(&temp_song.audio_path).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 44100);
}

#[test]
fn test_chart_builder_malformed_generators() {
    let b = ChartBuilder::new_4k("Malformed Test", 120.0);

    // Empty timing points
    let c1 = b.clone().build_with_empty_timing_points();
    assert_eq!(c1.validate(), Err(ChartValidationError::EmptyTimingPoints));

    // Negative BPM
    let c2 = b.clone().build_with_negative_bpm();
    assert!(matches!(c2.validate(), Err(ChartValidationError::InvalidBpm(_))));

    // Out of bound lane (lane 5 in 4K mode)
    let c3 = b.clone().build_with_out_of_bound_lane(5);
    assert!(matches!(
        c3.validate(),
        Err(ChartValidationError::InvalidLaneIndex { lane: 5, .. })
    ));

    // Overlapping holds
    let c4 = b.clone().build_with_overlapping_holds(0, 1000.0);
    assert!(matches!(
        c4.validate(),
        Err(ChartValidationError::OverlappingNotes { lane: 0, .. })
    ));

    // Negative hold duration
    let c5 = b.clone().build_with_negative_hold_duration(0, 1000.0);
    assert!(matches!(
        c5.validate(),
        Err(ChartValidationError::InvalidNoteDuration { .. })
    ));
}

#[test]
fn test_mock_audio_generation_and_wav_serialization() {
    // Generate 0.5s stereo sine wave
    let samples = MockAudioGenerator::sine_wave(440.0, 0.5, 44100, 0.5);
    assert_eq!(samples.len(), (0.5 * 44100.0) as usize * 2);

    let wav_bytes = MockAudioGenerator::samples_to_wav_bytes(&samples, 44100, 2);
    assert!(!wav_bytes.is_empty());

    let mut cursor = std::io::Cursor::new(wav_bytes);
    let reader = hound::WavReader::new(&mut cursor).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 44100);

    // Silence generator
    let silence = MockAudioGenerator::silence(0.2, 48000, 2);
    assert_eq!(silence.len(), (0.2 * 48000.0) as usize * 2);
    assert!(silence.iter().all(|&s| s == 0.0));

    // Metronome clicks generator
    let clicks = MockAudioGenerator::metronome_clicks(120.0, 4, 44100);
    assert_eq!(clicks.len(), (2.0 * 44100.0) as usize * 2);
}

#[test]
fn test_mock_audio_buffer_waveform_and_rms_peaks() {
    let samples = MockAudioGenerator::sine_wave(440.0, 1.0, 44100, 0.8);
    let buffer = MockAudioBuffer::new(samples, 2, 44100);

    assert_approx!(buffer.duration_ms(), 1000.0, 1e-4);
    assert_eq!(buffer.total_frames(), 44100);

    let peaks = buffer.compute_waveform_peaks(10); // 10 bins per second
    assert_eq!(peaks.len(), 10);
    for (min_val, max_val) in peaks {
        assert!(min_val < 0.0);
        assert!(max_val > 0.0);
        assert!(max_val <= 0.81);
    }

    let rms = buffer.compute_rms_peaks(10);
    assert_eq!(rms.len(), 10);
    for val in rms {
        assert!(val > 0.4 && val < 0.7); // RMS of sine with amplitude A is A / sqrt(2) ≈ 0.8 * 0.707 ≈ 0.565
    }
}

#[test]
fn test_mock_audio_device_clock_and_hitsound_mixer() {
    let mut device = MockAudioDevice::new(44100);

    assert_approx!(device.current_time_ms(), 0.0, 1e-5);
    device.play();
    assert!(device.is_playing());

    // Advance 500ms
    device.advance_time_ms(500.0);
    assert_approx!(device.current_time_ms(), 500.0, 1e-4);

    // Apply global and song offsets
    device.set_offsets(25.0, -10.0); // net offset +15ms
    assert_approx!(device.current_time_ms(), 515.0, 1e-4);

    // Hitsound trigger
    device.trigger_hitsound("soft-hitnormal.wav", 0.9);
    assert_eq!(device.recorded_hitsounds().len(), 1);
    assert_eq!(device.recorded_hitsounds()[0].sample_name, "soft-hitnormal.wav");
    assert_approx!(device.recorded_hitsounds()[0].time_ms, 515.0, 1e-4);
    assert_approx!(device.recorded_hitsounds()[0].volume, 0.9, 1e-4);

    // Pause and seek
    device.pause();
    assert!(!device.is_playing());
    device.seek_to_ms(2000.0);
    device.play();
    assert_approx!(device.current_time_ms(), 2015.0, 1e-4);

    // Clear hitsounds
    device.clear_hitsounds();
    assert!(device.recorded_hitsounds().is_empty());
}

#[test]
fn test_input_simulator_and_autoplayer() {
    let chart = ChartBuilder::new_4k("Input Test", 120.0)
        .add_tap(0, 1000.0)
        .add_tap(1, 1500.0)
        .add_hold(2, 2000.0, 1000.0)
        .build();

    // Perfect play
    let mut perfect_queue = AutoPlayer::perfect_play(&chart);
    assert_eq!(perfect_queue.len(), 6); // 2 taps (press+release) + 1 hold (press+release) = 6 events

    let events = perfect_queue.drain_up_to(1200.0);
    assert_eq!(events.len(), 2); // Lane 0 press + release
    assert_eq!(events[0].lane, 0);
    assert_eq!(events[0].action, KeyAction::Press);
    assert_approx!(events[0].timestamp_ms, 1000.0, 1e-4);

    // Offset play
    let offset_queue = AutoPlayer::offset_play(&chart, 30.0);
    let all_offset_events: Vec<_> = offset_queue.events().iter().cloned().collect();
    assert_approx!(all_offset_events[0].timestamp_ms, 1030.0, 1e-4);

    // Hold chatter
    let chatter_queue = AutoPlayer::hold_with_chatter(&chart, 40.0);
    assert!(!chatter_queue.is_empty());

    // Mashing
    let mashing_queue = AutoPlayer::mashing(&[0, 1, 2, 3], 0.0, 1000.0, 100.0);
    assert!(mashing_queue.len() >= 40);
}

#[test]
fn test_timing_windows_and_score_evaluation() {
    // Marvelous window: <= 22.5ms
    assert_eq!(evaluate_hit_window(0.0), HitJudgment::Marvelous);
    assert_eq!(evaluate_hit_window(22.5), HitJudgment::Marvelous);
    assert_eq!(evaluate_hit_window(-22.5), HitJudgment::Marvelous);

    // Great window: <= 45.0ms
    assert_eq!(evaluate_hit_window(22.6), HitJudgment::Great);
    assert_eq!(evaluate_hit_window(45.0), HitJudgment::Great);
    assert_eq!(evaluate_hit_window(-45.0), HitJudgment::Great);

    // Good window: <= 90.0ms
    assert_eq!(evaluate_hit_window(45.1), HitJudgment::Good);
    assert_eq!(evaluate_hit_window(90.0), HitJudgment::Good);

    // Bad window: <= 135.0ms
    assert_eq!(evaluate_hit_window(90.1), HitJudgment::Bad);
    assert_eq!(evaluate_hit_window(135.0), HitJudgment::Bad);

    // Miss: > 135.0ms
    assert_eq!(evaluate_hit_window(135.1), HitJudgment::Miss);

    // Scoring calculation
    let weights = vec![1.0; 100]; // 100 Marvelous hits
    let score = calculate_expected_score(&weights, 100);
    assert_eq!(score, 1_000_000);
}

#[test]
fn test_fixtures_integrity() {
    let f4k = fixture_simple_4k();
    assert_eq!(f4k.metadata.mode, "4K");
    assert!(f4k.validate().is_ok());

    let f7k = fixture_simple_7k();
    assert_eq!(f7k.metadata.mode, "7K");
    assert!(f7k.validate().is_ok());

    let fmulti = fixture_multi_bpm();
    assert_eq!(fmulti.timing_points.len(), 3);
    assert!(fmulti.validate().is_ok());

    let fstream = fixture_dense_stream_4k();
    assert_eq!(fstream.notes.len(), 32);
    assert!(fstream.validate().is_ok());

    let fhold = fixture_hold_chords_7k();
    assert!(fhold.validate().is_ok());
}

#[test]
fn test_grid_divisions() {
    let bpm = 120.0;
    // Whole: 240000 / (120 * 1) = 2000ms
    assert_approx!(GridDivision::Whole.interval_ms(bpm), 2000.0, 1e-4);
    // Half: 240000 / (120 * 2) = 1000ms
    assert_approx!(GridDivision::Half.interval_ms(bpm), 1000.0, 1e-4);
    // Quarter: 240000 / (120 * 4) = 500ms
    assert_approx!(GridDivision::Quarter.interval_ms(bpm), 500.0, 1e-4);
    // Eighth: 240000 / (120 * 8) = 250ms
    assert_approx!(GridDivision::Eighth.interval_ms(bpm), 250.0, 1e-4);
    // Triplet Eighth (1/12): 240000 / (120 * 12) = 166.6667ms
    assert_approx!(GridDivision::TripletEighth.interval_ms(bpm), 166.6667, 1e-3);
    // Sixteenth: 240000 / (120 * 16) = 125ms
    assert_approx!(GridDivision::Sixteenth.interval_ms(bpm), 125.0, 1e-4);
    // Triplet 16th (1/24): 240000 / (120 * 24) = 83.3333ms
    assert_approx!(GridDivision::Triplet16th.interval_ms(bpm), 83.3333, 1e-3);
    // Thirty-Second (1/32): 240000 / (120 * 32) = 62.5ms
    assert_approx!(GridDivision::ThirtySecond.interval_ms(bpm), 62.5, 1e-4);
    // Sixty-Fourth (1/64): 240000 / (120 * 64) = 31.25ms
    assert_approx!(GridDivision::SixtyFourth.interval_ms(bpm), 31.25, 1e-4);
    // Free: 0ms
    assert_approx!(GridDivision::Free.interval_ms(bpm), 0.0, 1e-4);
}

#[test]
fn test_license_audit_zero_copyleft() {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path("./Cargo.toml")
        .exec()
        .expect("Failed to execute cargo_metadata");

    let forbidden_copyleft = ["GPL", "LGPL", "AGPL", "SSPL", "EUPL", "CDDL"];

    for pkg in &metadata.packages {
        if let Some(license) = &pkg.license {
            let upper = license.to_uppercase();
            for &forbidden in &forbidden_copyleft {
                let is_dual_permissive = upper.contains("OR MIT")
                    || upper.contains("OR APACHE")
                    || upper.contains("OR BSD")
                    || upper.contains("MIT OR")
                    || upper.contains("APACHE-2.0 OR")
                    || upper.contains("APACHE OR");

                assert!(
                    !upper.contains(forbidden) || is_dual_permissive,
                    "Package {} violates strict permissive license policy: {}",
                    pkg.name,
                    license
                );
            }
        }
    }
}

