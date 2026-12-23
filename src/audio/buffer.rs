//! In-memory stereo f32 PCM audio buffer, frame indexing, sub-frame interpolation,
//! time-based slicing, and waveform RMS/peak envelope analysis.

use std::sync::Arc;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::decoders::DecodedAudio;

/// Error types for AudioBuffer creation, validation, and slicing.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum AudioBufferError {
    #[error("Invalid sample rate: {0} Hz (must be > 0)")]
    InvalidSampleRate(u32),

    #[error("Invalid sample count: {len} samples is not divisible by channel count {channels}")]
    InvalidSampleLength { len: usize, channels: u16 },

    #[error("Unsupported channel count: {0} (strictly 2 stereo channels supported)")]
    UnsupportedChannelCount(u16),

    #[error("Slice frame range out of bounds: start frame {start} + count {count} exceeds total frames {total}")]
    SliceOutOfBounds {
        start: usize,
        count: usize,
        total: usize,
    },

    #[error("Invalid time slice range: start_ms {start_ms:.2}ms > end_ms {end_ms:.2}ms")]
    InvalidTimeRange { start_ms: f64, end_ms: f64 },
}

/// A single time bucket of waveform peak and RMS energy data for timeline visualization.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaveformBin {
    /// Minimum sample amplitude in left channel [-1.0, 1.0]
    pub min_l: f32,
    /// Maximum sample amplitude in left channel [-1.0, 1.0]
    pub max_l: f32,
    /// RMS energy in left channel [0.0, 1.0]
    pub rms_l: f32,
    /// Minimum sample amplitude in right channel [-1.0, 1.0]
    pub min_r: f32,
    /// Maximum sample amplitude in right channel [-1.0, 1.0]
    pub max_r: f32,
    /// RMS energy in right channel [0.0, 1.0]
    pub rms_r: f32,
    /// Combined peak amplitude across both channels [0.0, 1.0]
    pub peak: f32,
    /// Combined RMS energy across both channels [0.0, 1.0]
    pub rms: f32,
}

/// Precomputed multi-bin waveform envelope data for an entire audio track or region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaveformData {
    /// Array of waveform bins chronologically ordered
    pub bins: Vec<WaveformBin>,
    /// Duration of each bin in milliseconds
    pub bin_duration_ms: f64,
    /// Total duration of the analyzed audio in milliseconds
    pub total_duration_ms: f64,
    /// Original audio sample rate in Hz
    pub sample_rate: u32,
}

/// In-memory decoded stereo f32 PCM audio buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    /// Interleaved stereo samples: [L0, R0, L1, R1, L2, R2, ...]
    samples: Arc<[f32]>,
    /// Sample rate in Hz (e.g. 44100, 48000)
    sample_rate: u32,
    /// Channel count (strictly 2 for stereo)
    channels: u16,
}

impl AudioBuffer {
    /// Creates a new `AudioBuffer` from interleaved stereo f32 samples.
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> Result<Self, AudioBufferError> {
        if sample_rate == 0 {
            return Err(AudioBufferError::InvalidSampleRate(sample_rate));
        }
        if !samples.len().is_multiple_of(2) {
            return Err(AudioBufferError::InvalidSampleLength {
                len: samples.len(),
                channels: 2,
            });
        }
        // Sanitize samples: clamp to [-1.0, 1.0] and replace non-finite values with 0.0
        let sanitized: Vec<f32> = samples
            .into_iter()
            .map(|s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 })
            .collect();

