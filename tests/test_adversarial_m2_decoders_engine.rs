//! Tier 5 Adversarial and Stress Test Suite for Milestone 2:
//! Decoders, SfxMixer, and AudioEngine Stress Testing (Challenger 2).
//!
//! Covers:
//! 1. Decoders Stress Testing:
//!    - Corrupted WAV/MP3/FLAC/OGG header bytes and truncated byte streams.
//!    - Empty 0-byte inputs and single-frame audio inputs across all bit depths.
//!    - Unusual sample rates (8000 Hz, 11025 Hz, 22050 Hz, 88200 Hz, 96000 Hz, 192000 Hz).
//!    - Multi-channel audio (mono, 3-channel, 5.1-channel, 7.1-channel, 16-channel) downmixing without clipping or panic.
//! 2. SfxMixer Stress Testing:
//!    - Spawning 150+ concurrent hitsound triggers across 32-voice pool (voice stealing verification).
//!    - Superposition of 32 maximum-amplitude signals, verifying soft-clipping bounds ([-1.0, 1.0]).
//!    - Custom polyphony capacities (1, 32, 512) and mid-render clear().
//! 3. AudioEngine Stress Testing:
//!    - High-throughput command bursts (2,000+ commands in rapid succession).
//!    - Multithreaded concurrent command spamming.
//!    - Headless engine simulation (`step_headless`) running full song workflows.
//!    - Playback rate scaling clock behavior.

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
use emmg::audio::engine::{AudioCommand, AudioEngine};
use emmg::audio::mixer::{cubic_soft_clip, soft_clip, SfxMixer};

// ============================================================================
// HELPER: Synthetic WAV Generator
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
// 1. DECODER STRESS & MALFORMED BYTE TESTS
// ============================================================================

#[test]
fn test_decoder_stress_empty_bytes_all_formats() {
    let empty: &[u8] = &[];

    // Format-specific decoders
    assert!(matches!(
        WavDecoder.decode_bytes(empty).unwrap_err(),
        AudioDecoderError::EmptyData
    ));
    assert!(matches!(
        Mp3Decoder.decode_bytes(empty).unwrap_err(),
        AudioDecoderError::EmptyData
    ));
    assert!(matches!(
        FlacDecoder.decode_bytes(empty).unwrap_err(),
        AudioDecoderError::EmptyData
    ));
    assert!(matches!(
        OggDecoder.decode_bytes(empty).unwrap_err(),
        AudioDecoderError::EmptyData
    ));

    // Dispatcher auto-detection
    assert!(matches!(
        AudioDecoderDispatcher::decode_bytes(empty).unwrap_err(),
        AudioDecoderError::EmptyData
    ));
    assert!(matches!(
        AudioDecoderDispatcher::detect_format(empty, None).unwrap_err(),
        AudioDecoderError::EmptyData
    ));
}

#[test]
fn test_decoder_stress_corrupted_wav_headers_and_truncation() {
    // 1. Incomplete RIFF headers of various lengths (1..11 bytes)
    let riff_bytes = b"RIFF\x24\x00\x00\x00WAVE";
    for len in 1..riff_bytes.len() {
        let truncated = &riff_bytes[..len];
        assert!(WavDecoder.decode_bytes(truncated).is_err());
    }

    // 2. Non-WAVE RIFF chunk (e.g. RIFF AVI or RIFF WEBP)
    let riff_avi = b"RIFF\x20\x00\x00\x00AVI LIST\x00\x00\x00\x00hdrl";
    assert!(WavDecoder.decode_bytes(riff_avi).is_err());

    // 3. Valid WAV header but truncated audio payload
    let valid_wav = generate_synthetic_wav(2, 44100, 16, hound::SampleFormat::Int, 1000);
    // Truncate at various cut points within header and body
    for cut in [12, 24, 36, 44, 100, valid_wav.len() - 1] {
        if cut < valid_wav.len() {
            let truncated = &valid_wav[..cut];
            // Must either return Err or handle gracefully without panicking
            let _ = WavDecoder.decode_bytes(truncated);
        }
    }

    // 4. Deterministic byte-flip fuzzing on valid WAV
    let mut rng_state: u64 = 0x123456789ABCDEF0;
    let mut next_u32 = || -> u32 {
        rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (rng_state >> 32) as u32
    };

    for _ in 0..50 {
        let mut corrupted = valid_wav.clone();
        let flip_pos = (next_u32() as usize) % corrupted.len();
        corrupted[flip_pos] ^= 0xFF; // Flip all 8 bits at random position

        // Must never panic
        let _ = WavDecoder.decode_bytes(&corrupted);
    }
}

