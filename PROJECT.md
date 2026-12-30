# Project: Even More Music Games (EMMG)

## Architecture

EMMG is a modular, high-performance rhythm game and chart editor built in Rust using GPUI and a 100% strictly permissive audio engine (Apache-2.0 / MIT / BSD compatible).

```
┌─────────────────────────────────────────────────────────────────────────────┐
│                            EMMG Application (GPUI)                          │
│                                                                             │
│  ┌───────────────┐ ┌───────────────┐ ┌───────────────┐ ┌─────────────────┐  │
│  │  Song Select  │ │   Gameplay    │ │ Chart Editor  │ │ Results & Setup │  │
│  │   Screen      │ │ (GPUI Canvas) │ │(Timeline GUI) │ │     Screens     │  │
│  └───────┬───────┘ └───────┬───────┘ └───────┬───────┘ └────────┬────────┘  │
└──────────┼─────────────────┼─────────────────┼──────────────────┼───────────┘
           │                 │                 │                  │
┌──────────▼─────────────────▼─────────────────▼──────────────────▼───────────┐
│                           Editor & Gameplay Layer                           │
│                                                                             │
│  ┌────────────────────────────────────┐ ┌────────────────────────────────┐  │
│  │        emmg_engine                 │ │        emmg_editor             │  │
│  │  - 4K / 7K Vertical Lane Modes     │ │  - Timeline Track & Grid Snap  │  │
│  │  - Tap & Hold Note State Machines  │ │  - Note Add/Delete/Move/Resize │  │
│  │  - Real-time Input & Judgment Loop │ │  - Undo/Redo (Command Pattern) │  │
│  │  - Score & Combo Tracking          │ │  - Audio Scrubbing & Test Play │  │
│  └─────────────────┬──────────────────┘ └────────────────┬───────────────┘  │
└────────────────────┼─────────────────────────────────────┼──────────────────┘
                     │                                     │
┌────────────────────▼─────────────────────────────────────▼──────────────────┐
│                             Core & Audio Layer                              │
│                                                                             │
│  ┌────────────────────────────────────┐ ┌────────────────────────────────┐  │
│  │        emmg_core                   │ │        emmg_audio              │  │
│  │  - Chart JSON Schema & Validation  │ │  - Strictly Permissive Audio   │  │
│  │  - Timing Points (BPM, ms <-> beat)│ │    (cpal + hound/minimp3/etc.) │  │
│  │  - Hit Windows (Marvelous..Miss)   │ │  - In-Memory Stereo PCM Buffer │  │
│  │  - 1,000,000 Point Scoring & Grade │ │  - High-Precision Audio Clock  │  │
│  │  - Modular GameMode/State Traits   │ │  - Zero-Latency Hitsound Mixer │  │
│  └────────────────────────────────────┘ └────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────────────────┘
```

## Feature Inventory

