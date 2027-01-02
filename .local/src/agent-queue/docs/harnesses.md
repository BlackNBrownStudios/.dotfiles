# Harnesses

Which harness runs a queue item, how a start on one is refused, and how to add one. The code is fleet-dispatch's routing (`.local/src/fleet/src/dispatch/routing.rs`) and launch (`dispatch/gateway.rs`); the data is `~/.config/agentctl/harnesses.json` (private overlay); the contract is `tests/unit/harness_contract.bats`.

## Routing

An item's `agent:` names its harness; `claude` is the default.

- A pass routes a `claude` item. `model-lane classify` gives the lane's (harness, model) candidates in fit order (`candidates` in `lanes.yaml`). Within a fit, fleet-dispatch orders them by the rank of each one's source, the one that would leave the most unused at its reset first (claude-acct's `rank`), and starts the first candidate whose source has room and that may take the item (`Router::route`).
- A routed start records `agent: <harness>` and `routed: <harness>`, so a requeued item routes again.
- An item whose `agent:` names another harness is pinned to it. A pass starts it when that harness's source has room, and the run logs under lane `eval`.
- A worker takes an item only on a launcher its kit lists (`fleet-dispatch kit`: claude, codex, opencode, agy, claude-lazer, srt for a sandboxed start, and ghwf when its gh token holds the workflow scope).

A harness is refused an item, routed or pinned, when (`Router::refusal`, `pass_why`):

- it has no `source`, or its source has no room or is unread (`kblab acct room --source <source>`); claude-cloud asks `kblab acct room` for any account instead;
- the item's model is missing from its `models` map; a gateway start needs a model, because the pairing is the experiment;
- the item is a plan item and the harness is `headless` without `resume` (`takes_plan`). A headless harness that resumes writes the plan, files it as an approval ask, requeues on that ask, and the next start resumes its thread with the answer;
- the item is an excluded kind of work for a headless run, pinned or not: a row of fleet-bench `matrix.json` `excluded` whose `match` the headline or tags hold (deploy, prod, secrets, release, store, Unity editor and play);
- the item's tier is over the harness's `max_tier` (`tier_why`), except a trainee row on a sandboxed harness, whose diff a review lands or rejects;
- the item needs a capability the harness lacks (below);
- the project is not in the harness's `projects` (`ladder.rs` `project_why`);
- the harness is `metered` and the item is routed: it takes only a class `model-lane score` promoted it for or its trial pick, only tier-1 work, and only while no account has room.

## Capabilities

`capabilities` is what a harness can do that routing may need. Each entry lists names from the top-level `capabilities` vocabulary in `harnesses.json` (each with a `why`); one that lists none has none, and claude has them all. Today the vocabulary is:

- `code_review`: a tier-3 red routed (not pinned) needs it, since its red-fix gate runs `/code-review high` in the session.
- `lane_sandbox`: a pass under a lane sandbox profile (`DISPATCH_SANDBOX_PROFILE`) needs it, and only claude's launcher applies one.

Giving a harness one is a one-line edit to the map once its runs prove it.

## Gateway, free and cloud harnesses

- The gateway harnesses (`claude-lazer`, `lazer-reserve`, `opencode` and its siblings) run on the key in the map's `gateway.key_file`, or their own `key_file`. Each tags its calls `queue:<slug>`, which session outcomes copy to the item's `gateway_cost_usd` (`session_outcomes/push/gateway.rs`). `fleet-bench models` compares the pairings from counted outcomes.
- The free and flat-plan harnesses (`ocfree` on OpenCode's free models, whose providers may train on prompts; `opencode-go` on the Go plan; `nim` on the NVIDIA NIM free tier) take public input only. Their `projects` name only projects whose checkout is public, and a start runs them only in the item's own repo, so a private item is refused them however it was started (`a_project_a_harness_does_not_list_never_goes_to_it_pinned_or_routed` in `routing.rs`, `fleet_dispatch_start_harness.bats` "in its item's own repo").
- Their `config_dir` keeps a run off `~/.config/opencode`, `~/.claude` and `~/AGENTS.md` (the launch sets `OPENCODE_DISABLE_CLAUDE_CODE` and `OPENCODE_DISABLE_PROJECT_CONFIG`). Their `sandbox`, the `gateway` profile, runs them in srt with `~/` masked and egress to the gateway alone (`tests/container/sandbox-proof.sh --srt`).
- `claude-cloud` is a Claude Code cloud session (`claude --cloud`) on Anthropic's VM, drawing on the same plan as a local start. A pass routes a `claude` item to it when the item is tagged `cloud-ok` and names no model but `cloud` (`cloud_routed`); the item records `agent: claude-cloud`, `model: cloud`. `claude-cloud-run` holds the pane, records the session URL in `note:`, waits for the PR whose body has the line `Item: <slug>`, and parks the item in `review` on it, so reap closes it on the merge. A cloud session has no stop or list API: the timeout only flags an item whose session opened no PR, and the session runs on.

## The map entry

claude is the baseline every score compares against: its entry states only `ready`, `capabilities` and a `note`, and the facts, modes and launcher clauses of the contract skip it.

| Key | Holds | Read by |
| --- | --- | --- |
| `launcher` | the launch branch, when it is not the harness name | `ladder.rs` `launcher_of` |
| `source` | the `~/.config/claude-acct/sources` row it spends; only claude-cloud has none | fleet-dispatch, claude-acct, fleet-bench |
| `models`, `timeout_min`, `key_file`, `config` | the model ids a start may ask for, the run's timeout, a gateway key other than the default, a launcher config | fleet-dispatch |
| `ready` | when its pane takes the brief: `{"signal": "pane-text", "text": {"<permission mode>": "<what the pane shows>"}}` for a Claude TUI pane, which `claude-acct trust` waits for (bounded by `CLAUDE_ACCT_MOVE_TIMEOUT`), or `{"signal": "none", "why": "..."}` for a run whose brief is an argument | fleet-dispatch `start`, fleet-shepherd, through `launch-ready` |
| `headless` | true when a run goes to its end with no human at the pane | fleet-dispatch (plan items, the red-fix gate) |
| `modes` | at least one of `headless` (agrees with `headless: true`), `interactive` (a human can sit at the pane and answer an ask in it) and `cloud` (a vendor-hosted session reached only by its PR) | the use-case contract |
| `sandbox` | the lane sandbox profile (`~/.config/agentctl/sandbox/<name>.json`) every start runs under, through srt; only an opencode or agy harness may hold one, and a harness with `projects` must. A sandboxed harness takes a trainee row (stamped `trainee: <harness>:<model>`, its PR reviewed by a second agent) or a direct row (a tier-1 row of a class `model-lane score` promoted the pair for, stamped `direct: <harness>:<model>`, landed on CI with no review by `fleet-dispatch direct-land`); agent-run `docs/contract.md` "Lane sandbox" | fleet-dispatch (`sandbox_why`, the launch) |
| `projects` | the projects whose items it may run; none takes every project, and an empty or unreadable list takes none | `ladder.rs` `project_why`, every start |
| `config_dir` | an opencode config dir in place of `~/.config/opencode`; a harness with `projects` must be an opencode harness with one, or an agy harness whose sandbox masks `~/`, or its start is refused | fleet-dispatch (the opencode launch) |
| `metered` | true when it bills per call through the gateway (none does today); see Routing | fleet-dispatch (`route`) |
| `max_tier` | its trust ceiling: the highest `fleet-dispatch/policy.md` tier it may take, 1, 2 or 3; none means no ceiling. Raising it is the human's promotion step once `model-lane score` rates it beside claude, never a session's | `routing.rs` `tier_why`, the contract |
| `provider_hold_min` | minutes its source takes no start after a run on it ended on a provider refusal (`end_reason: provider`); unset is `DISPATCH_PROVIDER_HOLD_MIN` (60). The start after the hold is the probe | `pass.rs` `provider_hold_scan`, `ladder.rs` `hold_why` |
| `resume` | true when a later run can take up an earlier run's thread: a limit requeue, an answered ask, a plan's approval, `start --resume` | fleet-dispatch (`resumes`) |
| `reports` | which facts its runs report: `end_reason`, `tokens`, `cost`, `hard_errors`, `tests`, `effort` | `model-lane score`, the contract |
| `end_classifier` | which reader turns a run's end into the item's `end_reason` (`codex`, `opencode`, `agy` or `claude`); present exactly when `reports.end_reason` is true | `runend.rs` `item_end`, the contract |
| `use_case_gaps` | use case to why, for a use case of one of its modes that no test proves for its launcher | the use-case contract |
| `why_not` | for each false in `resume` and `reports`, why | the contract |

## The contract

`tests/unit/harness_contract.bats` holds every harness to two contracts; its header says what each case checks.

- Facts: every harness states `resume` and all six `reports` keys; a false names its reason in `why_not`, and a true is proved by its launcher's reader run on that launcher's fixture in `tests/fixtures/harness-contract/`, so a launcher with no reader there can claim no true.
- Use cases: `tests/fixtures/harness-contract/use-cases.json` names the use cases a run must keep and, per mode, the test that proves each. A harness is held to every use case of every mode it declares, unless `use_case_gaps` owns the gap (a gap on a use case that has a proof is stale and fails).

`model-lane score` never promotes a trial candidate on a harness whose `reports.end_reason` is not true: without it a quota or provider end rates as the model's own failure.

## Adding a harness

1. Add a launcher branch to `Gateway::launch` in `dispatch/gateway.rs` (none is needed for a harness that reuses one through `launcher`), and the entry in `harnesses.json` with its `capabilities` list. A harness that spends a new source also needs a `~/.config/claude-acct/sources` row.
2. Give its sessions an outcome reader in `.local/src/fleet/src/session_outcomes/headless/` when they are not Claude transcripts, and an end reader like `.local/lib/codex-rollout.jq` if it is to report `end_reason`.
3. State the contract and its `modes`; add the reader and fixture to the test, and the use-case tests for a mode with no proof yet.
4. Run the contract against the new map: `HARNESS_CONTRACT_MAP=<private checkout>/.config/agentctl/harnesses.json tests/vendor/bats-core/bin/bats tests/unit/harness_contract.bats`. Without the variable it reads the private overlay under `$ACCOUNT_HOME`.
5. Put it on a lane's `trial` or `trainee: candidates` in `lanes.yaml`.

## How codex differs

- `codex` bills the ChatGPT plan login: its launch drops `OPENAI_API_KEY` and `CODEX_API_KEY`, and its `codex` source (`kblab acct room --source codex`) gates the start like any other.
- `agent-codex run` claims Codex's thread id on the item. A run that ends with its item open and no PR commits its work, pushes it to `salvage/<slug>` on origin (unless a branch there already holds it) and records `salvage: <branch>@<sha>`.
- The next start of that item on codex runs `agent-codex resume --salvage <branch>@<sha> <thread>` in a fresh worktree checked out at that sha (`Router::resume_thread`); an item another harness runs next gets the salvage branch in its brief.
- A fleet launch passes `--dangerously-bypass-hook-trust`, so `~/.codex/hooks.json` (from `.config/codex/hooks.json`: the guards and the item-close check) fires as written.
- Its outcome row comes from the rollout under `~/.codex/sessions` (`session_outcomes/headless/codex.rs`) and its end from the same rollout (`.local/lib/codex-rollout.jq`).
- It reads a repo's `CLAUDE.md` when the repo has no `AGENTS.md` (`project_doc_fallback_filenames` in `.config/codex/config.owned.toml`). It holds no lane sandbox profile.

## How agy differs

- `agy` (the Antigravity CLI) bills the Google AI Pro login through its `agy` source, the claude-acct row that reads the "Gemini Models" group's week and 5h windows from `agy -p /usage`; an unread source refuses every start. The Claude models agy serves are the `agy-claude` harness on the `agy-3p` source, so a Claude run never draws the Gemini week. One harness per source, as `opencode-go` is beside `opencode`.
- agy has no headless write boundary of its own, so it runs only under a lane sandbox (`gateway.rs` refuses it otherwise). `agent-agy run`, outside srt, writes the stream and stderr to the run's log `agy_<n>.jsonl`, masked from the run; `agy -p` runs inside srt under `env -i`, with `~/` masked and egress to agy's Google hosts alone (`~/.config/agentctl/sandbox/agy.json`).
- Google may review its interactions, so its `projects` holds public projects only.
- Its end comes from that log (`.local/lib/agy-result.jq`) and its row from `session_outcomes/headless/agy.rs`, which counts hard errors and test runs from the stream; cost stays null, since agy reports none. After the run its pane opens agy's TUI on the run's conversation.
- It earns work as a trainee (its pairs in `lanes.yaml` `trainee: candidates`), never as a lane fit or trial, since its sandbox takes no plain lane item. It takes no plan item (no `resume`), and under `agentctl-run` it refuses a role that denies writes, bash or subagents (agent-run `docs/contract.md` "Harness mapping").