#[test]
fn test_decoder_stress_corrupted_mp3_headers_and_truncation() {
    // 1. ID3v2 tag with corrupted size / incomplete tag
    let corrupt_id3 = b"ID3\x03\x00\x00\xFF\xFF\xFF\xFFsome random trailing garbage";
    assert!(Mp3Decoder.decode_bytes(corrupt_id3).is_err());

    // 2. MPEG sync word followed by zero bytes / invalid header fields
    let invalid_sync_1 = b"\xFF\xFB\x00\x00"; // Bitrate index 0000 (free) / invalid
    assert!(Mp3Decoder.decode_bytes(invalid_sync_1).is_err());

    let invalid_sync_2 = b"\xFF\xFB\xF0\x00"; // Bitrate index 1111 (bad)
    assert!(Mp3Decoder.decode_bytes(invalid_sync_2).is_err());

    // 3. Random noise stream (512 bytes of pseudo-random noise)
    let mut noise = vec![0u8; 512];
    for (i, b) in noise.iter_mut().enumerate() {
        *b = ((i * 37 + 13) % 256) as u8;
    }
    assert!(Mp3Decoder.decode_bytes(&noise).is_err());
}

#[test]
fn test_decoder_stress_corrupted_flac_headers_and_truncation() {
    // 1. "fLaC" magic followed by truncated metadata block
    let flac_short = b"fLaC\x00\x00\x00\x22\x00\x00";
    assert!(FlacDecoder.decode_bytes(flac_short).is_err());

    // 2. "fLaC" magic followed by garbage
    let flac_garbage = b"fLaC\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF";
    assert!(FlacDecoder.decode_bytes(flac_garbage).is_err());

    // 3. Random stream starting with "fLaC"
    let mut flac_fuzz = Vec::from(&b"fLaC"[..]);
    flac_fuzz.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]); // Last metadata block flag + length 34
    flac_fuzz.extend_from_slice(&[0x00; 34]); // Zero-filled streaminfo
    assert!(FlacDecoder.decode_bytes(&flac_fuzz).is_err());
}

#[test]
fn test_decoder_stress_corrupted_ogg_headers_and_truncation() {
    // 1. "OggS" magic with truncated header
    let ogg_short = b"OggS\x00\x02\x00\x00\x00\x00";
    assert!(OggDecoder.decode_bytes(ogg_short).is_err());

    // 2. "OggS" magic with broken checksum and invalid pages
    let mut ogg_corrupt = vec![0u8; 100];
    ogg_corrupt[..4].copy_from_slice(b"OggS");
    assert!(OggDecoder.decode_bytes(&ogg_corrupt).is_err());
}

// ============================================================================
// 2. BOUNDARY AUDIO INPUTS (SINGLE-FRAME & UNUSUAL SAMPLE RATES)
// ============================================================================

#[test]
fn test_decoder_single_frame_wav_all_bit_depths() {
    let test_specs = [
        (1, 8, hound::SampleFormat::Int),    // 8-bit mono
        (2, 8, hound::SampleFormat::Int),    // 8-bit stereo
        (1, 16, hound::SampleFormat::Int),   // 16-bit mono
        (2, 16, hound::SampleFormat::Int),   // 16-bit stereo
        (1, 24, hound::SampleFormat::Int),   // 24-bit mono
        (2, 24, hound::SampleFormat::Int),   // 24-bit stereo
        (1, 32, hound::SampleFormat::Int),   // 32-bit int mono
        (2, 32, hound::SampleFormat::Int),   // 32-bit int stereo
        (1, 32, hound::SampleFormat::Float), // 32-bit float mono
        (2, 32, hound::SampleFormat::Float), // 32-bit float stereo
    ];

    for &(channels, bits, format) in &test_specs {
        let bytes = generate_synthetic_wav(channels, 44100, bits, format, 1);
        let decoded = WavDecoder.decode_bytes(&bytes).unwrap_or_else(|e| {
            panic!(
                "Failed single-frame decode for ch={}, bits={}: {:?}",
                channels, bits, e
            )
        });

        assert_eq!(decoded.total_frames(), 1);
        assert_eq!(decoded.channels, 2); // Always normalized to stereo
        assert_eq!(decoded.samples.len(), 2);
        assert!(decoded.duration_ms() > 0.0);

        for &sample in &decoded.samples {
            assert!(sample.is_finite());
            assert!((-1.0..=1.0).contains(&sample));
        }
    }
}

