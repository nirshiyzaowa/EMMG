#!/usr/bin/env bash
set -euo pipefail

# Run mutation testing on core non-UI logic layers: src/core/, src/engine/, src/editor/.
if ! command -v cargo-mutants >/dev/null 2>&1; then
  echo "error: cargo-mutants is not installed. Install with: cargo install cargo-mutants --locked" >&2
  exit 1
fi

JOBS="${MUTANTS_JOBS:-4}"

echo "Running cargo-mutants on src/core/, src/engine/, src/editor/ (jobs=${JOBS})..."
cargo mutants \
  --file "src/core/*.rs" \
  --file "src/engine/*.rs" \
  --file "src/editor/*.rs" \
  --jobs "${JOBS}" \
  --timeout 60 \
  --cargo-arg=--lib \
  --cargo-arg=--test --cargo-arg=proptest_invariants \
  --cargo-arg=--test --cargo-arg=tier1_feature \
  --cargo-arg=--test --cargo-arg=tier2_boundary \
  --cargo-arg=--test --cargo-arg=unit_coverage_gaps \
  "$@"