| # | Feature | Description | Milestone | Source |
|---|---------|-------------|-----------|--------|
| F1 | Strict Permissive Licensing | All source and dependencies Apache-2.0 / MIT / BSD compliant with zero copyleft | M1 | ORIGINAL_REQUEST §R3 |
| F2 | JSON Chart Schema | Structured chart format with metadata, timing points, notes (tap/hold), sound cues | M1 | ORIGINAL_REQUEST §R1 |
| F3 | Timing & Beat Converter | Piecewise linear conversion between millisecond timestamps and musical beat positions | M1 | Survey Explorer 2 |
| F4 | Hit Judgment System | Accurate tiered hit windows (Marvelous: ±22.5ms, Great: ±45ms, Good: ±90ms, Bad: ±135ms, Miss) | M1 | ORIGINAL_REQUEST §R1 |
| F5 | Scoring & Grade System | Standard 1,000,000 point scoring (900k base + 100k combo) with accuracy % and SS..F grades | M1 | ORIGINAL_REQUEST §R1 |
| F6 | Modular Game Mode Traits | Extensible trait interfaces (`GameMode`, `GameState`, `Playfield`) for game variations | M1 | ORIGINAL_REQUEST §R1 |
| F7 | Permissive Audio Decoder | Multi-format decoding (WAV via hound, MP3 via minimp3, FLAC via claxon, OGG via lewton) | M2 | Survey Explorer 1 |
| F8 | In-Memory Audio Buffer | Interleaved stereo f32 PCM buffer for O(1) random seeking and instant scrubbing | M2 | Survey Explorer 1 |
| F9 | High-Precision Audio Clock | Atomic sample counter combined with monotonic Instant interpolation and offset calibration | M2 | ORIGINAL_REQUEST §R1 |
| F10 | Hitsound & Mixer System | Multi-channel real-time SFX playback mixed directly into audio stream | M2 | Survey Explorer 2 |
| F11 | Vertical Lane 4K Mode | 4-lane vertical scrolling gameplay with configurable key bindings | M3 | ORIGINAL_REQUEST §R1 |
| F12 | Vertical Lane 7K Mode | 7-lane vertical scrolling gameplay with configurable key bindings | M3 | ORIGINAL_REQUEST §R1 |
| F13 | Tap Note Mechanics | Press-time judgment evaluation, visual receptor hit feedback | M3 | ORIGINAL_REQUEST §R1 |
| F14 | Hold Note Mechanics | Initial head hit, continuous hold tracking, 100ms switch chatter grace period, tail release | M3 | ORIGINAL_REQUEST §R1 |
| F15 | Real-Time Input Engine | Low-latency key press/release event processing mapped to game lane actions | M3 | ORIGINAL_REQUEST §R1 |
| F16 | Health & Life Gauge | Removed (no life gauge / stage fail mechanic) | M3 | Survey Explorer 2 |
| F17 | Timeline Editor Layout | Multi-lane timeline editor with beat divisions, cursor, and lane highway | M4 | ORIGINAL_REQUEST §R2 |
| F18 | Grid Snapping & Colors | Musical division quantization (1/1 white, 1/2 yellow, 1/4 red, 1/8 blue, 1/16 orange, etc.) | M4 | ORIGINAL_REQUEST §R2 |
| F19 | Note Editing Operations | Place tap/hold notes, drag/move, resize hold length, delete notes via keyboard/mouse | M4 | ORIGINAL_REQUEST §R2 |
| F20 | Undo/Redo Engine | Full Command pattern history stack for all note and timing point operations | M4 | Survey Explorer 3 |
| F21 | Audio Scrubbing & Seek | Interactive scrub bar, spacebar toggle, variable playback rate (0.5x..1.0x) | M4 | ORIGINAL_REQUEST §R2 |
| F22 | Chart Save & Validation | Save chart to JSON file, validate integrity, sort timestamps, compute stats | M4 | ORIGINAL_REQUEST §R2 |
| F23 | Seamless Test-Play | Instant launch into gameplay from cursor/start, returning cleanly to editor on escape/finish | M4 | ORIGINAL_REQUEST §R2 |
| F24 | GPUI Canvas Highway | High-framerate GPU-accelerated canvas rendering of falling notes, lasers, and receptors | M5 | ORIGINAL_REQUEST §R4 |
| F25 | Song Select Screen | Song list carousel, difficulty selection, audio preview loop, jacket art display, ZIP song package import | M5 | ORIGINAL_REQUEST §R4 |
| F26 | Gameplay UI & HUD | Score, combo, accuracy, judgment splash animations, lane lighting, pause overlay | M5 | ORIGINAL_REQUEST §R4 |
| F27 | Results Screen | Final score, max combo, judgment breakdown, accuracy %, grade badge, retry/continue | M5 | ORIGINAL_REQUEST §R4 |
| F28 | Settings & Offset Calibration | Key bindings configuration, Hi-Speed slider, volume controls, interactive tap calibration | M5 | ORIGINAL_REQUEST §R4 |
| F29 | E2E & Adversarial Hardening | 100% pass of Tiers 1-4 requirement tests and Tier 5 adversarial edge case tests | M6 | ORIGINAL_REQUEST §Acceptance Criteria |

## Milestones