#[test]
fn test_decoder_extreme_and_unusual_sample_rates() {
    let sample_rates = [8000, 11025, 22050, 88200, 96000, 192000];

    for &rate in &sample_rates {
        let num_frames = (rate as f64 * 0.1).round() as usize; // 100ms
        let bytes = generate_synthetic_wav(2, rate, 16, hound::SampleFormat::Int, num_frames);
        let decoded = WavDecoder
            .decode_bytes(&bytes)
            .unwrap_or_else(|e| panic!("Failed to decode sample rate {} Hz: {:?}", rate, e));

        assert_eq!(decoded.sample_rate, rate);
        assert_eq!(decoded.total_frames(), num_frames);
        assert!((decoded.duration_ms() - 100.0).abs() < 1.0);

        // Test conversion to AudioBuffer
        let buffer = AudioBuffer::from_decoded(decoded).expect("Buffer creation failed");
        assert_eq!(buffer.sample_rate(), rate);
        assert_eq!(buffer.total_frames(), num_frames);

        // Test sub-sample interpolation
        let (l, r) = buffer.get_frame_interpolated(0.5);
        assert!(l.is_finite() && r.is_finite());
        assert!((-1.0..=1.0).contains(&l));
        assert!((-1.0..=1.0).contains(&r));
    }
}

#[test]
fn test_multichannel_downmix_adversarial_matrix() {
    // 1. Mono (1 channel)
    let mono_raw = vec![0.75, -0.75, 0.5];
    let stereo = normalize_to_stereo(&mono_raw, 1);
    assert_eq!(stereo, vec![0.75, 0.75, -0.75, -0.75, 0.5, 0.5]);

    // 2. 2.1 / 3-channel (L, R, Center) with extreme clipping
    let lcr_raw = vec![1.0, 1.0, 1.0]; // L + 0.7071*C = 1.7071 -> clamped to 1.0
    let lcr_stereo = normalize_to_stereo(&lcr_raw, 3);
    assert_eq!(lcr_stereo, vec![1.0, 1.0]);

    // 3. Quadraphonic (4-channel: L, R, Ls, Rs)
    let quad_raw = vec![0.8, 0.4, 0.2, 0.6];
    let quad_stereo = normalize_to_stereo(&quad_raw, 4);
    // (0.8 + 0.2) / 2 = 0.5, (0.4 + 0.6) / 2 = 0.5
    assert_eq!(quad_stereo.len(), 2);
    assert!((quad_stereo[0] - 0.5).abs() < 1e-5);
    assert!((quad_stereo[1] - 0.5).abs() < 1e-5);

    // 4. 5.1 Surround (6-channel: L, R, C, LFE, Ls, Rs)
    let surround_raw = vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
    let surround_stereo = normalize_to_stereo(&surround_raw, 6);
    assert_eq!(surround_stereo.len(), 2);
    assert!(surround_stereo[0] <= 1.0 && surround_stereo[0] >= -1.0);
    assert!(surround_stereo[1] <= 1.0 && surround_stereo[1] >= -1.0);

    // 5. 7.1 Surround (8-channel)
    let oct_raw = vec![1.0; 8];
    let oct_stereo = normalize_to_stereo(&oct_raw, 8);
    assert_eq!(oct_stereo.len(), 2);
    assert!(oct_stereo[0] <= 1.0 && oct_stereo[0] >= -1.0);

    // 6. 16-channel extreme multi-channel
    let large_raw = vec![0.5; 32]; // 2 frames of 16 channels
    let large_stereo = normalize_to_stereo(&large_raw, 16);
    assert_eq!(large_stereo.len(), 4); // 2 frames * 2 channels

    // 7. Non-finite values: NaNs, +Infs, -Infs
    let toxic_raw = vec![
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1000.0,
        -1000.0,
        0.5,
    ];
    let sanitized = normalize_to_stereo(&toxic_raw, 3);
    for &s in &sanitized {
        assert!(s.is_finite(), "Sanitized sample was not finite: {}", s);
        assert!(
            (-1.0..=1.0).contains(&s),
            "Sanitized sample out of bounds: {}",
            s
        );
    }
}

