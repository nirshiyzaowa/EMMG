//! WAV audio decoder wrapping `hound`.
//!
//! Supports 8-bit, 16-bit, 24-bit, 32-bit integer PCM and 32-bit float PCM.
//! License: Apache-2.0.

use std::io::Cursor;
use hound::{SampleFormat, WavReader};

use super::{normalize_to_stereo, AudioDecoder, AudioDecoderError, AudioFormat, DecodedAudio};

/// WAV audio decoder.
#[derive(Debug, Default, Clone, Copy)]
pub struct WavDecoder;

impl AudioDecoder for WavDecoder {
    fn format(&self) -> AudioFormat {
        AudioFormat::Wav
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError> {
        if bytes.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        let cursor = Cursor::new(bytes);
        let mut reader = WavReader::new(cursor).map_err(|e| match e {
            hound::Error::FormatError(msg) => AudioDecoderError::CorruptedHeader(msg.to_string()),
            hound::Error::IoError(io) => AudioDecoderError::Io {
                path: None,
                source: io,
            },
            hound::Error::TooWide => AudioDecoderError::UnsupportedBitDepth {
                bits: 0,
                format: AudioFormat::Wav,
            },
            hound::Error::UnfinishedSample => AudioDecoderError::CorruptedStream(
                "Unfinished sample encountered in WAV stream".to_string(),
            ),
            hound::Error::InvalidSampleFormat => AudioDecoderError::UnsupportedFormat,
            hound::Error::Unsupported => AudioDecoderError::UnsupportedFormat,
        })?;

        let spec = reader.spec();
        let channels = spec.channels;
        let sample_rate = spec.sample_rate;
        let bits_per_sample = spec.bits_per_sample;
        let sample_format = spec.sample_format;

        if channels == 0 {
            return Err(AudioDecoderError::UnsupportedChannels { channels });
        }
        if sample_rate == 0 {
            return Err(AudioDecoderError::UnsupportedSampleRate { sample_rate });
        }

        let mut raw_samples: Vec<f32> = Vec::new();

        match sample_format {
            SampleFormat::Float => {
                if bits_per_sample == 32 {
                    for sample_res in reader.samples::<f32>() {
                        let s = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
                        let clean = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
                        raw_samples.push(clean);
                    }
                } else {
                    return Err(AudioDecoderError::UnsupportedBitDepth {
                        bits: bits_per_sample,
                        format: AudioFormat::Wav,
                    });
                }
            }
            SampleFormat::Int => match bits_per_sample {
                8 => {
                    // 8-bit unsigned PCM
                    for sample_res in reader.samples::<i8>() {
                        let s = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
                        let u = s as u8;
                        let normalized = (u as f32 - 128.0) / 128.0;
                        raw_samples.push(normalized.clamp(-1.0, 1.0));
                    }
                }
                16 => {
                    for sample_res in reader.samples::<i16>() {
                        let s = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
                        let normalized = s as f32 / 32768.0;
                        raw_samples.push(normalized);
                    }
                }
                24 => {
                    for sample_res in reader.samples::<i32>() {
                        let s = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
                        let normalized = s as f32 / 8388608.0;
                        raw_samples.push(normalized.clamp(-1.0, 1.0));
                    }
                }
                32 => {
                    for sample_res in reader.samples::<i32>() {
                        let s = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
                        let normalized = (s as f64 / 2147483648.0) as f32;
                        raw_samples.push(normalized.clamp(-1.0, 1.0));
                    }
                }
                _ => {
                    return Err(AudioDecoderError::UnsupportedBitDepth {
                        bits: bits_per_sample,
                        format: AudioFormat::Wav,
                    });
                }
            },
        }

        let stereo_samples = normalize_to_stereo(&raw_samples, channels);

        Ok(DecodedAudio {
            samples: stereo_samples,
            channels: 2,
            sample_rate,
            source_channels: channels,
            format: AudioFormat::Wav,
        })
    }
}
