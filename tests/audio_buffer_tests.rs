//! Comprehensive unit and integration tests for `src/audio/buffer.rs`.

use std::sync::Arc;
use emmg::audio::buffer::{AudioBuffer, AudioBufferError};

#[test]
fn test_audio_buffer_creation_and_properties() {
    let samples = vec![0.1, -0.1, 0.2, -0.2, 0.3, -0.3];
    let buffer = AudioBuffer::new(samples.clone(), 44100).expect("Failed to create buffer");

    assert_eq!(buffer.sample_rate(), 44100);
    assert_eq!(buffer.channels(), 2);
    assert_eq!(buffer.total_samples(), 6);
    assert_eq!(buffer.total_frames(), 3);
    assert!((buffer.duration_secs() - 3.0 / 44100.0).abs() < 1e-6);
    assert!((buffer.duration_ms() - (3.0 * 1000.0 / 44100.0)).abs() < 1e-4);
    assert_eq!(buffer.samples(), &[0.1, -0.1, 0.2, -0.2, 0.3, -0.3]);

    let arc = buffer.samples_arc();
    assert_eq!(arc.len(), 6);
}

#[test]
fn test_audio_buffer_from_mono() {
    let mono = vec![0.5, -0.5, 0.25];
    let buffer = AudioBuffer::from_mono(&mono, 48000).expect("from_mono failed");
    assert_eq!(buffer.channels(), 2);
    assert_eq!(buffer.total_frames(), 3);
    assert_eq!(buffer.samples(), &[0.5, 0.5, -0.5, -0.5, 0.25, 0.25]);
}

#[test]
fn test_audio_buffer_from_arc() {
    let raw: Arc<[f32]> = vec![0.0, 0.0, 0.5, 0.5].into();
    let buffer = AudioBuffer::from_arc(raw, 44100).expect("from_arc failed");
    assert_eq!(buffer.total_frames(), 2);
}

#[test]
fn test_audio_buffer_empty_and_zero_duration() {
    let empty = AudioBuffer::empty(44100);
    assert_eq!(empty.total_frames(), 0);
    assert_eq!(empty.duration_ms(), 0.0);
    assert!(empty.samples().is_empty());
    assert_eq!(empty.compute_waveform_peaks(10), Vec::<(f32, f32)>::new());
    assert_eq!(empty.compute_rms_peaks(10), Vec::<f32>::new());
}

#[test]
fn test_audio_buffer_sine_and_silence_generation() {
    let sine = AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.8);
    assert_eq!(sine.total_frames(), 44100);
    assert!((sine.duration_ms() - 1000.0).abs() < 1e-4);

    let silence = AudioBuffer::generate_silence(500.0, 48000);
    assert_eq!(silence.total_frames(), 24000);
    assert!((silence.duration_ms() - 500.0).abs() < 1e-4);
    assert!(silence.samples().iter().all(|&s| s == 0.0));
}

#[test]
fn test_audio_buffer_frame_ms_conversions() {
    let buffer = AudioBuffer::generate_silence(1000.0, 44100);
    assert_eq!(buffer.ms_to_frame(0.0), 0);
    assert_eq!(buffer.ms_to_frame(500.0), 22050);
    assert_eq!(buffer.ms_to_frame(1000.0), 44100);
    assert_eq!(buffer.ms_to_frame(1500.0), 44100); // clamped to total_frames

    assert!((buffer.frame_to_ms(0) - 0.0).abs() < 1e-6);
    assert!((buffer.frame_to_ms(22050) - 500.0).abs() < 1e-4);
    assert!((buffer.frame_to_ms(44100) - 1000.0).abs() < 1e-4);
}

