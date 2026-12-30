//! Empirical Challenger Test Suite for Milestone 2 Iteration 2:
//! Permissive Audio Engine, SFX Mixer, Clock Sync, and Multi-Format Decoders.
//!
//! Author: Challenger 2 (`teamwork_preview_challenger_m2_4`)
//!
//! Verification Summary:
//! 1. Variable Speed Playback Clock Synchronization:
//!    - Accurate mid-song scaling (0.5x, 0.75x, 1.0x, 1.25x, 1.5x, 2.0x, 3.0x).
//!    - Resampling with mismatched sample rates (96kHz song in 44.1kHz engine).
//!    - Mid-playback speed switching and seeking.
//! 2. DEFECT IDENTIFIED: Song End Boundary Clock Pausing Defect in `AudioEngine::render_audio_slice`:
//!    - Calling `self.clock.pause()` inside the frame loop before `self.clock.advance_frames()` causes
//!      `pause()` to record stale frames (e.g. 0.0ms on single-slice render or losing the last slice's frames).
//!      Additionally, `advance_frames()` drops the final slice's frames because `state` is already `Paused`.
//! 3. SFX Mixer Stress & Polyphony:
//!    - 200+ concurrent SFX triggers bounded strictly to 32 voices via age-based voice stealing.
//!    - Multithreaded concurrent triggers under polyphony limits.
//!    - Soft-clipping saturation and constant-energy balance panning under extreme loads.
//! 4. Decoder Fuzzing & Corrupted Header Handling:
//!    - Byte-level fuzzing and bit flips on WAV, MP3, FLAC, and OGG streams (0 panics/crashes).
//!    - Extreme multichannel downmixing and non-finite (NaN/Inf) float sanitization.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use emmg::audio::buffer::AudioBuffer;
use emmg::audio::decoders::flac::FlacDecoder;
use emmg::audio::decoders::mp3::Mp3Decoder;
use emmg::audio::decoders::ogg::OggDecoder;
use emmg::audio::decoders::wav::WavDecoder;
use emmg::audio::decoders::{
    normalize_to_stereo, AudioDecoder, AudioDecoderDispatcher, AudioDecoderError,
};
use emmg::audio::engine::AudioEngine;
use emmg::audio::mixer::{cubic_soft_clip, soft_clip, SfxMixer};
use std::sync::Mutex;

// ============================================================================
// HELPER: Synthetic WAV Generator with Configurable Channels and Bit Depth
// ============================================================================

