#!/usr/bin/env bash
# Checks that the desktop app gets all of the sound for each length of PipeWire's
# cycle. Another program that uses the mic can make the cycle longer than the app
# asks for, and sound is lost when a cycle does not fit in the app's buffer.
#
# Usage: scripts/pipewire-block-test.sh [cycle length in frames]...
#
# It records silence from a virtual mic that it adds and removes, so it leaves
# the real mic and the default devices alone. Needs pactl and pw-record.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."

mic=oversample_block_test
module="$(pactl load-module module-null-sink sink_name=$mic rate=48000 channels=2)"
other=
trap '[[ -z $other ]] || kill "$other" 2>/dev/null || true; pactl unload-module "$module"' EXIT

cargo test -p oversample-desktop --lib --no-run
failed=0
for cycle in "${@:-512 1024 2048 4096}"; do
    for frames in $cycle; do
        # Another program that sets the length of the cycle.
        pw-record --target $mic \
            -P "{ stream.capture.sink=true node.force-quantum=$frames }" - >/dev/null 2>&1 &
        other=$!
        sleep 1
        out="$(PIPEWIRE_ALSA="{ target.object=$mic stream.capture.sink=true }" \
            OVERSAMPLE_TEST_STALL=0 cargo test -q -p oversample-desktop --lib \
            stalled_capture -- --ignored --nocapture 2>&1 | grep ' recorded, ' || true)"
        kill "$other"
        wait "$other" 2>/dev/null || true
        other=
        echo "cycle of $frames frames: ${out:-the test did not run}"
        [[ $out == *"reported: None"* ]] || failed=1
    done
done
exit "$failed"
