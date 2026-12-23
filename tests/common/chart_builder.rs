//! Fluent ChartBuilder DSL and synthetic chart test harness.
//! Supports 4K/7K modes, multi-BPM timing points, tap and hold notes,
//! beat-to-millisecond conversion, sound effect cues, temporary song directories,
//! and boundary/malformed chart generators for Tier 2 testing.

#![allow(dead_code)]

pub use emmg::core::chart::{
    Chart, ChartValidationError, Note, NoteType, SongMetadata, SoundEffect,
};
pub use emmg::core::timing::TimingPoint;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Wrapper around a temporary song directory on disk for file I/O tests.
pub struct TempSongDir {
    pub dir: TempDir,
    pub chart_path: PathBuf,
    pub audio_path: PathBuf,
    pub jacket_path: PathBuf,
}

impl TempSongDir {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Fluent builder for constructing valid, complex, or malformed synthetic charts.
#[derive(Debug, Clone)]
pub struct ChartBuilder {
    metadata: SongMetadata,
    timing_points: Vec<TimingPoint>,
    notes: Vec<Note>,
    next_note_id: u64,
}

impl Default for ChartBuilder {
    fn default() -> Self {
        Self::new_4k("Test Song", 120.0)
    }
}

impl ChartBuilder {
    /// Creates a new ChartBuilder configured for 4K mode.
    pub fn new_4k(title: &str, bpm: f64) -> Self {
        Self::new(title, bpm, "4K")
    }

    /// Creates a new ChartBuilder configured for 7K mode.
    pub fn new_7k(title: &str, bpm: f64) -> Self {
        Self::new(title, bpm, "7K")
    }

    /// Creates a generic ChartBuilder with specified mode ("4K" or "7K").
    pub fn new(title: &str, bpm: f64, mode: &str) -> Self {
        let metadata = SongMetadata {
            title: title.to_string(),
            artist: "Test Artist".to_string(),
            charter: "Test Charter".to_string(),
            source: Some("EMMG Test Suite".to_string()),
            bpm,
            audio_file: "audio.wav".to_string(),
            jacket_file: "jacket.png".to_string(),
            preview_start_ms: 0.0,
            preview_duration_ms: 10000.0,
            song_offset_ms: 0.0,
            difficulty_name: "Normal".to_string(),
            difficulty_level: 5,
            mode: mode.to_string(),
        };

        let initial_tp = TimingPoint {
            time_ms: 0.0,
            bpm,
            time_signature: (4, 4),
            scroll_speed: 1.0,
        };

        Self {
            metadata,
            timing_points: vec![initial_tp],
            notes: Vec::new(),
            next_note_id: 1,
        }
    }

    pub fn title(mut self, title: &str) -> Self {
        self.metadata.title = title.to_string();
        self
    }

    pub fn artist(mut self, artist: &str) -> Self {
        self.metadata.artist = artist.to_string();
        self
    }

    pub fn charter(mut self, charter: &str) -> Self {
        self.metadata.charter = charter.to_string();
        self
    }

    pub fn source(mut self, source: &str) -> Self {
        self.metadata.source = Some(source.to_string());
        self
    }

    pub fn mode_4k(mut self) -> Self {
        self.metadata.mode = "4K".to_string();
        self
    }

    pub fn mode_7k(mut self) -> Self {
        self.metadata.mode = "7K".to_string();
        self
    }

    pub fn initial_bpm(mut self, bpm: f64) -> Self {
        self.metadata.bpm = bpm;
        if let Some(tp) = self.timing_points.first_mut() {
            tp.bpm = bpm;
        }
        self
    }

    pub fn with_offset(mut self, offset_ms: f64) -> Self {
        self.metadata.song_offset_ms = offset_ms;
        self
    }

    pub fn song_offset(self, offset_ms: f64) -> Self {
        self.with_offset(offset_ms)
    }

    pub fn with_difficulty(mut self, name: &str, level: u32) -> Self {
        self.metadata.difficulty_name = name.to_string();
        self.metadata.difficulty_level = level;
        self
    }

    pub fn difficulty(self, name: &str, level: u32) -> Self {
        self.with_difficulty(name, level)
    }

    pub fn with_audio_file(mut self, audio_file: &str) -> Self {
        self.metadata.audio_file = audio_file.to_string();
        self
    }

    pub fn with_jacket_file(mut self, jacket_file: &str) -> Self {
        self.metadata.jacket_file = jacket_file.to_string();
        self
    }

    pub fn with_preview(mut self, start_ms: f64, duration_ms: f64) -> Self {
        self.metadata.preview_start_ms = start_ms;
        self.metadata.preview_duration_ms = duration_ms;
        self
    }