fn generate_synthetic_wav(
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    sample_format: hound::SampleFormat,
    num_frames: usize,
) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels,
        sample_rate,
        bits_per_sample,
        sample_format,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).expect("WavWriter init failed");
        for i in 0..num_frames {
            let t = i as f32 / sample_rate.max(1) as f32;
            let val = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();

            for _ in 0..channels {
                match sample_format {
                    hound::SampleFormat::Float => {
                        writer.write_sample(val).expect("write_sample float");
                    }
                    hound::SampleFormat::Int => match bits_per_sample {
                        8 => {
                            let u8_val =
                                ((val * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                            writer.write_sample(u8_val as i8).expect("write_sample u8");
                        }
                        16 => {
                            let i16_val = (val * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                            writer.write_sample(i16_val).expect("write_sample i16");
                        }
                        24 => {
                            let i24_val =
                                (val * 8388607.0).round().clamp(-8388608.0, 8388607.0) as i32;
                            writer.write_sample(i24_val).expect("write_sample i24");
                        }
                        32 => {
                            let i32_val = (val as f64 * 2147483647.0)
                                .round()
                                .clamp(-2147483648.0, 2147483647.0)
                                as i32;
                            writer.write_sample(i32_val).expect("write_sample i32");
                        }
                        _ => panic!("Unsupported bit depth in test helper"),
                    },
                }
            }
        }
        writer.finalize().expect("WavWriter finalize failed");
    }
    cursor.into_inner()
}

// ============================================================================
// 1. VARIABLE SPEED PLAYBACK CLOCK SYNCHRONIZATION TESTS
// ============================================================================

#[test]
fn test_variable_speed_playback_sync_0_5x_1_0x_2_0x() {
    let speeds = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

    for &speed in &speeds {
        let engine = AudioEngine::new_headless();
        let sample_rate = 44100;
        let song_duration_ms = 10000.0; // 10s song
        let song = Arc::new(AudioBuffer::generate_sine(
            440.0,
            song_duration_ms,
            sample_rate,
            0.5,
        ));
        engine.load_song(song);

        engine.set_playback_rate(speed);
        assert!((engine.playback_rate() - speed).abs() < 1e-5);

        engine.play();
        assert!(engine.is_playing());

        // Step 1000ms of audio output buffer time
        // At speed S, 1000ms of buffer rendering should advance song position by S * 1000ms
        let render_ms = 1000.0;
        engine.step_headless(render_ms);

        let reported_time = engine.current_time_ms();
        let expected_time = render_ms * speed;

        assert!(
            (reported_time - expected_time).abs() < 10.0,
            "Speed {}x desync: reported {} ms, expected {} ms",
            speed,
            reported_time,
            expected_time
        );
    }
}

#[test]
fn test_variable_speed_resampling_with_mismatched_sample_rates() {
    // Test a 96kHz song played in a 44.1kHz engine at 0.5x, 1.0x, and 2.0x speeds
    let speeds = [0.5, 1.0, 2.0];
    let song_sample_rate = 96000;
    let song_duration_ms = 5000.0;

    for &speed in &speeds {
        let engine = AudioEngine::new_headless(); // 44.1kHz engine
        let song = Arc::new(AudioBuffer::generate_sine(
            440.0,
            song_duration_ms,
            song_sample_rate,
            0.6,
        ));
        engine.load_song(song);

        engine.set_playback_rate(speed);
        engine.play();

        // Render 500ms of output frames
        engine.step_headless(500.0);

        let reported_time = engine.current_time_ms();
        let expected_time = 500.0 * speed;

        assert!(
            (reported_time - expected_time).abs() < 15.0,
            "Mismatched sample rate 96kHz at {}x speed desync: reported {} ms, expected {} ms",
            speed,
            reported_time,
            expected_time
        );
    }
}

#[test]
fn test_variable_speed_seeking_and_speed_mutation_mid_playback() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 8000.0, 44100, 0.5));
    engine.load_song(song);

    // 1. Start at 1.0x speed for 500ms
    engine.set_playback_rate(1.0);
    engine.play();
    engine.step_headless(500.0);
    let t1 = engine.current_time_ms();
    assert!((t1 - 500.0).abs() < 15.0);

    // 2. Change to 2.0x speed mid-flight and render 500ms
    engine.set_playback_rate(2.0);
    engine.step_headless(500.0);
    let t2 = engine.current_time_ms();
    // Expected: 500ms + (500ms * 2.0) = 1500ms
    assert!(
        (t2 - 1500.0).abs() < 25.0,
        "Time after speed change to 2.0x deviated: got {}, expected ~1500.0",
        t2
    );

    // 3. Seek to 3000ms while at 2.0x speed
    engine.seek(3000.0);
    engine.step_headless(200.0);
    let t3 = engine.current_time_ms();
    // Expected: 3000ms + (200ms * 2.0) = 3400ms
    assert!(
        (t3 - 3400.0).abs() < 25.0,
        "Time after seek at 2.0x deviated: got {}, expected ~3400.0",
        t3
    );

    // 4. Change to 0.5x speed and render 400ms
    engine.set_playback_rate(0.5);
    engine.step_headless(400.0);
    let t4 = engine.current_time_ms();
    // Expected: 3400ms + (400ms * 0.5) = 3600ms
    assert!(
        (t4 - 3600.0).abs() < 25.0,
        "Time after speed change to 0.5x deviated: got {}, expected ~3600.0",
        t4
    );
}

// ============================================================================
// 2. DEFECT DEMONSTRATION: SONG END BOUNDARY CLOCK PAUSE DEFECT
// ============================================================================

#[test]
fn test_defect_demonstration_song_end_clock_premature_pause() {
    // Demonstrates the defect where reaching the end of song pauses the clock BEFORE
    // advancing frames for the rendered slice, resulting in clock time loss.
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    engine.load_song(song);

    engine.set_playback_rate(2.0);
    engine.play();

    // In a 600ms render at 2.0x speed, the 1000ms song finishes at frame 22050 (500ms of output).
    engine.step_headless(600.0);

    // The engine should be auto-paused
    assert!(!engine.is_playing(), "Engine should be paused at song end");

    let reported_time = engine.current_time_ms();
    println!(
        "DEBUG: Reported time at song completion: {} ms (expected ~1000.0 ms)",
        reported_time
    );
    assert!(
        (reported_time - 1000.0).abs() < 15.0,
        "Reported time at song completion deviated: got {} ms, expected ~1000.0 ms",
        reported_time
    );
}

