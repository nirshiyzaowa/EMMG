---
name: emmg-project-structure
description: >-
  EMMG (Even More Music Games) プロジェクトの全体構造・モジュール構成・設計思想・依存関係を解説するスキル。
  コードを編集・追加する前にプロジェクトを把握したいときや、モジュール間のインターフェースを確認したいときに使用する。
---

# EMMG Project Structure Guide

## Overview

**EMMG (Even More Music Games)** is a high-performance modular rhythm game and in-app chart editor written in **Rust**, using **GPUI** for GPU-accelerated rendering. All dependencies are strictly permissive licenses (Apache-2.0 / MIT / BSD-3-Clause).

- **Crate name**: `emmg`
- **Edition**: Rust 2021
- **License**: Apache-2.0
- **Root path**: `/Users/ryo/programming/EMMG/`

---

## Top-Level Directory Layout

```
EMMG/
├── AGENTS.md               # Project operational rules and engineering constraints
├── Cargo.toml              # Single-crate manifest with all dependencies
├── Cargo.lock
├── build.rs                # Windows icon & executable metadata resource embedding (winresource)
├── LICENSE                 # Apache-2.0
├── about.toml              # cargo-about accepted permissive licenses config
├── about.hbs               # cargo-about HTML template
├── license.html            # Generated third-party license report
├── PROJECT.md              # Architecture, milestones, feature inventory
├── assets/                 # Runtime assets (songs, sounds, platform app icons)
│   ├── macos/              # macOS bundle icon source (AppIcon.png)
│   ├── windows/            # Multi-resolution Windows icon (AppIcon.ico, embedded as resource ID 1)
│   ├── songs/              # Song/chart packages (package.toml, charts, audio, jacket)
│   └── sounds/             # Hitsound SFX files (clap.wav, hold_tick.wav, tap.wav)
├── scripts/                # Helper scripts (build_macos_app.sh, coverage.sh, mutants.sh)
├── src/                    # All source code
├── tests/                  # Integration & E2E test suite
└── .agents/                # Project customizations (skills/emmg-project-structure/, plugins/emmg-subagents/)
```

---

## Source Modules (`src/`)

The codebase is structured into **5 top-level modules**, organized by responsibility:

```
src/
├── lib.rs          # Re-exports: AudioEngine, EditorState, VerticalLaneState, AppRouter
├── main.rs         # GPUI Application binary entry point (`--headless`, `--editor [pkg/chart | path]`)
├── bin/
│   └── generate_assets.rs # Sample song/chart/SFX asset generator binary
├── core/           # emmg_core  — Domain models & game rules
├── audio/          # emmg_audio — Permissive audio engine
├── engine/         # emmg_engine — Gameplay simulation
├── editor/         # emmg_editor — Chart timeline editor
└── ui/             # emmg_ui   — GPUI screens and components
```

### Module Dependency Graph

```
ui (AppRouter)
 ├── engine (VerticalLaneState)
 │    ├── core (Chart, GameMode, Judgment, Scoring)
 │    └── audio (AudioEngine, AudioClock)
 ├── editor (EditorState)
 │    ├── core
 │    └── audio
 └── core
```

---

## Module Details

### `src/core/` — emmg_core

Foundation layer: all chart data, timing math, hit judgment, and scoring logic.

| File | Responsibility |
|------|---------------|
| `chart.rs` | JSON chart schema (`Chart`, `Note`, `TimingPoint`, `SoundCue`) and serde logic |
| `import.rs` | Safe `.zip` song/chart package importer (`import_song_packages_from_zip`, `ZipImportReport`, `ZipImportError`) skipping existing `package.id`s |
| `package.rs` | `package.toml` manifest (`PackageManifest`), `ContentId` (`<package_id>/<item_id>`), and 2-pass cross-package `PackageCatalog` loader |
| `paths.rs` | Cross-platform OS application data directory (`AppPaths`, `Platform`, `PathEnv`) for songs (`assets/songs` in dev, `<data_dir>/songs` in release) and `settings.json` |
| `timing.rs` | `TimingPoint`, piecewise-linear `beat_to_ms` / `ms_to_beat` converters |
| `judgment.rs` | `JudgmentWindow` (Marvelous +/-22.5ms ... Miss), `HitJudgment` evaluation |
| `scoring.rs` | 1,000,000-point max score (900k base + 100k combo), accuracy %, `Grade` (SS...F) |
| `mode.rs` | Modular traits: `GameMode`, `GameState`, `Playfield` |

**Key types exported**: `Chart`, `Note`, `TimingPoint`, `JudgmentWindow`, `HitJudgment`, `ScoreState`, `GameMode`, `PackageManifest`, `PackageCatalog`, `ContentId`, `ResolvedSong`, `ResolvedChart`, `AppPaths`, `ZipImportReport`, `ZipImportError`, `ImportedPackageInfo`

