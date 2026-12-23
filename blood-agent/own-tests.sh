#!/bin/sh
# The agent's own tests: Blood's in-memory ones, then its Rust tests of the built escrow.
set -eu
cd "$(dirname "$0")"
blood test
cargo test --manifest-path hosttest/Cargo.toml --test escrow
