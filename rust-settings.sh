#!/bin/sh
# Builds the Rust contracts at four opt-levels and three stack sizes, to find the best settings for Rust.
# Usage: ./rust-settings.sh WORKDIR, then measure them all:
#   WASM_DIR=WORKDIR/wasm LANGS=z1m,z64k,z16k,s1m,s64k,s16k,21m,264k,216k,31m,364k,316k CONTRACTS=token,escrow,calc \
#     cargo test --manifest-path harness/Cargo.toml --test costs -- --nocapture
# `z1m` is what `stellar contract init` sets up: opt-level "z" and rustc's 1 MiB stack.
set -eu
cd "$(dirname "$0")"
mkdir -p "$1/wasm"; work=$(cd "$1" && pwd)
one() { # opt-level, stack name, stack bytes
  export CARGO_TARGET_DIR="$work/target-$1$2" CARGO_PROFILE_RELEASE_OPT_LEVEL=$1 CARGO_BUILD_JOBS=3
  # Not RUSTFLAGS: the CLI adds its own flags to this one, and warns that RUSTFLAGS would replace them.
  [ "$3" = default ] || export CARGO_BUILD_RUSTFLAGS="-C link-arg=-zstack-size=$3"
  for src in rust/token rust-agent/escrow rust-agent/calc; do
    c=${src#*/}; stellar contract build --manifest-path $src/Cargo.toml --out-dir "$work/out-$1$2" --optimize > "$work/$c-$1$2.log" 2>&1 || { cat "$work/$c-$1$2.log"; exit 1; }
    cp "$work/out-$1$2/$c.wasm" "$work/wasm/$c-$1$2.wasm"
  done
}
for opt in z s 2 3; do # Three builds at a time.
  one $opt 1m default & a=$!; one $opt 64k 65536 & b=$!; one $opt 16k 16384 & c=$!
  wait $a; wait $b; wait $c # Stops here if a build failed.
done
echo "built $(ls "$work/wasm" | wc -l | tr -d " ") files in $work/wasm"
