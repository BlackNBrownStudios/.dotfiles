# GitHub App for the fleet's gh reads

Every agent account runs `gh` as the same GitHub user, so the whole fleet shares one 5,000 an hour REST budget, and adding an account adds no budget. On 2026-11-10 that budget hit 0 at 22:36 and again at 04:36 PST: pushes, merges and sentinel probes all failed until the reset. A GitHub App installation has its own 5,000 an hour, one per installation, so reads sent there stop competing with the writes that only your token can do.

## How it works

`.local/bin/gh` (a link to the fleet crate's `gh` binary, `.local/src/fleet/src/gh_wrap.rs`) sits ahead of the real `gh` on PATH. `gh-app` (`gh_app.rs`) and `gh-run-wait` (`gh_run_wait.rs`) are binaries of the same crate. For each call it:

1. Decides whether the call is a read it can route: `run list|view|download`, `pr checks|diff`, `pr list|view` and `issue list|view` with `--json`, `workflow list|view`, `release list|view|download`, and `gh api` GETs under `repos/<owner>/`.
2. Finds the repo owner from `-R`, `GH_REPO`, a github.com URL argument, the `gh api` path, or the directory's origin when that is its only GitHub remote.
3. Asks `gh-app token <owner>` for that owner's installation token and runs the real `gh` with `GH_TOKEN` set to it.

Everything else stays on your token: writes (`pr create`, `pr merge`, `pr edit`, `api -X POST`), anything with `@me`, a `--watch` (it can outlive the token's hour), `gh api graphql`, `rate_limit`, a `GH_HOST` other than github.com, an owner with no installation, and a caller that set `GH_TOKEN` itself. PRs and merges keep your name.

When GitHub refuses the App's token for a read (HTTP 401 or 403 that is not a rate limit, or `Resource not accessible by integration`), the wrapper reruns it on your token, so a broken App slows nothing down. The refused attempt's stderr is dropped, and so is the error body `gh api` prints on stdout, so a routed `gh api` read arrives whole when gh exits instead of streaming. After a failed mint, `gh-app` skips the App for 5 minutes instead of waiting on the network for every call; `gh-app status` clears that.

Every call, routed or not, gets one row in `~/.local/state/gh-calls/<YYYY-MM-DD>.tsv`: epoch, bucket (`user`, `app:<owner>`, `user:app-error`, `user:app-denied`, `deferred:app`, `user:deferred`, `shared`, `env`), exit code, caller (the script that ran gh, `zsh` for an agent's own command), `$AGENT_QUEUE_ITEM`, the command with bodies, fields and headers blanked (`secret`, `variable` and `auth` keep only their subcommand), and last the `GH_RESERVE_CALLERS` program that let the read through under the reserve (`-` when no reserve check ran or none granted it, so a deferred row and a read made above the reserve both show `-`: tell them apart by bucket; rows logged before ar-3009 landed have six columns). The files are mode 600, and files older than 7 days are deleted. When the user budget runs LOW, `fleet-assess` names the top spenders from this log; `fleet-assess --gh-callers [since epoch]` counts `user:deferred` rows by caller and reserve-granted reads by granting ancestor over every day file.

With no App configured, the wrapper only logs and passes every call straight through.

## Setup (one time, by you)

1. Create the App at https://github.com/settings/apps/new. Name it something like `kb-fleet-reader`, use any homepage URL, and turn off the webhook.
2. Repository permissions, all **Read-only**: Actions, Checks, Commit statuses, Contents, Issues, Metadata, Pull requests. Grant nothing with write access: the wrapper only sends reads, and a read-only App cannot post even by mistake.
3. Under "Where can this GitHub App be installed?", pick "Any account" so your organization can install it too.
4. Generate a private key and save it as `~/.config/gh-app/fleet.pem` with `chmod 600`.
5. Install the App on your account and on each organization whose repos the fleet works in, each with **All repositories**. An installation scoped to selected repositories is skipped (`gh-app` exits 2), because it would 404 the owner's other repos.
6. Write `~/.config/gh-app/fleet.env`:

   ```sh
   GH_APP_ID=<the App ID from the App's settings page>
   GH_APP_KEY_FILE=$HOME/.config/gh-app/fleet.pem
   ```

7. Check it with `gh-app status`. Each installation should print its REST calls left.

An agent can drive steps 1 to 5 with no tap from you. Find the owner's GitHub login with `rbw list | grep -i github`; `rbw get --full <entry>` shows its username and password, which sit in the entry's notes. The sign-in then asks 2FA by GitHub Mobile, which only your own phone has, so skip it: open `https://github.com/sessions/two-factor/app` and enter the code from the agent phone's Google Authenticator (how to claim the phone and read the code: the `adb-ops` skill, "Reading an authenticator code"). The manifest flow replaces steps 1 to 3 and the key download of step 4: a localhost page posts a manifest with the step 2 permissions, `public: true` (step 3), no webhook and a `redirect_url` on 127.0.0.1 to `github.com/settings/apps/new`, an agent clicks "Create GitHub App" on the confirmation page in its scratch browser, and the callback `code` (valid about an hour) is exchanged at `POST /app-manifests/<code>/conversions` for the App id and the pem to write as steps 4 and 6 say. An organization account has no password sign-in: sign in as the owner (who must own the organization), open the App's install page, choose the organization, and pick All repositories.

The config and key are per machine. Repeat steps 4 and 6 on the mac-mini to route its reads too.

## The shared budget

The App is the lever that adds budget; until it is set up (`gh-app status` prints `off`) every read spends the user's 5,000 an hour, so the wrapper also keeps one shared reading of it. Whoever calls `gh` first in a 30 second window renews `~/.local/state/gh-calls/budget` with `gh api rate_limit` (free, never counted); every other process reads the file. Below `GH_BUDGET_RESERVE` calls left (1000, in `.local/lib/gh-budget.sh`; the env wins), every read exits 75 with `gh: N REST calls left ... waits for the reset at HH:MM` and a `user:deferred` log row, except a read from the human at a terminal (stdin and stdout both; a dashboard in a pane reads gh through a pipe, so it waits) and one with a `GH_RESERVE_CALLERS` program anywhere above it in the process tree (the default list in `.local/bin/gh`, found through `timeout`, `bash -c` or `xargs`). Every write and the `rate_limit` probe never wait, and a call on the App's token is never deferred. The list names who may spend the reserve. The list it replaced named who waits, so each new script spent the reserve, and `ci-cost.py --phases` took the budget to 14 on 2026-11-17. `tests/unit/gh_wrapper.bats` pins each case.

A read that fails with `HTTP 5xx`, an unparseable reply, or no reply at all (`GH_RETRY_ERR`: Go's `Get "https://...": dial tcp ...` for a timeout, reset or TLS failure, and gh's `error connecting to` for DNS) is run again (ar-4701; network errors since ar-8614, when a tag list failed a release-window pass twice in about 36): a lone GitHub 504 failed `schedules-sync.service` 3 times in 7 days and tripped `systemd-user-failed`. Only reads qualify (the `is_read` set, stdout not a terminal, no `--watch` or `--web`); a write is never retried, since a 5xx does not say whether it landed (`api-clients.md`). The wrapper buffers the read, drops a failed run's output, and waits `GH_RETRY_BASE_S` (2) seconds, doubling up to `GH_RETRY_CAP_S` (10), for at most `GH_RETRY_TRIES` (4) runs; `GH_RETRY_TRIES=1` turns it off. `gh` prints no response headers on an error, so `Retry-After` is not honored. A retry run is not logged as its own row: the log keeps the final result. `tests/unit/gh_wrapper.bats` (the `retry:` tests) pins it.

A read that fails on a rate limit (`GH_RATE_ERR`: `API rate limit exceeded`, `secondary rate limit`, `HTTP 429`) waits and runs again, up to `GH_RATE_TRIES` (3) runs (ar-6683: agent-land's split gate, a `gh search prs`, failed 20 land runs on a spent GraphQL budget on 2026-11-27, and each re-run spent more). `gh search` counts as a read here, but is never deferred on the core budget, which it does not spend. Neither wait is tied to `GH_RETRY_TRIES`, and a human at a terminal (stdin) never waits. A secondary limit or a 429 waits `GH_RATE_PAUSE_S` (60) seconds, doubling up to `GH_RATE_WAIT_CAP_S`, for any other caller, as GitHub asks when it sends no `Retry-After`. A spent primary budget waits only under a `GH_RESERVE_CALLERS` program: until the reset `gh api rate_limit` reads (the `graphql` bucket for a `GraphQL:` error, else the earliest reset of a bucket at 0, waiting again on the next if that was not the one), plus up to `GH_RATE_JITTER_S` (20) seconds so waiters spread out, and only when that reset is at most `GH_RATE_WAIT_CAP_S` (3600) seconds away. A waited read prints nothing extra; one that still fails says why on its last stderr line. A routed read the App's own budget refuses never spills onto the user's token by default: the App's budget is not the human's overflow (on 2026-12-08 PST the kblack0610-lab installation spent its 5,000 and the reruns drained the human's bucket too). The wrapper reads the App's reset with the free `rate_limit` probe on the App's token for the bucket the read spends (`graphql` for `pr` and `issue` reads or a `GraphQL:` error, else `core`) and, when it is at 0, writes it to `~/.local/state/gh-calls/app-spent-<owner>-<bucket>`; until that reset no read for that owner and bucket tries the App. Only the human at a terminal (stdin and stdout, as for the reserve, so `gh ... | jq` waits too; run it without the pipe) and a `GH_RESERVE_CALLERS` caller then run the read on the user's token (`user:app-denied`), so gates and merges do overflow onto it; any other exits 75 (`deferred:app`), the same contract as the reserve. A refusal that gives no reset (a secondary limit, or a probe that failed or reads calls left) writes a back-off to the same file, `<until> <pause>`: `GH_RATE_PAUSE_S` (60) seconds, doubled each time the App refuses again after one has passed, up to `GH_RATE_WAIT_CAP_S`; the first read the App answers after it ends it (ar-11281: on 2026-12-22 a secondary limit held for 20 minutes while every caller kept hitting the App). A caller that sets `GH_APP_WAIT_UNTIL` (epoch seconds, one deadline for all its reads) sleeps through a back-off that ends by then, or until a spent budget's reset that comes by then, and reads on the App again, instead of exiting 75; day-log's nightly sets it for its CI reads, which one exit 75 fails (ar-11280): an hour ahead, or 50 minutes before its runner step's `STEP_TIMEOUT` ends when that is sooner, so a wait never gets the step killed. `<owner>` is lowercase in the file name, so every spelling of a login shares it. `tests/unit/gh_wrapper.bats` (the `rate:` and `app budget:` tests) pins it.

Every step deploy-step runs sets `GH_APP_WAIT_UNTIL` an hour ahead (fleet `deploy_step.rs` IN_DIR), inside that runner's 4h `MAX_RUNTIME` cap: a step has no session, and an App back-off of minutes failed one into a session (2026-12-30).

The hour the budget ran out (2026-11-13 05:35Z to 06:35Z, 4,651 calls, all on the user token because the App was off):

| Caller | Calls | What |
|---|---|---|
| playground gate pollers (deleted in unity-core-playground#4156) | 2,021 | `test.yml` runs per branch 409, `pulls/N` 387, issue events 410, runs lists 167 |
| `schedules-sync` | 628 | run reads for the Builds section, already conditional (ETag) |
| `ci-failures.py` | 336 | annotations, jobs and logs of finished runs |
| `fleet-sessions` | 300 | 287 of them `repo view` for the default branch, now kept an hour |
| `gh-run-wait` | 202 | one `run view` a minute per waiting session |

The gate pollers were the largest; unity-core-playground#4156 deleted them, and its PRs now land through `kblab land merge` on the Unity tests check.

The reserve has held since it landed (2026-11-13 19:04Z): on 2026-11-14 the budget dipped under it once (03Z, 58 deferred reads) and no night logged a 403. The day still spent 3,000 to 5,100 an hour, so it runs close. The top callers on the user token that day:

| Caller | Calls/day | What | Owner |
|---|---|---|---|
| playground gate pollers (`bash`) | 27,371 | `pr view` per branch 3,219; `gh_rate_wait`'s two header probes after every failed call, limit or not, 4,326 | gone: deleted in unity-core-playground#4156 |
| `schedules-sync` | 21,107 | one `runs/N` read per run, 8,127 for the playground | its own item: cache finished runs, batch per repo |
| `agent-queue` | 6,625 | 5,241 failed `pr view` of home-config PRs on the GitHub mirror, uncached | this change (re-measure on the next day's log): `pr_state` reads a Forgejo-canonical PR from Forgejo (`agent-core forge view`), off the GitHub budget, and caches a failed read for `AGENT_QUEUE_PR_TTL` (120 s) |
| `fleet-assess` | 3,011 | the `-i actions/workflows` header probe, every pass (it reads `X-Ratelimit-Resource: core` now, the bucket `rate_limit` already shows for free) | its own item: cache the probe for the cadence |

## The App's secondary limit (ar-13106)

GitHub refused the App on a secondary limit on 2026-12-28, 12-30 and 12-31 with its hourly budgets far from spent, after 65 to 186 App reads a minute: its compute limit, fed by total load and heavy reads (job logs, job lists, artifacts). Two cuts, in `gh_wrap/pace.rs`:

- Per-item pace: a queue item's App reads go at once up to 60, then one a second (`APP_PACE_BURST`, `APP_PACE_S`; slots in `~/.local/state/gh-calls/app-pace`). One item's reads had a p99.9 of 53 a minute; the loops it slows ran 64 to 340. A terminal or a read with no item is not paced.
- CI waits slow as they grow: agent-land's check watch and `gh-run-wait` read once a minute, then every fifth of the time waited, at most every 5 minutes (`poll_gap`).

## One answer for every landing (ar-13295)

In the hour to 22:20 on 2026-12-31 the fleet made 9080 App reads, and more than a third were the overlay gate of each dotfiles landing asking what another landing had just asked. Three cuts remove the repeats:

- Shared answer (`gh_wrap/share.rs`): a caller that sets `GH_SHARE_S=<seconds>` takes the answer another process fetched up to that long ago, and makes no request. Callers asking the same question at once wait for one fetch. `GH_SHARE_S=0` takes no older answer but leaves its own, for a caller about to act on what it reads. Only a successful read that names its repo is kept, in `~/.local/state/gh-calls/shared`, for a day. agent-land sets it on its polls (`POLL_SHARE_S`) and on a run's workflow path, which never changes (`FIXED_SHARE_S`). Any other `gh` call reads as it always did.
- Kept builds (`land/gate/overlay/fleet_bin.rs`): the first gate to download a run's `fleet-bin` leaves its `agent-core` and `fleet-bin.ids` in `~/.cache/agent-land/fleet-bin/<run id>`, and later gates read those. One that no gate has used for 12 hours is removed.
- `gh-run-wait` reads the run itself with one `gh api` call.

## Reading the log

```sh
# top callers on your token in the last hour
awk -F'\t' -v s=$(( $(date +%s) - 3600 )) '$1 >= s && $2 ~ /^user/ { n[$4]++ } END { for (c in n) print n[c], c }' \
  ~/.local/state/gh-calls/$(date +%F).tsv | sort -rn | head
```

The App's own callers are the rows whose second column starts with `app:`. A row in the bucket `shared` was answered from another caller's read and spent no budget.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `gh-app status` prints `off` | No `~/.config/gh-app/fleet.env` | Setup step 6 |
| Log rows read `user:app-error` | Minting failed: wrong App ID, unreadable key, or no network to api.github.com | `gh-app token <owner>` prints the error |
| Log rows read `user:app-denied` | GitHub refused the App's token (a missing read permission or an uninstalled App) and the read reran on your token; or the App's budget was spent and a terminal or `GH_RESERVE_CALLERS` read used yours | Add the permission as Read-only in the App's settings and accept it on each installation, or reinstall |
| An owner's reads stay on `user` | No installation for that owner, it covers selected repos only, or the installation list is stale (next row) | Install on that account with All repositories |
| `gh-app status` and `gh-app token <owner>` miss an owner you just installed on | The installation list is cached for an hour (`INSTALLS_TTL_S`) | `rm ~/.cache/gh-app/installations`, then `gh-app status` |
| A session's `gh` is not the wrapper | `~/.local/bin/gh` is not stowed yet, or the binary it links (`.local/src/target/release/gh`) is not built, so PATH skips the dangling link and runs /usr/bin/gh with no reserve, App routing or log row. Nothing pages on it yet (outbox row "fix(deploy): page on an unbuilt fleet front, gh first") | `dotfiles-deploy --check` names the link UNBUILT; `dotfiles-autopull --now ~/.dotfiles` builds it, and the dotfiles deploy stows a missing link |
| `gh: HOME is <dir>, not <home>: a sandboxed caller never reaches GitHub`, exit 3 | The caller runs under a HOME that is not the account's, as a test does, and `gh` on its PATH is this wrapper, not the test's stub | Put the stub first on PATH in the test; the refusal is the point, never work around it |
| `gh: a read rate limited, not waited: ...` | The budget the read spends is out: a non-reserve caller never waits for its reset, and a reserve caller waits only up to `GH_RATE_WAIT_CAP_S` | Nothing for a non-reserve caller: run it after the reset the message or `gh api rate_limit` gives. A gate or merge that sees it runs under a program `GH_RESERVE_CALLERS` does not name; add it there |
| `gh: the GitHub App's budget for <owner> is spent until HH:MM; <caller> waits`, exit 75 | That installation's 5,000 an hour is out, so the read neither uses the App nor spills onto your token | Nothing: it reads again after that time. Find the spender with the `app:<owner>` rows of the day's log. `rm ~/.local/state/gh-calls/app-spent-<owner>-*` tries the App again at once |
| `gh: the GitHub App's budget for <owner> is rate limited, backing off until HH:MM:SS; <caller> waits`, exit 75 | GitHub refused the App on a secondary limit (too many requests at once or in a minute), which has no reset to read | Nothing: it reads again after that time. Refusals that go on for several back-offs mean a burst: find it with the `app:<owner>` rows of the day's log |
| `gh: <item> reads the App faster than 60 at once and one per 1s after; this read waits Ns` | That queue item's reads ran past its pace, as a loop over many runs or jobs does | Nothing: the read goes on after the wait. A loop that reads the same runs again and again is worth cutting at its source |
| `gh: N REST calls left, under the 1000 kept for gates and merges; <caller> waits for the reset`, exit 75 | The shared budget is under `GH_BUDGET_RESERVE` and no `GH_RESERVE_CALLERS` program is above the read | Nothing: it reads again after the reset. A gate or merge that sees it runs under a program the list does not name; add that program to `RESERVE_CALLERS` in `.local/src/fleet/src/gh_wrap.rs` (the default of `GH_RESERVE_CALLERS`). `rm ~/.local/state/gh-calls/budget` forces a fresh reading |
