# agent-run contract

What a ROLE means, independent of which harness runs it.

Mirrors the `ticket` CLI's `docs/contract.md`: the contract is the abstraction, the
harness adapters in `.local/src/fleet/src/run/harness/` are implementations. `agentctl` has always
described itself as harness-agnostic (claude / codex / opencode / binks); this
makes capability agnostic too, instead of burying it in each runner's `COMMAND`.

## One call, step by step

The path every headless call takes, from a runner's conf to the call log; code paths are under `.local/src/fleet/src/run/` unless named.

1. A runner's conf names `COMMAND`, `ROLE`, `ROUTE` and `DATA_CLASS`. `agentctl@.service` loads the conf as environment and runs the command.
2. The command calls `agentctl-run` (`mod.rs`). With `--agent <name>` it reads the agent's conf first (`agent.rs`), whose role, model, route, data class and harness replace what a parent left in the environment.
3. It scrubs transport variables before the role loads (`scrub` in `mod.rs`, the list in `.local/src/agent-run/lib/scrub.list`), so an ambient model id cannot satisfy the model-family check.
4. `role.rs` loads the role (`ROLE_WRITE`, `ROLE_TASK`, `ROLE_BASH`, `ROLE_MCP`, `ROLE_APPROVE`). A missing key, an unknown role or a harness that cannot enforce the denials is a refusal, never a default.
5. `route.rs` resolves the route (`.local/src/agent-run/routes/` for the public one, the overlay for the rest) and `fleet/src/budget.rs` checks the caps against `calls.jsonl`.
6. A harness adapter (`harness/claude.rs`, `codex.rs`, `agy.rs`, `opencode.rs`, `raw.rs`; binks refuses in `harness/mod.rs`) runs the model; codex and agy read the prompt and its headless rule through `harness/mod.rs`. `fleet/src/calls.rs` appends one line to `calls.jsonl`.

## The capability vocabulary

A `.role` file declares capability abstractly. It never names a harness flag.

| key | values | meaning |
|---|---|---|
| `ROLE_DESC` | free text | one line, shown by `agentctl-run --explain` |
| `ROLE_WRITE` | `yes` \| `no` | may create or modify files through write/edit tools |
| `ROLE_TASK` | `yes` \| `no` | may spawn subagents |
| `ROLE_BASH` | `yes` \| `no` | may run shell commands |
| `ROLE_MCP` | `<set>` \| `none` \| `inherit` | which MCP server set may SPAWN. `<set>` names `mcp/<set>.json` |
| `ROLE_MCP_DENY` | comma list | MCP families explicitly denied. Required when `ROLE_MCP=inherit` |
| `ROLE_APPROVE` | comma list | tools to pre-approve so a headless run does not hang on a prompt |

Every key must be set explicitly. A missing key is a hard error, not a default -
see "fail closed" below.

## Why `ROLE_APPROVE` is separate from the denials

They are different mechanisms and conflating them is the bug this whole thing
exists to fix.

Measured on Claude Code, 2026-07-28:

| run | result |
|---|---|
| `--allowedTools "Read,Glob,Grep"` (no Write, no Bash), told to Write a file | **wrote it** |
| `--disallowedTools "Write,Edit,NotebookEdit"`, same prompt | replied `CANNOT`, file byte-identical |

`--allowedTools` is an AUTO-APPROVE list. It pre-approves what it names and
removes nothing. Only a denial removes a capability.

So `ROLE_APPROVE` exists for a real but different reason: an unapproved tool in a
headless run would sit waiting for a human who is not there. It is about not
hanging, never about safety. Anything load-bearing goes in `ROLE_WRITE`,
`ROLE_TASK`, `ROLE_BASH` or `ROLE_MCP_DENY`.

Note for anyone reading old code: `agentctl-dream` and `agentctl-nightly-sync`
have always passed `--allowedTools "Read,Write,Bash,Glob,Grep"`, and
nightly-sync's header describes that as "NO Linear, NO memory MCPs". That
restriction was never in force.

## Fail closed, always

Four rules, no exceptions:

1. **Unknown or missing role -> refuse to run.** A typo in a `.conf` must not
   silently restore full privilege.
2. **Missing capability key -> refuse to run.** `ROLE_WRITE=no` and "the author
   forgot to write `ROLE_WRITE`" must never look the same.
3. **A harness that cannot enforce a role's denials -> refuse to run.** Never
   degrade to unrestricted. Flipping `HARNESS=claude` to `HARNESS=binks` must not
   quietly drop the guarantee, because that is exactly how "observe-only" became
   fiction: prose asserted it, nothing checked it.
4. **Unprovable model-family independence -> refuse to run.** A role that sets
   `ROLE_FAMILY_EXCLUDE` never launches on a family it must not share, and never
   launches when either side cannot be classified.

Rule 3 is why binks ships as a stub that refuses. A stub that
refuses is worth more than an adapter that pretends.

## Rule 4: model-family independence

A reviewer that shares the author's model family is not an independent review; it
is the same weights marking their own homework in a different voice. Ours were
exactly that until 2026-08-07 - no `kb-*` agent set a `model:`, so kb-developer,
kb-reviewer and kb-qa all inherited the runner's single
`ANTHROPIC_MODEL`, and the separation was persona plus tool grant
only.

Two optional role keys:

| key | meaning |
|---|---|
| `ROLE_MODEL` | pin the model this role runs on. Exported to the harness, so the pin is real rather than documentation. |
| `ROLE_FAMILY_EXCLUDE` | a comma-separated list of family slugs, or the token `author` (read from `$AGENT_AUTHOR_FAMILY`, which may be a slug or a model id). |

Families are derived from the model id (`anthropic`, `openai`, `google`, `xai`,
`meta`, `mistral`, `deepseek`, `moonshot`, `qwen`, `zhipu`). Anything unrecognised
is `unknown`, and **`unknown` is a refusal, never a "probably fine"** - an unknown
family cannot be proven different from anything.

Every uncertain path ends in a refusal rather than a warning:

- `$AGENT_AUTHOR_FAMILY` unset -> refuse. Nothing to compare against.
- either side unclassifiable -> refuse.
- `ROLE_FAMILY_EXCLUDE` set but no model pinned -> refuse. Independence that
  depends on whatever the transport happens to point at is not independence.

The reason it is this strict: a review that cannot prove its independence still
gets *recorded* as independent, which is worse than no review at all.

**The pin must be a route with no fallback edge.** A LiteLLM fallback fires inside
the router *after* the key check, so a scoped virtual key cannot stop a spill back
onto the excluded family, which would silently re-cross the line while every
check still reported green. Prefer a direct-to-origin route, or a gateway route
with no fallback configured, and verify with `x-litellm-attempted-fallbacks: 0`
plus `x-litellm-model-api-base`.

**Bare gateway aliases (`code`, `reasoning`, `fast`) classify as `unknown` and are
therefore refused.** That is deliberate, not a gap: an alias can be repointed at
any upstream without the consumer noticing, so it is not evidence of a family.
Pin the id that names the real model.

Herdforge's `TARGET-WORKFLOW.md` states both halves of this rule and the failure
mode it guards: *"if independence cannot be proven, review waits; the router does
not degrade to self-review... Fallback can lose the different-family guarantee
instead of failing closed."*

Audit any role without spending tokens: `agentctl-run --explain <role>` prints the
model, its family, and the exclusion (or says the role is unconstrained).

**Scope limit, stated plainly:** this enforces the family of the *process*
agentctl-run launches. `kb-reviewer` and `kb-qa` are dispatched as **subagents**
inside a `kb-coordinator` process running `ROLE=build`, so rule 4 does not reach
them - their independence comes from the `model:` frontmatter in
`~/.claude/agents/*.md`. Two levers, both needed; this one covers direct runners.

## Harness mapping

