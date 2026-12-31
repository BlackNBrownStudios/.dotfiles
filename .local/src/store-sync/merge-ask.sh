# shellcheck shell=bash
# store-sync merge-ask, sourced by .local/bin/store-sync, which sets `asks/*/*.md merge=ask` in each agent clone's
# info/attributes (apply_merge_drivers). It uses store-sync's log and keep_ours.

# cmd_merge_ask <base> <ours> <theirs> <path>: the driver for an ask (`key: value` lines, no `---`),
# leaving the result in <ours>. A clean text merge stands. Otherwise a side that settled the ask
# (`status:` answered or cancelled, agent-ask's lifecycle) wins whole over a side still pending: what the
# pending side wrote, a judge pass or a delivery try, was about a question already answered or
# cancelled. Two sides in one status (a judge pass, a close or a delivery run on two hosts against one copy)
# merge key by key in merge-ask.awk: a key only one side changed takes its value, and one set two ways takes
# the side the step's stamp picks (the later `judged_at:`, the earlier `closed_at:` or `delivery_at:`), and
# sync.log names it. A key only the other pass changed (its resume:, reopen:) is a write this pass never saw,
# so it stays. A two-way `answer:` or `answered_by:` is a real disagreement and still goes to lost/.
# An ask answered on one host and cancelled on the other, from a base that was neither, keeps the answered
# side whole: the answer is a decision that goes on to the session, and the cancel closed a copy that had
# not seen it. Why: JQ4maq (12-12) and WMLyhe (12-10) were judged and delivered on one host while a sweep
# or the asking session closed them on the other, each a lost copy (ar-3439).
# Any other clash (two settles, a cancel of an ask already answered, two pending edits, a status it does
# not know, a line that is not `key: value`) keeps this side and the other as a lost file (keep_ours),
# which store-sync-age reads as red, so the store goes on syncing.
cmd_merge_ask() {
  [ $# -eq 4 ] || die "merge-ask needs <base> <ours> <theirs> <path>"
  local tmp o t b
  tmp=$(scratch_mktemp) || return 1
  if git merge-file -q -p "$2" "$1" "$3" > "$tmp"; then
    cat "$tmp" > "$2"; rm -f "$tmp"; return 0
  fi
  o=$(sed -n '/^status: /{s///p;q;}' "$2"); t=$(sed -n '/^status: /{s///p;q;}' "$3")
  b=$(sed -n '/^status: /{s///p;q;}' "$1")
  case "$o:$t" in
    answered:pending|cancelled:pending) rm -f "$tmp"; return 0 ;;
    pending:answered|pending:cancelled) rm -f "$tmp"; cat "$3" > "$2"; return 0 ;;
    answered:cancelled|cancelled:answered)
      if [ "$b" != answered ] && [ "$b" != cancelled ]; then
        rm -f "$tmp"; [ "$o" = answered ] || cat "$3" > "$2"
        QUIET=1 log "merge-ask: $4 answered on one host and cancelled on the other; kept the answer whole"; return 0
      fi ;;
  esac
  if [ -n "$o" ] && [ "$o" = "$t" ] &&
     awk -v won="$tmp.won" -f "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/merge-ask.awk" "$1" "$2" "$3" > "$tmp"; then
    [ ! -s "$tmp.won" ] || QUIET=1 log "merge-ask: $4 written twice in one status; kept the keys of $(cat "$tmp.won")"
    cat "$tmp" > "$2"; rm -f "$tmp" "$tmp.won"; return 0
  fi
  rm -f "$tmp" "$tmp.won"
  keep_ours "$3" "$4"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: sessions
