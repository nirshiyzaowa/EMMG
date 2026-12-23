//! Integration tests for normal-path audio decoding using pre-generated fixture files
//! (FLAC stereo/mono, MP3 stereo, OGG Vorbis stereo) and downstream `AudioBuffer` integration.

use std::path::PathBuf;

use emmg::audio::decoders::flac::FlacDecoder;
use emmg::audio::decoders::mp3::Mp3Decoder;
use emmg::audio::decoders::ogg::OggDecoder;
use emmg::audio::{AudioBuffer, AudioDecoder, AudioDecoderDispatcher, AudioFormat, DecodedAudio};

const EXPECTED_SAMPLE_RATE: u32 = 44100;
const EXPECTED_NORMALIZED_CHANNELS: u16 = 2;
// Fixtures were generated with FFmpeg's default sine level (-18 dBFS, amplitude 0.125),
// yielding RMS ~0.088 (mono FLAC), ~0.0625 (stereo FLAC), ~0.058 (OGG), and ~0.047 (MP3 with padding).
const MIN_SIGNAL_RMS: f32 = 0.04;

/// Resolves the absolute path to an audio fixture file inside `tests/fixtures/`.
fn fixture_path(filename: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(filename)
}

/// Computes the root-mean-square energy across all interleaved samples.
fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Verifies core invariants on a decoded audio stream:
/// format, sample rate, channel normalization, duration bounds, sample finiteness/range, and RMS energy.
fn assert_decoded_invariants(
    decoded: &DecodedAudio,
    expected_format: AudioFormat,
    expected_source_channels: u16,
    min_duration_ms: f64,
    max_duration_ms: f64,
) {
    assert_eq!(decoded.format, expected_format);
    assert_eq!(decoded.sample_rate, EXPECTED_SAMPLE_RATE);
    assert_eq!(decoded.channels, EXPECTED_NORMALIZED_CHANNELS);
    assert_eq!(decoded.source_channels, expected_source_channels);

    assert!(
        !decoded.samples.is_empty(),
        "decoded sample buffer must not be empty"
    );
    assert_eq!(
        decoded.samples.len() % 2,
        0,
        "interleaved stereo samples must have even length"
    );
    assert_eq!(decoded.total_frames() * 2, decoded.samples.len());

    let duration_ms = decoded.duration_ms();
    assert!(
        (min_duration_ms..=max_duration_ms).contains(&duration_ms),
        "decoded duration {duration_ms:.3}ms outside expected range [{min_duration_ms:.1}ms, {max_duration_ms:.1}ms]"
    );

    for (idx, &sample) in decoded.samples.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "non-finite sample {sample} at index {idx}"
        );
        assert!(
            (-1.0..=1.0).contains(&sample),
            "sample {sample} at index {idx} out of normalized [-1.0, 1.0] range"
        );
    }

    let rms = compute_rms(&decoded.samples);
    assert!(
        rms > MIN_SIGNAL_RMS,
        "decoded RMS {rms:.4} is too low (expected > {MIN_SIGNAL_RMS}, indicates silence or corrupted decode)"
    );
}