// ============================================================================
// 3. SFX MIXER STRESS & VOICE STEALING TESTS
// ============================================================================

#[test]
fn test_sfx_mixer_150_concurrent_triggers_voice_stealing() {
    let mut mixer = SfxMixer::new(); // 32 polyphony capacity
    let sound = Arc::new(AudioBuffer::generate_sine(440.0, 50.0, 44100, 0.8));

    // Fire 150 sounds across different pans and volumes
    for i in 0..150 {
        let pan = ((i % 21) as f32 - 10.0) / 10.0; // Panning from -1.0 to 1.0
        let volume = 0.5 + ((i % 10) as f32) * 0.1;
        mixer.play_sound(Arc::clone(&sound), volume, pan, 44100);

        // Active voice count must never exceed 32
        assert!(
            mixer.active_voice_count() <= 32,
            "Active voices {} exceeded polyphony limit 32 at trigger {}",
            mixer.active_voice_count(),
            i
        );
    }

    assert_eq!(mixer.active_voice_count(), 32);

    // Render 5,000 frames: verify all output samples are finite and bounded
    let mut block = vec![0.0f32; 1024 * 2];
    for _ in 0..5 {
        mixer.render_block(&mut block);
        for &s in &block {
            assert!(s.is_finite(), "Mixer rendered non-finite sample");
        }
    }
}

#[test]
fn test_sfx_mixer_soft_clip_superposition_stress() {
    let mut mixer = SfxMixer::new();
    let max_amp_sound = Arc::new(AudioBuffer::generate_sine(100.0, 100.0, 44100, 1.0));

    // Play 32 voices of 1.0 amplitude at 1.0 volume center panned
    for _ in 0..32 {
        mixer.play_sound(Arc::clone(&max_amp_sound), 1.0, 0.0, 44100);
    }

    // Render raw mixed samples
    for _ in 0..100 {
        let (raw_l, raw_r) = mixer.render_frame();
        // The raw sum could exceed 1.0 (e.g. up to 32.0)
        let clipped_l = soft_clip(raw_l);
        let clipped_r = soft_clip(raw_r);
        let cubic_l = cubic_soft_clip(raw_l);
        let cubic_r = cubic_soft_clip(raw_r);

        assert!(
            (-1.0..=1.0).contains(&clipped_l),
            "soft_clip Left {} out of [-1.0, 1.0]",
            clipped_l
        );
        assert!(
            (-1.0..=1.0).contains(&clipped_r),
            "soft_clip Right {} out of [-1.0, 1.0]",
            clipped_r
        );
        assert!(
            (-1.0..=1.0).contains(&cubic_l),
            "cubic_soft_clip Left {} out of [-1.0, 1.0]",
            cubic_l
        );
        assert!(
            (-1.0..=1.0).contains(&cubic_r),
            "cubic_soft_clip Right {} out of [-1.0, 1.0]",
            cubic_r
        );
    }
}

#[test]
fn test_sfx_mixer_polyphony_bounds_and_clear() {
    // 1. Capacity 1 mixer
    let mut mixer_1 = SfxMixer::with_polyphony(1);
    let sound = Arc::new(AudioBuffer::generate_sine(440.0, 100.0, 44100, 0.5));

    mixer_1.play_sound(Arc::clone(&sound), 1.0, 0.0, 44100);
    assert_eq!(mixer_1.active_voice_count(), 1);

    mixer_1.play_sound(Arc::clone(&sound), 1.0, 0.0, 44100);
    assert_eq!(mixer_1.active_voice_count(), 1); // Stolen

    // 2. Clear mid-render
    mixer_1.clear();
    assert_eq!(mixer_1.active_voice_count(), 0);
    let (l, r) = mixer_1.render_frame();
    assert_eq!(l, 0.0);
    assert_eq!(r, 0.0);

    // 3. Large polyphony (512 voices)
    let mut mixer_large = SfxMixer::with_polyphony(512);
    for _ in 0..600 {
        mixer_large.play_sound(Arc::clone(&sound), 0.1, 0.0, 44100);
    }
    assert_eq!(mixer_large.active_voice_count(), 512);
}