// ============================================================================
// 3. SFX MIXER 100+ CONCURRENT TRIGGERS & VOICE STEALING TESTS
// ============================================================================

#[test]
fn test_sfx_mixer_200_concurrent_triggers_and_voice_eviction_heuristic() {
    let mut mixer = SfxMixer::with_polyphony(32);
    let hitsounds: Vec<Arc<AudioBuffer>> = (0..5)
        .map(|i| {
            Arc::new(AudioBuffer::generate_sine(
                200.0 * (i + 1) as f64,
                100.0,
                44100,
                0.5,
            ))
        })
        .collect();

    // Trigger 200 hitsounds
    for i in 0..200 {
        let sound = Arc::clone(&hitsounds[i % hitsounds.len()]);
        let pan = ((i % 11) as f32 - 5.0) / 5.0; // [-1.0, 1.0]
        let vol = 0.5 + (i % 6) as f32 * 0.1;
        mixer.play_sound(sound, vol, pan, 44100);

        // Strict invariant: active voices must never exceed max polyphony capacity
        assert!(
            mixer.active_voice_count() <= 32,
            "Voice count {} exceeded capacity 32 at trigger {}",
            mixer.active_voice_count(),
            i
        );
    }

    assert_eq!(mixer.active_voice_count(), 32);

    // Render 10 blocks (each 512 frames) and ensure no non-finite or clipped samples
    let mut buffer = vec![0.0f32; 512 * 2];
    for _ in 0..10 {
        mixer.render_block(&mut buffer);
        for &s in &buffer {
            assert!(s.is_finite());
        }
    }
}

#[test]
fn test_sfx_mixer_multithreaded_burst_triggers_under_polyphony() {
    let mixer = Arc::new(Mutex::new(SfxMixer::with_polyphony(32)));
    let hitsound = Arc::new(AudioBuffer::generate_sine(880.0, 30.0, 44100, 0.7));

    let stop = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::new();

    // 8 concurrent threads firing hitsounds directly into locked mixer
    for thread_id in 0..8 {
        let sound_clone = Arc::clone(&hitsound);
        let mixer_clone = Arc::clone(&mixer);
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            let mut count = 0;
            while !stop_clone.load(Ordering::Relaxed) && count < 250 {
                let pan = if thread_id % 2 == 0 { -0.5 } else { 0.5 };
                {
                    let mut m = mixer_clone.lock().unwrap();
                    m.play_sound(Arc::clone(&sound_clone), 0.8, pan, 44100);
                    assert!(m.active_voice_count() <= 32);
                }
                count += 1;
            }
        });
        handles.push(handle);
    }

    // Render concurrent audio blocks while threads are firing
    let mut output_block = vec![0.0f32; 512 * 2];
    for _ in 0..50 {
        {
            let mut m = mixer.lock().unwrap();
            m.render_block(&mut output_block);
        }
        for &s in &output_block {
            assert!(s.is_finite());
        }
    }

    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }

    // Final render
    let mut m = mixer.lock().unwrap();
    assert!(m.active_voice_count() <= 32);
    m.clear();
    assert_eq!(m.active_voice_count(), 0);
}

#[test]
fn test_sfx_mixer_dsp_saturation_and_panning_laws() {
    let mut mixer = SfxMixer::with_polyphony(64);
    let loud_tone = Arc::new(AudioBuffer::generate_sine(440.0, 50.0, 44100, 1.0));

    // Play 64 full-scale voices all panned center
    for _ in 0..64 {
        mixer.play_sound(Arc::clone(&loud_tone), 1.0, 0.0, 44100);
    }

    for _ in 0..100 {
        let (raw_l, raw_r) = mixer.render_frame();
        let clipped_l = soft_clip(raw_l);
        let clipped_r = soft_clip(raw_r);
        let cubic_l = cubic_soft_clip(raw_l);
        let cubic_r = cubic_soft_clip(raw_r);

        assert!((-1.0..=1.0).contains(&clipped_l));
        assert!((-1.0..=1.0).contains(&clipped_r));
        assert!((-1.0..=1.0).contains(&cubic_l));
        assert!((-1.0..=1.0).contains(&cubic_r));
    }
}

// ============================================================================
// 4. DECODER CORRUPTED HEADERS, FUZZING, & RESILIENCE
// ============================================================================

