//! Real-time multi-channel hitsound SFX mixer, 32-voice polyphony voice pool,
//! age-based voice stealing heuristics, constant-power balance panning, and soft-clipping DSP.

use std::sync::Arc;
use super::buffer::AudioBuffer;

/// Default maximum concurrent hitsound voices.
pub const DEFAULT_POLYPHONY: usize = 32;

/// Hyperbolic tangent soft-clipping saturation function.
/// Provides smooth compression toward [-1.0, 1.0] without harsh digital clipping.
#[inline(always)]
pub fn soft_clip(sample: f32) -> f32 {
    sample.tanh()
}

/// Fast polynomial cubic soft-clipping saturation function (C1 smooth transition at +/-1.5).
#[inline(always)]
pub fn cubic_soft_clip(sample: f32) -> f32 {
    if sample <= -1.5 {
        -1.0
    } else if sample >= 1.5 {
        1.0
    } else {
        sample - (sample * sample * sample) / 6.75
    }
}

/// An individual playback voice in the SFX mixer pool.
#[derive(Debug, Clone)]
pub struct ActiveVoice {
    /// Reference to pre-decoded stereo PCM audio buffer.
    pub buffer: Arc<AudioBuffer>,
    /// Current playback position in frames (floating point for sub-sample accuracy).
    pub current_frame: f64,
    /// Resampling step ratio: (sound_sample_rate / output_sample_rate).
    pub step: f64,
    /// Voice playback volume [0.0, 1.0+].
    pub volume: f32,
    /// Panning [-1.0 (full left), 0.0 (center), 1.0 (full right)].
    pub pan: f32,
    /// Monotonic trigger timestamp tick for age-based voice stealing.
    pub start_tick: u64,
    /// Active flag indicating voice is currently rendering.
    pub is_active: bool,
}

/// Real-time multi-channel hitsound SFX mixer.
#[derive(Debug, Clone)]
pub struct SfxMixer {
    /// Pre-allocated voice pool.
    voices: Vec<ActiveVoice>,
    /// Maximum polyphony capacity limit.
    max_polyphony: usize,
    /// Master SFX volume multiplier.
    master_volume: f32,
    /// Monotonic trigger tick counter for voice age tracking.
    tick_counter: u64,
}

impl Default for SfxMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl SfxMixer {
    /// Creates a new SFX mixer with default 32-voice polyphony limit.
    pub fn new() -> Self {
        Self::with_polyphony(DEFAULT_POLYPHONY)
    }

    /// Creates a new SFX mixer with custom polyphony capacity limit.
    pub fn with_polyphony(max_polyphony: usize) -> Self {
        let capacity = max_polyphony.max(1);
        Self {
            voices: Vec::with_capacity(capacity),
            max_polyphony: capacity,
            master_volume: 1.0,
            tick_counter: 0,
        }
    }

    /// Triggers playback of an audio buffer as a hitsound voice.
    pub fn play_sound(
        &mut self,
        buffer: Arc<AudioBuffer>,
        volume: f32,
        pan: f32,
        output_sample_rate: u32,
    ) {
        if buffer.total_frames() == 0 {
            return;
        }

        let out_rate = if output_sample_rate > 0 {
            output_sample_rate as f64
        } else {
            44100.0
        };
        let step = (buffer.sample_rate() as f64 / out_rate).max(0.0001);
        self.tick_counter = self.tick_counter.wrapping_add(1);

        let new_voice = ActiveVoice {
            buffer,
            current_frame: 0.0,
            step,
            volume: volume.max(0.0),
            pan: pan.clamp(-1.0, 1.0),
            start_tick: self.tick_counter,
            is_active: true,
        };

        // 1. Look for an inactive voice slot to reuse
        for slot in &mut self.voices {
            if !slot.is_active || slot.current_frame >= slot.buffer.total_frames() as f64 {
                *slot = new_voice;
                return;
            }
        }

        // 2. If voice pool has not reached capacity, allocate slot
        if self.voices.len() < self.max_polyphony {
            self.voices.push(new_voice);
            return;
        }

        // 3. Voice Stealing: find the oldest active voice slot (minimum start_tick)
        let mut oldest_idx = 0;
        let mut min_tick = u64::MAX;

        for (idx, slot) in self.voices.iter().enumerate() {
            if slot.start_tick < min_tick {
                min_tick = slot.start_tick;
                oldest_idx = idx;
            }
        }

        if oldest_idx < self.voices.len() {
            self.voices[oldest_idx] = new_voice;
        }
    }

