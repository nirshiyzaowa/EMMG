//! High-precision audio synchronization clock with lock-free atomic dual-time reference,
//! sub-millisecond monotonic Instant interpolation, and multi-tier latency offset compensation.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::Instant;
use serde::{Deserialize, Serialize};

/// Lock-free atomic `f64` backed by `std::sync::atomic::AtomicU64` bit representation.
struct AtomicF64(AtomicU64);

impl AtomicF64 {
    #[inline]
    fn new(value: f64) -> Self {
        Self(AtomicU64::new(value.to_bits()))
    }

    #[inline]
    fn load(&self, order: Ordering) -> f64 {
        f64::from_bits(self.0.load(order))
    }

    #[inline]
    fn store(&self, value: f64, order: Ordering) {
        self.0.store(value.to_bits(), order);
    }

    #[inline]
    fn compare_exchange_weak(
        &self,
        current: f64,
        new: f64,
        success: Ordering,
        failure: Ordering,
    ) -> Result<f64, f64> {
        self.0
            .compare_exchange_weak(current.to_bits(), new.to_bits(), success, failure)
            .map(f64::from_bits)
            .map_err(f64::from_bits)
    }
}

/// Playback state of the audio clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockState {
    Stopped = 0,
    Playing = 1,
    Paused = 2,
}

/// Latency and offset configuration for timing synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioOffsetConfig {
    /// User global calibration offset in ms (from Settings screen)
    pub user_global_offset_ms: f64,
    /// Song-specific offset in ms (from Chart metadata)
    pub song_offset_ms: f64,
    /// Visual rendering highway lead offset in ms
    pub visual_offset_ms: f64,
    /// Hardware audio output buffer latency in ms (DAC delay)
    pub hw_output_latency_ms: f64,
}

impl Default for AudioOffsetConfig {
    fn default() -> Self {
        Self {
            user_global_offset_ms: 0.0,
            song_offset_ms: 0.0,
            visual_offset_ms: 0.0,
            hw_output_latency_ms: 0.0,
        }
    }
}

/// High-precision, lock-free, thread-safe Audio Clock (Send + Sync).
pub struct AudioClock {
    /// Audio sample rate in Hz (e.g. 44100, 48000)
    sample_rate: u32,
    /// Monotonic reference epoch established at clock instantiation
    epoch: Instant,
    /// Total audio frames processed by the real-time audio callback
    frames_played: AtomicU64,
    /// Nanoseconds elapsed since `epoch` at the time `frames_played` was last updated
    last_update_nanos: AtomicU64,
    /// Clock state (0 = Stopped, 1 = Playing, 2 = Paused)
    state: AtomicU8,
    /// Exact audio time in ms when pause() was invoked
    paused_time_ms: AtomicF64,
    /// Playback speed multiplier (e.g. 1.0 = normal, 0.5 = half speed)
    playback_rate: AtomicF64,
    /// User global offset in ms
    user_offset_ms: AtomicF64,
    /// Song-specific offset in ms
    song_offset_ms: AtomicF64,
    /// Visual rendering offset in ms
    visual_offset_ms: AtomicF64,
    /// Hardware DAC output buffer latency in ms
    hw_latency_ms: AtomicF64,
    /// Monotonic enforcement barrier for current_time_ms()
    last_reported_time_ms: AtomicF64,
    /// Monotonic seek generation counter to cleanly reset time baseline across seek events
    seek_generation: AtomicU64,
    /// Maximum allowed duration in ms (for song playback clamping)
    max_duration_ms: AtomicF64,
}

impl AudioClock {
    /// Creates a new `AudioClock` with the designated sample rate.
    pub fn new(sample_rate: u32) -> Self {
        let rate = if sample_rate > 0 { sample_rate } else { 44100 };
        Self {
            sample_rate: rate,
            epoch: Instant::now(),
            frames_played: AtomicU64::new(0),
            last_update_nanos: AtomicU64::new(0),
            state: AtomicU8::new(ClockState::Stopped as u8),
            paused_time_ms: AtomicF64::new(0.0),
            playback_rate: AtomicF64::new(1.0),
            user_offset_ms: AtomicF64::new(0.0),
            song_offset_ms: AtomicF64::new(0.0),
            visual_offset_ms: AtomicF64::new(0.0),
            hw_latency_ms: AtomicF64::new(0.0),
            last_reported_time_ms: AtomicF64::new(0.0),
            seek_generation: AtomicU64::new(0),
            max_duration_ms: AtomicF64::new(f64::INFINITY),
        }
    }

    // --- Audio Callback Hot Path (Wait-Free O(1)) ---

