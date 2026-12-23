# EMMG Lightweight Subagent Auto-Invocation Policy

This rule governs when the main agent should automatically delegate focused work to project subagents (`emmg-reviewer`, `emmg-challenger`, `emmg-auditor`, `emmg-test-writer`) or the built-in `research` subagent during normal development—**without** launching heavy `/teamwork` or swarm orchestrations.

## 1. Core Principles

- **Default to direct execution for small tasks**: Do NOT invoke subagents for simple questions, single-file minor edits, typos, or small mechanical fixes. Keep overhead low.
- **No heavy orchestration layers**: Never spawn sub-orchestrators, sentinels, or large waves. Delegate directly from the main agent to at most 2–3 focused subagents per task.
- **Separation of concerns**: Let the main agent own planning, primary implementation, and user communication; delegate independent verification, adversarial testing, structured E2E test authoring, and compliance audits.

## 2. Automatic Invocation Triggers

Automatically call `invoke_subagent` when a task matches the triggers below:

| Trigger Condition | Subagent (`TypeName`) | When to Invoke |
| :--- | :--- | :--- |
| Broad codebase exploration (3+ files across modules, unfamiliar subsystem investigation, or multi-file root-cause tracing) | `research` (built-in) | Before planning/editing |
| Non-trivial code changes spanning multiple `src/` modules, modifying public interfaces/contracts, touching real-time audio (`src/audio/`), or modifying editor commands/undo logic (`src/editor/`) | `emmg-reviewer` | After implementation, before finalizing |
| New feature implementation, complex state-machine changes (gameplay, hold notes, audio clock/seek, DAW editor interactions/layout), or critical bug fixes | `emmg-challenger` | After core implementation passes basic tests |
| Any modification to `Cargo.toml`, `Cargo.lock`, `about.toml`, or audio decoders; or final pre-delivery check on a major feature/milestone | `emmg-auditor` | After dependency/feature changes, before concluding |
| Adding or updating structured E2E/integration test coverage (`tests/tier1_feature.rs`..`tier4_scenarios.rs`, `tests/common/`, or module integration suites) for a new feature or spec change | `emmg-test-writer` | After implementation interface is stable |

## 3. Coordination & Conflict Avoidance

- **Parallel read-only verification**: `emmg-reviewer` and `emmg-auditor` are read-only and may be invoked in parallel with each other.
- **Serialize file writers**: Do NOT run `emmg-challenger` and `emmg-test-writer` concurrently on overlapping test files; either run them sequentially or assign disjoint target files explicitly in each prompt.
- **Clear completion prompts**: Always tell the subagent the exact scope (modified files, changed behavior, or feature requirement) and what verdict/output to return.
- **Retry cap**: If a subagent reports `REQUEST_CHANGES`, `FAIL`, or `VIOLATION`, fix the issue in the main agent and re-verify. If the same failure persists after 2 attempts, stop and ask the user for guidance.
