#!/bin/sh
# Blood asks for a 1 MiB stack. Each contract call pays for its memory, so ask for 16 KiB:
# `--stack-first` puts the stack at address 0, so overflowing it traps instead of corrupting data.
# `--fatal-warnings`: a signature mismatch is otherwise only a warning, and links a call that traps.
exec "${SOROBAN_WASM_LD:-wasm-ld}" "$@" -z stack-size=16384 --fatal-warnings
