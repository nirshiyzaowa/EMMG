# EMMG Project Rules

This file defines mandatory operational rules and engineering constraints for **Even More Music Games (EMMG)**.

## 1. Licensing & Dependency Compliance (Strict)

- This project is licensed under **Apache-2.0**.
- All dependencies in `Cargo.toml` MUST use strictly permissive / compatible licenses listed in `about.toml`:
  - `Apache-2.0`, `MIT`, `BSD-3-Clause`, `BSD-2-Clause`, `ISC`, `Zlib`, `MPL-2.0`, `Unicode-3.0`, `NCSA`, `Apache-2.0 WITH LLVM-exception`, `CC0-1.0`.
- **Copyleft licenses (GPL, LGPL, AGPL, etc.) are strictly prohibited.**
- Do NOT introduce `symphonia` or other non-compliant / copyleft-tainted audio crates; keep using the permissive decoder stack (`hound`, `minimp3`, `claxon`, `lewton`, `ogg`).
- Whenever dependencies are added or updated, verify compliance against `about.toml` (and `cargo about` / `license.html` if applicable) and ensure the license audit tests pass.

## 2. Architecture & Module Boundaries

Maintain the strict layered dependency direction across the 5 modules in `src/`:

- `ui` -> `engine`, `editor`, `core`
- `engine` -> `core`, `audio`
- `editor` -> `core`, `audio`
- `core` & `audio` -> independent foundation layers (must NOT depend on `engine`, `editor`, or `ui`)

Additional architectural constraints:
- Keep `core`, `audio`, `engine`, and `editor` decoupled from GPUI so all game/editor logic remains testable headlessly without a window loop.
- Audio playback and mixing (`src/audio/`) must remain real-time safe (lock-free `rtrb` ring buffers, no blocking I/O on the audio callback thread).
- All chart mutations in `src/editor/` must go through the `Command` trait and `UndoStack` to preserve full Undo/Redo support.

## 3. Quality Gates & Verification

Before concluding any code change, run and pass all of the following checks with zero failures and zero warnings:

```sh
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test -- --nocapture
```

- Do NOT add `#[ignore]` to tests or relax assertions to bypass failing checks.
- Keep opaque-box E2E tests (`tests/tier1_feature.rs`, `tests/tier2_boundary.rs`, `tests/tier3_interaction.rs`, `tests/tier4_scenarios.rs`) passing alongside unit/adversarial tests.

## 4. Documentation & Knowledge Hygiene

- When modifying module boundaries, public interfaces, dependencies, or directory layout, update both `PROJECT.md` and `.agents/skills/emmg-project-structure/SKILL.md` to stay accurate.
- Refer to `.agents/skills/emmg-project-structure/SKILL.md` before editing unfamiliar modules to understand existing contracts and test suite conventions.

## 5. Git Workflow & Branching (Strict)

- **Always work on a dedicated branch**: Whenever the user requests a task that modifies files (features, bug fixes, refactors, docs, chores, etc.), create and switch to a new descriptive branch before making any edits (e.g., `feat/<topic>`, `fix/<topic>`, `chore/<topic>`, `docs/<topic>`, `refactor/<topic>`).
- **Never commit or edit directly on `main`**: Unless the user explicitly instructs otherwise, check `git status` and `git branch` first, and branch off from `main` (or the current clean base branch) for each new request. Purely read-only questions or investigations that do not modify files do not require a new branch.
- **Safe Git operations**: Keep commits focused with clear messages. Do NOT force-push, reset hard, or merge/push to `main` without explicit user confirmation.