| # | Name | Scope | Dependencies | Status |
|---|------|-------|-------------|--------|
| M1 | Core Rhythm Engine & Data Models | `emmg_core`: Chart schema, timing, judgment windows, scoring, modular traits | none | DONE |
| M2 | Permissive Audio Engine & Clock Sync | `emmg_audio`: cpal audio output, WAV/MP3/FLAC/OGG decoders, audio clock, mixer | M1 | DONE |
| M3 | Vertical Lane Gameplay Engine | `emmg_engine`: 4K/7K modes, tap/hold note logic, real-time input loop | M1, M2 | DONE |
| M4 | Chart Timeline Editor Engine | `emmg_editor`: Grid snap, note editing, undo/redo, scrubbing, save, test-play bridge | M1, M2, M3 | DONE |
| M5 | Complete GPUI App UI & Flow | `emmg_app`: GPUI Canvas renderer, Song Select, Gameplay, Results, Settings screens | M1, M2, M3, M4 | DONE |
| M6 | E2E Integration & Adversarial Hardening | Full system validation, Tier 1-4 requirement tests, Tier 5 whitebox adversarial tests | M1, M2, M3, M4, M5 | DONE |

## Interface Contracts

### emmg_core ↔ emmg_audio
- `emmg_core::Chart` provides `audio_path: String`, `initial_bpm: f64`, and `offset_ms: i64`.
- `emmg_audio::AudioEngine` provides `play()`, `pause()`, `seek(ms: f64)`, `set_loop_region(Option<LoopRegion>)`, `current_time_ms() -> f64`, `is_playing() -> bool`, `play_hitsound(sound_id: u32)`.
- `emmg_audio::AudioClock` supplies monotonic, sub-millisecond interpolated timestamps adjusted for hardware and user latency offsets.

### emmg_core ↔ emmg_engine
- `emmg_core::Chart` and `emmg_core::GameMode` initialize `emmg_engine::VerticalLaneState`.
- `emmg_engine::VerticalLaneState::update(audio_time_ms: f64)` advances note positions, updates hold notes, triggers auto-miss for overdue notes.
- `emmg_engine::VerticalLaneState::handle_input(event: InputEvent) -> Option<JudgmentResult>` yields hit feedback.
- `emmg_engine::VerticalLaneState::get_score() -> ScoreState` provides real-time score, combo, and judgment counts.

### emmg_engine ↔ emmg_editor
- `emmg_editor::EditorState` mutates `emmg_core::Chart` via `UndoStack::execute(Box<dyn EditorCommand>)` (`AddNoteCommand`, `DeleteNoteCommand`, `MoveNoteCommand`, `ResizeHoldCommand`, `AddTimingPointCommand`, `BatchCommand`, `UpdateChartMetadataCommand`, `UpdateTimingPointCommand`, `DeleteTimingPointCommand`, `UpdateNoteSoundCommand`).
- `EditorState` tracks `is_dirty`, `source_path`, and `audio_path`, and exposes `mark_saved()`, `can_place_note(...)`, `active_bpm_at(time_ms)`, `active_time_signature_at(time_ms)`, `quantize_time(time_ms)`, and `start_test_play(from_cursor: bool) -> (VerticalLaneState, f64)`.
- `emmg_editor::WaveformTrack` generates peak/RMS envelope bins (`from_audio_buffer`, `bins_in_range`) for synchronized timeline rendering.