    /// Adds a timing point for dynamic tempo changes, meter shifts, or scroll speed changes.
    pub fn add_timing_point(
        mut self,
        time_ms: f64,
        bpm: f64,
        time_signature: (u32, u32),
        scroll_speed: f64,
    ) -> Self {
        self.timing_points.push(TimingPoint {
            time_ms,
            bpm,
            time_signature,
            scroll_speed,
        });
        self.timing_points
            .sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
        self
    }

    /// Adds a tap note to a specific lane at a millisecond timestamp.
    pub fn add_tap(mut self, lane: u32, time_ms: f64) -> Self {
        let id = self.next_note_id;
        self.next_note_id += 1;
        self.notes.push(Note {
            id,
            lane,
            time_ms,
            note_type: NoteType::Tap,
            sound_effect: None,
        });
        self
    }

    pub fn tap(self, lane: u32, time_ms: f64) -> Self {
        self.add_tap(lane, time_ms)
    }

    /// Adds a tap note with sound effect cue.
    pub fn add_tap_with_sfx(mut self, lane: u32, time_ms: f64, sample: &str, volume: f32) -> Self {
        let id = self.next_note_id;
        self.next_note_id += 1;
        self.notes.push(Note {
            id,
            lane,
            time_ms,
            note_type: NoteType::Tap,
            sound_effect: Some(SoundEffect {
                sample: sample.to_string(),
                volume,
            }),
        });
        self
    }

    pub fn tap_with_sound(self, lane: u32, time_ms: f64, sample: &str, volume: f32) -> Self {
        self.add_tap_with_sfx(lane, time_ms, sample, volume)
    }

    /// Adds a hold note to a specific lane with start timestamp and duration in milliseconds.
    pub fn add_hold(mut self, lane: u32, time_ms: f64, duration_ms: f64) -> Self {
        let id = self.next_note_id;
        self.next_note_id += 1;
        self.notes.push(Note {
            id,
            lane,
            time_ms,
            note_type: NoteType::Hold { duration_ms },
            sound_effect: None,
        });
        self
    }

    pub fn hold(self, lane: u32, time_ms: f64, duration_ms: f64) -> Self {
        self.add_hold(lane, time_ms, duration_ms)
    }

    /// Adds a hold note with sound effect cue.
    pub fn add_hold_with_sfx(
        mut self,
        lane: u32,
        time_ms: f64,
        duration_ms: f64,
        sample: &str,
        volume: f32,
    ) -> Self {
        let id = self.next_note_id;
        self.next_note_id += 1;
        self.notes.push(Note {
            id,
            lane,
            time_ms,
            note_type: NoteType::Hold { duration_ms },
            sound_effect: Some(SoundEffect {
                sample: sample.to_string(),
                volume,
            }),
        });
        self
    }

    /// Adds a simultaneous chord across multiple lanes at the given timestamp.
    pub fn add_chord(mut self, lanes: &[u32], time_ms: f64) -> Self {
        for &lane in lanes {
            self = self.add_tap(lane, time_ms);
        }
        self
    }

    pub fn chord(self, lanes: &[u32], time_ms: f64) -> Self {
        self.add_chord(lanes, time_ms)
    }

    /// Adds a stream of tap notes cycling through the provided lanes.
    pub fn add_stream(
        mut self,
        lanes: &[u32],
        start_time_ms: f64,
        interval_ms: f64,
        count: usize,
    ) -> Self {
        if lanes.is_empty() {
            return self;
        }
        for i in 0..count {
            let lane = lanes[i % lanes.len()];
            let time_ms = start_time_ms + i as f64 * interval_ms;
            self = self.add_tap(lane, time_ms);
        }
        self
    }

    pub fn uniform_stream(
        self,
        start_ms: f64,
        count: usize,
        interval_ms: f64,
        lane_cycle: &[u32],
    ) -> Self {
        self.add_stream(lane_cycle, start_ms, interval_ms, count)
    }

    /// Converts a musical beat to millisecond timestamp based on the registered timing points.
    pub fn beat_to_ms(&self, target_beat: f64) -> f64 {
        emmg::core::timing::beat_to_ms(&self.timing_points, target_beat, self.metadata.bpm)
    }

    /// Adds a tap note placed at a musical beat position.
    pub fn tap_beat(self, lane: u32, beat: f64) -> Self {
        let ms = self.beat_to_ms(beat);
        self.add_tap(lane, ms)
    }

    /// Adds a hold note specified with musical beat position and duration in beats.
    pub fn hold_beat(self, lane: u32, start_beat: f64, duration_beats: f64) -> Self {
        let start_ms = self.beat_to_ms(start_beat);
        let end_ms = self.beat_to_ms(start_beat + duration_beats);
        let duration_ms = end_ms - start_ms;
        self.add_hold(lane, start_ms, duration_ms)
    }

    /// Finalizes and sorts notes by timestamp, building a valid `Chart`.
    pub fn build(mut self) -> Chart {
        self.notes
            .sort_by(|a, b| a.time_ms.partial_cmp(&b.time_ms).unwrap());
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: self.metadata,
            timing_points: self.timing_points,
            notes: self.notes,
        }
    }

