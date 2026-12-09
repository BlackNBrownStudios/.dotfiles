# shellcheck shell=bash
# agent-ask lib/session.sh: Whether a session can be reopened, its directory and branch, the panel row and dialog it sits in, whether it lives, and the titles of the registry's sessions.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# session_resumable <session id>: claude --resume can open it, because it has a Claude
# transcript. A headless run that owns an ask under another harness's id (a Codex thread) has
# none, so nothing offers to reopen it and its answer is given on the card.
session_resumable() { [ -n "$(session_transcript "$1")" ]; }

# session_cwd <claude session>: the directory the conversation started in, from the first
# transcript line that records one.
session_cwd() {
  local t; t="$(session_transcript "$1")"
  [ -n "$t" ] || return 0
  grep -m1 '"cwd":' "$t" | jq -r '.cwd // empty' 2>/dev/null
}

# session_branch <claude session>: the git branch the conversation last ran on, from the last
# transcript line that records one (a session can switch branches mid-run).
session_branch() {
  local t; t="$(session_transcript "$1")"
  [ -n "$t" ] || return 0
  # Only a top-level field counts: a message can quote the key.
  grep '"gitBranch":' "$t" | jq -rR 'fromjson? | objects | .gitBranch // empty | strings' 2>/dev/null | tail -1
}

# live_row <claude_session>: the agent-panel row of that session while it lives, else nothing. This
# machine's panel first, then each fleet worker's (fleet_panel_row), whose row carries `host`: a
# session placed on a worker is live there, so its answer is typed in there and it is never
# reopened here as a second copy.
# Status 2, with nothing printed: this machine's panel could not be read (`agent-panel list` failed
# or printed text that is not JSON; an empty list is no sessions) and no row was found, so the
# session is unseen, not gone. A caller that acts on
# "gone" (a reroute, a reopen, a requeue) skips on 2 and tries again on its next pass.
live_row() {
  [ -n "${1:-}" ] || return 0
  local row='' out unread=0
  if command -v agent-panel >/dev/null 2>&1; then
    out="$(agent-panel list --json 2>/dev/null)" || unread=1
    row="$(jq -cn --arg s "$1" '[inputs | select(.session_id == $s)] | .[:1][]' <<< "$out" 2>/dev/null)" || unread=1
  fi
  [ -z "$row" ] || { printf '%s\n' "$row"; return 0; }
  row="$(fleet_panel_row "$1")"
  [ -z "$row" ] || { printf '%s\n' "$row"; return 0; }
  [ "$unread" = 0 ] || return 2
}

# in_dialog <live row>: the session sits in a permission/question dialog, where a paste would
# answer the dialog by accident.
in_dialog() { [ -n "$1" ] && [ "$(jq -r .status <<< "$1" 2>/dev/null)" = waiting ]; }

# session_alive <claude session id>: a Claude process holding that session is running
# (.local/lib/live-sessions.sh reads the per-process files in each account's sessions/ dir, in bash,
# so a card does not wait half a second on `agent-panel list` just to say whether the session ended).
session_alive() { live_session_alive "$1"; }

# session_titles: Claude session ids on stdin -> "<id><TAB><title>", the newest titled registry
# row per id. The card's request line and the questions panel's rows both read it here.
session_titles() {
  local ids reg
  ids="$(grep . | sed 's/.*/"session_id":"&"/')"
  [ -n "$ids" ] || return 0
  reg="$(store_dir sessions)" || return 2
  grep -hF -f <(printf '%s\n' "$ids") "$reg"/*/sessions.jsonl 2>/dev/null |
    jq -r 'select((.title // "") != "") | [.session_id, .title] | @tsv' 2>/dev/null |
    awk -F'\t' '{ t[$1] = $2 } END { for (s in t) print s "\t" t[s] }'
}
