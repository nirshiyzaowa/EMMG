//! Permissive multi-format audio decoders and format auto-detection dispatcher.
//!
//! Supports WAV (via `hound`), MP3 (via `minimp3`), FLAC (via `claxon`),
//! and OGG Vorbis (via `lewton` and `ogg`).
//! All dependencies are 100% permissively licensed (Apache-2.0 / MIT / BSD compatible).

pub mod flac;
pub mod mp3;
pub mod ogg;
pub mod wav;

use std::path::{Path, PathBuf};
use thiserror::Error;

/// Supported permissive audio formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    Wav,
    Mp3,
    Flac,
    Ogg,
}

/// Fully decoded audio stream ready for buffer storage and playback.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    /// Interleaved stereo f32 samples normalized to [-1.0, 1.0].
    pub samples: Vec<f32>,
    /// Number of channels in the decoded output (always 2 for normalized stereo).
    pub channels: u16,
    /// Sample rate in Hz (e.g. 44100, 48000, 96000).
    pub sample_rate: u32,
    /// Source channel count prior to stereo conversion (1 for mono, 2 for stereo, etc.).
    pub source_channels: u16,
    /// Detected format of the source audio.
    pub format: AudioFormat,
}

impl DecodedAudio {
    /// Computes duration in milliseconds.
    pub fn duration_ms(&self) -> f64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0.0;
        }
        let total_frames = self.samples.len() / self.channels as usize;
        (total_frames as f64 / self.sample_rate as f64) * 1000.0
    }

    /// Computes duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0.0;
        }
        let total_frames = self.samples.len() / self.channels as usize;
        total_frames as f64 / self.sample_rate as f64
    }

    /// Computes total frame count (samples / channels).
    pub fn total_frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }
}

/// Error types occurring during audio decoding.
#[derive(Debug, Error)]
pub enum AudioDecoderError {
    #[error("I/O error reading audio source {path:?}: {source}")]
    Io {
        path: Option<PathBuf>,
        #[source]
        source: std::io::Error,
    },

    #[error("Unsupported audio format or unknown file signature")]
    UnsupportedFormat,

    #[error("Audio file contains no audio data or has zero duration")]
    EmptyData,

    #[error("Corrupted audio header: {0}")]
    CorruptedHeader(String),

    #[error("Corrupted audio stream: {0}")]
    CorruptedStream(String),

    #[error("Unsupported bit depth: {bits} bits ({format:?})")]
    UnsupportedBitDepth { bits: u16, format: AudioFormat },

    #[error("Unsupported sample rate: {sample_rate} Hz (expected 8000..=192000 Hz)")]
    UnsupportedSampleRate { sample_rate: u32 },

    #[error("Unsupported channel configuration: {channels} channels")]
    UnsupportedChannels { channels: u16 },