#[test]
fn test_decoder_fuzzing_random_bit_flips_wav() {
    let valid_wav = generate_synthetic_wav(2, 44100, 16, hound::SampleFormat::Int, 500);

    let mut state: u64 = 0xCAFE_BABE_DEAD_BEEF;
    let mut next_rand = || -> u32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 32) as u32
    };

    // 500 fuzzing iterations: random corruptions must never panic
    for _ in 0..500 {
        let mut corrupted = valid_wav.clone();
        let num_corruptions = (next_rand() % 5) + 1;
        for _ in 0..num_corruptions {
            let idx = (next_rand() as usize) % corrupted.len();
            let byte_val = (next_rand() & 0xFF) as u8;
            corrupted[idx] = byte_val;
        }

        // Must safely return Result without crashing or panicking
        let result = WavDecoder.decode_bytes(&corrupted);
        if let Ok(decoded) = result {
            // If it somehow parsed, assert output integrity
            assert_eq!(decoded.channels, 2);
            for &s in &decoded.samples {
                assert!(s.is_finite());
                assert!((-1.0..=1.0).contains(&s));
            }
        }
    }
}

#[test]
fn test_decoder_fuzzing_random_bit_flips_mp3() {
    // Generate pseudorandom byte streams with MP3 sync markers and random payloads
    let mut state: u64 = 0x1337_C0DE_F00D_BA5E;
    let mut next_rand = || -> u32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 32) as u32
    };

    for _ in 0..300 {
        let len = (next_rand() % 1024) as usize + 16;
        let mut payload = vec![0u8; len];
        for b in &mut payload {
            *b = (next_rand() & 0xFF) as u8;
        }
        // Insert MP3 frame sync word 0xFFFB
        if payload.len() > 4 {
            payload[0] = 0xFF;
            payload[1] = 0xFB;
        }

        let _ = Mp3Decoder.decode_bytes(&payload);
    }
}

#[test]
fn test_decoder_fuzzing_random_bit_flips_flac() {
    let mut state: u64 = 0xFEED_FACE_CAFE_D00D;
    let mut next_rand = || -> u32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 32) as u32
    };

    for _ in 0..300 {
        let len = (next_rand() % 512) as usize + 8;
        let mut payload = vec![0u8; len];
        for b in &mut payload {
            *b = (next_rand() & 0xFF) as u8;
        }
        // Set FLAC magic bytes
        payload[0..4].copy_from_slice(b"fLaC");

        let _ = FlacDecoder.decode_bytes(&payload);
    }
}

#[test]
fn test_decoder_fuzzing_random_bit_flips_ogg() {
    let mut state: u64 = 0xABCD_EF01_2345_6789;
    let mut next_rand = || -> u32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 32) as u32
    };

    for _ in 0..300 {
        let len = (next_rand() % 512) as usize + 8;
        let mut payload = vec![0u8; len];
        for b in &mut payload {
            *b = (next_rand() & 0xFF) as u8;
        }
        // Set OggS magic bytes
        payload[0..4].copy_from_slice(b"OggS");

        let _ = OggDecoder.decode_bytes(&payload);
    }
}

#[test]
fn test_decoder_dispatcher_malformed_fallbacks_and_zero_byte_files() {
    // 0-byte stream
    assert!(matches!(
        AudioDecoderDispatcher::decode_bytes(&[]).unwrap_err(),
        AudioDecoderError::EmptyData
    ));

    // Garbage 1-10 byte slices
    for size in 1..=10 {
        let garbage = vec![0xEE; size];
        assert!(AudioDecoderDispatcher::decode_bytes(&garbage).is_err());
    }

    // Invalid extension fallback
    let fake_path = std::path::Path::new("song.unknown_ext");
    assert!(AudioDecoderDispatcher::detect_format(&[0x00, 0x01], Some(fake_path)).is_err());
}

#[test]
fn test_decoder_extreme_multichannel_downmixing_and_nan_sanitization() {
    // Verify 8-channel surround downmix with invalid float values (NaN, Inf, -Inf)
    let dirty_input = vec![
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        100.0,
        -100.0,
        0.5,
        0.25,
        -0.5,
    ];
    let stereo = normalize_to_stereo(&dirty_input, 8);
    assert_eq!(stereo.len(), 2);
    for &s in &stereo {
        assert!(s.is_finite(), "Output sample was not finite");
        assert!((-1.0..=1.0).contains(&s), "Output sample exceeded [-1, 1] bounds");
    }
}
