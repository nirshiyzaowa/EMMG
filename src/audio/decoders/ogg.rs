//! OGG Vorbis audio decoder wrapping `lewton` and `ogg`.
//!
//! Supports OGG container demuxing and Vorbis audio decompression.
//! License: MIT / BSD-3-Clause compatible.

use std::io::Cursor;
use lewton::inside_ogg::OggStreamReader;

use super::{normalize_to_stereo, AudioDecoder, AudioDecoderError, AudioFormat, DecodedAudio};

/// OGG Vorbis audio decoder.
#[derive(Debug, Default, Clone, Copy)]
pub struct OggDecoder;

impl AudioDecoder for OggDecoder {
    fn format(&self) -> AudioFormat {
        AudioFormat::Ogg
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError> {
        if bytes.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        let cursor = Cursor::new(bytes);
        let mut reader = OggStreamReader::new(cursor).map_err(|e| match e {
            lewton::VorbisError::BadHeader(msg) => {
                AudioDecoderError::CorruptedHeader(format!("Bad Vorbis header: {:?}", msg))
            }
            lewton::VorbisError::BadAudio(msg) => {
                AudioDecoderError::CorruptedStream(format!("Bad Vorbis audio: {:?}", msg))
            }
            lewton::VorbisError::OggError(e) => {
                AudioDecoderError::CorruptedHeader(format!("OGG container error: {:?}", e))
            }
        })?;

        let channels = reader.ident_hdr.audio_channels as u16;
        let sample_rate = reader.ident_hdr.audio_sample_rate;

        if channels == 0 {
            return Err(AudioDecoderError::UnsupportedChannels { channels });
        }
        if sample_rate == 0 {
            return Err(AudioDecoderError::UnsupportedSampleRate { sample_rate });
        }

        let mut raw_f32 = Vec::new();

        while let Some(packet) = reader
            .read_dec_packet_itl()
            .map_err(|e| AudioDecoderError::CorruptedStream(format!("{:?}", e)))?
        {
            for s in packet {
                let normalized = (s as f32 / 32768.0).clamp(-1.0, 1.0);
                raw_f32.push(normalized);
            }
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
            format: AudioFormat::Ogg,
        })
    }
}
