//! FLAC audio decoder wrapping `claxon`.
//!
//! Supports variable bit depths (8, 16, 24, 32-bit PCM) and multi-channel streams.
//! License: Apache-2.0.

use std::io::Cursor;
use claxon::FlacReader;

use super::{normalize_to_stereo, AudioDecoder, AudioDecoderError, AudioFormat, DecodedAudio};

/// FLAC audio decoder.
#[derive(Debug, Default, Clone, Copy)]
pub struct FlacDecoder;

impl AudioDecoder for FlacDecoder {
    fn format(&self) -> AudioFormat {
        AudioFormat::Flac
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError> {
        if bytes.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        let cursor = Cursor::new(bytes);
        let mut reader = FlacReader::new(cursor).map_err(|e| match e {
            claxon::Error::FormatError(msg) => AudioDecoderError::CorruptedHeader(msg.to_string()),
            claxon::Error::IoError(io) => AudioDecoderError::Io {
                path: None,
                source: io,
            },
            claxon::Error::Unsupported(msg) => AudioDecoderError::CorruptedHeader(msg.to_string()),
        })?;

        let streaminfo = reader.streaminfo();
        let channels = streaminfo.channels as u16;
        let sample_rate = streaminfo.sample_rate;
        let bits_per_sample = streaminfo.bits_per_sample as u16;

        if channels == 0 {
            return Err(AudioDecoderError::UnsupportedChannels { channels });
        }
        if sample_rate == 0 {
            return Err(AudioDecoderError::UnsupportedSampleRate { sample_rate });
        }
        if bits_per_sample == 0 || bits_per_sample > 32 {
            return Err(AudioDecoderError::UnsupportedBitDepth {
                bits: bits_per_sample,
                format: AudioFormat::Flac,
            });
        }

        let divisor = (1i64 << (bits_per_sample - 1)) as f32;
        let mut raw_f32 = Vec::new();

        for sample_res in reader.samples() {
            let sample_i32 = sample_res.map_err(|e| AudioDecoderError::CorruptedStream(e.to_string()))?;
            let normalized = (sample_i32 as f32 / divisor).clamp(-1.0, 1.0);
            raw_f32.push(normalized);
        }

        if raw_f32.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        let stereo_samples = normalize_to_stereo(&raw_f32, channels);

        Ok(DecodedAudio {
            samples: stereo_samples,
            channels: 2,
            sample_rate,
            source_channels: channels,
            format: AudioFormat::Flac,
        })
    }
}