### emmg_engine & emmg_editor ↔ emmg_app (GPUI)
- `AppRouter` manages active `Screen` (`Title`, `SongSelectPlay(SongSelectScreen)`, `SongSelectEditor(SongSelectScreen)`, `Gameplay(GameplayScreen)`, `Editor(EditorScreen)`, `Results(ResultsScreen)`) plus `settings_overlay: Option<SettingsScreen>` and ZIP song package importing (`import_songs_from_zip`, `import_songs_from_zips`).
- `AppRouter::goto_editor_with_song(&mut self, song, source_path, waveform)` initializes the DAW editor with decoded audio waveform and source file tracking.
- `EditorScreen` (`src/ui/screens/editor.rs`) provides pure-Rust DAW state & geometry (`InspectorTab`, `LayoutRect`, `EditorLayoutMetrics`, `TimelineViewport`, `DragOperation`, `HoverTarget`, pointer hit-testing/drag state machine, musical time formatting, and undoable editing helpers).
- `src/ui/editor_view.rs` renders the 5-region simplified DAW workspace (Header Transport Bar, Left Tool Rail, Timeline Control Strip + Beat Ruler + Audio Waveform + 4K/7K Lane Tracks, Collapsible Scrollable Right Inspector, Status Bar, and Unsaved Changes confirmation modal) and handles native GPUI (`prompt_for_paths` / `prompt_for_new_path`) Open/Save/Save As file dialogs and editor shortcuts.
- `EditorReturnContext` (`src/ui/app.rs`) preserves the `EditorScreen` snapshot (including `UndoStack`, cursor, dirty flag) and decoded `AudioBuffer` across Test Play (`T` / `Shift+T` / `▶ Test`) and `Results` Retry/Exit roundtrips.
- `src/main.rs` supports `--editor [optional_pkg_chart_id_or_path]` to launch directly into the DAW editor (defaulting to `sample_song/4k_normal`) via `run_app_with_settings`. Dev builds (`cfg!(debug_assertions)`) resolve songs from `cwd/assets/songs`, while release builds use `<app_data_dir>/songs` (auto-created empty if absent; macOS: `~/Library/Application Support/EMMG/songs`, Windows: `%APPDATA%\EMMG\songs`, Linux: `$XDG_DATA_HOME/EMMG/songs` or `~/.local/share/EMMG/songs`). User settings are persisted to `<app_data_dir>/settings.json`.
- High-framerate rendering calls `window.request_animation_frame()` during gameplay and editor playback.

## Code Layout