#[test]
fn test_audio_buffer_sub_sample_interpolation() {
    let samples = vec![0.0, 0.0, 1.0, 1.0, 0.0, 0.0];
    let buffer = AudioBuffer::new(samples, 1000).expect("failed"); // 1 frame per ms (1000 Hz)

    // Frame 0: [0, 0], Frame 1: [1, 1], Frame 2: [0, 0]
    let frame_exact = buffer.get_frame(1).unwrap();
    assert_eq!(frame_exact, [1.0, 1.0]);

    // Sub-frame at frame 0.5 (ms 0.5) -> linear interpolation gives 0.5
    let interpolated = buffer.sample_at_ms_interpolated(0.5).unwrap();
    assert!((interpolated[0] - 0.5).abs() < 1e-4);
    assert!((interpolated[1] - 0.5).abs() < 1e-4);

    let (fl, fr) = buffer.get_frame_interpolated(0.5);
    assert!((fl - 0.5).abs() < 1e-4);
    assert!((fr - 0.5).abs() < 1e-4);

    // Out of bounds queries return None / (0,0)
    assert!(buffer.sample_at_ms_interpolated(-1.0).is_none());
    assert!(buffer.sample_at_ms_interpolated(10.0).is_none());
    assert_eq!(buffer.get_frame_interpolated(-1.0), (0.0, 0.0));
    assert_eq!(buffer.get_frame_interpolated(10.0), (0.0, 0.0));
}

#[test]
fn test_audio_buffer_slicing() {
    let sine = AudioBuffer::generate_sine(440.0, 2000.0, 44100, 0.8);
    // Slice frames 44100..88200 (1 second slice)
    let slice_f = sine.slice_frames(44100, 44100).expect("slice_frames failed");
    assert_eq!(slice_f.total_frames(), 44100);
    assert!((slice_f.duration_ms() - 1000.0).abs() < 1e-4);

    // Slice ms 500..1500ms
    let slice_m = sine.slice_ms(500.0, 1500.0).expect("slice_ms failed");
    assert_eq!(slice_m.total_frames(), 44100);
    assert!((slice_m.duration_ms() - 1000.0).abs() < 1e-4);

    // Interleaved slice
    let raw_slice = sine.get_interleaved_slice(0, 100).expect("get_interleaved_slice failed");
    assert_eq!(raw_slice.len(), 200);

    // Slicing out of bounds errors
    assert!(matches!(
        sine.slice_frames(80000, 20000).unwrap_err(),
        AudioBufferError::SliceOutOfBounds { .. }
    ));
    assert!(matches!(
        sine.slice_ms(1500.0, 500.0).unwrap_err(),
        AudioBufferError::InvalidTimeRange { .. }
    ));
}

#[test]
fn test_audio_buffer_waveform_bins_and_rms_energy() {
    let sine = AudioBuffer::generate_sine(440.0, 1000.0, 44100, 0.8);
    let waveform_bins = sine.compute_waveform_bins(100);

    assert_eq!(waveform_bins.bins.len(), 100);
    assert!((waveform_bins.bin_duration_ms - 10.0).abs() < 1e-4);
    assert!((waveform_bins.total_duration_ms - 1000.0).abs() < 1e-4);

    for bin in &waveform_bins.bins {
        assert!(bin.min_l <= 0.0);
        assert!(bin.max_l >= 0.0);
        assert!(bin.peak <= 0.81);
        assert!(bin.rms > 0.4 && bin.rms < 0.7);
    }

    let waveform_by_res = sine.compute_waveform_by_resolution(5.0); // 5ms per bin -> 200 bins
    assert_eq!(waveform_by_res.bins.len(), 200);

    let peaks = sine.compute_waveform_peaks(20);
    assert_eq!(peaks.len(), 20);

    let rms = sine.compute_rms_peaks(20);
    assert_eq!(rms.len(), 20);
}

#[test]
fn test_audio_buffer_error_conditions_and_sanitization() {
    // Odd sample length
    let err = AudioBuffer::new(vec![0.1, 0.2, 0.3], 44100).unwrap_err();
    assert!(matches!(err, AudioBufferError::InvalidSampleLength { .. }));

    // Zero sample rate
    let err = AudioBuffer::new(vec![0.1, 0.2], 0).unwrap_err();
    assert!(matches!(err, AudioBufferError::InvalidSampleRate(0)));

    // NaN / Inf sanitization
    let buffer = AudioBuffer::new(vec![f32::NAN, f32::INFINITY, -5.0, 5.0], 44100).unwrap();
    assert_eq!(buffer.samples(), &[0.0, 0.0, -1.0, 1.0]);
}
