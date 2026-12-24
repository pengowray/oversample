#!/usr/bin/env bash
# Set the app's version in src-tauri/tauri.conf.json, the only file that has it.
# scripts/push-main.sh runs this. Run it yourself only for a new minor or major
# version.
#   scripts/bump-version.sh          0.5.595 becomes 0.5.596
#   scripts/bump-version.sh 0.6.0    set this version
set -euo pipefail
conf="$(dirname "${BASH_SOURCE[0]}")/../src-tauri/tauri.conf.json"
now="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$conf")"
[[ "$now" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "bump-version.sh: no version found in $conf" >&2; exit 1; }
new="${1:-${now%.*}.$((${now##*.} + 1))}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "bump-version.sh: '$new' is not a version such as 0.6.0" >&2; exit 1; }
sed -i "s/^  \"version\": \"$now\",$/  \"version\": \"$new\",/" "$conf"
echo "$now -> $new"
