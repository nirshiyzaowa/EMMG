//! Real-time audio playback engine with `cpal` hardware output stream management,
//! lock-free SPSC command queue (`rtrb`), low-latency hitsound mixing, and automated headless fallback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use rtrb::{Producer, RingBuffer};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

use super::buffer::AudioBuffer;
use super::clock::AudioClock;
use super::mixer::{soft_clip, SfxMixer};

/// Command queue buffer capacity.
const COMMAND_QUEUE_CAPACITY: usize = 1024;

/// Loop playback region in milliseconds with optional symmetric edge fading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopRegion {
    /// Inclusive loop start timestamp in milliseconds.
    pub start_ms: f64,
    /// Exclusive loop end timestamp in milliseconds.
    pub end_ms: f64,
    /// Symmetric fade-in / fade-out duration at loop boundaries in milliseconds (0.0 disables fading).
    pub fade_ms: f64,
}

impl LoopRegion {
    /// Creates a validated loop region, returning `None` for non-finite or invalid bounds.
    pub fn new(start_ms: f64, end_ms: f64, fade_ms: f64) -> Option<Self> {
        if !start_ms.is_finite()
            || !end_ms.is_finite()
            || !fade_ms.is_finite()
            || start_ms < 0.0
            || end_ms <= start_ms
            || fade_ms < 0.0
        {
            return None;
        }
        Some(Self {
            start_ms,
            end_ms,
            fade_ms,
        })
    }
}

/// Real-time audio commands sent to the audio thread.
#[derive(Debug, Clone)]
pub enum AudioCommand {
    Play,
    Pause,
    Stop,
    SeekMs(f64),
    SetLoopRegion(Option<LoopRegion>),
    SetSongVolume(f32),
    SetSfxVolume(f32),
    SetMasterVolume(f32),
    SetPlaybackSpeed(f64),
    LoadSong(Arc<AudioBuffer>),
    UnloadSong,
    RegisterHitsound(u32, Arc<AudioBuffer>),
    PlayHitsound {
        sound_id: u32,
        volume: f32,
        pan: f32,
    },
    PlayHitsoundBuffer {
        buffer: Arc<AudioBuffer>,
        volume: f32,
        pan: f32,
    },
    SetOffsets {
        global_offset_ms: f64,
        song_offset_ms: f64,
        visual_offset_ms: f64,
    },
}

/// Internal mutable state maintained by the real-time audio playback thread.
struct InternalAudioState {
    clock: Arc<AudioClock>,
    current_song: Option<Arc<AudioBuffer>>,
    song_frame: f64,
    clock_frames_accum: f64,
    headless_frame_accum: f64,
    is_playing: bool,
    loop_region: Option<LoopRegion>,
    song_volume: f32,
    sfx_volume: f32,
    master_volume: f32,
    playback_speed: f64,
    hitsounds: HashMap<u32, Arc<AudioBuffer>>,
    mixer: SfxMixer,
    output_sample_rate: u32,
}

impl InternalAudioState {
    fn new(clock: Arc<AudioClock>, output_sample_rate: u32) -> Self {
        Self {
            clock,
            current_song: None,
            song_frame: 0.0,
            clock_frames_accum: 0.0,
            headless_frame_accum: 0.0,
            is_playing: false,
            loop_region: None,
            song_volume: 1.0,
            sfx_volume: 1.0,
            master_volume: 1.0,
            playback_speed: 1.0,
            hitsounds: HashMap::new(),
            mixer: SfxMixer::new(),
            output_sample_rate,
        }
    }