```
/Users/ryo/programming/EMMG/
├── AGENTS.md                   # Project operational rules and engineering constraints
├── Cargo.toml                  # Unified crate Cargo manifest
├── Cargo.lock                  # Locked dependency versions
├── build.rs                    # Windows icon & executable metadata resource embedding (winresource)
├── LICENSE                     # Apache-2.0 License file
├── about.toml                  # cargo-about accepted permissive licenses config
├── about.hbs                   # cargo-about HTML template
├── license.html                # Generated third-party license report
├── PROJECT.md                  # Project architecture & master milestone record
├── .agents/                    # Project customizations (skills/, plugins/emmg-subagents/)
├── assets/                     # Sample songs, audio files, jacket images, hitsounds, platform icons
│   ├── macos/
│   │   └── AppIcon.png         # Source icon image used to build AppIcon.icns
│   ├── windows/
│   │   └── AppIcon.ico         # Multi-resolution Windows icon embedded as resource ID 1
│   ├── songs/                  # Package directories (each with package.toml)
│   │   ├── sample_song/
│   │   │   ├── package.toml    # Package metadata, songs & charts manifest
│   │   │   ├── chart_4k.json
│   │   │   ├── chart_7k.json
│   │   │   ├── audio.wav
│   │   │   └── jacket.png
│   │   └── wedding march/
│   │       ├── package.toml
│   │       ├── chart_4k.json
│   │       ├── audio.wav
│   │       └── jacket.png
│   └── sounds/
│       ├── clap.wav
│       ├── hold_tick.wav
│       └── tap.wav
├── src/
│   ├── lib.rs                  # Library entry re-exporting modules
│   ├── main.rs                 # GPUI Application binary entry point (--headless, --editor [path])
│   ├── bin/
│   │   └── generate_assets.rs  # Sample song/chart/SFX asset generator binary
│   ├── core/                   # emmg_core
│   │   ├── mod.rs
│   │   ├── chart.rs            # JSON chart data structures & serde logic
│   │   ├── import.rs           # Safe ZIP song/chart package importer (`import_song_packages_from_zip`)
│   │   ├── package.rs          # package.toml manifest, ContentId (pkg/item), PackageCatalog
│   │   ├── paths.rs            # Cross-platform OS app data dir, songs dir, and settings.json path resolution
│   │   ├── timing.rs           # TimingPoint, beat_to_ms, ms_to_beat converter
│   │   ├── judgment.rs         # JudgmentWindow, HitJudgment, timing evaluation
│   │   ├── scoring.rs          # 1,000,000 max score, accuracy %, grade calculation
│   │   └── mode.rs             # Modular GameMode & GameState traits
│   ├── audio/                  # emmg_audio
│   │   ├── mod.rs
│   │   ├── buffer.rs           # In-memory decoded stereo f32 PCM buffer
│   │   ├── clock.rs            # High-precision audio clock with atomic interpolation
│   │   ├── decoders/           # Permissive decoders (hound, minimp3, claxon, lewton)
│   │   │   ├── mod.rs
│   │   │   ├── wav.rs
│   │   │   ├── mp3.rs
│   │   │   ├── flac.rs
│   │   │   └── ogg.rs
│   │   ├── engine.rs           # cpal stream management, play/pause/seek
│   │   ├── hitsounds.rs        # Embedded built-in hitsound WAV assets (`include_bytes!`)
│   │   └── mixer.rs            # Real-time multi-channel hitsound SFX mixer
│   ├── engine/                 # emmg_engine
│   │   ├── mod.rs
│   │   ├── lane.rs             # 4K / 7K vertical lane data structures & note active list
│   │   ├── note.rs             # TapNote, HoldNote state machine (Press/Hold/Release)
│   │   ├── input.rs            # Key event to lane action mapper
│   │   └── state.rs            # VerticalLaneState gameplay simulation loop
│   ├── editor/                 # emmg_editor
│   │   ├── mod.rs
│   │   ├── state.rs            # EditorState: cursor, selection, zoom, dirty tracking, validation helpers
│   │   ├── grid.rs             # Musical division snapping (1/1 .. 1/64, triplets)
│   │   ├── command.rs          # Undo/Redo commands (Note, Batch, Metadata, TimingPoint, NoteSound)
│   │   ├── waveform.rs         # Min/Max RMS audio waveform peak generator
│   │   └── test_play.rs        # Seamless test-play launcher and return context
│   └── ui/                     # emmg_ui (GPUI)
│       ├── mod.rs
│       ├── app.rs              # AppRouter, AppView, EditorReturnContext, audio/test-play wiring
│       ├── canvas.rs           # High-framerate GPUI Canvas highway renderer
│       ├── editor_view.rs      # Simplified DAW-style editor view, timeline canvas, inspector, file dialogs
│       ├── screens/
│       │   ├── mod.rs
│       │   ├── song_select.rs  # Song carousel, jacket preview, difficulty selector, audio preview controller
│       │   ├── gameplay.rs     # Real-time gameplay screen with HUD & pause
│       │   ├── editor.rs       # Pure-Rust DAW EditorScreen model, EditorLayoutMetrics, TimelineViewport
│       │   ├── results.rs      # Score breakdown, accuracy %, grade badge
│       │   └── settings.rs     # Key bindings, volume, interactive offset wizard
│       └── components/         # Reusable UI widgets (buttons, modals, sliders)
│           ├── mod.rs
│           ├── button.rs
│           ├── modal.rs
│           └── slider.rs
└── tests/                      # Comprehensive E2E & Tier 1-5 test suite
    ├── common/                 # Test harness, mock audio, synthetic chart generator
    ├── test_common_harness.rs  # Common harness self-tests & license audit
    ├── tier1_feature.rs        # Tier 1: Feature coverage (>=5 per feature)
    ├── tier2_boundary.rs       # Tier 2: Boundary & corner cases
    ├── tier3_interaction.rs    # Tier 3: Cross-feature pairwise interactions
    ├── tier4_scenarios.rs      # Tier 4: Real-world application scenarios entry
    ├── tier4_scenarios/        # Tier 4: Scenario 1..7 implementations
    ├── audio_*_tests.rs        # Audio unit/integration tests
    ├── test_drift_measurement.rs
    ├── test_adversarial_*.rs   # Tier 5: White-box adversarial edge cases
    ├── test_challenger_*.rs    # Empirical challenger verification tests (incl. test_challenger_daw_editor.rs)
    └── editor_daw_ui_tests.rs  # Simplified DAW editor workflow & layout integration tests
```