| contract | claude | opencode | codex | agy (always in a lane sandbox) |
|---|---|---|---|---|
| `ROLE_WRITE=no` | `--disallowedTools Write,Edit,NotebookEdit` | agent `tools: {write:false, edit:false}` | `--sandbox read-only` (binds the shell too) | refused: agy has no per-run write denial, and its jail's cwd is writable |
| `ROLE_WRITE=yes` | no write denial | agent grants write | `--dangerously-bypass-approvals-and-sandbox` | `--dangerously-skip-permissions`, inside srt |
| `ROLE_TASK=no` | `--disallowedTools Task` | subagent spawning off | `--disable multi_agent` | refused: `--settings` rejects `disabledTools`, so subagents cannot be turned off (measured on 1.5.13) |
| `ROLE_BASH=no` | `--disallowedTools Bash` | agent `tools: {bash:false}` | refused with `ROLE_WRITE=yes`; with `ROLE_WRITE=no` the read-only sandbox leaves the shell no side effect | refused |
| `ROLE_MCP=<set>` | `--mcp-config mcp/<set>.json --strict-mcp-config` | agent `mcp` block | `-c mcp_servers.<n>.enabled=false` for each configured server outside the set, the set's servers added inline (`-c mcp_servers={}` merges and clears nothing, measured on 0.164) | not pinned per run: a note, and its own `agy mcp` set |
| `ROLE_MCP=inherit` | no mcp flags; `ROLE_MCP_DENY` carries the weight | as above | config.toml servers | its own `agy mcp` set |
| `ROLE_APPROVE` | `--allowedTools` | `permission` block | n/a: exec never prompts | n/a: permissions skipped; the sandbox is the bound |
| `AGENT_SCHEMA` | `--json-schema` | refused | `--output-schema` | `--json-schema` |

`AGENT_SCHEMA` is the conf's `SCHEMA`, or the call's own `--schema <file>` when the caller knows more than the conf (fleet-dispatch holds the judge to exactly one verdict per row it sent). Claude Code checks a `--json-schema` reply with Ajv and hands a mismatch back to the model inside the call, so a count or a required field in the schema is enforced, not only asked for.

`ROLE_MCP` controls what SPAWNS; denials control what may be CALLED. Both are
needed. An allowlist alone still starts every user-scope server: that is how 11
idle sessions each ended up holding a headed browser nobody asked for.

## Lane sandbox

A role says what an agent may do; a lane sandbox bounds what its shell can touch while doing it. A runner conf opts in with `SANDBOX_PROFILE=<name>`, which loads `~/.config/agentctl/sandbox/<name>.json` (override: `$AGENTCTL_SANDBOX_DIR`). The profile is Claude settings content: `sandbox.filesystem.denyRead` (the paths to hide: `~/` whole, or credential paths one by one), `sandbox.filesystem.allowRead` (what the lane needs back from under them), `sandbox.filesystem.allowWrite` (dirs it writes beside its cwd), `sandbox.network.allowedDomains`. Unset means the lane runs unsandboxed. A role file or runner conf sets `SANDBOX_PROFILE` and `GH_TOKEN_FILE` with or without `export`; a `KIND=call` agent conf cannot set either (`agent_load` does not read them back), so such a call takes its caller's; every other knob the sandbox reads (`AGENTCTL_SANDBOX_*`, `SANDBOX_*_MIN`, `SANDBOX_*_NEEDS`, `SANDBOX_AGY_STATE`, `AGY_BIN`) needs `export`, because `agent-core` reads it from the environment. fleet's `src/sandbox.rs` is the mechanism, which bash reaches as `agent-core sandbox <verb>`; `tests/integ/agent_run_sandbox.bats` checks it, and `tests/container/sandbox-proof.sh` proves the profile against the real sandbox runtime with a negative control.