        Ok(Self {
            samples: sanitized.into(),
            sample_rate,
            channels: 2,
        })
    }

    /// Creates an `AudioBuffer` from an existing `Arc<[f32]>` slice.
    pub fn from_arc(samples: Arc<[f32]>, sample_rate: u32) -> Result<Self, AudioBufferError> {
        if sample_rate == 0 {
            return Err(AudioBufferError::InvalidSampleRate(sample_rate));
        }
        if !samples.len().is_multiple_of(2) {
            return Err(AudioBufferError::InvalidSampleLength {
                len: samples.len(),
                channels: 2,
            });
        }
        Ok(Self {
            samples,
            sample_rate,
            channels: 2,
        })
    }

    /// Creates an `AudioBuffer` from mono samples by duplicating left to right.
    pub fn from_mono(mono_samples: &[f32], sample_rate: u32) -> Result<Self, AudioBufferError> {
        if sample_rate == 0 {
            return Err(AudioBufferError::InvalidSampleRate(sample_rate));
        }
        let mut stereo = Vec::with_capacity(mono_samples.len() * 2);
        for &s in mono_samples {
            let sample = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
            stereo.push(sample);
            stereo.push(sample);
        }
        Ok(Self {
            samples: stereo.into(),
            sample_rate,
            channels: 2,
        })
    }

    /// Creates an `AudioBuffer` from a decoded audio stream.
    pub fn from_decoded(decoded: DecodedAudio) -> Result<Self, AudioBufferError> {
        Self::new(decoded.samples, decoded.sample_rate)
    }

    /// Creates an empty stereo buffer.
    pub fn empty(sample_rate: u32) -> Self {
        Self {
            samples: Arc::new([]),
            sample_rate: if sample_rate > 0 { sample_rate } else { 44100 },
            channels: 2,
        }
    }

    /// Synthesizes a pure sine wave buffer (for testing and calibration).
    pub fn generate_sine(freq_hz: f64, duration_ms: f64, sample_rate: u32, amplitude: f32) -> Self {
        let rate = if sample_rate > 0 { sample_rate } else { 44100 };
        let total_frames = ((duration_ms.max(0.0) / 1000.0) * rate as f64).round() as usize;
        let mut samples = Vec::with_capacity(total_frames * 2);
        let amp = amplitude.clamp(0.0, 1.0);

        for i in 0..total_frames {
            let t = i as f64 / rate as f64;
            let val = (t * freq_hz * 2.0 * std::f64::consts::PI).sin() as f32 * amp;
            samples.push(val);
            samples.push(val);
        }

        Self {
            samples: samples.into(),
            sample_rate: rate,
            channels: 2,
        }
    }

    /// Synthesizes silence buffer of given duration.
    pub fn generate_silence(duration_ms: f64, sample_rate: u32) -> Self {
        let rate = if sample_rate > 0 { sample_rate } else { 44100 };
        let total_frames = ((duration_ms.max(0.0) / 1000.0) * rate as f64).round() as usize;
        let samples = vec![0.0f32; total_frames * 2];
        Self {
            samples: samples.into(),
            sample_rate: rate,
            channels: 2,
        }
    }

    // --- Property Getters ---

    /// Returns a reference to the raw interleaved stereo samples.
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Returns an `Arc<[f32]>` reference to share sample memory with O(1) overhead.
    pub fn samples_arc(&self) -> Arc<[f32]> {
        Arc::clone(&self.samples)
    }

    /// Returns the sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Returns the channel count (always 2 for stereo).
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Returns the total number of audio frames (samples / 2).
    pub fn total_frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// Returns the total number of individual float samples.
    pub fn total_samples(&self) -> usize {
        self.samples.len()
    }

    /// Returns the total audio duration in milliseconds.
    pub fn duration_ms(&self) -> f64 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        (self.total_frames() as f64 * 1000.0) / self.sample_rate as f64
    }

    /// Returns the total audio duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.total_frames() as f64 / self.sample_rate as f64
    }

    // --- Frame & Time Conversions ---

    /// Converts frame index to millisecond timestamp.
    pub fn frame_to_ms(&self, frame: usize) -> f64 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        (frame as f64 * 1000.0) / self.sample_rate as f64
    }

    /// Converts millisecond timestamp to closest frame index (clamped to `0..=total_frames`).
    pub fn ms_to_frame(&self, ms: f64) -> usize {
        if self.sample_rate == 0 || ms <= 0.0 {
            return 0;
        }
        let frame = ((ms / 1000.0) * self.sample_rate as f64).round() as usize;
        frame.min(self.total_frames())
    }

    /// Retrieves the stereo frame `[L, R]` at a specific frame index.
    pub fn get_frame(&self, frame: usize) -> Option<[f32; 2]> {
        let idx = frame * 2;
        if idx + 1 < self.samples.len() {
            Some([self.samples[idx], self.samples[idx + 1]])
        } else {
            None
        }
    }

    /// Linearly interpolated stereo sample lookup at fractional millisecond timestamp.
    pub fn sample_at_ms_interpolated(&self, ms: f64) -> Option<[f32; 2]> {
        if self.samples.is_empty() || ms < 0.0 {
            return None;
        }
        let exact_frame = (ms / 1000.0) * self.sample_rate as f64;
        let total = self.total_frames();
        if exact_frame >= total as f64 {
            return None;
        }
        let f0 = exact_frame.floor() as usize;
        let frac = (exact_frame - f0 as f64) as f32;
        let frame0 = self.get_frame(f0)?;
        let frame1 = self.get_frame(f0 + 1).unwrap_or(frame0);

        Some([
            frame0[0] * (1.0 - frac) + frame1[0] * frac,
            frame0[1] * (1.0 - frac) + frame1[1] * frac,
        ])
    }

    /// Retrieves linearly interpolated stereo sample pair at floating-point frame index.
    pub fn get_frame_interpolated(&self, frame: f64) -> (f32, f32) {
        if self.samples.is_empty() || frame < 0.0 {
            return (0.0, 0.0);
        }
        let total = self.total_frames();
        if frame >= total as f64 {
            return (0.0, 0.0);
        }
        let f0 = frame.floor() as usize;
        let f1 = (f0 + 1).min(total.saturating_sub(1));
        let frac = (frame - f0 as f64) as f32;

        let l0 = self.samples[f0 * 2];
        let r0 = self.samples[f0 * 2 + 1];
        let l1 = self.samples[f1 * 2];
        let r1 = self.samples[f1 * 2 + 1];

        (
            l0 * (1.0 - frac) + l1 * frac,
            r0 * (1.0 - frac) + r1 * frac,
        )
    }

    // --- Slicing ---

    /// Extracts a sub-buffer slice given frame boundaries.
    pub fn slice_frames(
        &self,
        start_frame: usize,
        frame_count: usize,
    ) -> Result<Self, AudioBufferError> {
        let total = self.total_frames();
        if start_frame + frame_count > total {
            return Err(AudioBufferError::SliceOutOfBounds {
                start: start_frame,
                count: frame_count,
                total,
            });
        }
        let sample_start = start_frame * 2;
        let sample_end = (start_frame + frame_count) * 2;
        let sliced_samples = self.samples[sample_start..sample_end].to_vec();

        Ok(Self {
            samples: sliced_samples.into(),
            sample_rate: self.sample_rate,
            channels: 2,
        })
    }

    /// Extracts a sub-buffer slice given millisecond timestamps (e.g. for preview loops).
    pub fn slice_ms(&self, start_ms: f64, end_ms: f64) -> Result<Self, AudioBufferError> {
        if start_ms > end_ms {
            return Err(AudioBufferError::InvalidTimeRange { start_ms, end_ms });
        }
        let start_frame = self.ms_to_frame(start_ms);
        let end_frame = self.ms_to_frame(end_ms);
        let frame_count = end_frame.saturating_sub(start_frame);
        self.slice_frames(start_frame, frame_count)
    }

    /// Returns a contiguous slice of interleaved samples `&[f32]` for direct output streaming.
    pub fn get_interleaved_slice(&self, start_frame: usize, frame_count: usize) -> Option<&[f32]> {
        let sample_start = start_frame * 2;
        let sample_end = (start_frame + frame_count) * 2;
        if sample_end <= self.samples.len() {
            Some(&self.samples[sample_start..sample_end])
        } else {
            None
        }
    }

    // --- Waveform Peak & RMS Computation Engine ---

    /// Computes $N$ waveform bins across the entire audio buffer for song visualization.
    pub fn compute_waveform_bins(&self, num_bins: usize) -> WaveformData {
        let total_frames = self.total_frames();
        if total_frames == 0 || num_bins == 0 {
            return WaveformData {
                bins: Vec::new(),
                bin_duration_ms: 0.0,
                total_duration_ms: self.duration_ms(),
                sample_rate: self.sample_rate,
            };
        }

        let bins_count = num_bins.min(total_frames);
        let mut bins = Vec::with_capacity(bins_count);
        let total_duration = self.duration_ms();
        let bin_duration_ms = total_duration / bins_count as f64;

        for bin_idx in 0..bins_count {
            let start_frame = bin_idx * total_frames / bins_count;
            let end_frame = ((bin_idx + 1) * total_frames / bins_count).max(start_frame + 1);

            let mut min_l = f32::INFINITY;
            let mut max_l = f32::NEG_INFINITY;
            let mut min_r = f32::INFINITY;
            let mut max_r = f32::NEG_INFINITY;
            let mut sum_sq_l = 0.0f64;
            let mut sum_sq_r = 0.0f64;
            let count = end_frame - start_frame;

            for f in start_frame..end_frame {
                let s_l = self.samples[f * 2];
                let s_r = self.samples[f * 2 + 1];

                if s_l < min_l {
                    min_l = s_l;
                }
                if s_l > max_l {
                    max_l = s_l;
                }
                if s_r < min_r {
                    min_r = s_r;
                }
                if s_r > max_r {
                    max_r = s_r;
                }

                sum_sq_l += (s_l * s_l) as f64;
                sum_sq_r += (s_r * s_r) as f64;
            }

            let (min_l, max_l) = if count > 0 && min_l <= max_l {
                (min_l, max_l)
            } else {
                (0.0f32, 0.0f32)
            };
            let (min_r, max_r) = if count > 0 && min_r <= max_r {
                (min_r, max_r)
            } else {
                (0.0f32, 0.0f32)
            };

            let rms_l = if count > 0 {
                (sum_sq_l / count as f64).sqrt() as f32
            } else {
                0.0
            };
            let rms_r = if count > 0 {
                (sum_sq_r / count as f64).sqrt() as f32
            } else {
                0.0
            };
            let peak = min_l.abs().max(max_l.abs()).max(min_r.abs()).max(max_r.abs());
            let combined_rms = ((rms_l * rms_l + rms_r * rms_r) * 0.5).sqrt();

            bins.push(WaveformBin {
                min_l,
                max_l,
                rms_l,
                min_r,
                max_r,
                rms_r,
                peak,
                rms: combined_rms,
            });
        }

        WaveformData {
            bins,
            bin_duration_ms,
            total_duration_ms: total_duration,
            sample_rate: self.sample_rate,
        }
    }

    /// Computes waveform bins at a fixed time resolution (e.g. 5.0ms per bin) for timeline editor zoom.
    pub fn compute_waveform_by_resolution(&self, ms_per_bin: f64) -> WaveformData {
        let total_ms = self.duration_ms();
        if total_ms <= 0.0 || ms_per_bin <= 0.0 {
            return self.compute_waveform_bins(0);
        }
        let num_bins = (total_ms / ms_per_bin).ceil() as usize;
        self.compute_waveform_bins(num_bins)
    }

    /// Min/Max peak envelope generator by frequency (bins per second) matching test expectations.
    pub fn compute_waveform_peaks(&self, bins_per_sec: usize) -> Vec<(f32, f32)> {
        let total_frames = self.total_frames();
        if total_frames == 0 || bins_per_sec == 0 {
            return Vec::new();
        }

        let frames_per_bin = (self.sample_rate as usize / bins_per_sec).max(1);
        let total_bins = total_frames.div_ceil(frames_per_bin);
        let mut peaks = Vec::with_capacity(total_bins);

        for bin_idx in 0..total_bins {
            let start_frame = bin_idx * frames_per_bin;
            let end_frame = (start_frame + frames_per_bin).min(total_frames);
            let mut min_val = f32::INFINITY;
            let mut max_val = f32::NEG_INFINITY;

            for frame in start_frame..end_frame {
                let s_l = self.samples[frame * 2];
                let s_r = self.samples[frame * 2 + 1];

                if s_l < min_val {
                    min_val = s_l;
                }
                if s_l > max_val {
                    max_val = s_l;
                }
                if s_r < min_val {
                    min_val = s_r;
                }
                if s_r > max_val {
                    max_val = s_r;
                }
            }
            if min_val > max_val {
                min_val = 0.0;
                max_val = 0.0;
            }
            peaks.push((min_val, max_val));
        }

        peaks
    }

    /// RMS energy envelope generator by frequency (bins per second) matching test expectations.
    pub fn compute_rms_peaks(&self, bins_per_sec: usize) -> Vec<f32> {
        let total_frames = self.total_frames();
        if total_frames == 0 || bins_per_sec == 0 {
            return Vec::new();
        }

        let frames_per_bin = (self.sample_rate as usize / bins_per_sec).max(1);
        let total_bins = total_frames.div_ceil(frames_per_bin);
        let mut rms_values = Vec::with_capacity(total_bins);

        for bin_idx in 0..total_bins {
            let start_frame = bin_idx * frames_per_bin;
            let end_frame = (start_frame + frames_per_bin).min(total_frames);
            let mut sum_squares = 0.0f64;
            let count = (end_frame - start_frame) * 2;

            for frame in start_frame..end_frame {
                let s_l = self.samples[frame * 2] as f64;
                let s_r = self.samples[frame * 2 + 1] as f64;
                sum_squares += s_l * s_l + s_r * s_r;
            }

            if count > 0 {
                let rms = (sum_squares / count as f64).sqrt() as f32;
                rms_values.push(rms);
            } else {
                rms_values.push(0.0);
            }
        }

        rms_values
    }
}

