# Run-type inventory

Every place the dispatch code and its readers branch on a run type or a harness, one row per function. It is the checklist for the later phases of the run-type profile epic (ar-3937): ar-3981 moves the branches marked `ar-3981` (`done` once moved) onto the profiles in `.config/fleet-dispatch/run-types.json` and deletes them, ar-3937 did the same for the reap witness and the worker ready probe, ar-3982 for the models table (fleet-bench reads a record's run type through fleet `src/bench/models.rs`), the rows marked `open` are its follow-up, and a row marked `keep` stays as it is. The profile schema is `.local/src/agent-run/docs/run-types.md`.

## Reading a row

- Function is the function that holds the branch, `*` for every function of the file, `canary_*` for the functions of that name family, and `(top)` for lines outside any function.
- Kind: `branch` is an `if` or `case` on a run type, `name` is a list or constant that names run types and decides nothing, `owner` is a function that exists for one run type, `default` is a fallback to one run type.
- Field is the profile field the branch reads, or the harness-map fact it reads: `host_tool` and `holds_claude_room` come from the map's `launcher`, and `end_classifier` and `outside_ends` are profile fields (ar-3981). The map keeps `launcher` (one source of truth, a profile never copies it); the map's per-harness `end_classifier` stays too, and `fleet_dispatch_run_types.bats` holds it equal to its run type's.
- Phase is who ticks the row off: `ar-3981` (dispatch, the end and the requeue; still open), `done` (ar-3981, ar-3982 or ar-3937, which moved the watch and ready-probe branches, moved it onto the profiles), `open` (a fleet-bench or rollup reader still to move: ar-3982 moved the models table, its KPIs and the chain's canary test, and filed the rest as a follow-up row) or `keep`.

## Completeness

`tests/unit/fleet_dispatch/fleet_dispatch_run_types.bats` checks this table two ways. Every row's file exists and holds its function (or a `(top)` hit, or a function of the glob). And an awk scan of the fleet-dispatch files below, with this pattern matched case-insensitively against each non-comment line, finds no function that is missing from the fleet-dispatch table.

```run-type-regex
codex|opencode|ocfree|canary|trainee|[^a-z]nim[^a-z]|[^a-z]agy[^a-z]|launcher|claude-lazer|claude-cloud|(=|!=) *"?claude"?( |]|;|[)]|$)|// *"claude"|agent == "claude"|[|][|] *"claude"|claude[)]
```

A change that adds a run-type branch to a fleet-dispatch function adds its row here in the same PR.

## fleet-dispatch

The scan covers `.local/src/fleet-dispatch/fleet-dispatch`, `lib/*.sh` and the `.sh` files beside the entry.

| File | Function | Kind | What it decides | Field | Phase |
|---|---|---|---|---|---|
| `.local/src/fleet-dispatch/canary-return.sh` | `canary_return` | branch | sends a canary item its pinned source holds back to its lane | item_match | ar-3981 |
| `.local/src/fleet/src/dispatch/source_gate.rs` | `route_held` | branch | a claude-cloud launcher has no route to ask, so its source is never held by a route | harnesses | keep |
| `.local/src/fleet-dispatch/fleet-dispatch` | `(top)` | name | conf keys, state paths and jq defs that name a run type: CANARY_JQ, the Codex, opencode and agy record paths, TRAINEE_DIR, the worker-verb list, and the DISPATCH_CONF_KEYS trainee and canary tuning keys | item_match | keep |
| `.local/src/fleet/src/dispatch/adopt.rs` | `stamp` | branch | a tier-3 land owner item for an adopted PR is set to agent claude | default | keep |
| `.local/src/fleet-dispatch/lib/adopt.sh` | `own_parked_pr` | branch | reads the item's trainee field; a tier-3 land owner item is reset to agent claude | default | keep |
| `.local/src/fleet-dispatch/lib/asks.sh` | `oom_ask` | branch | a trainee pass asks nobody, as its marks are its own | item_match | keep |
| `.local/src/fleet-dispatch/lib/core.sh` | `harness_launcher` | owner | the one read of a harness's launcher, the harness name when the map has none | harnesses | keep |
| `.local/src/fleet-dispatch/lib/core.sh` | `harness_profiled` | branch | a harness no profile lists takes the profile of its launcher | harnesses | keep |
| `.local/src/fleet-dispatch/lib/core.sh` | `is_canary` | branch | the one test that an item is a canary item | item_match | ar-3981 |
| `.local/src/fleet-dispatch/lib/core.sh` | `item_pinned` | branch | an item is pinned when its agent is neither claude nor claude-cloud nor its routed one | default | keep |
| `.local/src/fleet-dispatch/lib/core.sh` | `item_end` | branch | passes the Codex, opencode, agy and Claude record paths to the item-end store op, which decides (runend.rs) | end_classifier | done |
| `.local/src/fleet-dispatch/lib/core.sh` | `main` | name | the verb trainee-pool | item_match | keep |
| `.local/src/fleet/src/dispatch/route.rs` | `host_agent` | branch | a cloud-ok or trainee-batch item has no agent pin; a trainee pass places on TRAINEE_HARNESS; any other on route's pick from its cached verdict, else the item's own agent, claude when it names none | harnesses | keep |
| `.local/src/fleet/src/dispatch/place.rs` | `runs` | branch | a worker takes a launcher in its kit, and a non-claude harness by assignment | host_tool | keep |
| `.local/src/fleet/src/dispatch/place.rs` | `start_why` | branch | a worker runs an item only when its launcher is in the kit | host_tool | keep |
| `.local/src/fleet/src/dispatch/route.rs` | `takers` | branch | classes a host takes: canary and trainee | item_match | keep |
| `.local/src/fleet/src/dispatch/place.rs` | `unfit` | name | the sentence lists the kit: claude, codex | host_tool | keep |
| `.local/src/fleet/src/dispatch/route.rs` | `route_place` | branch | a trainee pass keeps its place, as its route reads only the floor's harness; any other start goes on the first harness route allows that its place runs, else moves to a worker that runs it (ar-10376, ar-11070) | harnesses | keep |
| `.local/src/fleet-dispatch/lib/headroom.sh` | `starved_run` | name | exports the trainee dry record for the starved probe (starved.rs), which reads it; no run type is chosen | item_match | keep |
| `.local/src/fleet-dispatch/lib/hosts.sh` | `probe_hosts` | name | calls trainee_load once a probe, for the per-item routes that follow it (place_store) | item_match | keep |
| `.local/src/fleet-dispatch/lib/hosts.sh` | `place_routed` | name | loads the trainee conf for the store ops that route an item (host_agent, host_takers, place_host, unplaced), which decide | item_match | keep |
| `.local/src/fleet-dispatch/lib/hosts.sh` | `route_place` | name | loads the trainee conf for its store op, which decides | item_match | keep |
| `.local/src/fleet/src/dispatch/hostrows.rs` | `stuck` | branch | a stuck run is a claude one with a session | liveness | keep |
| `.local/src/fleet/src/dispatch/hostlive.rs` | `oom_line` | name | the process names a kernel OOM kill must name to count as the run itself (claude, opencode or npm's opencode.exe, agy); a kill of any other process in the scope, a child, is no witness | process_match | keep |
| `.local/src/fleet/src/dispatch/canary.rs` | `canary_close_verb` | owner | closes a canary item by fleet-bench's verdict, or requeues an end its profile lists in outside_ends | judged_by | done |
| `.local/src/fleet/src/dispatch/ladder.rs` | `item_rollout` | branch | finds a Codex rollout, only for a codex launcher | end_classifier | ar-3981 |
| `.local/src/fleet/src/dispatch/ladder.rs` | `run_log_verb` | branch | reads the opencode log of a gateway run | harnesses | keep |
| `.local/src/fleet/src/dispatch/ladder.rs` | `run_result_verb` | branch | a run's result is the trainee patch when one was left | judged_by | keep |
| `.local/src/fleet/src/dispatch/trainee_gate.rs` | `row_why` | branch | a canary, verify, validate or review item never takes a ladder run | item_match | keep |
| `.local/src/fleet/src/dispatch/trainee_verbs.rs` | `requeue` | branch | a ladder run sent back goes to claude | default | ar-3981 |
| `.local/src/fleet/src/dispatch/record.rs` | `world` | branch | records only the claude panel rows | liveness | keep |
| `.local/src/fleet/src/dispatch/rollup_pass.rs` | `part` | branch | the rollup reads the trainee lane's redo and failed outcomes, the ends keyed by harness:model, and the lane events (src/dispatch/rollup.rs holds the keys) | judged_by | open |
| `.local/src/fleet/src/dispatch/rollup_pass.rs` | `rollup_verb` | branch | the trainee section of the rollup | judged_by | open |
| `.local/src/fleet/src/dispatch/runend.rs` | `agy_end` | owner | reads an agy run's log for why it ended | end_classifier | ar-3981 |
| `.local/src/fleet/src/dispatch/runend.rs` | `classifier` | branch | the map's end_classifier, else the profile's (claude, whose map entry states none) | end_classifier | done |
| `.local/src/fleet/src/dispatch/runend.rs` | `item_end` | branch | the match over the classifier (opencode, agy, claude, codex): each reads its own record; no match on a harness name | end_classifier | done |
| `.local/src/fleet/src/dispatch/gateway.rs` | `agy` | owner | the agy command line and its resume line | harnesses | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `cloud_routed` | branch | a claude or claude-cloud item tagged cloud-ok runs in a cloud session | harnesses | keep |
| `.local/src/fleet/src/dispatch/gateway.rs` | `launch` | branch | the launch arms: claude-lazer, opencode, agy, codex each build their own command | harnesses | keep |
| `.local/src/fleet/src/dispatch/gateway.rs` | `opencode` | owner | the opencode environment of a gateway run | harnesses | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `needs_why` | branch | a canary item skips the capability routing | item_match | keep |
| `.local/src/fleet/src/dispatch/launch.rs` | `route` | branch | an opencode launcher strips its provider prefix off the model id | harnesses | keep |
| `.local/src/fleet/src/dispatch/gateway.rs` | `spends_gateway` | branch | the opencode and claude-lazer launchers decide which harness spends the gateway | harnesses | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `tier_why` | branch | a canary item is exempt from a harness's trust ceiling | item_match | keep |
| `.local/src/fleet/src/dispatch/claude_start.rs` | `replay_record` | branch | a non-claude run with a lane sandbox records a replay | holds_claude_room | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `resume_thread` | branch | a resume takes the item's agent, claude when none | default | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `route` | branch | routes an item to a harness: the trainee ladder, pinned runs, claude by default | harnesses | keep |
| `.local/src/fleet/src/dispatch/routing.rs` | `sandbox_why` | branch | a sandboxed harness takes only a canary item with its task id, a promoted class or a trainee row | item_match | keep |
| `.local/src/fleet/src/dispatch/gateway.rs` | `wrap` | branch | a canary item wraps in canary start and record-end, a trainee in trainee-review | judged_by | ar-3981 |
| `.local/src/fleet-dispatch/lib/pace.sh` | `gate` | branch | a trainee pass skips the gate that holds the others | item_match | keep |
| `.local/src/fleet-dispatch/lib/pace.sh` | `held_return` | name | sources canary-return.sh and returns a held canary to its lane | item_match | keep |
| `.local/src/fleet-dispatch/lib/pace.sh` | `other_source_start` | branch | a trainee candidate other than claude takes the free source's room first | harnesses | keep |
| `.local/src/fleet-dispatch/lib/pass.sh` | `cmd_run` | branch | a pass tops up the canary lane, then runs the trainee floor | item_match | keep |
| `.local/src/fleet-dispatch/lib/pass.sh` | `canary_top_up` | owner | tops the queue up with canary items for the lanes that have room | item_match | ar-3981 |
| `.local/src/fleet-dispatch/lib/pass.sh` | `canary_queued` | branch | counts the queued items whose from is canary, for the keep | item_match | keep |
| `.local/src/fleet-dispatch/lib/pass.sh` | `live_canaries` | branch | selects the live items whose from is canary | item_match | keep |
| `.local/src/fleet-dispatch/lib/pass.sh` | `provider_hold_scan` | branch | a trainee or direct run that ended on the provider holds its harness | end_reason | ar-3981 |
| `.local/src/fleet-dispatch/lib/pass.sh` | `pass_reset` | name | clears the NO_ROUTE list a trainee floor sets | item_match | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `claude_only_skip` | branch | drops the claude_only_of items while no account has room, never on the trainee floor (ar-8640) | item_match | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `pick_item` | branch | a trainee or batch pass names the trainee floor in its wait text and skips the machine read | item_match | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `preempt_victims` | branch | only a claude run is preempted | holds_claude_room | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `prep_floor` | branch | names the floor a start runs on: the claude floors, a trainee run on a sandboxed harness, the trainee and batch passes | item_match | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `start_item_done` | branch | a start routed off claude records `routed=<harness>`; a claude start on a floor marks the pass a floor pass | harnesses | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `start_item_launch` | branch | a claude start runs on its account, another harness with its model | harnesses | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `start_item_prep` | branch | starts on claude by default and on a gateway harness when routed; a trainee pass reads an account refusal as its rows | harnesses | keep |
| `.local/src/fleet-dispatch/lib/queue.sh` | `start_items` | branch | a pass with no route retries through the SPRINT, TRAINEE, BATCH and OTHER floor flags | item_match | keep |
| `.local/src/fleet-dispatch/lib/restore.sh` | `restore_world` | branch | restores only a running claude item | liveness | keep |
| `.local/src/fleet-dispatch/lib/settle.sh` | `claude_rows` | branch | reap reads the panel rows whose harness is claude | liveness | ar-3981 |
| `.local/src/fleet-dispatch/lib/settle.sh` | `process_gone` | branch | the reap witness for a run type whose liveness is `process`: past the grace, no process_match process holds the item | liveness | done |
| `.local/src/fleet/src/dispatch/closers.rs` | `process_holds` | owner | reads /proc for the run type's process_match process of one item | liveness | done |
| `.local/src/fleet-dispatch/lib/settle.sh` | `item_sessions` | default | reads an item's .agent with claude as the default run type | default | ar-3981 |
| `.local/src/fleet-dispatch/lib/settle.sh` | `panel_lists` | branch | a run holds a unit of Claude's pace target only when its run type's liveness is panel (run_liveness) | liveness | done |
| `.local/src/fleet-dispatch/lib/settle.sh` | `reap_once` | branch | closes a gone run by the panel witness, then the process one (process_gone); a claude-cloud run is never lost with a machine | liveness | done |
| `.local/src/fleet-dispatch/lib/settle.sh` | `lost_ladder` | branch | a lost trainee or direct run is requeued on claude, as trainee_verbs.rs `requeue` sends one back | default | ar-3981 |
| `.local/src/fleet-dispatch/lib/settle.sh` | `restoring` | name | reads the claude session ids of the saved pane rows; no run type is chosen | liveness | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `cmd_start` | branch | parses the harness flag and hands a job item on with it | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_lock_item` | branch | a cloud-routed item runs on claude-cloud; the lane picks for the item's harness | harnesses | keep |
| `.local/src/fleet/src/dispatch/startload.rs` | `resume_check` | branch | a resume takes the harness the item last ran on, refused for one that cannot resume | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_load_item` | branch | a resume of a harness other than claude keeps that harness for its launch; the checks are `startload.rs` `resume_check` | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_worker_checks` | branch | hands the start's harness and the harness list to `store start-host-checks`, which holds a worker to its fleet_harnesses past claude | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_fresh` | branch | chooses the harness (claude by default) and builds a claude or other command; a sandboxed non-claude run is a trainee's | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_other_cmd` | branch | a harness other than claude: no lane sandbox, its launcher, a direct run, its billing source | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `start_launch` | branch | a sandboxed harness's launch reads the trainee block, any other does not | harnesses | keep |
| `.local/src/fleet/src/dispatch/lanepick.rs` | `route` | branch | claude logs its lane, a trainee or direct run lane trainee, a routed one its lane, claude-cloud nothing | harnesses | keep |
| `.local/src/fleet-dispatch/lib/start.sh` | `item_brief` | default | a brief asked for with no harness is claude's | harnesses | keep |
| `.local/src/fleet/src/dispatch/brief.rs` | `brief` | branch | a canary, trainee-review or validate item gets its own brief | item_match | keep |
| `.local/src/fleet/src/dispatch/lanepick.rs` | `pick` | branch | the model lane picks only for a queued claude item | default | keep |
| `.local/src/fleet/src/dispatch/stack.rs` | `host_why` | branch | a harness other than claude must be in the worker's list | host_tool | keep |
| `.local/src/fleet/src/dispatch/startload.rs` | `live_why` | branch | an item is live while a Claude conversation its sessions: lists runs, or, for a run type whose liveness is `process` (run_liveness), while its process holds it (ar-8533) | liveness | keep |
| `.local/src/fleet/src/dispatch/starved.rs` | `starved_op` | branch | reads the trainee dry marks | item_match | keep |
| `.local/src/fleet-dispatch/lib/trainee.sh` | `*` | owner | the trainee run type, every function of the file: its floor, pool picks and batch review, for items a free provider ran in a sandbox | item_match | ar-3981 |
| `.local/src/fleet-dispatch/lib/trainee.sh` | `direct_why` | name | asks `store direct-why` (source_gate.rs) why the pair cannot run the item directly | item_match | keep |
| `.local/src/fleet-dispatch/lib/trainee.sh` | `ladder_counts` | branch | counts a harness's trainee and direct runs | item_match | keep |
| `.local/src/fleet-dispatch/lib/trainee.sh` | `ladder_open_why` | branch | a ladder opens only when lanes.yaml lists trainee candidates | item_match | keep |
| `.local/src/fleet/src/dispatch/source_gate.rs` | `ladder_route` | branch | a harness is shut while a route of one of its lanes.yaml trainee models is refused | item_match | keep |

## Other readers

These files read a run type too. Their rows are checked for existence only, so a rename shows up, but a new branch there is found by the next phase's own grep.

| File | Function | Kind | What it decides | Field | Phase |
|---|---|---|---|---|---|
| `.local/src/fleet/src/queue/setlink.rs` | `(top)` | name | SETTABLE lists agent, model and routed as plain item fields | - | keep |
| `.local/bin/agentctl` | `cmd_help` | name | the help text names claude, codex, opencode and binks | - | keep |
| `.local/bin/agentctl` | `cmd_list_json` | branch | a codex harness with no source takes the codex source | harnesses | keep |
| `.local/src/fleet/src/session_outcomes/inputs/metrics.rs` | `row_metrics` | branch | codex and agy rows keep their metrics | end_classifier | ar-3981 |
| `.local/src/fleet/src/session_outcomes/push/gateway.rs` | `on_gateway` | branch | prices a non-claude item at the gateway | harnesses | keep |
| `.local/src/fleet/src/session_outcomes/headless/mod.rs` | `rows` | branch | reads an opencode db, then Codex and agy records | end_classifier | ar-3981 |
| `.local/src/fleet/src/session_outcomes/index/mod.rs` | `queue_index` | branch | a trainee item (the item_match of the run type judged by trainee-review) credits its PR to the session before its last | judged_by | done |
| `.local/src/fleet/src/session_outcomes/join/mod.rs` | `join` | branch | opencode, codex and agy rows take the PR of their queue item | harnesses | ar-3981 |
| `.local/src/fleet-bench/fleet-bench` | `(top)` | name | canary paths and the harness-projects lib | item_match | open |
| `.local/src/fleet/src/bench/canary_cmd/mod.rs` | `(top)` | owner | the canary run type: its tasks, lanes, scoring, matrix and retirement, all for replays of a merged PR (the queue is fleet-triage's canary-queue.sh) | item_match | open |
| `.local/src/fleet/src/bench/canary_cmd/mod.rs` | `verb` | owner | the canary verbs: start, score, verdict, release and the lanes | judged_by | keep |
| `.local/src/fleet-bench/lib/kpi.sh` | `cmd_effect` | name | passes the canary file to the effect jq | item_match | open |
| `.local/src/fleet-bench/lib/scorecard.sh` | `cmd_scorecard` | name | prints the trainee section | judged_by | open |
| `.local/src/fleet/src/bench/native/launches.rs` | `headless` | branch | counts launches by claude, opencode, agy and codex command lines | harnesses | open |
| `.local/src/fleet-bench/lib/kpi.sh` | `kpi_canary` | name | the canary results file the KPIs read | item_match | open |
| `.local/src/fleet-bench/lib/kpi.sh` | `kpi_json` | name | passes the canary file to the KPI jq | item_match | open |
| `.local/src/fleet-bench/lib/kpi.sh` | `kpi_trend` | name | passes the canary file to the trend jq | item_match | open |
| `.local/src/fleet/src/bench/native/ledger_run.rs` | `points_lines` | branch | points count the claude sources only | default | open |
| `.local/src/fleet-bench/lib/core.sh` | `main` | name | the canary verb | judged_by | keep |
| `.local/src/fleet/src/bench/models.rs` | `models_json` | branch | keys items and model-lane runs by model and `run_type`, and a canary item by the shared mode reader | harnesses | done |
| `.local/src/fleet/src/bench/models.rs` | `table` | name | the models table's Run type column and the unrated ends of a canary | harnesses | done |
| `.local/src/fleet-bench/lib/core.sh` | `par_wait` | branch | the canary base: a claude run with no effort | default | open |
| `.local/src/fleet/src/bench/native/rules_changed.rs` | `verb` | name | the canary config repos | item_match | open |
| `.local/src/fleet/src/bench/sources.rs` | `dirkey` | branch | attributes a run to a claude account by its config dir | default | open |
| `.local/src/fleet-bench/lib/kpi.sh` | `sources_section` | name | the text names the claude-acct sources | default | open |
| `.local/src/fleet/src/bench/models.rs` | `trainee_pairs` | owner | the trainee section of the scorecard, its pairs keyed by run type and model | judged_by | done |
| `.local/src/fleet/src/bench/live.rs` | `sandbox` | branch | the sandbox KPI covers claude and codex runs | default | open |
| `.local/src/fleet/src/live_sessions.rs` | `eligible` | branch | a live account that is codex or opencode is no claude session | holds_claude_room | open |
| `.local/src/fleet/src/dispatch/ladder.rs` | `harness_run_dbs` | owner | the opencode.db of each lane-sandboxed harness | end_classifier | ar-3981 |
| `.local/src/fleet/src/dispatch/live.rs` | `on_panel` | branch | the runner's own run holds units only when its run type, or its launcher's, is watched on the panel | liveness | done |
| `.local/src/fleet/src/session_outcomes/headless/agy.rs` | `rows` | owner | the outcome rows of agy runs | end_classifier | ar-3981 |
| `.local/src/fleet/src/session_outcomes/headless/codex.rs` | `rows` | owner | the outcome rows of Codex rollouts | end_classifier | ar-3981 |
| `.local/src/fleet/src/session_outcomes/headless/opencode.rs` | `rows` | owner | the outcome rows of opencode sessions, read from session_v2 | end_classifier | ar-3981 |
| `.local/src/fleet/src/queue/addsteps.rs` | `admit` | branch | a trainee, canary or auto item is outside the daily intake cap | item_match | keep |
| `.local/src/fleet/src/queue/add.rs` | `from_known` | name | --from names canary and trainee as origins | item_match | keep |
| `.local/src/fleet/src/queue/addrun.rs` | `story` | name | a canary or trainee item needs no story | item_match | keep |
| `.local/src/fleet/src/queue/add.rs` | `parse` | default | an item's agent defaults to claude | default | keep |
| `.local/src/fleet/src/queue/admit.rs` | `board_hold` | branch | a canary or trainee item waits on no gate | item_match | keep |
| `.local/src/fleet/src/queue/admit.rs` | `row_guard` | branch | --row refuses a canary or trainee origin | item_match | keep |
| `.local/src/fleet/src/queue/handverbs.rs` | `claim_locked` | branch | a claim by a claude item records its account, another harness's does not | default | keep |
| `.local/src/fleet/src/queue/moveverbs.rs` | `lane_outcome` | branch | a failed canary with no end is unrated: canary-close gives its verdict | judged_by | ar-3981 |
| `.local/src/agent-run/agentctl-run` | `(top)` | branch | a call context outside claude needs a role | - | keep |
| `.local/src/agent-run/lib/role.sh` | `role_family_of` | name | a model id with codex or luna is the openai family | - | keep |
| `.local/src/agent-run/lib/route.sh` | `route_apply` | branch | an openai-native route is the Codex CLI's own login | harnesses | keep |
| `.local/src/agent-run/lib/route.sh` | `route_load` | name | the route fields name the claude, raw and opencode models | - | keep |
| `.local/src/agent-run/lib/route.sh` | `route_resolve` | branch | a codex harness defaults to the chatgpt route, agy to antigravity | harnesses | keep |
| `.local/src/fleet/src/sandbox.rs` | `codex_flags` | owner | the codex flags and permission profile for a lane sandbox | - | keep |
| `.local/src/fleet/src/sandbox.rs` | `codex_refusal` | owner | what a codex sandbox cannot hold | - | keep |
| `.local/src/fleet/src/sandbox.rs` | `agy_settings` | owner | the agy settings for a lane sandbox | - | keep |
| `.local/src/fleet/src/dispatch/ready.rs` | `prep` | branch | agy prepares its srt settings, the others a lane sandbox | harnesses | keep |
| `.local/src/fleet/src/dispatch/ready.rs` | `why` | branch | a worker runs a run type with a ready_probe (its tools, command, timeout and messages are the profile's: codex login, agy usage and its model list), or a sandboxed opencode harness | harnesses | done |
| `.local/src/fleet/src/bench/canary_cmd/mod.rs` | `source_why` | owner | the canary lanes: which harness and model take a canary task | item_match | open |
| `.local/src/fleet/src/dispatch/held.rs` | `claude_only_items` | branch | the items claude alone may run, those pinned to another harness left out (`store claude-only-items`, queue.sh `claude_only_of`) (ar-8640) | harnesses | keep |
| `.local/src/fleet/src/dispatch/launch.rs` | `claude_only` | branch | an item whose one candidate is claude; routing.rs `route` keeps it off the trainee floor (ar-8640) | harnesses | keep |
| `.local/src/fleet/src/dispatch/launch.rs` | `pin` | default | a claude item with no session, or one whose start ran its pin or a `--model` (`pin:`), carries its model pin (`store claude-pin`) | default | keep |
| `.local/src/fleet/src/dispatch/start.rs` | `routed` | branch | a harness other than claude records its routed model (`store start-routed`) | default | keep |