    /// Real-time audio callback hook: advances audio frame counter and records update timestamp.
    #[inline]
    pub fn advance_frames(&self, count: usize) {
        if self.state.load(Ordering::Relaxed) == ClockState::Playing as u8 {
            let elapsed_nanos = self.epoch.elapsed().as_nanos() as u64;
            self.last_update_nanos.store(elapsed_nanos, Ordering::Release);
            self.frames_played.fetch_add(count as u64, Ordering::Release);
        }
    }

    /// Increments the clock by simulated milliseconds (used for headless simulation / tests).
    pub fn advance_ms(&self, delta_ms: f64) {
        if delta_ms <= 0.0 {
            return;
        }
        if self.state.load(Ordering::Relaxed) != ClockState::Paused as u8 {
            let frames = ((delta_ms / 1000.0) * self.sample_rate as f64).round() as u64;
            let elapsed_nanos = self.epoch.elapsed().as_nanos() as u64;
            self.last_update_nanos.store(elapsed_nanos, Ordering::Release);
            self.frames_played.fetch_add(frames, Ordering::Release);
        }
    }

    /// Alias for advance_ms.
    pub fn advance_time_ms(&self, delta_ms: f64) {
        self.advance_ms(delta_ms);
    }

    // --- State Control ---

    /// Resumes or starts playback.
    pub fn resume(&self) {
        let prev_state = self.state.swap(ClockState::Playing as u8, Ordering::AcqRel);
        if prev_state != ClockState::Playing as u8 {
            let paused_ms = self.paused_time_ms.load(Ordering::Acquire);
            let target_frame = ((paused_ms / 1000.0) * self.sample_rate as f64).round() as u64;
            self.frames_played.store(target_frame, Ordering::Release);
            let elapsed_nanos = self.epoch.elapsed().as_nanos() as u64;
            self.last_update_nanos.store(elapsed_nanos, Ordering::Release);

            let net_offset = self.user_offset_ms.load(Ordering::Relaxed)
                + self.song_offset_ms.load(Ordering::Relaxed)
                - self.visual_offset_ms.load(Ordering::Relaxed);
            self.last_reported_time_ms
                .store((paused_ms + net_offset).max(0.0), Ordering::Release);
        }
    }

    /// Alias for resume().
    pub fn play(&self) {
        self.resume();
    }

    /// Pauses playback and freezes interpolated time.
    pub fn pause(&self) {
        if self.state.load(Ordering::Acquire) == ClockState::Playing as u8 {
            let t = self.raw_time_ms();
            self.paused_time_ms.store(t, Ordering::Release);
            self.state.store(ClockState::Paused as u8, Ordering::Release);
        }
    }

    /// Stops playback and resets the clock to 0ms.
    pub fn stop(&self) {
        self.state.store(ClockState::Stopped as u8, Ordering::Release);
        self.frames_played.store(0, Ordering::Release);
        self.paused_time_ms.store(0.0, Ordering::Release);
        self.last_reported_time_ms.store(0.0, Ordering::Release);
        self.last_update_nanos.store(0, Ordering::Release);
        self.seek_generation.fetch_add(1, Ordering::Release);
    }

    /// Sets maximum duration clamp in milliseconds (used during song playback).
    pub fn set_max_duration_ms(&self, max_ms: f64) {
        self.max_duration_ms.store(max_ms.max(0.0), Ordering::Release);
    }

    /// Clears maximum duration clamp.
    pub fn clear_max_duration_ms(&self) {
        self.max_duration_ms.store(f64::INFINITY, Ordering::Release);
    }

    /// Seeks playback to the designated timestamp in milliseconds.
    pub fn seek_to_ms(&self, target_ms: f64) {
        let max_dur = self.max_duration_ms.load(Ordering::Relaxed);
        let clamped_ms = target_ms.max(0.0).min(max_dur);
        let target_frame = ((clamped_ms / 1000.0) * self.sample_rate as f64).round() as u64;
        self.frames_played.store(target_frame, Ordering::Release);
        let elapsed_nanos = self.epoch.elapsed().as_nanos() as u64;
        self.last_update_nanos.store(elapsed_nanos, Ordering::Release);
        self.paused_time_ms.store(clamped_ms, Ordering::Release);

        let _ = self.state.compare_exchange(
            ClockState::Stopped as u8,
            ClockState::Paused as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );

        let net_offset = self.user_offset_ms.load(Ordering::Relaxed)
            + self.song_offset_ms.load(Ordering::Relaxed)
            - self.visual_offset_ms.load(Ordering::Relaxed);
        self.last_reported_time_ms
            .store((clamped_ms + net_offset).max(0.0), Ordering::Release);
        self.seek_generation.fetch_add(1, Ordering::Release);
    }

