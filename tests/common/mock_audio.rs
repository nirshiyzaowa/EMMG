//! Synthetic audio buffer generation, deterministic audio clock simulation, and hitsound spy.
//! Eliminates physical sound card dependencies for sample-accurate timing and waveform tests.

#![allow(dead_code)]

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Synthetic in-memory audio buffer holding stereo f32 PCM samples.
#[derive(Debug, Clone)]
pub struct MockAudioBuffer {
    pub samples: Vec<f32>,
    pub channels: u16,
    pub sample_rate: u32,
}

impl MockAudioBuffer {
    pub fn new(samples: Vec<f32>, channels: u16, sample_rate: u32) -> Self {
        Self {
            samples,
            channels,
            sample_rate,
        }
    }

    pub fn duration_ms(&self) -> f64 {
        let frames = self.samples.len() / self.channels as usize;
        (frames as f64 / self.sample_rate as f64) * 1000.0
    }

    pub fn total_frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }

    /// Computes Min/Max amplitude peak envelope buckets for timeline editor waveform visualization.
    pub fn compute_waveform_peaks(&self, bins_per_sec: usize) -> Vec<(f32, f32)> {
        let frames_per_bin = (self.sample_rate as usize / bins_per_sec).max(1);
        let total_frames = self.total_frames();
        let total_bins = total_frames.div_ceil(frames_per_bin);
        let mut peaks = Vec::with_capacity(total_bins);

        for bin_idx in 0..total_bins {
            let start_frame = bin_idx * frames_per_bin;
            let end_frame = (start_frame + frames_per_bin).min(total_frames);
            let mut min_val = 0.0f32;
            let mut max_val = 0.0f32;

            for frame in start_frame..end_frame {
                for ch in 0..self.channels as usize {
                    let sample = self.samples[frame * self.channels as usize + ch];
                    if sample < min_val {
                        min_val = sample;
                    }
                    if sample > max_val {
                        max_val = sample;
                    }
                }
            }
            peaks.push((min_val, max_val));
        }

        peaks
    }

    /// Computes RMS (Root Mean Square) energy envelope buckets for timeline audio analysis.
    pub fn compute_rms_peaks(&self, bins_per_sec: usize) -> Vec<f32> {
        let frames_per_bin = (self.sample_rate as usize / bins_per_sec).max(1);
        let total_frames = self.total_frames();
        let total_bins = total_frames.div_ceil(frames_per_bin);
        let mut rms_values = Vec::with_capacity(total_bins);

        for bin_idx in 0..total_bins {
            let start_frame = bin_idx * frames_per_bin;
            let end_frame = (start_frame + frames_per_bin).min(total_frames);
            let mut sum_squares = 0.0f64;
            let count = (end_frame - start_frame) * self.channels as usize;

            for frame in start_frame..end_frame {
                for ch in 0..self.channels as usize {
                    let sample = self.samples[frame * self.channels as usize + ch] as f64;
                    sum_squares += sample * sample;
                }
            }

            if count > 0 {
                let rms = (sum_squares / count as f64).sqrt() as f32;
                rms_values.push(rms);
            } else {
                rms_values.push(0.0);
            }
        }

        rms_values
    }
}

/// Synthetic PCM generator for unit and integration testing.
pub struct MockAudioGenerator;

impl MockAudioGenerator {
    /// Generates interleaved stereo f32 sine wave samples.
    pub fn sine_wave(freq_hz: f32, duration_secs: f32, sample_rate: u32, amplitude: f32) -> Vec<f32> {
        let total_frames = (duration_secs * sample_rate as f32) as usize;
        let mut buffer = Vec::with_capacity(total_frames * 2);
        for i in 0..total_frames {
            let t = i as f32 / sample_rate as f32;
            let sample = (t * freq_hz * 2.0 * std::f32::consts::PI).sin() * amplitude;
            buffer.push(sample); // Left channel
            buffer.push(sample); // Right channel
        }
        buffer
    }

    /// Generates interleaved stereo silence.
    pub fn silence(duration_secs: f32, sample_rate: u32, channels: u16) -> Vec<f32> {
        let total_samples = (duration_secs * sample_rate as f32) as usize * channels as usize;
        vec![0.0; total_samples]
    }

