//! Built-in hitsound WAV assets embedded directly into the binary.
//!
//! Embedding the small synthesized WAV hitsounds avoids runtime path resolution
//! issues when launching from a macOS `.app` bundle or standalone binary.

use std::sync::Arc;

use crate::audio::buffer::AudioBuffer;
use crate::audio::decoders::AudioDecoderDispatcher;
use crate::audio::engine::AudioEngine;

/// Hitsound ID for the standard tap sound.
pub const HITSOUND_TAP_ID: u32 = 0;
/// Hitsound ID for the clap sound.
pub const HITSOUND_CLAP_ID: u32 = 1;
/// Hitsound ID for the hold-tick sound.
pub const HITSOUND_HOLD_TICK_ID: u32 = 2;

/// Embedded `tap.wav` audio bytes.
pub const EMBEDDED_TAP_WAV: &[u8] = include_bytes!("../../assets/sounds/tap.wav");
/// Embedded `clap.wav` audio bytes.
pub const EMBEDDED_CLAP_WAV: &[u8] = include_bytes!("../../assets/sounds/clap.wav");
/// Embedded `hold_tick.wav` audio bytes.
pub const EMBEDDED_HOLD_TICK_WAV: &[u8] = include_bytes!("../../assets/sounds/hold_tick.wav");

/// Table of all embedded hitsounds: `(sound_id, display_name, wav_bytes)`.
pub const EMBEDDED_HITSOUNDS: &[(u32, &str, &[u8])] = &[
    (HITSOUND_TAP_ID, "tap.wav", EMBEDDED_TAP_WAV),
    (HITSOUND_CLAP_ID, "clap.wav", EMBEDDED_CLAP_WAV),
    (HITSOUND_HOLD_TICK_ID, "hold_tick.wav", EMBEDDED_HOLD_TICK_WAV),
];

/// Decodes an embedded WAV byte slice into an in-memory stereo `AudioBuffer`.
pub fn decode_embedded_hitsound(bytes: &[u8]) -> Result<AudioBuffer, String> {
    let decoded =
        AudioDecoderDispatcher::decode_bytes(bytes).map_err(|e| format!("decode error: {}", e))?;
    AudioBuffer::from_decoded(decoded).map_err(|e| format!("buffer error: {}", e))
}

/// Decodes and registers all built-in hitsounds on the given `AudioEngine`.
pub fn register_embedded_hitsounds(audio_engine: &AudioEngine) {
    for &(sound_id, name, bytes) in EMBEDDED_HITSOUNDS {
        match decode_embedded_hitsound(bytes) {
            Ok(buffer) => {
                audio_engine.register_hitsound(sound_id, Arc::new(buffer));
            }
            Err(err) => {
                log::warn!("Failed to load embedded hitsound '{}': {}", name, err);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_embedded_hitsounds_decode_cleanly() {
        for &(sound_id, name, bytes) in EMBEDDED_HITSOUNDS {
            assert!(!bytes.is_empty(), "Embedded hitsound '{}' is empty", name);
            let buffer = decode_embedded_hitsound(bytes)
                .unwrap_or_else(|e| panic!("Failed to decode '{}' (id {}): {}", name, sound_id, e));
            assert!(
                buffer.total_frames() > 0,
                "Embedded hitsound '{}' has zero frames",
                name
            );
            assert!(
                buffer.duration_ms() > 0.0,
                "Embedded hitsound '{}' has non-positive duration",
                name
            );
        }
    }
}