// ============================================================================
// 4. AUDIO ENGINE COMMAND BURST & CONCURRENCY STRESS TESTS
// ============================================================================

#[test]
fn test_audio_engine_2000_command_burst_saturation() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.5));
    let hitsound = Arc::new(AudioBuffer::generate_sine(880.0, 30.0, 44100, 0.8));

    engine.load_song(Arc::clone(&song));
    engine.register_hitsound(1, Arc::clone(&hitsound));

    // Rapid burst of 2,000 commands
    for i in 0..2000 {
        match i % 10 {
            0 => engine.play(),
            1 => engine.pause(),
            2 => engine.seek((i as f64) * 0.5),
            3 => engine.set_song_volume(0.5 + (i % 5) as f32 * 0.1),
            4 => engine.set_sfx_volume(0.8),
            5 => engine.set_master_volume(1.0),
            6 => engine.set_playback_rate(0.8 + (i % 10) as f64 * 0.1),
            7 => engine.play_hitsound(1),
            8 => engine.play_hitsound_ext(1, 0.7, -0.3),
            9 => engine.set_offsets(10.0, -5.0, 12.0),
            _ => unreachable!(),
        }
    }

    // Step to drain queue deterministically
    engine.step_headless(100.0);
    assert!(!engine.current_time_ms().is_nan());
}

#[test]
fn test_audio_engine_multithreaded_concurrent_command_spam() {
    let engine = AudioEngine::new_headless();
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 2000.0, 44100, 0.5));
    let hitsound = Arc::new(AudioBuffer::generate_sine(880.0, 20.0, 44100, 0.8));

    engine.load_song(song);
    engine.register_hitsound(1, hitsound);

    let (tx, rx) = std::sync::mpsc::channel::<AudioCommand>();
    let stop_signal = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::new();

    // Spawn 4 worker threads spamming commands to channel
    for t_idx in 0..4 {
        let tx_clone = tx.clone();
        let stop_clone = Arc::clone(&stop_signal);

        let handle = thread::spawn(move || {
            let mut iter = 0;
            while !stop_clone.load(Ordering::Relaxed) && iter < 500 {
                let cmd = match (t_idx + iter) % 5 {
                    0 => AudioCommand::Play,
                    1 => AudioCommand::Pause,
                    2 => AudioCommand::SeekMs((iter % 500) as f64),
                    3 => AudioCommand::PlayHitsound {
                        sound_id: 1,
                        volume: 0.8,
                        pan: 0.0,
                    },
                    4 => AudioCommand::SetPlaybackSpeed(1.0 + (iter % 5) as f64 * 0.1),
                    _ => AudioCommand::Play,
                };
                let _ = tx_clone.send(cmd);
                iter += 1;
            }
        });
        handles.push(handle);
    }
    drop(tx); // Close original sender

    // Main thread receives commands and feeds into engine while stepping
    let mut received_count = 0;
    while let Ok(cmd) = rx.try_recv() {
        match cmd {
            AudioCommand::Play => engine.play(),
            AudioCommand::Pause => engine.pause(),
            AudioCommand::SeekMs(ms) => engine.seek(ms),
            AudioCommand::PlayHitsound {
                sound_id,
                volume,
                pan,
            } => engine.play_hitsound_ext(sound_id, volume, pan),
            AudioCommand::SetPlaybackSpeed(s) => engine.set_playback_rate(s),
            _ => {}
        }
        received_count += 1;
        if received_count % 50 == 0 {
            engine.step_headless(10.0);
        }
    }

    stop_signal.store(true, Ordering::Relaxed);

    for h in handles {
        h.join().expect("Worker thread panicked during command spam");
    }

    // Drain any remaining messages
    while let Ok(cmd) = rx.try_recv() {
        match cmd {
            AudioCommand::Play => engine.play(),
            AudioCommand::Pause => engine.pause(),
            AudioCommand::SeekMs(ms) => engine.seek(ms),
            AudioCommand::PlayHitsound {
                sound_id,
                volume,
                pan,
            } => engine.play_hitsound_ext(sound_id, volume, pan),
            AudioCommand::SetPlaybackSpeed(s) => engine.set_playback_rate(s),
            _ => {}
        }
    }

    // Final drain step
    engine.step_headless(50.0);
    assert!(engine.current_time_ms() >= 0.0);
}

