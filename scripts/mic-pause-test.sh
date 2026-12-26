#!/usr/bin/env bash
# Checks that the desktop app loses no sound when a busy computer keeps it waiting:
# the program that records is stopped 20 times for a moment (40 ms) while it records
# from a real mic for 7 s. No sound is kept.
#
# Usage: scripts/mic-pause-test.sh "<name in the mic menu>" [length of a stop in s]
#
# No other program may use the mic, or play to the same USB interface: the app then
# records through PipeWire, which skips a program that is stopped.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."

test="$(cargo test -p oversample-desktop --lib --no-run --message-format=json 2>/dev/null |
    grep -o '"executable":"[^"]*oversample_desktop-[^"]*"' | cut -d'"' -f4)"
out="$(mktemp)"
trap 'rm -f "$out"' EXIT
OVERSAMPLE_TEST_MIC="$1" OVERSAMPLE_TEST_STALL=0 \
    "$test" stalled_capture --ignored --nocapture >"$out" 2>&1 &
app=$!
sleep 3
for _ in {1..20}; do
    kill -STOP "$app"
    sleep "${2:-0.04}"
    kill -CONT "$app"
    sleep 0.16
done
wait "$app" || true
grep -a -E ' recorded, |open the mic' "$out"
grep -a -q 'reported: None' "$out"
