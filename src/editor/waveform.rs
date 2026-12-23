//! Audio waveform track analysis and peak envelope slicing for editor timeline rendering.

use crate::audio::buffer::{AudioBuffer, WaveformBin, WaveformData};

/// Waveform peak envelope track for timeline visualization.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaveformTrack {
    pub data: Option<WaveformData>,
}

impl WaveformTrack {
    /// Creates an empty waveform track.
    pub fn new() -> Self {
        Self { data: None }
    }

    /// Generates waveform peak data from an in-memory AudioBuffer with specified bin resolution.
    pub fn from_audio_buffer(buffer: &AudioBuffer, bin_duration_ms: f64) -> Self {
        let res = if bin_duration_ms > 0.0 { bin_duration_ms } else { 10.0 };
        let data = buffer.compute_waveform_by_resolution(res);
        Self { data: Some(data) }
    }

    /// Returns whether the waveform track contains computed data.
    pub fn is_empty(&self) -> bool {
        self.data.as_ref().is_none_or(|d| d.bins.is_empty())
    }

    /// Returns a slice of waveform bins within the specified time range [start_ms, end_ms].
    pub fn bins_in_range(&self, start_ms: f64, end_ms: f64) -> &[WaveformBin] {
        if let Some(ref data) = self.data {
            if data.bins.is_empty() || data.bin_duration_ms <= 0.0 || start_ms >= end_ms {
                return &[];
            }

            let start_bin = (start_ms.max(0.0) / data.bin_duration_ms).floor() as usize;
            let end_bin = (end_ms.max(0.0) / data.bin_duration_ms).ceil() as usize;

            let start_idx = start_bin.min(data.bins.len());
            let end_idx = end_bin.min(data.bins.len());

            if start_idx < end_idx {
                &data.bins[start_idx..end_idx]
            } else {
                &[]
            }
        } else {
            &[]
        }
    }

    /// Queries the waveform bin at a specific timestamp.
    pub fn bin_at(&self, time_ms: f64) -> Option<WaveformBin> {
        if let Some(ref data) = self.data {
            if time_ms < 0.0 || data.bin_duration_ms <= 0.0 {
                return None;
            }
            let idx = (time_ms / data.bin_duration_ms).floor() as usize;
            data.bins.get(idx).copied()
        } else {
            None
        }
    }
}
