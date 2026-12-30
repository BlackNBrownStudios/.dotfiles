# shellcheck shell=bash
# seen.sh - what a later sweep skips: the chain event log's seen map, and the boards paused for
# intake that keep a line waiting. Sourced by agentctl-inbox-triage, which sets the say, RECORD and
# REASONS_TSV it uses.

# intake_paused: the projects whose page carries #intake/paused (Settings -> Projects), one per line:
# their boards take no new agent row, so a line one refused waits (record_seen). A failed read lists
# none, so every such line is asked again and notes refuses it again.
intake_paused() {
  notes projects --switches 2>/dev/null | awk -F'\t' '$2 == "intake" && $3 == "paused" { print $1 }' | sort -u
}

# dispatch_off: the projects whose dispatch switch reads off (Settings -> Projects), one
# `<project>\t<word>` line each: an unfiled `(was <id>)` line of one waits in its Inbox (rowref.sh).
# A failed read stops the pass, never an empty list, which would file every such line again.
dispatch_off() {
  local out
  out="$(notes projects --switches 2>&1)" || { say "notes projects --switches failed: $out"; proof_why "notes projects --switches failed: $out"; return 1; }
  awk -F'\t' '$2 == "dispatch" && $3 == "off" { print $1 "\t" $3 }' <<<"$out" | sort -u
}

# record_seen <script>...: the chain event log read for pass, {seen, near}. seen: the lines left or
# refused, by where they waited and their words. A line the model left before any <script> last changed
# is asked once more, so a better router reaches what an older one passed over, and so is a refused one:
# the CLI refuses the row the scripts built, so a script fix can file it (ar-10096: line_words gave a
# #normal row a #high reason, refusing every #why/red-main session line for good). A line a paused board refused (`paused: <board>:`,
# route.sh) waits while that board is paused (PAUSED, intake_paused's list) and is asked again once it
# reopens. An unfiled line left while its project's dispatch is off (`unfiled: <project>:`,
# rowref.sh) waits while HELD still lists that project. A line the board refused in other words (`the board refused it:`) waits out the day it was
# refused (TODAY, the local date), since the scripts cannot tell when that board takes it. A line left for the planner (`plan: `, leave_for_plan) is the planner's until it plans the
# line (a later `planned` record of the same words), so no sweep asks it again; the same words typed
# again after that are new. A line put to the person in a vague ask (an `asked` record whose `to` is `vague`, vague.sh) waits
# until it is dropped or left (a later `dropped` or `left` record of the same words). near: for an outbox line asked again, the projects the lines written
# beside it were filed to (they left the outbox with their rows), from its newest left record that
# names them.
record_seen() {
  local since f none='{"seen": {}, "near": {}}'
  since="$(for f in "$@"; do stat -c %Y "$(readlink -f "$f")" 2>/dev/null; done | sort -n | tail -1)"; since="${since:-0}"
  [ -s "$RECORD" ] || { echo "$none"; return 0; }
  # shellcheck disable=SC2016 # jq source, not shell
  # bounded: since is one epoch number; paused and today are --arg, a few board names and a date
  jq -cn --argjson since "$since" --arg paused "${PAUSED:-}" --arg held "${HELD:-}" --arg today "${TODAY:-$(date +%F)}" "$JQ_EPOCH"'
    ($paused | split("\n") | map(select(. != ""))) as $paused
    | ($held | split("\n") | map(select(. != "") | split("\t")[0])) as $held
    | def waits($pre; $list): (.why // "" | capture("^" + $pre + ": (?<p>[^:]+):")?) as $h | $h != null and ($list | index($h.p)) != null;
    [inputs | select((.action == "refused" or .action == "left" or .action == "planned" or .action == "dropped" or (.action == "asked" and .to == "vague")) and (.text | type) == "string")] as $r
    | {seen: ([$r[] | if .action == "planned" or .action == "dropped" then {key: ((.from // "") + "\t" + .text), value: false}
               elif .action == "asked" then {key: ((.from // "") + "\t" + .text), value: true}
               else select(if (.why // "" | startswith("paused: ")) then waits("paused"; $paused) elif (.why // "" | startswith("unfiled: ")) then waits("unfiled"; $held) elif (.why // "" | startswith("plan: ")) then true elif (.why // "" | startswith("the board refused it: ")) then (.ts // "" | .[0:10]) == $today else ((.ts | epoch) // 0) >= $since end)
               | {key: ((.from // "") + "\t" + .text), value: true} end] | from_entries | with_entries(select(.value))),
       near: ([$r[] | select(.action == "left" and .from == "outbox" and (.near | type) == "string" and .near != "")
               | {key: .text, value: (.near | split(",") | map(select(. != "")))}] | from_entries)}' "$RECORD" \
    || { say "the chain event log did not parse; every line is asked as new"; echo "$none"; }
}
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes
