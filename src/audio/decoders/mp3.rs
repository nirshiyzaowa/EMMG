//! MP3 audio decoder wrapping `minimp3`.
//!
//! Supports MPEG Audio Layer III frames, ID3 tag skipping, and multi-channel downmixing.
//! License: MIT.

use std::io::Cursor;
use minimp3::{Decoder, Error};

use super::{normalize_to_stereo, AudioDecoder, AudioDecoderError, AudioFormat, DecodedAudio};

/// MP3 audio decoder.
#[derive(Debug, Default, Clone, Copy)]
pub struct Mp3Decoder;

impl AudioDecoder for Mp3Decoder {
    fn format(&self) -> AudioFormat {
        AudioFormat::Mp3
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Result<DecodedAudio, AudioDecoderError> {
        if bytes.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        let cursor = Cursor::new(bytes);
        let mut decoder = Decoder::new(cursor);

        let mut all_samples_i16: Vec<i16> = Vec::new();
        let mut sample_rate: u32 = 0;
        let mut channels: u16 = 0;
        let mut frame_count: usize = 0;

        loop {
            match decoder.next_frame() {
                Ok(frame) => {
                    if frame_count == 0 {
                        sample_rate = frame.sample_rate as u32;
                        channels = frame.channels as u16;
                    }
                    all_samples_i16.extend_from_slice(&frame.data);
                    frame_count += 1;
                }
                Err(Error::Eof) => break,
                Err(Error::SkippedData) => {
                    // Skip ID3 tags or unaligned synchronization bytes
                    continue;
                }
                Err(Error::InsufficientData) => break,
                Err(e) => {
                    if frame_count > 0 {
                        // If we already decoded some frames, we can break gracefully on trailing corrupted bytes
                        break;
                    } else {
                        return Err(AudioDecoderError::Mp3(format!("{:?}", e)));
                    }
                }
            }
        }

        if frame_count == 0 || all_samples_i16.is_empty() {
            return Err(AudioDecoderError::EmptyData);
        }

        if sample_rate == 0 {
            return Err(AudioDecoderError::UnsupportedSampleRate { sample_rate: 0 });
        }
        if channels == 0 {
            return Err(AudioDecoderError::UnsupportedChannels { channels: 0 });
        }

        let raw_f32: Vec<f32> = all_samples_i16
            .into_iter()
            .map(|s| (s as f32 / 32768.0).clamp(-1.0, 1.0))
            .collect();

        let stereo_samples = normalize_to_stereo(&raw_f32, channels);

        Ok(DecodedAudio {
            samples: stereo_samples,
            channels: 2,
            sample_rate,
            source_channels: channels,
            format: AudioFormat::Mp3,
        })
    }
}
