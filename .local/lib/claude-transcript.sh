# shellcheck shell=bash
# claude-transcript.sh -- the one locate of a Claude session's transcript under every account's ~/.claude* dir: agent-ask (reopen, resume, the card) and fleet-dispatch (resume mode) and fleet-shepherd (the pass) source it, so no caller globs a single account's projects dir.

# session_transcript <claude session>: its transcript file. Accounts share the transcripts, so
# any copy will do.
session_transcript() { ls "$HOME"/.claude*/projects/*/"$1".jsonl 2>/dev/null | awk 'NR==1'; }