    /// Alias for seek_to_ms().
    pub fn seek(&self, target_ms: f64) {
        self.seek_to_ms(target_ms);
    }

    /// Configures playback speed rate multiplier (e.g. 0.5x .. 2.0x).
    pub fn set_playback_rate(&self, rate: f64) {
        let valid_rate = rate.clamp(0.05, 10.0);
        let current_raw = self.raw_time_ms();
        let target_frame = ((current_raw / 1000.0) * self.sample_rate as f64).round() as u64;
        self.frames_played.store(target_frame, Ordering::Release);
        let elapsed_nanos = self.epoch.elapsed().as_nanos() as u64;
        self.last_update_nanos.store(elapsed_nanos, Ordering::Release);
        self.playback_rate.store(valid_rate, Ordering::Release);
    }

    /// Returns the current playback rate multiplier.
    pub fn playback_rate(&self) -> f64 {
        self.playback_rate.load(Ordering::Relaxed)
    }

    /// Returns true if the clock is actively playing.
    pub fn is_playing(&self) -> bool {
        self.state.load(Ordering::Relaxed) == ClockState::Playing as u8
    }

    /// Returns the total audio frames counted.
    pub fn frames_played(&self) -> u64 {
        self.frames_played.load(Ordering::Acquire)
    }

    /// Returns the sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    // --- Latency Offset Configuration ---

    /// Sets all latency offsets simultaneously.
    pub fn set_offsets(&self, global_offset_ms: f64, song_offset_ms: f64, visual_offset_ms: f64) {
        self.user_offset_ms.store(global_offset_ms, Ordering::Release);
        self.song_offset_ms.store(song_offset_ms, Ordering::Release);
        self.visual_offset_ms.store(visual_offset_ms, Ordering::Release);

        // Reset monotonic barrier based on new effective offset
        let raw = self.raw_time_ms();
        let net_offset = global_offset_ms + song_offset_ms - visual_offset_ms;
        self.last_reported_time_ms
            .store((raw + net_offset).max(0.0), Ordering::Release);
    }

    /// Sets hardware output DAC buffer latency in milliseconds.
    pub fn set_hardware_latency_ms(&self, hw_latency_ms: f64) {
        self.hw_latency_ms.store(hw_latency_ms.max(0.0), Ordering::Release);
    }

    /// Sets configuration from AudioOffsetConfig.
    pub fn set_config(&self, config: AudioOffsetConfig) {
        self.set_offsets(
            config.user_global_offset_ms,
            config.song_offset_ms,
            config.visual_offset_ms,
        );
        self.set_hardware_latency_ms(config.hw_output_latency_ms);
    }

    /// Returns current AudioOffsetConfig snapshot.
    pub fn config(&self) -> AudioOffsetConfig {
        AudioOffsetConfig {
            user_global_offset_ms: self.user_offset_ms.load(Ordering::Relaxed),
            song_offset_ms: self.song_offset_ms.load(Ordering::Relaxed),
            visual_offset_ms: self.visual_offset_ms.load(Ordering::Relaxed),
            hw_output_latency_ms: self.hw_latency_ms.load(Ordering::Relaxed),
        }
    }

    // --- High-Precision Time Queries ---

    /// Returns raw, sub-millisecond interpolated audio stream timestamp in milliseconds.
    pub fn raw_time_ms(&self) -> f64 {
        let state = self.state.load(Ordering::Acquire);
        if state == ClockState::Paused as u8 {
            return self.paused_time_ms.load(Ordering::Acquire);
        }
        if state == ClockState::Stopped as u8 {
            return 0.0;
        }

        let frames = self.frames_played.load(Ordering::Acquire);
        let base_ms = (frames as f64 * 1000.0) / self.sample_rate as f64;

        let last_nanos = self.last_update_nanos.load(Ordering::Acquire);
        if last_nanos == 0 {
            return base_ms;
        }
        let now_nanos = self.epoch.elapsed().as_nanos() as u64;
        let delta_secs = if now_nanos >= last_nanos {
            (now_nanos - last_nanos) as f64 / 1_000_000_000.0
        } else {
            0.0
        };

        // Clamp interpolation window to 100ms to prevent runaway extrapolation during system stalls
        let clamped_delta_secs = delta_secs.clamp(0.0, 0.100);
        let rate = self.playback_rate.load(Ordering::Relaxed);

        let max_dur = self.max_duration_ms.load(Ordering::Relaxed);
        let raw = base_ms + (clamped_delta_secs * 1000.0 * rate);
        raw.min(max_dur)
    }

