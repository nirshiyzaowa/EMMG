//! Permissive audio subsystem for Even More Music Games (EMMG).
//!
//! Provides multi-format audio decoding (WAV, MP3, FLAC, OGG),
//! in-memory stereo PCM buffer with waveform peak/RMS energy calculation,
//! sub-millisecond atomic monotonic audio clock synchronization with multi-tier latency compensation,
//! 32-voice polyphonic hitsound mixer with soft-clipping DSP,
//! and `cpal`-based real-time audio playback engine with headless fallback.
//!
//! All dependencies are strictly permissively licensed (Apache-2.0 / MIT / BSD compatible).

pub mod buffer;
pub mod clock;
pub mod decoders;
pub mod engine;
pub mod hitsounds;
pub mod mixer;

pub use buffer::{AudioBuffer, AudioBufferError, WaveformBin, WaveformData};
pub use clock::{AudioClock, AudioOffsetConfig, ClockState};
pub use decoders::{
    normalize_to_stereo, AudioDecoder, AudioDecoderDispatcher, AudioDecoderError, AudioFormat,
    DecodedAudio,
};
pub use engine::{AudioCommand, AudioEngine, LoopRegion};
pub use hitsounds::{
    decode_embedded_hitsound, register_embedded_hitsounds, EMBEDDED_CLAP_WAV, EMBEDDED_HITSOUNDS,
    EMBEDDED_HOLD_TICK_WAV, EMBEDDED_TAP_WAV, HITSOUND_CLAP_ID, HITSOUND_HOLD_TICK_ID,
    HITSOUND_TAP_ID,
};
pub use mixer::{cubic_soft_clip, soft_clip, ActiveVoice, SfxMixer, DEFAULT_POLYPHONY};
