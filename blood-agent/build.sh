#!/bin/sh
# Builds a contract package into build/<name>.wasm. Usage: ./build.sh token
set -eu
cd "$(dirname "$0")"
pkg=$1
mkdir -p build
python3 -I tools/spec.py "$pkg/spec.json" > "$pkg/abi/meta.c"
BLOOD_CPU=-mno-simd128 BLOOD_WASM_LD="$PWD/tools/wasm-ld.sh" \
  blood build "$pkg" --target wasm32-unknown-unknown --emit cdylib --release --opt s -o "build/$pkg.raw.wasm"

# Keep only the exports in the spec: Blood also exports its allocator, which anyone could call.
python3 -I - "$pkg/spec.json" > "build/$pkg.roots.json" <<'PY'
import json, sys
names = ["memory"] + [f["name"] for f in json.load(open(sys.argv[1]))["functions"]]
json.dump([{"name": n, "export": n, "root": True} for n in names], sys.stdout)
PY
# Only the features the Soroban host turns on; wasm-opt fails on anything else.
features="--mvp-features --enable-sign-ext --enable-mutable-globals --enable-bulk-memory"
wasm-metadce $features "build/$pkg.raw.wasm" --graph-file "build/$pkg.roots.json" -o "build/$pkg.dce.wasm" > /dev/null
wasm-opt $features -Oz --converge "build/$pkg.dce.wasm" -o "build/$pkg.wasm"
echo "build/$pkg.wasm: $(wc -c < "build/$pkg.wasm" | tr -d ' ') bytes (raw $(wc -c < "build/$pkg.raw.wasm" | tr -d ' '))"