    /// Returns the effective gameplay / hit judgment timestamp in milliseconds:
    /// `effective_time = raw_time - hw_latency + user_offset + song_offset`
    pub fn gameplay_time_ms(&self) -> f64 {
        let raw = self.raw_time_ms();
        let hw = self.hw_latency_ms.load(Ordering::Relaxed);
        let user = self.user_offset_ms.load(Ordering::Relaxed);
        let song = self.song_offset_ms.load(Ordering::Relaxed);
        raw - hw + user + song
    }

    /// Returns the visual rendering timestamp in milliseconds:
    /// `visual_time = gameplay_time + visual_offset`
    pub fn visual_time_ms(&self) -> f64 {
        self.gameplay_time_ms() + self.visual_offset_ms.load(Ordering::Relaxed)
    }

    /// Primary monotonic effective time getter (with monotonic clamping and offset adjustments).
    pub fn current_time_ms(&self) -> f64 {
        let max_dur = self.max_duration_ms.load(Ordering::Relaxed);
        let state = self.state.load(Ordering::Acquire);
        if state == ClockState::Paused as u8 {
            let paused_ms = self.paused_time_ms.load(Ordering::Acquire);
            let user = self.user_offset_ms.load(Ordering::Relaxed);
            let song = self.song_offset_ms.load(Ordering::Relaxed);
            let visual = self.visual_offset_ms.load(Ordering::Relaxed);
            return (paused_ms + user + song - visual).max(0.0).min(max_dur);
        }
        if state == ClockState::Stopped as u8 {
            return 0.0;
        }

        loop {
            let gen = self.seek_generation.load(Ordering::Acquire);
            let raw = self.raw_time_ms();
            let user = self.user_offset_ms.load(Ordering::Relaxed);
            let song = self.song_offset_ms.load(Ordering::Relaxed);
            let visual = self.visual_offset_ms.load(Ordering::Relaxed);
            let effective = (raw + user + song - visual).max(0.0).min(max_dur);

            if self.state.load(Ordering::Acquire) == ClockState::Stopped as u8 {
                return 0.0;
            }
            if self.seek_generation.load(Ordering::Acquire) != gen {
                continue;
            }

            let current_reported = self.last_reported_time_ms.load(Ordering::Acquire);
            let monotonic = effective.max(current_reported);
            if self.seek_generation.load(Ordering::Acquire) != gen {
                continue;
            }
            match self.last_reported_time_ms.compare_exchange_weak(
                current_reported,
                monotonic,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return monotonic,
                Err(_) => {
                    if self.seek_generation.load(Ordering::Acquire) != gen {
                        continue;
                    }
                }
            }
        }
    }
}

// Thread-Safety Assertions
unsafe impl Send for AudioClock {}
unsafe impl Sync for AudioClock {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clock_basic_lifecycle() {
        let clock = AudioClock::new(48000);
        assert!(!clock.is_playing());
        assert_eq!(clock.frames_played(), 0);
        assert_eq!(clock.sample_rate(), 48000);

        clock.play();
        assert!(clock.is_playing());

        clock.advance_frames(480);
        assert_eq!(clock.frames_played(), 480);
        assert!((clock.raw_time_ms() - 10.0).abs() < 1.0);

        clock.pause();
        assert!(!clock.is_playing());

        clock.stop();
        assert_eq!(clock.frames_played(), 0);
        assert_eq!(clock.current_time_ms(), 0.0);
    }

    #[test]
    fn test_clock_offsets() {
        let clock = AudioClock::new(44100);
        clock.set_config(AudioOffsetConfig {
            user_global_offset_ms: 20.0,
            song_offset_ms: -5.0,
            visual_offset_ms: 10.0,
            hw_output_latency_ms: 15.0,
        });

        clock.play();
        clock.advance_ms(100.0);

        assert!((clock.raw_time_ms() - 100.0).abs() < 1.0);
        assert!((clock.gameplay_time_ms() - 100.0).abs() < 1.0); // 100 - 15 + 20 - 5 = 100
        assert!((clock.visual_time_ms() - 110.0).abs() < 1.0); // 100 + 10 = 110
    }

    #[test]
    fn test_clock_seek() {
        let clock = AudioClock::new(44100);
        clock.play();
        clock.seek_to_ms(2500.0);
        assert!((clock.current_time_ms() - 2500.0).abs() < 1.0);

        // Backward seek
        clock.seek(500.0);
        assert!((clock.current_time_ms() - 500.0).abs() < 1.0);
    }
}
