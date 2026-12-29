#!/bin/bash
# Stop-post: regenerate this project's anchor AUTO block, so the next session's
# preflight injects a current one.
#
# regen-anchor.sh was wired to NOTHING. Its only caller was a skill a human had to
# invoke by hand, and the result was an AUTO block two months stale: the dotfiles
# anchor advertised its latest eval as 2026-06-08 while the directory held
# 2026-08-09, and the file's Aug mtime came from someone hand-appending BELOW the
# AUTO:END marker. Nothing failed, because a stale generated block and a fresh one
# render identically -- the same class of silent drift as the lab index rendering
# every project as a dash.
#
# It matters more now than it did: the session preflight stopped listing plans and
# lessons itself and delegates both to this block. Delegating to a generator nobody
# runs would be a straight regression, so the generator gets a caller in the same
# change.
#
# Ordered AFTER 85-sync-plans.sh on purpose: that hook is what links this session's
# plans into ~/.agent/plans/{project}/, and the anchor's "Active plans" section reads
# that directory. Running first would publish the previous session's list.
#
# Cheap enough to run every Stop: bash + jq over directory listings plus two local reads,
# `notes projects --stats` and `hub projects --json` (about 1.3 s together), no network.
# And it only WRITES when the content actually changed (md_splice's cmp guard), which
# is what keeps ~/.agent -- a git repo with a 15-minute auto-commit -- from gaining a
# meaningless anchor commit every turn.
#
# Never blocks; always exits 0. --rotate is deliberately NOT passed: rotation rewrites
# a hand-curated section, which a hook must not do behind a human's back.

set -uo pipefail

. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/stop-hook-context.sh" ||
  { echo "87-regen-anchor: cannot source stop-hook-context.sh, so the hook did not run" >&2; exit 0; }

# The DEPLOYED path, not the repo path. ~/.claude/skills is flat and stable:
# skill-deploy flattens <category>/<name> while linking, so this keeps resolving
# across a re-categorisation and across a skill moving between the public and
# private repos. The repo path did neither - it broke the moment project-index
# moved into memory/.
REGEN="$HOME/.claude/skills/project-index/regen-anchor.sh"
[ -x "$REGEN" ] || exit 0

# --- project ---
hook_context ""
hook_project_name
[ -n "$PROJECT_NAME" ] || exit 0

# Only refresh an anchor that already exists. Scaffolding one is a deliberate act
# (`/project-index`), and a Stop hook that mints project files for every directory
# anyone opens is how ~/.agent filled with namespaces nobody reads.
ANCHORS="$(store_dir anchors)" || exit 0
[ -f "$ANCHORS/$PROJECT_NAME.md" ] || exit 0

timeout 20 "$REGEN" "$PROJECT_NAME" >/dev/null 2>&1 || true

exit 0
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: notes
