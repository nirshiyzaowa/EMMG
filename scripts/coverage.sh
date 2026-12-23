#!/usr/bin/env bash
set -euo pipefail

# Enforce minimum 60% line coverage (ideal target: 90%).
MIN_LINE_COVERAGE="${MIN_LINE_COVERAGE:-60}"

if ! command -v cargo-llvm-cov >/dev/null 2>&1; then
  echo "error: cargo-llvm-cov is not installed. Install with: cargo install cargo-llvm-cov --locked" >&2
  exit 1
fi

echo "Running test suite with LLVM coverage (minimum line coverage: ${MIN_LINE_COVERAGE}%, ideal: 90%)..."
cargo llvm-cov \
  --fail-under-lines "${MIN_LINE_COVERAGE}" \
  --summary-only \
  "$@" \
  -- --test-threads=1
