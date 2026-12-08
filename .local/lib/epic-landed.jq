# epic-landed.jq -- the one reading of an epic whose every leaf has landed, ready to verify. fleet-bench
# adds it to JQ_LIB (landed_unverified, the epic chain's "landed" step), and fleet-dispatch's
# reconcile_epics queues one verify item for each epic landed_epics gives.
# leaves_landed: a `notes projects --stats` rollup epic with every leaf closed. A standing epic
# (`<system> to standard`, notes `standing`) stays open with every leaf done by design, so it never is.
def leaves_landed: .open == 0 and .done > 0 and .standing != true;
# kidsof: board rows -> {<parent id>: [the project of each row naming it #of/]}
def kidsof: map({p: .project, of: (.tags // [] | .[] | select(startswith("of/")) | ltrimstr("of/"))})
  | group_by(.of) | map({key: .[0].of, value: map(.p)}) | from_entries;
# epic_landed($kids; $project): leaves_landed, and no open row in another project ($kids, kidsof over
# the open board) names the epic its parent; a project's rollup counts its own leaves alone
def epic_landed($kids; $project): leaves_landed and (($kids[.id] // []) | all(. == $project));
# epic_homes: the project map -> {<row code>: <project>}, the first tracker naming each code (as project_of_code
# reads it), in one pass; the $home both callers give landed_epics
def epic_homes: .trackers // {} | to_entries | reverse
  | map(select(.value | objects | .code | strings) | {key: .value.code, value: .key}) | from_entries;
# landed_epics($kids; $home): `notes projects --stats` projects -> one record per landed epic, however many
# rollups list it: the playground's rollup lists each game epic it holds leaves of, so one epic read per
# rollup queued two verify items on one story row (ar-8037, bar-93). Landed: epic_landed in some rollup,
# and in its home rollup ($home: row code -> project) when that one lists it with leaves of its own. The
# record is the epic with .project and .profile of its home rollup whenever that one lists it (the epic row,
# and so its close, lives on the home sheet, childless there or not), else of the first rollup that passes,
# and .done summed over every rollup, so a leaf landing in any of them raises it. .automation is the picked
# rollup's, so a caller filters on the epic's home and never hands an automation-off home's epic to another rollup.
def landed_epics($kids; $home):
  [.[] | . as $p | (.epics // [])[] | select(.id | strings) | {e: ., p: $p, ok: epic_landed($kids; $p.name)}]
  | group_by(.e.id)[]
  | ($home[.[0].e.id | sub("-[0-9]+$"; "")]) as $h
  | select(any(.ok) and all(.[]; .p.name != $h or .ok or .e.childless == true))
  | ([.[] | select(.p.name == $h)] + [.[] | select(.ok)])[0] as $pick
  | $pick.e + {done: (map(.e.done // 0) | add), project: $pick.p.name, profile: ($pick.p.profile // ""), automation: $pick.p.automation};
