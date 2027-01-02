#!/usr/bin/env bash
# collect-tools.sh <dotfiles> <out> -- the Rust tools the installer built, copied out of a build stage
# into the tools image (Containerfile, stage `tools`): each binary at <out>/<build root>/target/release/<name>,
# the path it has under <dotfiles>/.local/src, so the image stage copies them back with one cp. The list is
# the installer's own (local_rust_tools and `agent-core bins crate-links`), so a tool added there is carried with no edit here.
# A tool with no binary fails the stage: a tools image missing one would be pulled by every later build and
# make each of them compile it, which is the cost the image exists to remove.
set -euo pipefail
[ $# -eq 2 ] || { echo "usage: collect-tools.sh <dotfiles> <out>" >&2; exit 2; }
dot=$1 out=$2
# shellcheck source=../../.local/src/installation_scripts/base_functions.sh
. "$dot/.local/src/installation_scripts/base_functions.sh"

want=()
while IFS= read -r entry; do
  want+=("$dot/.local/src/target/release/${entry%%:*}")
done < <(local_rust_tools)
fronts=$("$dot/.local/src/target/release/agent-core" bins crate-links "$dot") || exit 1
while IFS=$'\t' read -r _ bin; do
  [ -z "$bin" ] || want+=("$bin")
done <<<"$fronts"

missing=0
for bin in "${want[@]}"; do
  if [ -x "$bin" ]; then
    rel=${bin#"$dot"/.local/src/}
    install -D -m 755 "$bin" "$out/$rel"
  else
    echo "collect-tools: no build of ${bin#"$dot"/}" >&2
    missing=1
  fi
done
exit "$missing"
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
