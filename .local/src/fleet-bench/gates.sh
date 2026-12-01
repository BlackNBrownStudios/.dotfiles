# shellcheck shell=bash
# gates.sh - what fleet-bench says of the gates: rules_new (the gate rows of the register added lately) and
# cmd_gates (the gate changes merged lately). Sourced by fleet-bench, whose say and RULES_REGISTER it uses; split
# out because fleet-bench is at its file cap (shape-grow).

# gates [--days N] [--json | --line | --file] -> `gate-guard report`: every gate change merged in the last N days
# (default 7), what passed it (the human's label, an agent review, neither), the reviewer fails and reverts
# among them, and each one's revert command. --line is the sentence the briefing prints, --file files the
# weekly inbox report (day-log nightly does, on a Sunday). It reads GitHub, so it is not part of kpi.
: "${BENCH_GATES_CMD:=gate-guard}"
cmd_gates() { $BENCH_GATES_CMD report "$@"; }

# rules_new [--days N | --since T] [--until D] [--json | --line] -> the gate rows (those with an id) whose
# `added` date, the local day the gate first merged, is in the window: N local days ending today (default
# 7), or from the day of T (epoch or a date) on, up to D when given. Agent-added first, newest first in each.
# A date has no time, so a gate that merged on T's own day is listed even when it merged before T: shown
# twice beats missed. Text is one tab-separated line a gate (added, id, asked_by, repo #PR or -, rule);
# --json the rows plus by_agent and pr; --line the one sentence for the briefing and day-log, nothing
# when no gate is new. Reads the register alone, no measure, so a 5-minute day-log pass can call it.
rules_new() {
  local days="" since="" until="" mode=text from to window list
  while [ $# -gt 0 ]; do
    case "$1" in
      --days|--since|--until) [ -n "${2:-}" ] || { say "rules --new: $1 needs a value"; return 2; } ;;&
      --days) days="$2"; shift 2 ;;
      --since) since="$2"; shift 2 ;;
      --until) until="$2"; shift 2 ;;
      --json|--line) mode="${1#--}"; shift ;;
      *) say "rules --new: unknown option $1"; return 2 ;;
    esac
  done
  [ -z "$since" ] || [ -z "$days" ] || { say "rules --new: give --days or --since, not both"; return 2; }
  [ -n "$since" ] || [ -z "$until" ] || { say "rules --new: --until bounds a --since window; --days always ends today"; return 2; }
  [ -s "$RULES_REGISTER" ] || { say "rules --new: no register at $RULES_REGISTER"; return 1; }
  if [ -n "$since" ]; then
    [[ "$since" =~ ^[0-9]+$ ]] && since="@$since"
    from=$(date -d "$since" +%F 2>/dev/null) || { say "rules --new: not a time: $since"; return 2; }
    list="--since $from"
  else
    days="${days:-7}"
    [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "rules --new: --days takes a whole number of days, 1 or more: $days"; return 2; }
    from=$(date -d "$((days - 1)) days ago" +%F)
    list="--days $days"
  fi
  to=$(date -d "${until:-today}" +%F 2>/dev/null) || { say "rules --new: not a date: $until"; return 2; }
  [ -z "$until" ] || list+=" --until $to"
  if [ "$from" = "$to" ]; then window="on $from"; elif [ -n "$until" ]; then window="from $from to $to"
  elif [ -n "$since" ]; then window="since $from"; else window="in $days days"; fi
  jq -rs --arg from "$from" --arg to "$to" --arg mode "$mode" --arg window "$window" --arg list "$list" '
    def by_agent: (.asked_by // "") | startswith("agent:");
    def repo: .source // "" | sub("^~/"; "") | ltrimstr(env.HOME + "/") | split("/")[0] | ltrimstr(".");
    def pr: (((.asked_by // "") | capture("^agent:#(?<n>[0-9]+)")? | .n) // null) as $n | if $n then "\(repo) #\($n)" else null end;
    def gates($n): if $n == 1 then "1 gate" else "\($n) gates" end;
    [.[] | select(.id != null and (.added // "") >= $from and (.added // "") <= $to)]
    | sort_by(.added, .id) | reverse | sort_by(by_agent | not)
    | if $mode == "json" then map(. + {by_agent: by_agent, pr: pr})
      elif $mode == "text" then .[] | [.added, .id, .asked_by, (pr // "-"), (.rule // "" | gsub("[\t\n]"; " "))] | @tsv
      elif length == 0 then empty
      else map(select(by_agent)) as $a | ($a | length) as $k | length as $total
        | ($a | map("\(.id) (\(pr // (.asked_by | ltrimstr("agent:") | sub(" [(].*$"; ""))))")) as $full
        | def line($names; $n): ($names[:$n] | join(", ")) as $shown
            | "\(gates($total)) added \($window), "
            + (if $k == 0 then (if $total == 1 then "on your ask" else "all on your ask" end)
               elif $k == $total and $k == 1 then "by an agent without your ask: \($shown)"
               else "\($k) by an agent without your ask: \($shown)" end)
            + (if $k > $n then ", and \($k - $n) more" else "" end)
            + ". List: fleet-bench rules --new \($list).";
          # How many names fit the briefing line (channels.toml [channel.briefing] max_line 200).
          def fits($names; $n): line($names; $n) | length <= 200;
          def fit($names): [range(1; $k + 1) | select(fits($names; .))] | max // 0;
          # Names with their PR or plan, or bare ids when those show more; at least one either way.
          ($a | map(.id)) as $ids
        | (if fit($full) >= fit($ids) then $full else $ids end) as $names
        | line($names; [fit($names), $k, 1] | sort | .[1])
      end' "$RULES_REGISTER"
}