---

### `src/audio/` — emmg_audio

Audio engine layer using only permissive-licensed decoders. No copyleft dependencies.

| File/Dir | Responsibility |
|----------|---------------|
| `buffer.rs` | In-memory interleaved stereo `f32` PCM buffer; O(1) random seeking |
| `clock.rs` | High-precision audio clock: atomic sample counter + monotonic `Instant` interpolation |
| `engine.rs` | `cpal` stream management: `play()`, `pause()`, `seek(ms)`, `set_loop_region(Option<LoopRegion>)`, `current_time_ms()` |
| `hitsounds.rs` | Built-in hitsound WAV assets (`tap.wav`, `clap.wav`, `hold_tick.wav`) embedded via `include_bytes!` and `register_embedded_hitsounds` |
| `mixer.rs` | Real-time multi-channel hitsound SFX mixer (zero-latency, mixed into stream) |
| `decoders/wav.rs` | WAV decoder via `hound` |
| `decoders/mp3.rs` | MP3 decoder via `minimp3` |
| `decoders/flac.rs` | FLAC decoder via `claxon` |
| `decoders/ogg.rs` | OGG Vorbis decoder via `lewton` |

**Key types exported**: `AudioEngine`, `AudioClock`, `AudioBuffer`, `LoopRegion`

---

### `src/engine/` — emmg_engine

Gameplay simulation layer. Handles real-time note logic, input, and scoring.

| File | Responsibility |
|------|---------------|
| `state.rs` | `VerticalLaneState` - main gameplay loop: `update(audio_time_ms)`, `handle_input(event)`, `get_score()` |
| `lane.rs` | 4K / 7K vertical lane data structures and active note list |
| `note.rs` | `TapNote` / `HoldNote` state machines (Press -> Hold -> Release) |
| `input.rs` | Key event -> lane action mapper |

**Key types exported**: `VerticalLaneState`, `InputEvent`, `JudgmentResult`

---

### `src/editor/` — emmg_editor

Chart timeline editor logic. Mutates `Chart` via the `EditorCommand` trait and `UndoStack`.

| File | Responsibility |
|------|---------------|
| `state.rs` | `EditorState` - cursor, selection, zoom, `is_dirty`, `source_path`, `audio_path`, `mark_saved()`, `can_place_note()`, `active_bpm_at()`, `active_time_signature_at()`, `quantize_time()`, `start_test_play()` |
| `grid.rs` | `GridDivision` musical division quantization: 1/1 (white) ... 1/64, triplets, Free |
| `command.rs` | `UndoStack` + `EditorCommand` trait: `AddNoteCommand`, `DeleteNoteCommand`, `MoveNoteCommand`, `ResizeHoldCommand`, `AddTimingPointCommand`, `BatchCommand`, `UpdateChartMetadataCommand`, `UpdateTimingPointCommand`, `DeleteTimingPointCommand`, `UpdateNoteSoundCommand` |
| `waveform.rs` | `WaveformTrack` Min/Max RMS audio waveform peak generator for timeline display |
| `test_play.rs` | `TestPlayBridge` seamless test-play launcher (`start_test_play`) returning to editor on exit |

**Key types exported**: `EditorState`, `EditorModel`, `EditorCommand`, `UndoStack`, `GridDivision`, `BatchCommand`, `UpdateChartMetadataCommand`, `UpdateTimingPointCommand`, `DeleteTimingPointCommand`, `UpdateNoteSoundCommand`, `WaveformTrack`, `TestPlayBridge`

---

### `src/ui/` — emmg_ui (GPUI)

GPUI-based presentation layer. All screen routing, pure-Rust screen models, and GPUI rendering live here.