    #[error("WAV decoding error: {0}")]
    Wav(#[from] hound::Error),

    #[error("FLAC decoding error: {0}")]
    Flac(#[from] claxon::Error),

    #[error("OGG Vorbis decoding error: {0}")]
    Ogg(#[from] lewton::VorbisError),

    #[error("MP3 decoding error: {0}")]
    Mp3(String),
}

/// Permissive audio decoder trait implemented by format-specific modules.
pub trait AudioDecoder: Send + Sync {
    /// Returns the format handled by this decoder.
    fn format(&self) -> AudioFormat;

    /// Decodes audio from an in-memory byte slice.
    fn decode_bytes(&self, bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError>;

    /// Decodes audio from a filesystem path.
    fn decode_file(&self, path: &Path) -> Result<DecodedAudio, AudioDecoderError> {
        let bytes = std::fs::read(path).map_err(|e| AudioDecoderError::Io {
            path: Some(path.to_path_buf()),
            source: e,
        })?;
        self.decode_bytes(&bytes)
    }
}

/// Unified multi-format audio decoding dispatcher.
pub struct AudioDecoderDispatcher;

impl AudioDecoderDispatcher {
    /// Detects audio format from magic bytes and optional file path extension.
    pub fn detect_format(bytes: &[u8], path: Option<&Path>) -> Result<AudioFormat, AudioDecoderError> {
        if bytes.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        // 1. Magic bytes check
        if bytes.starts_with(b"fLaC") {
            return Ok(AudioFormat::Flac);
        }
        if bytes.starts_with(b"OggS") {
            return Ok(AudioFormat::Ogg);
        }
        if bytes.len() >= 12
            && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"RIFX")
            && &bytes[8..12] == b"WAVE"
        {
            return Ok(AudioFormat::Wav);
        }
        if bytes.starts_with(b"ID3") {
            return Ok(AudioFormat::Mp3);
        }
        if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
            return Ok(AudioFormat::Mp3);
        }

        // 2. File extension fallback
        if let Some(p) = path {
            if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                match ext.to_ascii_lowercase().as_str() {
                    "wav" | "wave" | "wavefmt" => return Ok(AudioFormat::Wav),
                    "mp3" | "mp2" | "mpa" => return Ok(AudioFormat::Mp3),
                    "flac" | "fla" => return Ok(AudioFormat::Flac),
                    "ogg" | "oga" | "vorbis" => return Ok(AudioFormat::Ogg),
                    _ => {}
                }
            }
        }

        // 3. Fallback: trial probing
        if wav::WavDecoder.decode_bytes(bytes).is_ok() {
            return Ok(AudioFormat::Wav);
        }
        if flac::FlacDecoder.decode_bytes(bytes).is_ok() {
            return Ok(AudioFormat::Flac);
        }
        if ogg::OggDecoder.decode_bytes(bytes).is_ok() {
            return Ok(AudioFormat::Ogg);
        }
        if mp3::Mp3Decoder.decode_bytes(bytes).is_ok() {
            return Ok(AudioFormat::Mp3);
        }

        Err(AudioDecoderError::UnsupportedFormat)
    }

    /// Decodes an audio stream from memory bytes with automatic format detection.
    pub fn decode_bytes(bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError> {
        let format = Self::detect_format(bytes, None)?;
        Self::decode_bytes_with_format(bytes, format)
    }

    /// Decodes an audio stream with an explicit format specification.
    pub fn decode_bytes_with_format(
        bytes: &[u8],
        format: AudioFormat,
    ) -> Result<DecodedAudio, AudioDecoderError> {
        match format {
            AudioFormat::Wav => wav::WavDecoder.decode_bytes(bytes),
            AudioFormat::Mp3 => mp3::Mp3Decoder.decode_bytes(bytes),
            AudioFormat::Flac => flac::FlacDecoder.decode_bytes(bytes),
            AudioFormat::Ogg => ogg::OggDecoder.decode_bytes(bytes),
        }
    }

    /// Decodes an audio file from disk with auto-detection (magic bytes + path extension).
    pub fn decode_file<P: AsRef<Path>>(path: P) -> Result<DecodedAudio, AudioDecoderError> {
        let p = path.as_ref();
        let bytes = std::fs::read(p).map_err(|e| AudioDecoderError::Io {
            path: Some(p.to_path_buf()),
            source: e,
        })?;
        let format = Self::detect_format(&bytes, Some(p))?;
        Self::decode_bytes_with_format(&bytes, format)
    }
}

/// Normalizes raw interleaved multi-channel PCM f32 samples to stereo (2 channels).
/// Sanitizes NaNs and infinities, and clamps to [-1.0, 1.0].
pub fn normalize_to_stereo(raw_samples: &[f32], source_channels: u16) -> Vec<f32> {
    match source_channels {
        0 => Vec::new(),
        1 => {
            // Mono -> Stereo: duplicate Left and Right channels
            let mut stereo = Vec::with_capacity(raw_samples.len() * 2);
            for &s in raw_samples {
                let clean = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
                stereo.push(clean);
                stereo.push(clean);
            }
            stereo
        }
        2 => {
            // Stereo -> Stereo: sanitize and pass through
            let mut stereo = Vec::with_capacity(raw_samples.len());
            for &s in raw_samples {
                let clean = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
                stereo.push(clean);
            }
            stereo
        }
        channels => {
            // Multi-channel downmix to stereo
            let ch = channels as usize;
            let total_frames = raw_samples.len() / ch;
            let mut stereo = Vec::with_capacity(total_frames * 2);

            for frame_idx in 0..total_frames {
                let offset = frame_idx * ch;
                let (left, right) = if ch == 3 {
                    // 2.1 / LCR: Left, Right, Center
                    let l = raw_samples[offset];
                    let r = raw_samples[offset + 1];
                    let c = raw_samples[offset + 2];
                    (
                        l + std::f32::consts::FRAC_1_SQRT_2 * c,
                        r + std::f32::consts::FRAC_1_SQRT_2 * c,
                    )
                } else if ch == 6 {
                    // 5.1 Surround: L, R, C, LFE, Ls, Rs
                    let l = raw_samples[offset];
                    let r = raw_samples[offset + 1];
                    let c = raw_samples[offset + 2];
                    let ls = raw_samples[offset + 4];
                    let rs = raw_samples[offset + 5];
                    (
                        (l + std::f32::consts::FRAC_1_SQRT_2 * c + std::f32::consts::FRAC_1_SQRT_2 * ls) * 0.5858,
                        (r + std::f32::consts::FRAC_1_SQRT_2 * c + std::f32::consts::FRAC_1_SQRT_2 * rs) * 0.5858,
                    )
                } else {
                    // Generic N-channel downmix: Even channels -> Left, Odd channels -> Right
                    let mut l_acc = 0.0f32;
                    let mut r_acc = 0.0f32;
                    for c_idx in 0..ch {
                        let sample = raw_samples[offset + c_idx];
                        if c_idx % 2 == 0 {
                            l_acc += sample;
                        } else {
                            r_acc += sample;
                        }
                    }
                    let scale = 1.0 / (ch as f32 / 2.0).max(1.0);
                    (l_acc * scale, r_acc * scale)
                };

                let clean_l = if left.is_finite() { left.clamp(-1.0, 1.0) } else { 0.0 };
                let clean_r = if right.is_finite() { right.clamp(-1.0, 1.0) } else { 0.0 };
                stereo.push(clean_l);
                stereo.push(clean_r);
            }
            stereo
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decoded_audio_methods() {
        let decoded = DecodedAudio {
            samples: vec![0.0; 88200], // 44100 frames @ stereo
            channels: 2,
            sample_rate: 44100,
            source_channels: 2,
            format: AudioFormat::Wav,
        };

        assert_eq!(decoded.total_frames(), 44100);
        assert!((decoded.duration_ms() - 1000.0).abs() < 1e-4);
        assert!((decoded.duration_secs() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn test_normalize_stereo_edge_cases() {
        assert!(normalize_to_stereo(&[], 0).is_empty());
        let mono = vec![1.0, -1.0];
        let stereo = normalize_to_stereo(&mono, 1);
        assert_eq!(stereo, vec![1.0, 1.0, -1.0, -1.0]);
    }
}
