# shellcheck shell=bash
# store-sync merge-hold, sourced by .local/bin/store-sync, which sets `holds/* merge=hold` in each agent clone's
# info/attributes (apply_merge_drivers). Why: the workstation and razer-laptop both set holds/promote at 14:12 on
# 2026-12-06, each with its own since and by, the text merge stopped the lease holder's sync, and dispatch refused
# every worker for 20 minutes (ar-7832).

# cmd_merge_hold <base> <ours> <theirs> <path>: the driver for a hold (agent-hold's `key: value` lines), leaving
# the result in <ours>. A clean text merge stands. Otherwise both sides wrote one hold, often each from nothing (an
# add/add, which git merges against an empty base). It is one hold, in force either way, and the merge is the same
# file from either side:
# - the winner: a side by the human over one that is not (agent-hold refuses an agent's re-set of the human's
#   hold), else the earlier since, else the lower by, else the lower blob; its other keys stand whole.
# - the lists (granted, granted_ask, roster, scope, lowered) are both sides' entries, so no grant is lost and the
#   release still restores every unit either side lowered.
# - until: none when either side has none, else the later one, so the hold ends only when both would have.
# - a human's hold over an agent's keeps its own until, grants, roster and scope (agent-hold grants on one only on
#   the human's answered ask, and a human's hold says when it ends); only lowered takes both sides' units.
# - reason: the winner's, plus the other side's with its by and since when the winner's does not hold it; a claim
#   keeps the winner's alone, as it names one holder, and sync.log names the claim that lost.
# An edit against a delete (a release on one side) still conflicts: git calls no driver for it.
# Two kinds (a claim and a hold), two resources, or a side that is not a hold (no resource:, or a since no date
# reads) still conflict (exit 1).
cmd_merge_hold() {
  [ $# -eq 4 ] || die "merge-hold needs <base> <ours> <theirs> <path>"
  local tmp w="$2" l="$3" k wu lu wr lr kind human='' rc
  tmp=$(scratch_mktemp) || return 1
  if git merge-file -q -p "$2" "$1" "$3" > "$tmp"; then
    cat "$tmp" > "$2"; rm -f "$tmp"; return 0
  fi
  hold_mergeable "$2" "$3" || { rm -f "$tmp"; return 1; }
  hold_wins "$3" "$2" && w="$3" l="$2"
  [ "$(hold_field "$w" by)" != human ] || [ "$(hold_field "$l" by)" = human ] || human=1
  local -A val=()
  for k in granted granted_ask roster scope lowered; do
    if [ -n "$human" ] && [ "$k" != lowered ]; then val[$k]=$(hold_field "$w" "$k")
    else val[$k]=$(hold_union "$(hold_field "$w" "$k")" "$(hold_field "$l" "$k")"); fi
  done
  wu=$(hold_field "$w" until) lu=$(hold_field "$l" until)
  val[until]=''
  if [ -n "$human" ]; then val[until]=$wu
  elif [ -n "$wu" ] && [ -n "$lu" ]; then val[until]=$wu; [ "$(hold_epoch "$lu")" -le "$(hold_epoch "$wu")" ] || val[until]=$lu; fi
  wr=$(hold_field "$w" reason) lr=$(hold_field "$l" reason) kind=$(hold_field "$w" kind)
  [ "$kind" != claim ] || [ "$(hold_field "$w" by)" = "$(hold_field "$l" by)" ] ||
    QUIET=1 log "merge-hold: $4 claimed on two machines; kept $(hold_field "$w" by)'s, $(hold_field "$l" by)'s claim lost"
  val[reason]=$wr
  [ -z "$lr" ] || [[ "$wr" == *"$lr"* ]] || [ "$kind" = claim ] ||
    val[reason]="${wr:+$wr; }also set by $(hold_field "$l" by) since $(hold_field "$l" since): $lr"
  for k in "${!val[@]}"; do printf '%s\t%s\n' "$k" "${val[$k]}"; done |
    awk -F'\t' 'NR == FNR { v[$1] = $2; seen[$1] = 0; next }
      { k = $0; sub(/: .*/, "", k); sub(/:$/, "", k) }
      k in v { if (!seen[k]++ && (v[k] != "" || k != "until")) print k ": " v[k]; next }
      { print }
      END { for (k in v) if (!seen[k] && v[k] != "") print k ": " v[k] }' - "$w" > "$tmp" && cat "$tmp" > "$2"
  rc=$?
  rm -f "$tmp"; return "$rc"
}

# hold_field <file> <key> -> that key's value, as agent-hold's field reads it.
hold_field() { sed -n "/^$2: /{s///p;q;}" "$1"; }

# hold_epoch <time> -> epoch seconds: GNU date, else BSD date (the mac-mini) on agent-hold's own format
# (now_iso: 2026-12-06T14:12:11-0800); rc 1 when neither reads it.
hold_epoch() { date -d "$1" +%s 2>/dev/null || date -j -f '%Y-%m-%dT%H:%M:%S%z' "$1" +%s 2>/dev/null; }

# hold_mergeable <a> <b>: both are holds of one resource and one kind, each with a since a date reads.
hold_mergeable() {
  local f
  for f in "$1" "$2"; do
    [ -n "$(hold_field "$f" resource)" ] && [ -n "$(hold_field "$f" since)" ] && hold_epoch "$(hold_field "$f" since)" >/dev/null || return 1
  done
  [ "$(hold_field "$1" resource)" = "$(hold_field "$2" resource)" ] && [ "$(hold_field "$1" kind)" = "$(hold_field "$2" kind)" ]
}

# hold_wins <a> <b>: <a> wins over <b> (cmd_merge_hold's winner order). Byte order (LC_ALL=C), so every machine
# picks the same side.
hold_wins() {
  local ah bh as bs ab bb LC_ALL=C
  ah=$(hold_field "$1" by) bh=$(hold_field "$2" by)
  [ "$ah" = human ] && [ "$bh" != human ] && return 0
  [ "$bh" = human ] && [ "$ah" != human ] && return 1
  as=$(hold_epoch "$(hold_field "$1" since)") bs=$(hold_epoch "$(hold_field "$2" since)")
  [ "$as" = "$bs" ] || { [ "$as" -lt "$bs" ]; return; }
  [ "$ah" = "$bh" ] || { [[ "$ah" < "$bh" ]]; return; }
  ab=$(git hash-object -- "$1") bb=$(git hash-object -- "$2")
  [[ "$ab" < "$bb" ]]
}

# hold_union <a,b> <c,a> -> a,b,c: both comma lists, each entry once, in first-seen order.
hold_union() {
  local e out='' IFS=,
  for e in $1 $2; do
    e="${e#"${e%%[! ]*}"}"; e="${e%"${e##*[! ]}"}"
    [ -n "$e" ] || continue
    case ",$out," in *",$e,"*) ;; *) out="${out:+$out,}$e" ;; esac
  done
  printf '%s' "$out"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: sessions
