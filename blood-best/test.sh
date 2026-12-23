#!/bin/sh
# Checks, lints and tests every package, or only the ones named: ./test.sh token
set -eu
cd "$(dirname "$0")"
[ $# -gt 0 ] || set -- $(sed 's/.*\[//; s/\].*//; s/[",]/ /g' workspace.blood)
blood check
# Lint exits 0 even with findings, so read them. Naming packages keeps out advice about dependencies.
blood lint "$@"
for pkg in "$@"; do blood test "$pkg"; done