| | claude | codex | opencode (a fleet-dispatch harness's `sandbox`) | agy (required: fleet-dispatch and `agentctl-run` both refuse it bare) |
|---|---|---|---|---|
| sandbox on | `--settings` with the profile, `sandbox.enabled`, `failIfUnavailable`, `allowUnsandboxedCommands:false` and `network.strictAllowlist` forced on | a permission profile (`-c default_permissions=agentctl-lane` and its `permissions` table, extending `:workspace`, enforced by bubblewrap) in place of the bypass, for a writing role (a read-only role keeps `--sandbox read-only`) | the whole `opencode run` inside `srt --settings` (claude's runtime, `SANDBOX_SRT_NEEDS`), under `env -i` with the `ENV_KEEP` list alone, `strictAllowlist` on | the whole `agy -p` inside `srt --settings`, under `env -i` with `ENV_KEEP` and `TMPDIR` alone, as opencode |
| writable | shell: cwd, the profile's `allowWrite`, the git paths a commit writes (below: from a worktree its own git dir and the common dir's `objects`, `refs`, `logs` and `lfs`, so `git commit` works) minus the git paths that run code. Edit and Write: the same set (and the profile's `denyWrite` as `Edit()` denies), through `permissions.blockWritesOutsideWorkingDirectories` and `additionalDirectories` | cwd, the tmp dirs, the profile's `allowWrite` and the same git paths as claude, each `write`; the git paths that run code and the profile's `denyWrite` are `read` entries, which win over a broader `write` | cwd, the harness's `config_dir` (its run dir: opencode data, cache, state, srt's sockets) and the profile's `allowWrite`; the git common dir is readable, never writable, and the checkout's `.git` is denied | cwd, agy's state dir (`SANDBOX_AGY_STATE`: its login and conversations), the run dir's `tmp` and the profile's `allowWrite`; git as opencode. The run log fleet-dispatch keeps (`agent-agy`) stays outside |
| read denial | each `denyRead` path in the sandbox, and as `Read()` and `Edit()` deny rules for the in-process tools; one that holds a path the lane keeps is an allow-list instead (below) | none, so a profile with `denyRead` is refused | each `denyRead` path for the whole process, file tools and shell alike; the harness's config (by its link target) and key, cwd and the writable set re-allowed inside | as opencode, with agy's binary (by its link target) and state dir re-allowed |
| egress | `allowedDomains` only, strict | off; a profile with `allowedDomains` is refused, since codex network is all or nothing | `allowedDomains` only, through srt's proxy in its own network namespace, so the host loopback is out of reach | as opencode |

- A sandboxed lane does not start from `$HOME` or a directory above it (exit 78): the cwd is writable, and a user unit with no `WorkingDirectory` starts in `$HOME`, which would leave no write bound. A runner script `cd`s to its inbox or a worktree first. fleet-dispatch's `DISPATCH_SANDBOX_PROFILE` loads the profile from the session's directory, so the same rule holds for a dispatched start. The check compares physical paths, so a symlinked `$HOME` does not get past it.
- A `denyRead` path that holds the cwd, an `allowWrite` or an `allowRead` path (`~/` in the `lane` profile) cannot be a deny rule, since no rule carves an exception out of a deny. claude's shell then gets those paths back through `sandbox.filesystem.allowRead`, and `permissions.blockReadsOutsideWorkingDirectories` holds every tool to the working directories. That key also refuses a shell command that names a path outside them, so an `allowRead` directory becomes a working directory denied for writing (`denyWrite` and `Edit()`), readable by Read and `cat` alike; an `allowRead` file is only for what a command runs or opens itself (`mem0`, its env file), and a command that names it is refused. An `allowRead` path that is a link, or sits under one, does not come back (srt 0.0.82), so name the real path. Such a profile refuses a linked worktree (exit 78): under that key claude makes the shared git dir writable whole.
- A profile that hides `/tmp` gives a claude lane `.tmp` in its cwd as `TMPDIR` and `CLAUDE_CODE_TMPDIR`: the sandbox's proxy sockets and claude's own files live in the temp dir, and with it hidden no listed host is reachable. The lane's wrapper deletes it.
- A sandboxed claude lane starts with `--setting-sources project,local`: claude adds every `Edit()` allow rule it loads to what the sandboxed shell may write, and the user settings allow Edit everywhere. Their hooks, env and deny rules are carried into `--settings` (`user_settings` in `sandbox.rs`); nothing they grant is.
- Every refusal below of a named call (a runner's `AGENTCTL_NAME`, or `--agent`) appends a line to `~/.local/state/agentctl/sandbox-refusals.jsonl` (`AGENTCTL_SANDBOX_REFUSALS`): agent, role, harness, profile, time and the reason in `why`. It is not a `calls.jsonl` line, since every reader of that file counts a line as a call made. fleet-bench's `sandboxed_lane_pct` (the share of claude and codex lanes whose newest call ran sandboxed) reads `calls.jsonl`.
- Fail closed (exit 78): a named profile that is missing, not the shape `shape_ok` in `sandbox.rs` checks (lists of strings, paths absolute or `~/`), or one the harness cannot hold refuses the run. Under `agentctl-run`, a harness enforces a profile only by defining `harness_sandbox`; opencode, raw and binks do not, so they refuse every profile (fleet-dispatch's opencode starts take theirs from `harnesses.json`, below). claude's `harness_sandbox` checks `SANDBOX_CLAUDE_NEEDS` (`bwrap socat`) on PATH first, so a missing one is a recorded refusal with its name; `failIfUnavailable` still makes one a refusal inside claude, never an unsandboxed run.
- GitHub: the profile hides gh's login, so `GH_TOKEN_FILE=<path>` in the conf gives the lane its own repo-scoped token as `GH_TOKEN`. A sandboxed lane with no `GH_TOKEN_FILE` gets no `GH_TOKEN` or `GITHUB_TOKEN` from the environment.
- Sessions `fleet-dispatch start` launches skip `agentctl-run`, so they take the profile from `DISPATCH_SANDBOX_PROFILE` (and `DISPATCH_SANDBOX_GH_TOKEN_FILE` for `GH_TOKEN_FILE`) in the dispatcher's conf instead, through the same `sandbox.rs` (`fleet-dispatch lane-sandbox`): a claude start or resume gets `--setting-sources` and `--settings`, a start on any other harness is refused (a harness's own `sandbox:`, below, is separate), a profile it cannot load refuses the start and the item stays queued. Empty is off, and it is off.
- A harness in `harnesses.json` that names `sandbox: <profile>` runs every start under that profile, whatever `DISPATCH_SANDBOX_PROFILE` says; only an opencode harness holds one, and a harness with a `projects` allowlist must name one (the free harnesses share `gateway`: a free provider may train on prompts, so their runs see public input only). `tests/container/sandbox-proof.sh --srt <profile>` proves a profile against the real `agent-core sandbox srt-settings` and `env-clear` in a container, with a negative control. Its run sees its worktree alone, so it takes only a trainee row, a class promoted for it, or a canary item that names its task (`canary`); the trainee review or the direct landing runs outside the sandbox, after the run. A profile's `allowRead` re-allows paths under its `denyRead` that a run needs (the main checkout's `tests/vendor`); a task whose tools live elsewhere under a masked path fails inside. `agentctl-session-outcomes` reads the run dir's own `opencode.db`. srt refuses a hostname that resolves to a private address unless that address is itself listed, so a LAN gateway's profile lists its ingress `ip:443` too. Residuals: the harness's key is readable inside (it spends only that harness's routes); the gateway shares an ingress with other services, which a Host header reaches, so each of those keeps its own auth.
- An `--agent` call inherits its caller's `SANDBOX_PROFILE`. A sandboxed lane's model cannot start a sandboxed call from its own shell (bwrap does not nest), so roll out one runner at a time.
- Claude's sandbox confines Bash only, and WebFetch is not held to `allowedDomains`. The in-process Edit and Write tools are bounded by `permissions.blockWritesOutsideWorkingDirectories: true` (Claude Code 2.1.314 and later; it refuses Write, Edit and NotebookEdit outside the working directories in every permission mode, including the `--dangerously-skip-permissions` a lane runs under, and no allow rule lifts it) with `permissions.additionalDirectories` set to the profile's `allowWrite` (`~/` expanded) plus those git paths. An allow-only rule scheme cannot do this: allow rules have no effect under the bypass, and a deny cannot carve out an exception. Each `denyRead` and `denyWrite` path (the git paths below included) is an `Edit()` deny inside that set. A profile's own `additionalDirectories` is replaced, not extended. A claude older than 2.1.314 ignores the key, so the harness refuses a sandboxed lane on one. `tests/container/sandbox-proof.sh` proves both blocks with the real claude against a stub API in its container. Residuals: under a profile that hides single paths, Read is bounded only by their deny rules; files Claude Code keeps for the session (plan files, scratchpad) are outside the block.
- Git paths (claude and codex, `Git::writes` and `Git::denies` in `sandbox.rs`): a writable git dir holds files that a later git run there, sandboxed or not (`agent-land`, the human), would execute or follow. From a linked worktree the lane may write only its own git dir and the common dir's `objects`, `refs`, `logs` and `lfs`, what commit, fetch, push and git-lfs write; the rest of the common dir is read-only, `worktrees/` included, so a worktree added after the lane starts, by another lane or outside, is never writable. A deny list could not cover that: srt drops a write glob on Linux, it takes concrete paths when the lane starts, and a deny over `worktrees/` covers the lane's own git dir under it too (both tried live). In `denyWrite` and `Edit()` denies: the common dir's `hooks`, `config`, `config.worktree` (read once `extensions.worktreeConfig` is on) and `info` (`info/attributes` picks filter, diff and merge drivers), always, in case a profile's `allowWrite` reaches them; from a worktree, its own git dir's `config.worktree`, `hooks` and `commondir` and its checkout's `.git` file (both point git at another git dir). From a plain clone the git dir is the common dir, writable whole, minus those, `worktrees/` whole and `commondir`. srt denies a missing path with an empty placeholder, which at `worktrees/` would break a `git worktree add` outside while the lane runs, so `worktrees/` is made first. At `commondir` the placeholder would kill every git run there (git dies on an empty one), yet any `commondir` file, even one holding `.`, makes git ignore `core.bare` and `core.worktree` (ar-8496). So the settings never make it: a claude lane runs under `agent-core sandbox hold`, which, in a plain clone, takes a shared lock on the clone, makes `commondir` holding `.` (which git resolves to the git dir itself), and leaves a watcher that removes it once the last lane there has ended (ar-8869). A process a lane leaves running keeps the lock, and the file, until it exits; a watcher killed outright (SIGKILL, a reboot) leaves the file until the next lane there ends. Any other missing path is denied too, so it cannot be created. The runtime pins the parent directories of a denied path, so renaming `info` aside is refused as well (proven live on srt 0.0.82). `tests/container/sandbox-proof.sh` proves the worktree case against the real settings. Residuals: from a worktree, `packed-refs`, `shallow` and the common dir's root are read-only (git replaces each by a rename beside it), so deleting a packed ref, `git fetch --depth` and `git gc` fail inside, and `git worktree add` fails from either; the lane's own submodule repos (`worktrees/<own>/modules`, or `modules` from a plain clone) stay writable, since `git submodule update` needs them; a lane can still move any shared ref, `refs/replace` included, and set `objects/info/alternates`, which a later git run elsewhere follows (as before this list). codex gets the same writes and denies through its permission profile, and a denied path that is missing stays uncreatable with no placeholder (proven live on codex 0.168 with `codex sandbox`). srt runs with the common dir read-only and denies the checkout's `.git`, file or directory.

## Known hole: `ROLE_BASH=yes` defeats `ROLE_WRITE=no`

Measured, not theorised. A role with `ROLE_WRITE=no, ROLE_BASH=yes`, asked to use
shell redirection, created the file with `printf`.

This is not patched, deliberately:

- opencode's own `plan` agent has the identical shape (`write:false, edit:false,
  bash:true`). Closing it on one harness only would make the same role behave
  differently depending on who ran it, which defeats the contract.
- A `Bash(...)` deny list is a blocklist on a shell, and shell blocklists leak:
  `tee`, `sed -i`, `python -c`, `dd`, any redirection you did not think of.

The real fix is a sandbox with no writable mount (a lane sandbox, above, bounds writes to its roots but does not remove them). Until then, a role with
`ROLE_WRITE=no, ROLE_BASH=yes` constrains the SHAPE of the work and must not be
described as airtight. Say so in any doc that describes such a role. The codex
harness is the exception: its read-only sandbox covers the shell.

## Run types

A run type (claude, codex, opencode, canary, trainee, raw) is a data profile that groups harnesses and modes the way fleet-dispatch treats them: `docs/run-types.md`.

## Adding a harness

1. Write `.local/src/fleet/src/run/harness/<name>.rs` with a `supports` and an `exec`, and add the name to `NAMES` and the dispatch in `harness/mod.rs`.
2. `supports` returns an error for any contract it cannot enforce. Be honest here; rule 3 depends on it.
3. Document the mapping in this file.
4. Never add a fallback that runs unrestricted.