    /// Generates metronome click pulses at exact beat intervals.
    pub fn metronome_clicks(bpm: f64, num_beats: usize, sample_rate: u32) -> Vec<f32> {
        let beat_duration_secs = 60.0 / bpm;
        let total_secs = beat_duration_secs * num_beats as f64;
        let mut samples = Self::silence(total_secs as f32, sample_rate, 2);

        let samples_per_beat = (beat_duration_secs * sample_rate as f64) as usize;
        for b in 0..num_beats {
            let start_frame = b * samples_per_beat;
            let burst_frames = ((0.010 * sample_rate as f32) as usize).min(samples_per_beat);
            for i in 0..burst_frames {
                let frame = start_frame + i;
                if frame * 2 + 1 < samples.len() {
                    let s = (i as f32 * 1000.0 * 2.0 * std::f32::consts::PI / sample_rate as f32).sin();
                    samples[frame * 2] = s;
                    samples[frame * 2 + 1] = s;
                }
            }
        }
        samples
    }

    /// Generates an impulse train (1-sample delta spikes at given intervals).
    pub fn impulse_train(interval_secs: f32, duration_secs: f32, sample_rate: u32) -> Vec<f32> {
        let total_frames = (duration_secs * sample_rate as f32) as usize;
        let interval_frames = (interval_secs * sample_rate as f32) as usize;
        let mut samples = vec![0.0; total_frames * 2];
        if interval_frames > 0 {
            for frame in (0..total_frames).step_by(interval_frames) {
                samples[frame * 2] = 1.0;
                samples[frame * 2 + 1] = 1.0;
            }
        }
        samples
    }

    /// Converts float samples into standard 16-bit PCM WAV bytes in memory.
    pub fn samples_to_wav_bytes(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<u8> {
        let spec = hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = hound::WavWriter::new(&mut cursor, spec)
                .expect("Failed to create WAV writer in memory");
            for &s in samples {
                let sample_i16 = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                writer
                    .write_sample(sample_i16)
                    .expect("Failed to write PCM sample");
            }
            writer.finalize().expect("Failed to finalize WAV in memory");
        }
        cursor.into_inner()
    }

    /// Writes synthetic PCM float samples as a 16-bit stereo WAV file to disk.
    pub fn write_wav_file(path: &Path, samples: &[f32], sample_rate: u32) -> std::io::Result<()> {
        let bytes = Self::samples_to_wav_bytes(samples, sample_rate, 2);
        std::fs::write(path, bytes)
    }

    /// Creates a synthetic MockAudioBuffer.
    pub fn create_buffer(samples: Vec<f32>, sample_rate: u32, channels: u16) -> MockAudioBuffer {
        MockAudioBuffer::new(samples, channels, sample_rate)
    }
}

/// Recorded event of a hitsound trigger.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedHitsound {
    pub time_ms: f64,
    pub sample_name: String,
    pub volume: f32,
}

/// Mock hitsound mixer and spy.
#[derive(Debug, Default, Clone)]
pub struct MockHitsoundMixer {
    pub played_sounds: Vec<RecordedHitsound>,
}

impl MockHitsoundMixer {
    pub fn new() -> Self {
        Self {
            played_sounds: Vec::new(),
        }
    }

    pub fn play(&mut self, sample_name: &str, time_ms: f64, volume: f32) {
        self.played_sounds.push(RecordedHitsound {
            time_ms,
            sample_name: sample_name.to_string(),
            volume,
        });
    }

    pub fn trigger_hitsound(&mut self, sample_name: &str, time_ms: f64, volume: f32) {
        self.play(sample_name, time_ms, volume);
    }

    pub fn recorded_hitsounds(&self) -> &[RecordedHitsound] {
        &self.played_sounds
    }

    pub fn clear(&mut self) {
        self.played_sounds.clear();
    }
}

/// Sample-accurate monotonic Virtual/Mock Audio Clock.
#[derive(Debug)]
pub struct MockAudioClock {
    sample_rate: u32,
    current_time_ms: f64,
    last_reported_time_ms: f64,
    global_offset_ms: f64,
    song_offset_ms: f64,
    visual_offset_ms: f64,
    is_paused: bool,
    pause_time_ms: f64,
    frames_played: Arc<AtomicU64>,
}