    /// Serializes the chart into a pretty-printed JSON string.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.clone().build()).expect("Failed to serialize chart to JSON")
    }

    pub fn to_json_string(&self) -> String {
        self.to_json()
    }

    /// Creates a complete self-contained temporary directory with `chart.json`, synthetic WAV audio, and dummy jacket PNG.
    pub fn create_temp_song_dir(&self, audio_duration_secs: f32) -> TempSongDir {
        let temp_dir = tempfile::tempdir().expect("Failed to create temporary song directory");
        let dir_path = temp_dir.path();

        let chart = self.clone().build();
        let chart_json = serde_json::to_string_pretty(&chart).expect("Failed to serialize chart");
        let chart_path = dir_path.join("chart.json");
        std::fs::write(&chart_path, chart_json).expect("Failed to write chart.json");

        let audio_path = dir_path.join(&chart.metadata.audio_file);
        let samples = crate::common::mock_audio::MockAudioGenerator::sine_wave(
            440.0,
            audio_duration_secs,
            44100,
            0.5,
        );
        crate::common::mock_audio::MockAudioGenerator::write_wav_file(&audio_path, &samples, 44100)
            .expect("Failed to write synthetic WAV audio");

        let jacket_path = dir_path.join(&chart.metadata.jacket_file);
        // Valid 1x1 dummy PNG bytes (67 bytes)
        let dummy_png: [u8; 67] = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&jacket_path, dummy_png).expect("Failed to write dummy jacket PNG");

        let manifest = emmg::core::package::PackageManifest {
            package: emmg::core::package::PackageMetadata {
                id: "temp_song".to_string(),
                name: Some(chart.metadata.title.clone()),
                version: Some("1.0.0".to_string()),
                author: Some(chart.metadata.artist.clone()),
                description: None,
            },
            songs: vec![emmg::core::package::SongManifestEntry {
                id: "main".to_string(),
                title: chart.metadata.title.clone(),
                artist: chart.metadata.artist.clone(),
                source: chart.metadata.source.clone(),
                bpm: Some(chart.metadata.bpm),
                audio: chart.metadata.audio_file.clone(),
                jacket: Some(chart.metadata.jacket_file.clone()),
                preview_start_ms: Some(chart.metadata.preview_start_ms),
                preview_duration_ms: Some(chart.metadata.preview_duration_ms),
                song_offset_ms: Some(chart.metadata.song_offset_ms),
            }],
            charts: vec![emmg::core::package::ChartManifestEntry {
                id: "default".to_string(),
                song: "main".to_string(),
                file: "chart.json".to_string(),
                charter: Some(chart.metadata.charter.clone()),
                difficulty_name: Some(chart.metadata.difficulty_name.clone()),
                difficulty_level: Some(chart.metadata.difficulty_level),
                mode: Some(chart.metadata.mode.clone()),
                jacket: None,
            }],
        };
        std::fs::write(
            dir_path.join(emmg::core::package::PACKAGE_MANIFEST_FILENAME),
            manifest
                .to_toml_string()
                .expect("Failed to serialize package.toml"),
        )
        .expect("Failed to write package.toml");

        TempSongDir {
            dir: temp_dir,
            chart_path,
            audio_path,
            jacket_path,
        }
    }

    // --- Boundary & Malformed Chart Generators for Tier 2 Tests ---

    /// Generates a malformed chart with empty timing points.
    pub fn build_with_empty_timing_points(mut self) -> Chart {
        self.timing_points.clear();
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: self.metadata,
            timing_points: self.timing_points,
            notes: self.notes,
        }
    }

    /// Generates a malformed chart with negative BPM.
    pub fn build_with_negative_bpm(mut self) -> Chart {
        self.metadata.bpm = -120.0;
        if let Some(tp) = self.timing_points.first_mut() {
            tp.bpm = -120.0;
        }
        Chart {
            schema_version: "1.0.0".to_string(),
            metadata: self.metadata,
            timing_points: self.timing_points,
            notes: self.notes,
        }
    }

    /// Generates a chart with a note on an invalid/out-of-bounds lane.
    pub fn build_with_out_of_bound_lane(mut self, invalid_lane: u32) -> Chart {
        self = self.add_tap(invalid_lane, 1000.0);
        self.build()
    }

    /// Generates a chart with overlapping notes in the same lane.
    pub fn build_with_overlapping_holds(mut self, lane: u32, start_ms: f64) -> Chart {
        self = self.add_hold(lane, start_ms, 1000.0);
        self = self.add_hold(lane, start_ms + 500.0, 1000.0);
        self.build()
    }

    /// Generates a chart with a negative duration hold note.
    pub fn build_with_negative_hold_duration(mut self, lane: u32, start_ms: f64) -> Chart {
        self = self.add_hold(lane, start_ms, -100.0);
        self.build()
    }
}
