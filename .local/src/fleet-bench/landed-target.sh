# shellcheck shell=bash
# landed-target.sh - the jq LANDED_JQ adds to JQ_LIB for `fleet-bench landed` (landed_json in lib/kpi.sh): a board row's tags
# folded from its ingest events, and ask_target, the target an item takes when its own row names none (ar-8068). Pure
# defs: every input is an argument, so the file reads no state.
#   fold         a row's events, oldest first by ts, to the tags it carries now (#why/, #kpi/, #requested): a tagged event's
#                +# and -#, any other event's text (an add, a file, or a start, run, done, edit: the board line then)
#   row_target   a row key's kpi claim or tags to kpi, requested, why/<reason>, else null
#   ask_target   an item's plan, then what filed it, else null: the other phases of its plan (any item with its plan's
#                path) by their rows; then its `from`: human is requested, board:<row> that row's target (else the target
#                of the item that works it or filed it), item:<slug> that item's target, session is session, its own
#                filing with no ask recorded; any other filer (auto:*, a runner) names none. $d bounds the climb. An inherited
#                target reads tags and kpi claims on a row id only, never red: red is read on the item itself.
LANDED_JQ='
def tagset: [scan("#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]];
# in the order the row took them, the newest last, so the last #why/ is the one it carries now
def fold: reduce (sort_by(.ts)[]) as $e ([];
  if $e.action == "tagged" then ($e.why // "" | [scan("\\+#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]]) as $add
    | (. - $add - ($e.why // "" | [scan("-#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]])) + $add
  else ($e.text // "" | tagset) as $add | (. - $add) + $add end);
def tag_target: ([.[] | select(startswith("why/"))] | last) as $w
  | if any(.[]; startswith("kpi/")) then "kpi"
    elif index("requested") or $w == "why/requested" then "requested"
    else $w end;
def row_target($rk; $by; $claims):
  if any($claims[]; .subject == ($rk | split(":")[1])) then "kpi" else ($by[$rk] // [] | fold | tag_target) end;
def ask_target($it; $d; $items; $by; $claims):
  def of_row: (rowkey // "") | select(. != "") | row_target(.; $by; $claims);
  ($it | of_row)
  // (if ($it.plan // "") != "" then first($items[] | select(.plan == $it.plan) | of_row | select(. != null)) else null end)
  // ($it.from // "" | if . == "human" then "requested"
      elif startswith("board:") then ltrimstr("board:") as $k
        | ([$by[$k][]? | select(.action == "added" or .action == "filed") | .by] | first) as $filer
        | row_target($k; $by; $claims)
          // (if $d > 0 then first($items[] | select(.slug != $it.slug and (rowkey == $k or .slug == $filer)) | ask_target(.; $d - 1; $items; $by; $claims) | select(. != null)) else null end)
      elif startswith("item:") and $d > 0 then first($items[] | select(.slug == ($it.from | ltrimstr("item:"))) | ask_target(.; $d - 1; $items; $by; $claims) | select(. != null))
      elif . == "session" then "session"
      else null end);
'
