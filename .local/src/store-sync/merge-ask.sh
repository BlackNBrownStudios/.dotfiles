# shellcheck shell=bash
# store-sync merge-ask, sourced by .local/bin/store-sync, which sets `asks/*/*.md merge=ask` in each agent clone's
# info/attributes (apply_merge_drivers). It uses store-sync's log and keep_ours.

# cmd_merge_ask <base> <ours> <theirs> <path>: the driver for an ask (`key: value` lines, no `---`),
# leaving the result in <ours>. A clean text merge stands. Otherwise a side that settled the ask
# (`status:` answered or cancelled, agent-ask's lifecycle) wins whole over a side still pending: what the
# pending side wrote, a judge pass or a delivery try, was about a question already answered or
# cancelled. Two sides in one status (two judge passes, on two hosts, of one ask) merge key by key: a key
# only one side changed takes its value, and one set two ways takes the side with the later `judged_at:`,
# the pass whose answer went out (its delivery: keys are on that side), and sync.log names it. A key only the
# earlier pass changed (its resume:, reopen:) is a write the later pass never saw, so it stays. The two stamps
# compare only when both end in one offset (`Z` or `[+-]HHMM`) and have one length. Why: 0wfaIb and OKgGJu were answered twice 72 to 84 s apart and QgIRvv
# judged twice while pending, each a lost copy (2026-12-09 to 12-12, ar-9190). A two-way `answer:` or
# `answered_by:` is a real disagreement and still goes to lost/.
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
  # An empty base has no lines, so each file is told by its name.
  if [ -n "$o" ] && [ "$o" = "$t" ] &&
     awk -v won="$tmp.won" 'FILENAME == ARGV[1] {s = 1} FILENAME == ARGV[2] {s = 2} FILENAME == ARGV[3] {s = 3}
          { i = index($0, ":"); k = substr($0, 1, i - 1)
            if (i < 2 || k ~ /[[:space:]]/ || (s, k) in v) { bad = 1; exit }
            v[s, k] = $0
            if (s > 1 && !(k in seen)) { seen[k] = 1; order[++n] = k } }
          END { if (bad) exit 1
                jo = (2, "judged_at") in v ? substr(v[2, "judged_at"], 11) : ""; jt = (3, "judged_at") in v ? substr(v[3, "judged_at"], 11) : ""
                zo = match(jo, /(Z|[+-][0-9][0-9][0-9][0-9])$/) ? substr(jo, RSTART) : ""
                zt = match(jt, /(Z|[+-][0-9][0-9][0-9][0-9])$/) ? substr(jt, RSTART) : ""
                if (zo != "" && zo == zt && jo != jt && length(jo) == length(jt)) {
                  e = jo > jt ? 2 : 3; print (e == 2 ? "here" : "there") > won }
                for (j = 1; j <= n; j++) {
                  k = order[j]; b = (1, k) in v ? v[1, k] : SUBSEP
                  o = (2, k) in v ? v[2, k] : SUBSEP; t = (3, k) in v ? v[3, k] : SUBSEP
                  if (o == t || t == b) r = o; else if (o == b) r = t
                  else if (e && k != "answer" && k != "answered_by") r = e == 2 ? o : t; else exit 1
                  if (r != SUBSEP) print r } }' "$1" "$2" "$3" > "$tmp"; then
    [ ! -s "$tmp.won" ] || QUIET=1 log "merge-ask: $4 judged twice in one status; kept the later judged_at: pass's keys, the one $(cat "$tmp.won")"
    cat "$tmp" > "$2"; rm -f "$tmp" "$tmp.won"; return 0
  fi
  rm -f "$tmp" "$tmp.won"
  keep_ours "$3" "$4"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: sessions
