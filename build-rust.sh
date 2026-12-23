#!/bin/sh
# Builds the Rust wasm in build/:
#   *-rust.wasm          the reference contracts, which the judge compares events and interfaces with
#   *-rusttemplate.wasm  the measured contracts as `stellar contract init` sets them up: opt-level "z", 1 MiB stack
#   *-rusttuned.wasm     the same code with the fastest settings rust-settings.sh found: opt-level 3, 16 KiB stack
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
one() { # name, opt-level, stack flag, sources
  name=$1 stack=$3; export CARGO_TARGET_DIR="$work/$1" CARGO_PROFILE_RELEASE_OPT_LEVEL=$2; shift 3
  # Not RUSTFLAGS: the CLI adds its own flags to this one, and warns that RUSTFLAGS would replace them.
  [ -z "$stack" ] || export CARGO_BUILD_RUSTFLAGS="$stack"
  for src; do
    c=${src#*/}; stellar contract build --manifest-path $src/Cargo.toml --out-dir "$work/out-$name" --optimize > "$work/$name-$c.log" 2>&1 || { cat "$work/$name-$c.log"; exit 1; }
    cp "$work/out-$name/$c.wasm" build/$c-$name.wasm
  done
}
one rust z "" rust/token rust/escrow rust/calc & a=$!
one rusttemplate z "" rust/token rust-agent/escrow rust-agent/calc & b=$!
one rusttuned 3 "-C link-arg=-zstack-size=16384" rust/token rust-agent/escrow rust-agent/calc & c=$!
wait $a; wait $b; wait $c # Stops here if a build failed.
ls -l build/*rust*.wasm