// ============================================================================
// 5. HEADLESS ENGINE FULL SONG WORKFLOW SIMULATION
// ============================================================================

#[test]
fn test_audio_engine_full_song_workflow_simulation() {
    let engine = AudioEngine::new_headless();
    let sample_rate = 44100;
    let song_duration_ms = 3000.0; // 3 seconds

    // 1. Create and load synthetic 3-second song
    let song = Arc::new(AudioBuffer::generate_sine(
        440.0,
        song_duration_ms,
        sample_rate,
        0.7,
    ));
    engine.load_song(Arc::clone(&song));

    // 2. Register hitsounds
    let hitsound_perfect = Arc::new(AudioBuffer::generate_sine(1200.0, 40.0, sample_rate, 0.9));
    let hitsound_great = Arc::new(AudioBuffer::generate_sine(800.0, 40.0, sample_rate, 0.7));
    engine.register_hitsound(101, hitsound_perfect);
    engine.register_hitsound(102, hitsound_great);

    // 3. Start playback
    engine.play();
    assert!(engine.is_playing());

    // 4. Step 3,000ms in 50ms increments (60 steps)
    let step_ms = 50.0;
    let total_steps = 60;
    let mut hitsound_count = 0;

    for step in 0..total_steps {
        // Trigger hitsounds every 250ms (every 5 steps)
        if step % 5 == 0 {
            let sound_id = if step % 2 == 0 { 101 } else { 102 };
            let pan = if step % 2 == 0 { -0.5 } else { 0.5 };
            engine.play_hitsound_ext(sound_id, 0.8, pan);
            hitsound_count += 1;
        }

        engine.step_headless(step_ms);
        let current_t = engine.current_time_ms();
        assert!(
            current_t >= 0.0,
            "Current time {} was negative at step {}",
            current_t,
            step
        );
    }

    assert_eq!(hitsound_count, 12);
    let final_time = engine.current_time_ms();
    assert!(
        (final_time - song_duration_ms).abs() < 100.0,
        "Final time {} deviated from song duration {}",
        final_time,
        song_duration_ms
    );

    // 5. Verify auto-pause at end of song
    engine.step_headless(100.0);
    assert!(!engine.is_playing(), "Engine should auto-pause at end of song");

    // 6. Test backward seek to 1,000ms
    engine.seek(1000.0);
    engine.play();
    assert!(engine.is_playing());
    engine.step_headless(500.0);
    let time_after_seek = engine.current_time_ms();
    assert!(
        (time_after_seek - 1500.0).abs() < 50.0,
        "Time after seek {} expected near 1500ms",
        time_after_seek
    );
}

#[test]
fn test_audio_engine_playback_speed_desync_defect_demonstration() {
    // This test empirically proves whether AudioEngine / AudioClock advances
    // by scaled song time or unscaled output buffer duration when playback_rate != 1.0.
    let engine = AudioEngine::new_headless();
    let sample_rate = 44100;
    let song = Arc::new(AudioBuffer::generate_sine(440.0, 4000.0, sample_rate, 0.5));
    engine.load_song(song);

    // Set playback speed to 2.0x
    engine.set_playback_rate(2.0);
    engine.play();

    // Step 500ms of output buffer rendering
    // In 500ms of output at 2.0x speed, 1000ms of song audio was rendered.
    engine.step_headless(500.0);

    let reported_time_ms = engine.current_time_ms();
    assert!(
        (reported_time_ms - 1000.0).abs() < 10.0,
        "AudioEngine clock desynced at 2.0x speed: got {} ms, expected ~1000.0 ms",
        reported_time_ms
    );
}