impl TryFrom<DecodedAudio> for AudioBuffer {
    type Error = AudioBufferError;

    fn try_from(decoded: DecodedAudio) -> Result<Self, Self::Error> {
        Self::from_decoded(decoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_buffer_creation_and_getters() {
        let samples = vec![0.1, -0.1, 0.2, -0.2, 0.3, -0.3];
        let buf = AudioBuffer::new(samples, 44100).unwrap();

        assert_eq!(buf.sample_rate(), 44100);
        assert_eq!(buf.channels(), 2);
        assert_eq!(buf.total_frames(), 3);
        assert_eq!(buf.total_samples(), 6);
        assert!((buf.duration_ms() - (3.0 * 1000.0 / 44100.0)).abs() < 1e-4);
        assert!((buf.duration_secs() - (3.0 / 44100.0)).abs() < 1e-4);
        assert_eq!(buf.get_frame(1), Some([0.2, -0.2]));
        assert_eq!(buf.get_frame(10), None);
    }

    #[test]
    fn test_buffer_errors() {
        assert_eq!(
            AudioBuffer::new(vec![0.0], 44100).unwrap_err(),
            AudioBufferError::InvalidSampleLength { len: 1, channels: 2 }
        );
        assert_eq!(
            AudioBuffer::new(vec![0.0, 0.0], 0).unwrap_err(),
            AudioBufferError::InvalidSampleRate(0)
        );
    }

    #[test]
    fn test_mono_and_arc() {
        let mono = vec![0.5, -0.5];
        let buf = AudioBuffer::from_mono(&mono, 48000).unwrap();
        assert_eq!(buf.samples(), &[0.5, 0.5, -0.5, -0.5]);

        let arc_buf = AudioBuffer::from_arc(buf.samples_arc(), 48000).unwrap();
        assert_eq!(arc_buf.samples(), buf.samples());
    }

    #[test]
    fn test_synthetic_sine_and_silence() {
        let sine = AudioBuffer::generate_sine(440.0, 100.0, 44100, 0.5);
        assert_eq!(sine.total_frames(), 4410);
        assert!(!sine.samples().is_empty());

        let silence = AudioBuffer::generate_silence(50.0, 44100);
        assert_eq!(silence.total_frames(), 2205);
        assert!(silence.samples().iter().all(|&s| s == 0.0));
    }

    #[test]
    fn test_interpolation_and_slicing() {
        let samples = vec![0.0, 0.0, 1.0, 1.0];
        let buf = AudioBuffer::new(samples, 1000).unwrap(); // 1 frame per ms

        let frame = buf.get_frame_interpolated(0.5);
        assert!((frame.0 - 0.5).abs() < 1e-4);
        assert!((frame.1 - 0.5).abs() < 1e-4);

        let slice = buf.slice_frames(1, 1).unwrap();
        assert_eq!(slice.total_frames(), 1);
        assert_eq!(slice.samples(), &[1.0, 1.0]);

        assert!(buf.slice_frames(1, 5).is_err());
        assert!(buf.slice_ms(5.0, 1.0).is_err());
    }

    #[test]
    fn test_waveform_bins_and_rms() {
        let sine = AudioBuffer::generate_sine(440.0, 100.0, 44100, 1.0);
        let data = sine.compute_waveform_bins(10);
        assert_eq!(data.bins.len(), 10);
        assert!(data.bins[0].peak > 0.0);
        assert!(data.bins[0].rms > 0.0);

        let peaks = sine.compute_waveform_peaks(100);
        assert!(!peaks.is_empty());

        let rms = sine.compute_rms_peaks(100);
        assert!(!rms.is_empty());
    }
}