    fn process_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::Play => {
                self.is_playing = true;
                self.clock.resume();
            }
            AudioCommand::Pause => {
                self.is_playing = false;
                self.clock.pause();
            }
            AudioCommand::Stop => {
                self.is_playing = false;
                self.loop_region = None;
                self.song_frame = 0.0;
                self.clock_frames_accum = 0.0;
                self.headless_frame_accum = 0.0;
                self.clock.stop();
                self.mixer.clear();
            }
            AudioCommand::SeekMs(ms) => {
                let clamped_ms = ms.max(0.0);
                self.clock_frames_accum = 0.0;
                self.headless_frame_accum = 0.0;
                if let Some(ref song) = self.current_song {
                    let total_ms = song.duration_ms();
                    let target = clamped_ms.min(total_ms);
                    self.song_frame = (target / 1000.0) * song.sample_rate() as f64;
                    self.clock.seek_to_ms(target);
                } else {
                    self.song_frame = (clamped_ms / 1000.0) * self.output_sample_rate as f64;
                    self.clock.seek_to_ms(clamped_ms);
                }
            }
            AudioCommand::SetLoopRegion(region) => {
                self.loop_region = region.and_then(|r| LoopRegion::new(r.start_ms, r.end_ms, r.fade_ms));
            }
            AudioCommand::SetSongVolume(vol) => {
                self.song_volume = vol.max(0.0);
            }
            AudioCommand::SetSfxVolume(vol) => {
                self.sfx_volume = vol.max(0.0);
            }
            AudioCommand::SetMasterVolume(vol) => {
                self.master_volume = vol.max(0.0);
            }
            AudioCommand::SetPlaybackSpeed(speed) => {
                let valid_speed = speed.clamp(0.05, 10.0);
                self.playback_speed = valid_speed;
                self.clock.set_playback_rate(valid_speed);
            }
            AudioCommand::LoadSong(buf) => {
                self.is_playing = false;
                self.loop_region = None;
                self.current_song = Some(buf);
                self.song_frame = 0.0;
                self.clock_frames_accum = 0.0;
                self.headless_frame_accum = 0.0;
            }
            AudioCommand::UnloadSong => {
                self.current_song = None;
                self.loop_region = None;
                self.song_frame = 0.0;
                self.clock_frames_accum = 0.0;
                self.headless_frame_accum = 0.0;
                self.is_playing = false;
                self.clock.clear_max_duration_ms();
                self.clock.stop();
            }
            AudioCommand::RegisterHitsound(id, buf) => {
                self.hitsounds.insert(id, buf);
            }
            AudioCommand::PlayHitsound {
                sound_id,
                volume,
                pan,
            } => {
                if let Some(buf) = self.hitsounds.get(&sound_id) {
                    self.mixer.play_sound(
                        Arc::clone(buf),
                        volume * self.sfx_volume,
                        pan,
                        self.output_sample_rate,
                    );
                }
            }
            AudioCommand::PlayHitsoundBuffer {
                buffer,
                volume,
                pan,
            } => {
                self.mixer.play_sound(
                    buffer,
                    volume * self.sfx_volume,
                    pan,
                    self.output_sample_rate,
                );
            }
            AudioCommand::SetOffsets {
                global_offset_ms,
                song_offset_ms,
                visual_offset_ms,
            } => {
                self.clock
                    .set_offsets(global_offset_ms, song_offset_ms, visual_offset_ms);
            }
        }
    }

    fn render_audio_slice(&mut self, output: &mut [f32]) {
        let num_frames = output.len() / 2;
        let out_rate = self.output_sample_rate as f64;
        let start_song_frame = self.song_frame;
        let mut has_song = false;
        let mut song_finished = false;
        let mut loop_wrapped = false;
        let mut song_sample_rate = self.output_sample_rate;

        let active_loop = if self.is_playing {
            self.current_song.as_ref().and_then(|song| {
                let total_frames = song.total_frames() as f64;
                if total_frames <= 0.0 {
                    return None;
                }
                let region = self.loop_region?;
                let sr = song.sample_rate() as f64;
                let start_f = ((region.start_ms.max(0.0) / 1000.0) * sr).clamp(0.0, total_frames);
                let end_f = ((region.end_ms.max(0.0) / 1000.0) * sr).clamp(0.0, total_frames);
                if end_f <= start_f {
                    return None;
                }
                let region_len = end_f - start_f;
                let fade_f = ((region.fade_ms.max(0.0) / 1000.0) * sr).min(region_len * 0.5);
                Some((start_f, end_f, fade_f))
            })
        } else {
            None
        };

        for frame_idx in 0..num_frames {
            let mut song_l = 0.0f32;
            let mut song_r = 0.0f32;

            if self.is_playing {
                if let Some(ref song) = self.current_song {
                    has_song = true;
                    song_sample_rate = song.sample_rate();
                    let total_frames = song.total_frames() as f64;
                    let step = (song.sample_rate() as f64 / out_rate) * self.playback_speed;

                    if let Some((loop_start, loop_end, fade_f)) = active_loop {
                        let region_len = loop_end - loop_start;
                        if self.song_frame >= loop_end {
                            self.song_frame =
                                loop_start + (self.song_frame - loop_start).rem_euclid(region_len);
                            loop_wrapped = true;
                        } else if self.song_frame < loop_start {
                            self.song_frame = loop_start;
                            loop_wrapped = true;
                        }

                        let fade_gain = if fade_f > 0.0 {
                            let in_gain = ((self.song_frame - loop_start) / fade_f).clamp(0.0, 1.0);
                            let out_gain = ((loop_end - self.song_frame) / fade_f).clamp(0.0, 1.0);
                            in_gain.min(out_gain) as f32
                        } else {
                            1.0
                        };

                        let (l, r) = song.get_frame_interpolated(self.song_frame);
                        song_l = l * self.song_volume * fade_gain;
                        song_r = r * self.song_volume * fade_gain;

                        self.song_frame += step;
                        if self.song_frame >= loop_end {
                            self.song_frame =
                                loop_start + (self.song_frame - loop_start).rem_euclid(region_len);
                            loop_wrapped = true;
                        }
                    } else if self.song_frame < total_frames {
                        let (l, r) = song.get_frame_interpolated(self.song_frame);
                        song_l = l * self.song_volume;
                        song_r = r * self.song_volume;

                        self.song_frame += step;
                        if self.song_frame >= total_frames {
                            self.song_frame = total_frames;
                            song_finished = true;
                        }
                    } else {
                        song_finished = true;
                    }
                }
            }

            let (sfx_l, sfx_r) = self.mixer.render_frame();

            let mixed_l = (song_l + sfx_l) * self.master_volume;
            let mixed_r = (song_r + sfx_r) * self.master_volume;

            output[frame_idx * 2] = soft_clip(mixed_l);
            output[frame_idx * 2 + 1] = soft_clip(mixed_r);
        }

        if has_song {
            if loop_wrapped {
                let new_time_ms = (self.song_frame / song_sample_rate as f64) * 1000.0;
                self.clock_frames_accum = 0.0;
                self.clock.seek_to_ms(new_time_ms);
            } else {
                let delta_song_frames = self.song_frame - start_song_frame;
                if delta_song_frames > 0.0 {
                    let clock_frames_float = (delta_song_frames / song_sample_rate as f64)
                        * self.output_sample_rate as f64;
                    self.clock_frames_accum += clock_frames_float;
                    let whole_frames = self.clock_frames_accum.floor() as usize;
                    if whole_frames > 0 {
                        self.clock.advance_frames(whole_frames);
                        self.clock_frames_accum -= whole_frames as f64;
                    }
                }
            }
            if song_finished {
                let song_dur = if let Some(ref s) = self.current_song {
                    s.duration_ms()
                } else {
                    0.0
                };
                self.clock_frames_accum = 0.0;
                self.is_playing = false;
                self.clock.pause();
                self.clock.seek_to_ms(song_dur);
            }
        } else if self.is_playing {
            let clock_frames_float = (num_frames as f64) * self.playback_speed;
            self.clock_frames_accum += clock_frames_float;
            let whole_frames = self.clock_frames_accum.floor() as usize;
            if whole_frames > 0 {
                self.clock.advance_frames(whole_frames);
                self.clock_frames_accum -= whole_frames as f64;
            }
        }
    }
}