/// Verifies `AudioBuffer::from_decoded` metadata, frame/time seeking, linear interpolation,
/// time-based slicing, and waveform RMS/peak bin generation.
fn assert_audio_buffer_integration(decoded: DecodedAudio) {
    let expected_frames = decoded.total_frames();
    let expected_duration_ms = decoded.duration_ms();
    let expected_sample_rate = decoded.sample_rate;

    let buffer = AudioBuffer::from_decoded(decoded)
        .expect("AudioBuffer::from_decoded should succeed for valid decoded audio");

    // Verify buffer metadata matches decoded stream
    assert_eq!(buffer.sample_rate(), expected_sample_rate);
    assert_eq!(buffer.channels(), EXPECTED_NORMALIZED_CHANNELS);
    assert_eq!(buffer.total_frames(), expected_frames);
    assert_eq!(buffer.total_samples(), expected_frames * 2);
    assert!(
        (buffer.duration_ms() - expected_duration_ms).abs() < 1e-6,
        "buffer duration {:.6}ms does not match decoded duration {:.6}ms",
        buffer.duration_ms(),
        expected_duration_ms
    );

    // Verify seeking and frame/ms round-trip at midpoint (50ms)
    let mid_ms = 50.0;
    let mid_frame = buffer.ms_to_frame(mid_ms);
    assert!(mid_frame > 0 && mid_frame + 1 < buffer.total_frames());
    let roundtrip_ms = buffer.frame_to_ms(mid_frame);
    assert!(
        (roundtrip_ms - mid_ms).abs() < 0.1,
        "frame_to_ms(ms_to_frame(50.0)) = {roundtrip_ms:.4}ms drifted from 50.0ms"
    );

    // Verify exact frame lookup and out-of-bounds handling
    let f0 = buffer
        .get_frame(mid_frame)
        .expect("mid_frame must be in bounds");
    let f1 = buffer
        .get_frame(mid_frame + 1)
        .expect("mid_frame + 1 must be in bounds");
    assert!(f0.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(f1.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert_eq!(buffer.get_frame(buffer.total_frames()), None);

    // Verify sub-frame linear interpolation by frame index
    let (interp_l, interp_r) = buffer.get_frame_interpolated(mid_frame as f64 + 0.5);
    let expected_l = (f0[0] + f1[0]) * 0.5;
    let expected_r = (f0[1] + f1[1]) * 0.5;
    assert!(
        (interp_l - expected_l).abs() < 1e-5,
        "interpolated left {interp_l} != expected {expected_l}"
    );
    assert!(
        (interp_r - expected_r).abs() < 1e-5,
        "interpolated right {interp_r} != expected {expected_r}"
    );

    // Verify millisecond-based linear interpolation and out-of-bounds returns None
    let sample_mid = buffer
        .sample_at_ms_interpolated(50.25)
        .expect("50.25ms must be within buffer duration");
    assert!(sample_mid
        .iter()
        .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert_eq!(buffer.sample_at_ms_interpolated(-1.0), None);
    assert_eq!(
        buffer.sample_at_ms_interpolated(buffer.duration_ms() + 10.0),
        None
    );

    // Verify time-based slicing preserves audio energy (30..80ms clears MP3 encoder delay
    // while staying inside the 100ms duration of all formats)
    let slice = buffer
        .slice_ms(30.0, 80.0)
        .expect("slice_ms(30.0, 80.0) should succeed");
    assert!(
        (slice.duration_ms() - 50.0).abs() < 1.0,
        "sliced duration {:.3}ms should be ~50ms",
        slice.duration_ms()
    );
    let slice_rms = compute_rms(slice.samples());
    assert!(
        slice_rms > MIN_SIGNAL_RMS,
        "sliced region RMS {slice_rms:.4} must exceed {MIN_SIGNAL_RMS}"
    );

    // Verify waveform bin generation (peak + RMS envelope)
    let waveform = buffer.compute_waveform_bins(10);
    assert_eq!(waveform.bins.len(), 10);
    assert_eq!(waveform.sample_rate, expected_sample_rate);
    assert!((waveform.total_duration_ms - buffer.duration_ms()).abs() < 1e-6);
    assert!(waveform.bin_duration_ms > 0.0);

    let mut max_bin_rms = 0.0f32;
    for bin in &waveform.bins {
        assert!(bin.min_l.is_finite() && bin.max_l.is_finite() && bin.min_l <= bin.max_l);
        assert!(bin.min_r.is_finite() && bin.max_r.is_finite() && bin.min_r <= bin.max_r);
        assert!(bin.rms_l.is_finite() && (0.0..=1.0).contains(&bin.rms_l));
        assert!(bin.rms_r.is_finite() && (0.0..=1.0).contains(&bin.rms_r));
        assert!(bin.peak.is_finite() && (0.0..=1.0).contains(&bin.peak));
        assert!(bin.rms.is_finite() && (0.0..=1.0).contains(&bin.rms));
        assert!(
            bin.peak + 1e-5 >= bin.rms,
            "waveform peak {} must be >= rms {}",
            bin.peak,
            bin.rms
        );
        if bin.rms > max_bin_rms {
            max_bin_rms = bin.rms;
        }
    }
    assert!(
        max_bin_rms > MIN_SIGNAL_RMS,
        "waveform bins max RMS {max_bin_rms:.4} must exceed {MIN_SIGNAL_RMS}"
    );

    // Verify frequency-based RMS and peak helpers
    let rms_peaks = buffer.compute_rms_peaks(100);
    assert!(!rms_peaks.is_empty());
    assert!(rms_peaks
        .iter()
        .all(|r| r.is_finite() && (0.0..=1.0).contains(r)));
    assert!(
        rms_peaks.iter().copied().fold(0.0f32, f32::max) > MIN_SIGNAL_RMS,
        "compute_rms_peaks must capture sine energy"
    );

    let waveform_peaks = buffer.compute_waveform_peaks(100);
    assert_eq!(waveform_peaks.len(), rms_peaks.len());
    for &(min_v, max_v) in &waveform_peaks {
        assert!(min_v.is_finite() && max_v.is_finite() && min_v <= max_v);
        assert!((-1.0..=1.0).contains(&min_v) && (-1.0..=1.0).contains(&max_v));
    }
}

#[test]
fn test_flac_stereo_direct_and_dispatcher() {
    let path = fixture_path("sine_440hz_stereo.flac");
    let bytes = std::fs::read(&path).expect("failed to read stereo FLAC fixture");

    let decoder = FlacDecoder;
    assert_eq!(decoder.format(), AudioFormat::Flac);

    let direct = decoder
        .decode_bytes(&bytes)
        .expect("FlacDecoder::decode_bytes should decode stereo FLAC fixture");
    let dispatched = AudioDecoderDispatcher::decode_file(&path)
        .expect("AudioDecoderDispatcher::decode_file should decode stereo FLAC fixture");

    // Tight duration bounds for lossless FLAC (~100ms)
    assert_decoded_invariants(&direct, AudioFormat::Flac, 2, 99.0, 101.0);
    assert_decoded_invariants(&dispatched, AudioFormat::Flac, 2, 99.0, 101.0);
    assert_eq!(
        direct, dispatched,
        "direct decode_bytes and dispatcher decode_file must produce identical output"
    );
}

#[test]
fn test_flac_mono_direct_and_dispatcher_stereo_expansion() {
    let path = fixture_path("sine_440hz_mono.flac");
    let bytes = std::fs::read(&path).expect("failed to read mono FLAC fixture");

    let decoder = FlacDecoder;
    assert_eq!(decoder.format(), AudioFormat::Flac);

    let direct = decoder
        .decode_bytes(&bytes)
        .expect("FlacDecoder::decode_bytes should decode mono FLAC fixture");
    let dispatched = AudioDecoderDispatcher::decode_file(&path)
        .expect("AudioDecoderDispatcher::decode_file should decode mono FLAC fixture");

    // Tight duration bounds for lossless FLAC (~100ms)
    assert_decoded_invariants(&direct, AudioFormat::Flac, 1, 99.0, 101.0);
    assert_decoded_invariants(&dispatched, AudioFormat::Flac, 1, 99.0, 101.0);
    assert_eq!(direct, dispatched);

    // Verify mono-to-stereo expansion duplicated left == right for every frame
    for (frame_idx, frame) in direct.samples.chunks_exact(2).enumerate() {
        assert_eq!(
            frame[0], frame[1],
            "mono FLAC expansion mismatch at frame {frame_idx}: L={} != R={}",
            frame[0], frame[1]
        );
    }
}

#[test]
fn test_mp3_stereo_direct_and_dispatcher() {
    let path = fixture_path("sine_440hz_stereo.mp3");
    let bytes = std::fs::read(&path).expect("failed to read stereo MP3 fixture");

    let decoder = Mp3Decoder;
    assert_eq!(decoder.format(), AudioFormat::Mp3);

    let direct = decoder
        .decode_bytes(&bytes)
        .expect("Mp3Decoder::decode_bytes should decode stereo MP3 fixture");
    let dispatched = AudioDecoderDispatcher::decode_file(&path)
        .expect("AudioDecoderDispatcher::decode_file should decode stereo MP3 fixture");

    // Allow MP3 frame padding and encoder delay margin around 100ms
    assert_decoded_invariants(&direct, AudioFormat::Mp3, 2, 80.0, 180.0);
    assert_decoded_invariants(&dispatched, AudioFormat::Mp3, 2, 80.0, 180.0);
    assert_eq!(direct, dispatched);
}

#[test]
fn test_ogg_stereo_direct_and_dispatcher() {
    let path = fixture_path("sine_440hz_stereo.ogg");
    let bytes = std::fs::read(&path).expect("failed to read stereo OGG fixture");

    let decoder = OggDecoder;
    assert_eq!(decoder.format(), AudioFormat::Ogg);

    let direct = decoder
        .decode_bytes(&bytes)
        .expect("OggDecoder::decode_bytes should decode stereo OGG fixture");
    let dispatched = AudioDecoderDispatcher::decode_file(&path)
        .expect("AudioDecoderDispatcher::decode_file should decode stereo OGG fixture");

    // Allow Vorbis framing margin around 100ms
    assert_decoded_invariants(&direct, AudioFormat::Ogg, 2, 85.0, 130.0);
    assert_decoded_invariants(&dispatched, AudioFormat::Ogg, 2, 85.0, 130.0);
    assert_eq!(direct, dispatched);
}

#[test]
fn test_flac_stereo_audio_buffer_integration() {
    let decoded = AudioDecoderDispatcher::decode_file(fixture_path("sine_440hz_stereo.flac"))
        .expect("failed to decode stereo FLAC fixture");
    assert_audio_buffer_integration(decoded);
}

#[test]
fn test_flac_mono_audio_buffer_integration() {
    let decoded = AudioDecoderDispatcher::decode_file(fixture_path("sine_440hz_mono.flac"))
        .expect("failed to decode mono FLAC fixture");
    assert_audio_buffer_integration(decoded);
}

#[test]
fn test_mp3_stereo_audio_buffer_integration() {
    let decoded = AudioDecoderDispatcher::decode_file(fixture_path("sine_440hz_stereo.mp3"))
        .expect("failed to decode stereo MP3 fixture");
    assert_audio_buffer_integration(decoded);
}

#[test]
fn test_ogg_stereo_audio_buffer_integration() {
    let decoded = AudioDecoderDispatcher::decode_file(fixture_path("sine_440hz_stereo.ogg"))
        .expect("failed to decode stereo OGG fixture");
    assert_audio_buffer_integration(decoded);
}