| File/Dir | Responsibility |
|----------|---------------|
| `app.rs` | `AppRouter` (`goto_editor`, `goto_editor_with_song`, `with_settings_path`, `import_songs_from_zip`, `import_songs_from_zips`), `AppView`, `EditorReturnContext` (preserving edited chart + `UndoStack` + `AudioBuffer` across Test Play), GPUI window setup (`run_app`, `run_app_with_editor`, `run_app_with_settings`), audio/hitsound wiring |
| `canvas.rs` | High-framerate GPU-accelerated note highway canvas renderer (`HighwayLayout`) |
| `editor_view.rs` | Simplified 5-region DAW-style editor GPUI view (`render_editor`, `handle_editor_key_down`, `PendingEditorAction`): Header Transport Bar, Left Tool Rail, Timeline Sub-bar, Beat Ruler + Waveform + 4K/7K Lane Canvas, Collapsible Scrollable Inspector, Status Bar, Unsaved Changes modal, and GPUI native Open/Save/Save As dialogs |
| `screens/song_select.rs` | Song carousel, jacket art, difficulty selector, audio preview (`SongSelectScreen`, `SongLibraryEntry`, `LibraryScanner`, `SongPreviewController`, `resolve_preview_region`) |
| `screens/gameplay.rs` | Real-time gameplay HUD (`GameplayScreen`, score, combo, accuracy, judgment splashes, pause overlay) |
| `screens/editor.rs` | Pure-Rust DAW editor state & geometry: `EditorScreen`, `EditorTool`, `InspectorTab`, `ClipboardNote`, `LayoutRect`, `EditorLayoutMetrics` (no-overlap/no-clip invariants), `TimelineViewport`, `DragOperation`, `HoverTarget`, pointer drag/hit-test/box-select/multi-note-drag/copy-paste state machine, musical time formatting, and `collect_hitsounds_in_window` |
| `screens/results.rs` | Final score, judgment breakdown, grade badge, retry/continue (`ResultsScreen`) |
| `screens/settings.rs` | Key bindings, volume, Hi-Speed slider, interactive offset calibration (`SettingsScreen`, `SettingsConfig`) |
| `components/button.rs` | Reusable button widget model |
| `components/modal.rs` | Reusable modal dialog widget model |
| `components/slider.rs` | Reusable slider widget model |

**Screens enum**: `Screen::Title`, `Screen::SongSelectPlay(SongSelectScreen)`, `Screen::SongSelectEditor(SongSelectScreen)`, `Screen::Gameplay(GameplayScreen)`, `Screen::Editor(EditorScreen)`, `Screen::Results(ResultsScreen)`

Note render formula:
```rust
y = receptor_y - (note.time_ms - current_time_ms) * scroll_speed_px_per_ms
```

---

## Interface Contracts Between Modules

### `core` <-> `audio`
- `Chart` provides `audio_path: String`, `initial_bpm: f64`, `offset_ms: i64`
- `AudioEngine` provides `play()`, `pause()`, `seek(ms: f64)`, `set_loop_region(Option<LoopRegion>)`, `current_time_ms() -> f64`, `is_playing() -> bool`, `play_hitsound(sound_id: u32)`
- `AudioClock` supplies monotonic, sub-millisecond interpolated timestamps

### `core` <-> `engine`
- `Chart` + `GameMode` initialize `VerticalLaneState`
- `VerticalLaneState::update(audio_time_ms: f64)` advances note positions and triggers auto-miss
- `VerticalLaneState::handle_input(event: InputEvent) -> Option<JudgmentResult>`
- `VerticalLaneState::get_score() -> ScoreState`

### `engine` <-> `editor`
- `EditorState` mutates `Chart` via `UndoStack::execute(Box<dyn EditorCommand>)`
- `EditorState::quantize_time(time_ms: f64) -> f64` and `can_place_note(...)` validate placement
- `EditorState::start_test_play(from_cursor: bool) -> (VerticalLaneState, f64)` pre-rolls gameplay simulation from cursor

### `engine` & `editor` <-> `ui`
- `AppRouter` manages active `Screen` variant (`goto_editor_with_song`, `EditorReturnContext` for test-play roundtrip)
- `EditorScreen` (`screens/editor.rs`) + `editor_view.rs` provide the pure-Rust DAW model and 5-region GPUI view
- `src/main.rs` supports `--editor [optional_pkg_chart_id_or_path]` for direct DAW editor launch; dev builds (`cfg!(debug_assertions)`) resolve songs from `cwd/assets/songs`, while release builds use the OS application data directory (`~/Library/Application Support/EMMG/songs` on macOS, `%APPDATA%\EMMG\songs` on Windows, `$XDG_DATA_HOME/EMMG/songs` or `~/.local/share/EMMG/songs` on Linux, auto-created empty if absent). User settings are always persisted to `<app_data_dir>/settings.json`.
- Rendering driven by `window.request_animation_frame()` in GPUI

---

## Key Dependencies

| Crate | Purpose | License |
|-------|---------|---------|
| `gpui 0.2.2` | GPU-accelerated native GUI and native file dialogs (`prompt_for_paths` / `prompt_for_new_path`) | Apache-2.0 |
| `cpal 0.15` | Cross-platform audio I/O | Apache-2.0 |
| `hound 3.5` | WAV decode/encode | MIT |
| `minimp3 0.5` | MP3 decoding | MIT |
| `claxon 0.4` | FLAC decoding | Apache-2.0 |
| `lewton 0.10` | OGG Vorbis decoding | MIT/Apache-2.0 |
| `serde + serde_json` | Chart JSON & settings serialization | MIT/Apache-2.0 |
| `toml 0.8` | Package manifest (`package.toml`) serialization | MIT/Apache-2.0 |
| `rtrb 0.3` | Lock-free ring buffer for real-time audio | MIT/Apache-2.0 |
| `zip 2.2` | Permissive ZIP archive extraction (`deflate` only) | MIT |
| `image 0.25` | PNG/JPEG jacket art loading | MIT/Apache-2.0 |
| `thiserror 2.0` | Typed domain error definitions | MIT/Apache-2.0 |
| `log + env_logger` | Logging facade and initialization | MIT/Apache-2.0 |
| `winresource 0.1` | Windows-only build dependency for icon & metadata resource embedding | MIT |