/// Unified real-time audio playback engine.
pub struct AudioEngine {
    clock: Arc<AudioClock>,
    command_producer: Arc<Mutex<Producer<AudioCommand>>>,
    _stream: Option<Stream>,
    is_headless: bool,
    headless_running: Arc<AtomicBool>,
    _headless_thread: Option<JoinHandle<()>>,
    headless_state: Option<Arc<Mutex<InternalAudioState>>>,
    headless_consumer: Option<Arc<Mutex<rtrb::Consumer<AudioCommand>>>>,
    headless_last_manual_step: Option<Arc<Mutex<Option<Instant>>>>,
}

impl AudioEngine {
    /// Creates a new `AudioEngine` attempting to bind to the default audio output device.
    /// Gracefully falls back to headless mode if no output device is found or if stream creation fails.
    pub fn new() -> Self {
        match Self::try_create_hardware_engine() {
            Ok(engine) => engine,
            Err(err) => {
                log::warn!(
                    "Failed to initialize physical audio output device ({:?}); falling back to headless audio engine",
                    err
                );
                Self::new_headless()
            }
        }
    }

    fn try_create_hardware_engine() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "No default audio output device found".to_string())?;

        let supported_config = device
            .default_output_config()
            .map_err(|e| format!("Failed to get default output config: {:?}", e))?;

        let sample_format = supported_config.sample_format();
        let sample_rate = supported_config.sample_rate().0;

        let (producer, mut consumer) = RingBuffer::<AudioCommand>::new(COMMAND_QUEUE_CAPACITY);
        let clock = Arc::new(AudioClock::new(sample_rate));
        let mut internal_state = InternalAudioState::new(Arc::clone(&clock), sample_rate);

        let err_fn = |err| {
            log::error!("Audio output stream callback error: {:?}", err);
        };

        let stream = match sample_format {
            SampleFormat::F32 => {
                let config: cpal::StreamConfig = supported_config.into();
                device
                    .build_output_stream(
                        &config,
                        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                            while let Ok(cmd) = consumer.pop() {
                                internal_state.process_command(cmd);
                            }
                            internal_state.render_audio_slice(data);
                        },
                        err_fn,
                        None,
                    )
                    .map_err(|e| format!("Failed to build f32 output stream: {:?}", e))?
            }
            _ => {
                return Err(format!("Unsupported hardware sample format: {:?}", sample_format));
            }
        };

        stream
            .play()
            .map_err(|e| format!("Failed to start audio stream: {:?}", e))?;

        Ok(Self {
            clock,
            command_producer: Arc::new(Mutex::new(producer)),
            _stream: Some(stream),
            is_headless: false,
            headless_running: Arc::new(AtomicBool::new(false)),
            _headless_thread: None,
            headless_state: None,
            headless_consumer: None,
            headless_last_manual_step: None,
        })
    }

    /// Creates an `AudioEngine` in headless simulation mode (for CI, automated tests, or headless environments).
    pub fn new_headless() -> Self {
        let sample_rate = 44100;
        let (producer, consumer) = RingBuffer::<AudioCommand>::new(COMMAND_QUEUE_CAPACITY);
        let clock = Arc::new(AudioClock::new(sample_rate));
        let internal_state = Arc::new(Mutex::new(InternalAudioState::new(
            Arc::clone(&clock),
            sample_rate,
        )));
        let consumer_arc = Arc::new(Mutex::new(consumer));

        let running = Arc::new(AtomicBool::new(true));
        let running_clone = Arc::clone(&running);
        let state_clone = Arc::clone(&internal_state);
        let consumer_clone = Arc::clone(&consumer_arc);
        let last_manual_step: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let last_manual_step_clone = Arc::clone(&last_manual_step);

        let thread_handle = std::thread::spawn(move || {
            let chunk_frames = 512;
            let mut dummy_buffer = vec![0.0f32; chunk_frames * 2];
            let chunk_duration = Duration::from_secs_f64(chunk_frames as f64 / sample_rate as f64);
            while running_clone.load(Ordering::Relaxed) {
                let is_manual = {
                    let guard = last_manual_step_clone
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    guard.is_some_and(|inst| inst.elapsed() < Duration::from_millis(500))
                };
                {
                    let mut state = state_clone.lock().unwrap_or_else(|e| e.into_inner());
                    let mut consumer = consumer_clone.lock().unwrap_or_else(|e| e.into_inner());
                    while let Ok(cmd) = consumer.pop() {
                        state.process_command(cmd);
                    }
                    if !is_manual && state.is_playing {
                        state.render_audio_slice(&mut dummy_buffer);
                    }
                }
                std::thread::sleep(chunk_duration);
            }
        });

        Self {
            clock,
            command_producer: Arc::new(Mutex::new(producer)),
            _stream: None,
            is_headless: true,
            headless_running: running,
            _headless_thread: Some(thread_handle),
            headless_state: Some(internal_state),
            headless_consumer: Some(consumer_arc),
            headless_last_manual_step: Some(last_manual_step),
        }
    }

    /// Sends a command to the audio callback thread via lock-free queue.
    fn send_command(&self, cmd: AudioCommand) {
        let mut producer = self
            .command_producer
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Err(e) = producer.push(cmd) {
            log::warn!("Audio command ring buffer full, dropped command: {:?}", e);
        }
    }

    // --- Transport Controls ---

    /// Starts or resumes audio playback.
    pub fn play(&self) {
        self.clock.resume();
        self.send_command(AudioCommand::Play);
    }

    /// Pauses audio playback.
    pub fn pause(&self) {
        self.clock.pause();
        self.send_command(AudioCommand::Pause);
    }

    /// Stops audio playback and resets time to 0ms.
    pub fn stop(&self) {
        self.clock.stop();
        self.send_command(AudioCommand::Stop);
    }

    /// Seeks playback to the designated timestamp in milliseconds.
    pub fn seek(&self, ms: f64) {
        self.clock.seek_to_ms(ms);
        self.send_command(AudioCommand::SeekMs(ms));
    }

    /// Alias for seek(ms).
    pub fn seek_to_ms(&self, ms: f64) {
        self.seek(ms);
    }

    /// Configures or clears a looping playback region (e.g. for song select audio previews).
    pub fn set_loop_region(&self, region: Option<LoopRegion>) {
        self.send_command(AudioCommand::SetLoopRegion(region));
    }

    // --- Song & Hitsound Management ---

    /// Loads a decoded song buffer into the engine for background playback.
    pub fn load_song(&self, buffer: Arc<AudioBuffer>) {
        self.clock.stop();
        self.clock.set_max_duration_ms(buffer.duration_ms());
        self.send_command(AudioCommand::LoadSong(buffer));
    }

    /// Unloads the current song buffer.
    pub fn unload_song(&self) {
        self.clock.clear_max_duration_ms();
        self.clock.stop();
        self.send_command(AudioCommand::UnloadSong);
    }

    /// Registers a hitsound audio buffer by unique integer identifier.
    pub fn register_hitsound(&self, sound_id: u32, buffer: Arc<AudioBuffer>) {
        self.send_command(AudioCommand::RegisterHitsound(sound_id, buffer));
    }

    /// Triggers playback of a registered hitsound (default volume 1.0, pan 0.0).
    pub fn play_hitsound(&self, sound_id: u32) {
        self.play_hitsound_ext(sound_id, 1.0, 0.0);
    }

    /// Triggers playback of a registered hitsound with custom volume and panning.
    pub fn play_hitsound_ext(&self, sound_id: u32, volume: f32, pan: f32) {
        self.send_command(AudioCommand::PlayHitsound {
            sound_id,
            volume,
            pan,
        });
    }

    /// Triggers immediate playback of an arbitrary audio buffer as a hitsound.
    pub fn play_hitsound_buffer(&self, buffer: Arc<AudioBuffer>, volume: f32, pan: f32) {
        self.send_command(AudioCommand::PlayHitsoundBuffer {
            buffer,
            volume,
            pan,
        });
    }

    // --- Volume & Speed Controls ---

    /// Sets the song track volume.
    pub fn set_song_volume(&self, volume: f32) {
        self.send_command(AudioCommand::SetSongVolume(volume));
    }

    /// Sets the master SFX hitsound volume.
    pub fn set_sfx_volume(&self, volume: f32) {
        self.send_command(AudioCommand::SetSfxVolume(volume));
    }

    /// Sets the master overall engine volume.
    pub fn set_master_volume(&self, volume: f32) {
        self.send_command(AudioCommand::SetMasterVolume(volume));
    }

    /// Sets playback rate multiplier (e.g. 0.5x .. 2.0x).
    pub fn set_playback_rate(&self, rate: f64) {
        self.clock.set_playback_rate(rate);
        self.send_command(AudioCommand::SetPlaybackSpeed(rate));
    }

    /// Returns current playback rate.
    pub fn playback_rate(&self) -> f64 {
        self.clock.playback_rate()
    }

    // --- Offset Configuration ---

    /// Configures timing offsets.
    pub fn set_offsets(&self, global_offset_ms: f64, song_offset_ms: f64, visual_offset_ms: f64) {
        self.clock
            .set_offsets(global_offset_ms, song_offset_ms, visual_offset_ms);
        self.send_command(AudioCommand::SetOffsets {
            global_offset_ms,
            song_offset_ms,
            visual_offset_ms,
        });
    }

    /// Sets hardware output DAC buffer latency in milliseconds.
    pub fn set_hardware_latency_ms(&self, hw_latency_ms: f64) {
        self.clock.set_hardware_latency_ms(hw_latency_ms);
    }

    // --- Time & Clock Queries ---

    /// Returns current monotonic effective playback timestamp in milliseconds.
    pub fn current_time_ms(&self) -> f64 {
        self.clock.current_time_ms()
    }

    /// Returns raw unadjusted audio stream timestamp in milliseconds.
    pub fn raw_time_ms(&self) -> f64 {
        self.clock.raw_time_ms()
    }

    /// Returns gameplay hit judgment timestamp in milliseconds.
    pub fn gameplay_time_ms(&self) -> f64 {
        self.clock.gameplay_time_ms()
    }

    /// Returns visual highway rendering timestamp in milliseconds.
    pub fn visual_time_ms(&self) -> f64 {
        self.clock.visual_time_ms()
    }

    /// Returns true if the engine is actively playing.
    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    /// Returns reference to internal AudioClock.
    pub fn clock(&self) -> Arc<AudioClock> {
        Arc::clone(&self.clock)
    }

    /// Returns true if running in headless simulation mode.
    pub fn is_headless(&self) -> bool {
        self.is_headless
    }

    /// Step simulation deterministically in headless mode (used for high-speed test harnesses).
    pub fn step_headless(&self, delta_ms: f64) {
        if let Some(ref last_step) = self.headless_last_manual_step {
            *last_step.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        if let Some(ref state_mutex) = self.headless_state {
            let mut state = state_mutex.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref consumer_mutex) = self.headless_consumer {
                let mut consumer = consumer_mutex.lock().unwrap_or_else(|e| e.into_inner());
                while let Ok(cmd) = consumer.pop() {
                    state.process_command(cmd);
                }
            }
            let sample_rate = state.output_sample_rate;
            let frames_float = (delta_ms / 1000.0) * sample_rate as f64 + state.headless_frame_accum;
            let frames = frames_float.floor() as usize;
            state.headless_frame_accum = frames_float - (frames as f64);
            if frames > 0 {
                let mut dummy = vec![0.0f32; frames * 2];
                state.render_audio_slice(&mut dummy);
            }
        }
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.headless_running.store(false, Ordering::Relaxed);
    }
}

// AudioEngine Thread-Safety Assertions
unsafe impl Send for AudioEngine {}
unsafe impl Sync for AudioEngine {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_engine_headless_basic() {
        let engine = AudioEngine::new_headless();
        assert!(engine.is_headless());
        assert!(!engine.is_playing());

        engine.play();
        assert!(engine.is_playing());

        engine.step_headless(50.0);
        assert!(engine.current_time_ms() > 0.0);

        engine.pause();
        assert!(!engine.is_playing());

        engine.stop();
        assert_eq!(engine.current_time_ms(), 0.0);
    }

    #[test]
    fn test_engine_hitsounds_and_speed() {
        let engine = AudioEngine::new_headless();
        let sound = Arc::new(AudioBuffer::generate_sine(880.0, 50.0, 44100, 0.5));

        engine.register_hitsound(10, Arc::clone(&sound));
        engine.play_hitsound(10);
        engine.play_hitsound_ext(10, 0.8, -0.5);

        engine.set_playback_rate(1.25);
        assert_eq!(engine.playback_rate(), 1.25);

        engine.step_headless(20.0);
    }
}
