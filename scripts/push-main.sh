#!/usr/bin/env bash
# Push main to GitHub, which builds and deploys app.oversample.com. If the app
# changed since the last push, this raises its version first, in a commit of its
# own. It works from any worktree.
#   scripts/push-main.sh "what changed"      commit "v0.5.598: what changed", push
#   scripts/push-main.sh -n "what changed"   only show what it would do
set -euo pipefail
dry=
if [[ "${1:-}" == "-n" ]]; then dry=1; shift; fi
what="${1:-}"
stop() { echo "push-main.sh: $*" >&2; exit 1; }

cd "$(git worktree list --porcelain | sed -n '1s/^worktree //p')"
[[ "$(git branch --show-current)" == main ]] || stop "$PWD is not on main"
# One push at a time.
exec 9> "$(git rev-parse --git-common-dir)/push-main.lock"
flock -w 120 9 || stop "another push is still running"

git fetch -q origin main
[[ "$(git rev-list --count main..origin/main)" == 0 ]] || stop "GitHub has commits that main does not. Merge origin/main first"
[[ "$(git rev-list --count origin/main..main)" != 0 ]] || { echo "Nothing to push"; exit 0; }

conf=src-tauri/tauri.conf.json
version() { git show "$1:$conf" | sed -n 's/^  "version": "\(.*\)",$/\1/p'; }
# Notes, research and tests are not part of the app, but for the files that it is built with:
# those that index.html copies, and those that the Rust code includes.
changed="$(git diff --name-only origin/main main)"
built_with="$( { git show main:index.html | grep -o 'href="research/[^"]*"' | cut -d'"' -f2
  git grep -ho 'include_bytes!("[./]*research/[^"]*"' main -- '*.rs' | grep -o 'research/[^"]*'; } | sort -u)"
app="$({ grep -vE '^(docs|research|e2e|scripts|\.claude|\.github)/|\.md$' <<<"$changed"
  grep -Fx -f <(echo "$built_with") <<<"$changed"; } || true)"
if [[ -n "$app" && "$(version main)" == "$(version origin/main)" ]]; then
  [[ -n "$what" ]] || stop "the app changed, so say what changed: scripts/push-main.sh \"what changed\""
  git diff --quiet HEAD -- "$conf" || stop "$conf has uncommitted changes"
  if [[ -n "$dry" ]]; then
    echo "Would raise the version from $(version main) for: $what"
  else
    bash scripts/bump-version.sh
    git commit -q -m "v$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$conf"): $what" -- "$conf"
  fi
fi

git --no-pager log --oneline origin/main..main
if [[ -n "$dry" ]]; then echo "Would push these commits"; else git push origin main; fi