---

## Test Suite (`tests/`)

Tests are opaque-box, deterministic, and headless (no GPUI window loop required), organized in **5 tiers** plus module-level integration/adversarial suites:

| Tier | File/Dir | Focus | Target Baseline |
|------|----------|-------|-----------------|
| Tier 0 | `test_common_harness.rs` & `common/` | Shared harness (`mock_audio.rs`, `chart_builder.rs`, `input_simulator.rs`) & license audit | Harness self-tests |
| Tier 1 | `tier1_feature.rs` | Feature coverage (category-partition across F1..F28) | >= 5 tests/feature (>= 140) |
| Tier 2 | `tier2_boundary.rs` | Boundary & corner cases (0ms/999BPM, negative offset, 100ms hold grace) | >= 5 tests/feature (>= 140) |
| Tier 3 | `tier3_interaction.rs` | Cross-feature pairwise combinatorial interactions | >= 30 tests |
| Tier 4 | `tier4_scenarios.rs` & `tier4_scenarios/` | End-to-end real-world application scenarios (7 scenarios below) | >= 7 scenarios |
| Tier 5 | `test_adversarial_*.rs`, `test_challenger_*.rs` | White-box adversarial & empirical edge cases (incl. `test_challenger_daw_editor.rs`) | As needed per change |

**Tier 4 Real-World Scenarios**:
1. Full 4K Song Playthrough (All-Marvelous Perfect Play, 1,000,000 score, Grade SS)
2. Full 7K Song Playthrough with Dense Hold Note Streams (chatter recovery vs >100ms drop)
3. Multi-BPM Chart Creation, Quantized Grid Snapping, Undo/Redo, and JSON Export/Reload
4. Chart Editor to Gameplay Seamless Test-Play Cycle & Escape Return
5. Song Library Scanning, Audio Offset Calibration Wizard, & Settings Persistence
6. Stress Test: Extreme 999 BPM, Negative Offsets, Dense Chords & Rapid Scrubbing
7. Graceful Error Handling: Corrupted JSON, Missing Audio File, Malformed Image

**Additional integration & module tests**:
- `editor_daw_ui_tests.rs` - DAW editor workflow, layout invariants, and test-play roundtrip integration tests
- `audio_buffer_tests.rs`, `audio_clock_tests.rs`, `audio_decoders_tests.rs`
- `audio_engine_tests.rs`, `audio_mixer_tests.rs`, `test_drift_measurement.rs`

**Runner commands**:
- Full suite: `cargo test -- --nocapture`
- E2E tiers only: `cargo test --test test_common_harness --test tier1_feature --test tier2_boundary --test tier3_interaction --test tier4_scenarios -- --nocapture`

---

## Milestones (All DONE)

| # | Name | Module | Status |
|---|------|--------|--------|
| M1 | Core Rhythm Engine & Data Models | `core` | Done |
| M2 | Permissive Audio Engine & Clock Sync | `audio` | Done |
| M3 | Vertical Lane Gameplay Engine | `engine` | Done |
| M4 | Chart Timeline Editor Engine | `editor` | Done |
| M5 | Complete GPUI App UI & Flow | `ui` | Done |
| M6 | E2E Integration & Adversarial Hardening | `tests` | Done |

---

## Build Profiles

| Profile | `opt-level` | Notes |
|---------|-------------|-------|
| `release` | 3 + LTO thin | Strip symbols, no overflow checks, `panic = abort` |
| `dev` | 1 | Full debug symbols, overflow checks enabled |
| `test` | 1 | Balanced speed + debuggability |
| `bench` | 3 + LTO thin | Same as release |

---

## Assets Structure

```
assets/
├── songs/
│   ├── sample_song/
│   │   ├── package.toml    # Package metadata, songs, and charts manifest
│   │   ├── chart_4k.json   # 4-lane chart
│   │   ├── chart_7k.json   # 7-lane chart
│   │   ├── audio.wav       # Song audio
│   │   └── jacket.png      # Album art
│   └── wedding march/
│       ├── package.toml    # Package metadata, songs, and charts manifest
│       ├── chart_4k.json
│       ├── audio.wav
│       └── jacket.png
└── sounds/
    ├── clap.wav
    ├── hold_tick.wav
    └── tap.wav
```