    /// Renders a single stereo frame `(Left, Right)` across all active voices.
    pub fn render_frame(&mut self) -> (f32, f32) {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;

        for voice in &mut self.voices {
            if !voice.is_active {
                continue;
            }

            let total_frames = voice.buffer.total_frames();
            if voice.current_frame >= total_frames as f64 {
                voice.is_active = false;
                continue;
            }

            let (l, r) = voice.buffer.get_frame_interpolated(voice.current_frame);
            voice.current_frame += voice.step;

            // Constant-energy linear balance panning
            let left_gain = (1.0 - voice.pan).clamp(0.0, 1.0);
            let right_gain = (1.0 + voice.pan).clamp(0.0, 1.0);

            sum_l += l * voice.volume * left_gain;
            sum_r += r * voice.volume * right_gain;
        }

        (sum_l * self.master_volume, sum_r * self.master_volume)
    }

    /// Renders a block of interleaved stereo samples `&mut [f32]` into output buffer.
    pub fn render_block(&mut self, output: &mut [f32]) {
        let num_frames = output.len() / 2;
        for i in 0..num_frames {
            let (l, r) = self.render_frame();
            output[i * 2] += l;
            output[i * 2 + 1] += r;
        }
    }

    /// Returns the number of currently active rendering voices.
    pub fn active_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|v| v.is_active && v.current_frame < v.buffer.total_frames() as f64)
            .count()
    }

    /// Sets the master SFX volume.
    pub fn set_volume(&mut self, volume: f32) {
        self.master_volume = volume.max(0.0);
    }

    /// Returns the current master SFX volume.
    pub fn volume(&self) -> f32 {
        self.master_volume
    }

    /// Clears and stops all active voices.
    pub fn clear(&mut self) {
        for voice in &mut self.voices {
            voice.is_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mixer_polyphony_and_stealing() {
        let mut mixer = SfxMixer::with_polyphony(4);
        let buf = Arc::new(AudioBuffer::generate_sine(440.0, 100.0, 44100, 0.5));

        for _ in 0..4 {
            mixer.play_sound(Arc::clone(&buf), 1.0, 0.0, 44100);
        }
        assert_eq!(mixer.active_voice_count(), 4);

        // 5th voice triggers stealing
        mixer.play_sound(Arc::clone(&buf), 1.0, 0.0, 44100);
        assert_eq!(mixer.active_voice_count(), 4);
    }

    #[test]
    fn test_mixer_panning_and_render() {
        let mut mixer = SfxMixer::new();
        let buf = Arc::new(AudioBuffer::generate_sine(440.0, 50.0, 44100, 1.0));

        mixer.play_sound(Arc::clone(&buf), 1.0, -1.0, 44100); // full left
        let mut rendered_l = 0.0f32;
        let mut rendered_r = 0.0f32;
        for _ in 0..50 {
            let (l, r) = mixer.render_frame();
            rendered_l += l.abs();
            rendered_r += r.abs();
        }
        assert!(rendered_l > 0.0);
        assert_eq!(rendered_r, 0.0);

        mixer.clear();
        assert_eq!(mixer.active_voice_count(), 0);
    }

    #[test]
    fn test_soft_clipping_bounds() {
        assert!((soft_clip(0.0)).abs() < 1e-6);
        assert!(soft_clip(100.0) <= 1.0);
        assert!(soft_clip(-100.0) >= -1.0);

        assert_eq!(cubic_soft_clip(2.0), 1.0);
        assert_eq!(cubic_soft_clip(-2.0), -1.0);
    }
}