impl MockAudioClock {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            current_time_ms: 0.0,
            last_reported_time_ms: 0.0,
            global_offset_ms: 0.0,
            song_offset_ms: 0.0,
            visual_offset_ms: 0.0,
            is_paused: false,
            pause_time_ms: 0.0,
            frames_played: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn set_offsets(&mut self, global_offset_ms: f64, song_offset_ms: f64, visual_offset_ms: f64) {
        self.global_offset_ms = global_offset_ms;
        self.song_offset_ms = song_offset_ms;
        self.visual_offset_ms = visual_offset_ms;
    }

    pub fn advance_ms(&mut self, delta_ms: f64) {
        if !self.is_paused {
            self.current_time_ms += delta_ms;
            let added_frames = ((delta_ms / 1000.0) * self.sample_rate as f64) as u64;
            self.frames_played.fetch_add(added_frames, Ordering::SeqCst);
        }
    }

    pub fn advance_time_ms(&mut self, delta_ms: f64) {
        self.advance_ms(delta_ms);
    }

    pub fn set_time_ms(&mut self, time_ms: f64) {
        self.current_time_ms = time_ms.max(0.0);
        let total_frames = ((self.current_time_ms / 1000.0) * self.sample_rate as f64) as u64;
        self.frames_played.store(total_frames, Ordering::SeqCst);
        self.last_reported_time_ms = self.current_time_ms;
        self.pause_time_ms = self.current_time_ms;
    }

    pub fn seek_to_ms(&mut self, target_ms: f64) {
        self.set_time_ms(target_ms);
    }

    pub fn pause(&mut self) {
        if !self.is_paused {
            self.pause_time_ms = self.current_time_ms();
            self.is_paused = true;
        }
    }

    pub fn resume(&mut self) {
        if self.is_paused {
            self.is_paused = false;
            self.last_reported_time_ms = self.pause_time_ms;
        }
    }

    pub fn is_playing(&self) -> bool {
        !self.is_paused
    }

    /// Returns sample-accurate monotonic effective time in milliseconds with offsets applied.
    pub fn current_time_ms(&mut self) -> f64 {
        if self.is_paused {
            return self.pause_time_ms;
        }
        let raw_time = self.current_time_ms + self.global_offset_ms + self.song_offset_ms
            - self.visual_offset_ms;
        let monotonic = raw_time.max(self.last_reported_time_ms);
        self.last_reported_time_ms = monotonic;
        monotonic
    }

    /// Returns current audio frames played counter.
    pub fn frames_played(&self) -> u64 {
        self.frames_played.load(Ordering::SeqCst)
    }
}

/// Complete Mock Audio Device combining clock and hitsound mixer for tests.
pub struct MockAudioDevice {
    pub clock: MockAudioClock,
    pub mixer: MockHitsoundMixer,
}

impl MockAudioDevice {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            clock: MockAudioClock::new(sample_rate),
            mixer: MockHitsoundMixer::new(),
        }
    }

    pub fn play(&mut self) {
        self.clock.resume();
    }

    pub fn pause(&mut self) {
        self.clock.pause();
    }

    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    pub fn seek_to_ms(&mut self, time_ms: f64) {
        self.clock.seek_to_ms(time_ms);
    }

    pub fn advance_time_ms(&mut self, delta_ms: f64) {
        self.clock.advance_ms(delta_ms);
    }

    pub fn set_offsets(&mut self, global_offset_ms: f64, song_offset_ms: f64) {
        self.clock.set_offsets(global_offset_ms, song_offset_ms, 0.0);
    }

    pub fn current_time_ms(&mut self) -> f64 {
        self.clock.current_time_ms()
    }

    pub fn trigger_hitsound(&mut self, sample_name: &str, volume: f32) {
        let t = self.clock.current_time_ms();
        self.mixer.play(sample_name, t, volume);
    }

    pub fn recorded_hitsounds(&self) -> &[RecordedHitsound] {
        self.mixer.recorded_hitsounds()
    }

    pub fn clear_hitsounds(&mut self) {
        self.mixer.clear();
    }
}
