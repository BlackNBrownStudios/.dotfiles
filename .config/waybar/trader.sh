#!/usr/bin/env bash
# Waybar module: the trader chip (custom/trader), the dry-run league at a glance. The bar is a
# chart icon in the league's colour, the open trades across every bot, then the bots in profit
# over the bots. The hover names what coloured it (a bot trading for real, a bot past its daily
# loss limit, the bankroll stopped, an old ingest), then the top 3 and bottom 3 bots by profit
# (every bot once when there are 6 or fewer).
#
# It reads only the trader exporter's series (trader repo web/exporter.py) from Prometheus and
# judges three things itself: red when any bot's trader_bot_dry_run is 0, else amber when any
# trader_watch_breached or trader_bankroll_breached is 1 or the newest ingest is older than
# STALE_INGEST_S. Prometheus unreadable, or no trader_bot_* series, reads ? in amber.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=../../.local/lib/prom.sh
. "${PROM_LIB:-$here/../../.local/lib/prom.sh}" 2>/dev/null || . "$HOME/.local/lib/prom.sh"
# shellcheck source=pango.sh
. "$here/pango.sh"

# nf-fa-line_chart, written as an escape so an editor cannot strip it.
ICON=$'\uf201'
# The ingest CronJob runs hourly, so two hours is one missed run.
STALE_INGEST_S=7200
# Bots shown at each end of the hover's profit table.
ENDS=3

title="<b>Trader league</b>"

# One instant query, each family tagged with an `s` label. Aggregating by bot folds two exporter
# pods during a rollout into one series; dry_run takes the min so either pod reporting live counts.
# The bar's three figures are Prometheus aggregations, so this chip counts nothing itself
# (dotfiles docs/dashboards.md rule 8; no hub-core card owns the league). A bot is a name with a
# trader_bot_* series: the watcher also covers accounts that are not league bots.
q=''
for s in bot_open_trades bot_profit_pct watch_breached; do
  q+="${q:+ or }label_replace(max by (bot) (trader_$s), \"s\", \"$s\", \"\", \"\")"
done
q+=" or label_replace(min by (bot) (trader_bot_dry_run), \"s\", \"bot_dry_run\", \"\", \"\")"
for s in bankroll_breached ingest_age_seconds; do
  q+=" or label_replace(max (trader_$s), \"s\", \"$s\", \"\", \"\")"
done
q+=" or label_replace(sum (max by (bot) (trader_bot_open_trades)), \"s\", \"open\", \"\", \"\")"
q+=" or label_replace(count (max by (bot) (trader_bot_profit_pct) > 0), \"s\", \"in_profit\", \"\", \"\")"
q+=" or label_replace(count (max by (bot) ({__name__=~\"trader_bot_(open_trades|profit_pct|dry_run)\"})), \"s\", \"bots\", \"\", \"\")"
raw="$(prom_q "$q")" || waybar_unknown "$ICON" "$title" "cannot read $PROM_URL"

# The league as one object: the figures, per-bot fields by bot, the watched names breached today,
# the bankroll flag and the ingest age (null when not reported).
league="$(jq -c '
  [.data.result[] | {s: .metric.s, bot: .metric.bot, v: (.value[1] | tonumber)}] as $r
  | def fig($s): first($r[] | select(.s == $s and .bot == null) | .v);
  {open: (fig("open") // 0 | floor), up: (fig("in_profit") // 0 | floor), count: (fig("bots") // 0 | floor),
   bots: (reduce ($r[] | select(.bot != null and (.s | startswith("bot_")))) as $x ({}; .[$x.bot][$x.s] = $x.v)
          | to_entries | map(.value + {bot: .key})),
   breached: [$r[] | select(.s == "watch_breached" and .v == 1) | .bot] | sort,
   bankroll: (fig("bankroll_breached") // 0 | floor),
   ingest: (fig("ingest_age_seconds") // null)}' <<< "$raw" 2>/dev/null)"
[ "$(jq '.count' <<< "${league:-null}" 2>/dev/null)" -gt 0 ] 2>/dev/null \
  || waybar_unknown "$ICON" "$title" "no trader_bot_* series on $PROM_URL"

# open, in profit, bots, then the comma lists of live and breached bots, the bankroll flag and the
# ingest age in whole seconds (- when not reported).
IFS=$'\t' read -r open up count live breached bankroll ingest < <(jq -r '
  [.open, .up, .count,
   (.bots | map(select(.bot_dry_run == 0) | .bot) | sort | join(", ") | if . == "" then "-" else . end),
   (.breached | join(", ") | if . == "" then "-" else . end),
   .bankroll,
   (if .ingest == null then "-" else (.ingest | floor) end)] | @tsv' <<< "$league")

level=0 flags=''
flag() { flags+="$(paint "${LEVEL_COLOUR[$1]}" "$(pango_esc "$2")")"$'\n'; ((level >= $1)) || level=$1; }
[ "$live" = - ] || flag 2 "trading for real (dry_run 0): $live"
[ "$breached" = - ] || flag 1 "past the daily loss limit: $breached"
((bankroll == 0)) || flag 1 "bankroll stopped: no money account takes entries"
if [ "$ingest" = - ]; then
  flag 1 "ingest age not reported"
elif ((ingest > STALE_INGEST_S)); then
  flag 1 "ingest $(prom_dur "$ingest") old"
else
  flags+="$(paint "$C_DIM" "ingest $(prom_dur "$ingest") old")"$'\n'
fi

# bot<TAB>profit<TAB>open, best first; a bot with no profit reading is left out of the ranking.
mapfile -t rows < <(jq -r '.bots | map(select(.bot_profit_pct != null)) | sort_by(-.bot_profit_pct, .bot)[]
  | [.bot, .bot_profit_pct, (.bot_open_trades // 0 | floor)] | @tsv' <<< "$league")
if ((${#rows[@]} > 2 * ENDS)); then
  shown=("${rows[@]:0:ENDS}" "" "${rows[@]: -ENDS}")
else
  shown=("${rows[@]}")
fi
width=3
for row in "${shown[@]}"; do b="${row%%$'\t'*}"; ((${#b} > width)) && width=${#b}; done

printf -v body "%-${width}s  %8s  %4s" BOT PROFIT OPEN
for row in "${shown[@]}"; do
  if [ -z "$row" ]; then
    body+=$'\n'"$(paint "$C_DIM" "$((${#rows[@]} - 2 * ENDS)) more")"
    continue
  fi
  IFS=$'\t' read -r b p o <<< "$row"
  cell="$(printf '%+7.2f%%' "$p")"
  case "$cell" in
    *[+-]0.00%) ;;
    *+*) cell="$(paint "$C_GRN" "$cell")" ;;
    *-*) cell="$(paint "$C_RED" "$cell")" ;;
  esac
  body+=$'\n'"$(pango_esc "$(printf "%-${width}s" "$b")")  $cell  $(printf '%4s' "$o")"
done

emit "$(paint "${LEVEL_COLOUR[$level]}" "$ICON") $open $up/$count" \
  "$title  $open open trades, $up of $count bots in profit"$'\n'"$flags"$'\n'"<tt>$body</tt>" "${LEVEL_CLASS[$level]}"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
