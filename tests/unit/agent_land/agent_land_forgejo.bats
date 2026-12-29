#!/usr/bin/env bats
# agent-land: a Forgejo origin: the merge through its API, the prs store host, catch-up, status reads, the bouncer and token handling.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 16 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

load 'common'

@test "a PR on a Forgejo origin (bnb-game-servers): merged through the API pinned to HEAD, recorded on the item, no gh" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item-line: added "Item: ship" to the body'
  assert_line 'checks: green'
  assert_line 'merge: #42 MERGED at 01234567'
  assert_line 'item: ship done with pr:o/r#42'
  assert_line --index -1 'landed #42'
  run grep -v '^gh search prs ' <(grep '^gh ' "$LOG")
  assert_failure
  run grep -c '^curl POST pulls/42/merge {"Do":"squash","head_commit_id":"0123456789abcdef"}$' "$LOG"
  assert_output 1
  run grep -c '^git -C . fetch -q origin +refs/heads/main:refs/remotes/origin/main$' "$LOG"
  assert_output 1
  run grep -c '^curl GET pulls/42/files?limit=50&page=1$' "$LOG"
  assert_output 1
  run agent-queue show ship --json
  assert_output --partial '"pr":"o/r#42"'
  assert_output --partial '"merged":"fedcba9876543210fedcba9876543210fedcba98"'
  assert_output --partial '"state":"done"'
}

@test "prs: a Forgejo PR's store is named by the project map's forges.forgejo host, not the html_url host (ar-4530)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '{"forges":{"forgejo":"store.example"}}\n' >"$SANDBOX/map.json"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  run grep '^schedules-sync' "$LOG"
  assert_output 'schedules-sync sync-prs store.example/o/r'
}

@test "prs: a Forgejo PR with no readable project map keeps the html_url host (ar-4530)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf 'not json\n' >"$SANDBOX/map.json"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  run grep '^schedules-sync' "$LOG"
  assert_output 'schedules-sync sync-prs forgejo.example/o/r'
  : >"$LOG"
  SO_PROJECT_MAP="$SANDBOX/none.json" run "$LAND" 42 --item ship
  run grep '^schedules-sync' "$LOG"
  assert_output 'schedules-sync sync-prs forgejo.example/o/r'
}

@test "a Forgejo-canonical checkout (home-config): its forgejo remote, not the GitHub origin, carries every git step" {
  forgejo
  mkdir -p "$SANDBOX/hc/.forgejo/workflows"
  : >"$SANDBOX/hc/.forgejo/workflows/mirror-to-github.yaml"
  printf '%s\n' "$SANDBOX/hc" >"$NOTES_FIXTURE/toplevel"
  printf 'forgejo\norigin\n' >"$NOTES_FIXTURE/remotes"
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/forgejo.url"
  printf '1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship --merge-commit
  assert_success
  assert_line 'fetch: merged forgejo/main (1 behind) into the head and pushed it'
  assert_line 'proof: evidence commit 0123456789abcdef is an ancestor of forgejo/main'
  # (the ledger retire names its writer, --origin agent-land, no remote)
  run grep -c '^gh \(pr\|api\|run\)\|origin' <(grep -v -e ' --origin agent-land ' "$LOG")
  assert_output 0
  run grep -c '^git push -q forgejo HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
  run grep -c '"Do":"merge"' "$LOG"
  assert_output 1
}

@test "Forgejo: a head that merges another history onto the base (a mirror catch-up) lands as a merge commit, keeping that parent (ar-7535)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf 'aaaa1111\ncafe2222cafe2222\n' >"$NOTES_FIXTURE/merges"
  : >"$NOTES_FIXTURE/off.base.aaaa1111^1"
  : >"$NOTES_FIXTURE/off.base.cafe2222cafe2222^2"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: cafe2222 merges a history from outside origin/main onto it, so #42 lands as a merge commit, which keeps that parent, not a squash'
  run grep -c '^curl POST pulls/42/merge {"Do":"merge","head_commit_id":"0123456789abcdef"}$' "$LOG"
  assert_output 1
}

@test "Forgejo: a merge-up of the base (its second parent on the base) or a pull of the PR's own branch (first parent off it) still squashes (ar-7535)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf 'aaaa1111\nbbbb2222\n' >"$NOTES_FIXTURE/merges"
  : >"$NOTES_FIXTURE/off.base.aaaa1111^1"
  : >"$NOTES_FIXTURE/off.base.bbbb2222^1"
  : >"$NOTES_FIXTURE/off.base.bbbb2222^2"
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial 'lands as a merge commit'
  run grep -c '"Do":"squash"' "$LOG"
  assert_output 1
}

@test "Forgejo: the base moves on by one commit during the checks on files the head does not change: that green head lands behind it, no merge-up and no second run (ar-10593)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' apps/litellm/README.md >"$NOTES_FIXTURE/base.files"
  printf '%s\n' ansible/inventory.yml >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^checks: green$' <<<"$output"
  assert_output 1
  run grep -c '^git push -q origin' "$LOG"
  assert_output 0
  run grep -c '^git merge -q --no-edit .*origin/main$' "$LOG"
  assert_output 0
  run grep -c 'POST pulls/42/merge' "$LOG"
  assert_output 1
}

@test "Forgejo: a green head behind its base before the checks, on files it does not change, lands with no merge-up and no push (ar-10899)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  printf '61\n' >"$NOTES_FIXTURE/behind"
  printf '%s\n' apps/litellm/README.md >"$NOTES_FIXTURE/base.files"
  printf '%s\n' apps/binks-api/deployment.yaml >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: the head's own checks are pending or green; waiting on them before any merge of origin/main"
  assert_line 'fetch: origin/main moved on by 61 during the checks; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^git push -q origin\|^git merge -q --no-edit' "$LOG"
  assert_output 0
}

@test "Forgejo: a head behind its base with a red status, another still pending, is merged up before the checks (ar-10899)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  echo '[{"id":1,"status":"failure","context":"checks / lint","target_url":"/o/r/actions/runs/1/jobs/0"},{"id":2,"status":"pending","context":"checks / test","target_url":"/o/r/actions/runs/1/jobs/1"}]' >"$NOTES_FIXTURE/fj.status.once"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  refute_line --partial "the head's own checks are pending or green"
}

@test "Forgejo: a green head behind a base that refuses an outdated branch is merged up before the checks, one run not two (ar-10899)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[{"rule_name":"main","enable_status_check":true,"block_on_outdated_branch":true}]' >"$NOTES_FIXTURE/fj.protections"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  refute_line --partial "the head's own checks are pending or green"
  run grep -c '^checks: green$' <<<"$output"
  assert_output 1
}

@test "Forgejo: a green head whose merge with its base conflicts exits 3, nothing pushed or merged (ar-10899)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single" "$NOTES_FIXTURE/tree.conflicts"
  printf '2\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'merging it conflicts'
  run grep -c '^git push -q origin\|POST pulls/42/merge' "$LOG"
  assert_output 0
}

@test "Forgejo: a base move on a file the head changes, far from the head's lines (home-config#2590), lands the green head behind it, though the token cannot read the rules (ar-10593)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  : >"$NOTES_FIXTURE/fj.protections.403"
  echo '{"name":"main","protected":true,"enable_status_check":true,"status_check_contexts":["checks / *"]}' >"$NOTES_FIXTURE/fj.branch"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' docs/runbooks/fleet-worker.md .forgejo/workflows/checks.yaml >"$NOTES_FIXTURE/base.files"
  printf '%s\n' docs/runbooks/fleet-worker.md ansible/inventory.yml >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -213,0 +214 @@' >"$NOTES_FIXTURE/hunks.base"
  printf '%s\n' '@@ -9 +9 @@' '@@ -58 +58 @@' '@@ -62,2 +62,2 @@' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^git push -q origin' "$LOG"
  assert_output 0
}

@test "Forgejo: a base that moves on again by lines near the head's own during the merged-up head's checks is merged up and re-checked, not landed behind it (ar-6115)" {
  forgejo
  own_lines_move
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'landing that green head behind it'
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  assert_line 'fetch: merged origin/main (3 behind) into the head and pushed it'
  assert_line 'fetch: current with origin/main'
  assert_line 'landed #42'
  run grep -c '^checks: green$' <<<"$output"
  assert_output 3
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 2
  # The merge comes after the last push and the status read of that head.
  [ "$(grep -n '^git push -q origin' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n '^curl GET commits/.*/status' "$LOG" | tail -1 | cut -d: -f1)" ]
  [ "$(grep -n '^curl GET commits/.*/status' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n '^curl POST pulls/42/merge' "$LOG" | cut -d: -f1)" ]
}

@test "Forgejo: a base that keeps changing the head's lines through CATCHUP_OVERLAP_WAITS runs exits 3 with nothing merged (ar-6115)" {
  forgejo
  own_lines_move
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '1\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'agent-land: origin/main moved on by 1 after 3 checks runs, and it changes files the head changes (.local/bin/agent-land): merge it, push and re-run once it settles'
  refute_output --partial 'landing that green head behind it'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 3
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a Forgejo check that failed stops at checks, naming it; nothing merged" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[{"id":1,"status":"success","context":"lint"},{"id":2,"status":"failure","context":"checks / test"}]' >"$NOTES_FIXTURE/fj.status"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: checks / test'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a failed Forgejo job beside a blocked caller status stops at checks at once, naming the job (ar-11494)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[{"id":1,"status":"failure","context":"queue / doc (pull_request)","target_url":"/o/r/actions/runs/17599/jobs/0"},{"id":2,"status":"pending","context":"queue (pull_request)","description":"Blocked by required conditions","target_url":"/o/r/actions/runs/17599"}]' >"$NOTES_FIXTURE/fj.status"
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=5 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: queue / doc (pull_request)'
  refute_output --partial 'timed out waiting for checks'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a Forgejo red its own context's newer run replaces keeps waiting and lands on that run (ar-11494)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[{"id":1,"status":"failure","context":"checks / test","target_url":"/o/r/actions/runs/1/jobs/0"},{"id":2,"status":"pending","context":"checks / test","target_url":"/o/r/actions/runs/2/jobs/0"}]' >"$NOTES_FIXTURE/fj.status.once"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'checks failed'
}

@test "a Forgejo status read that loses its connection reads again and lands" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  : >"$NOTES_FIXTURE/fj.status.reset"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'checks: lost the connection to the API (1 of 5 retries), reading again'
  run grep -c 'POST pulls/42/merge' "$LOG"
  assert_output 1
}

@test "a Forgejo status read the bouncer refuses (a plain Forbidden) is sent again, and again after its tries run out, then lands" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo 6 >"$NOTES_FIXTURE/fj.status.gate"
  SO_FORGEJO_GATE_WAIT=0 AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'checks: lost the connection to the API (1 of 5 retries), reading again'
  assert_line 'checks: green'
  run grep -c 'POST pulls/42/merge' "$LOG"
  assert_output 1
}

@test "a Forgejo status read the bouncer refuses every time stops at checks naming the proxy; nothing merged" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo 999 >"$NOTES_FIXTURE/fj.status.gate"
  SO_FORGEJO_GATE_WAIT=0 AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'lost the connection to the API 6 times: forgejo.example: the proxy in front of Forgejo refused'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a Forgejo base whose protection rule requires statuses refuses a head with none; with no rule it lands" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[]' >"$NOTES_FIXTURE/fj.status"
  export AGENT_LAND_CHECKS_TRIES=1 AGENT_LAND_CHECKS_POLL=0
  echo '[{"rule_name":"main","enable_status_check":true,"block_on_outdated_branch":false}]' >"$NOTES_FIXTURE/fj.protections"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'origin/main requires checks, so Forgejo would refuse the merge'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
  echo '[{"rule_name":"release","enable_status_check":true}]' >"$NOTES_FIXTURE/fj.protections"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: none reported'
}

@test "a Forgejo token that cannot read the rules reads the base's branch: it requires statuses, so a head with none is refused (ar-10593)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[]' >"$NOTES_FIXTURE/fj.status"
  export AGENT_LAND_CHECKS_TRIES=1 AGENT_LAND_CHECKS_POLL=0
  : >"$NOTES_FIXTURE/fj.protections.403"
  echo '{"name":"main","protected":true,"enable_status_check":true}' >"$NOTES_FIXTURE/fj.branch"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'origin/main requires checks, so Forgejo would refuse the merge'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a Forgejo base whose rules and branch both go unread counts as strict: a move during the checks is merged up and re-checked, never landed behind (ar-10593)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  : >"$NOTES_FIXTURE/fj.protections.403"
  : >"$NOTES_FIXTURE/fj.branch.fail"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'landing that green head behind it'
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
}

@test "a Forgejo merge refusal ends with Forgejo's reason, not only curl's status line" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '{"message":"Please try again later","url":"https://forgejo.example/api/swagger"}' >"$NOTES_FIXTURE/fj.refuse"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'Forgejo: Please try again later'
}

@test "a body edit the proxy's bouncer refuses (a plain Forbidden, not Forgejo's) is sent again and lands" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo 2 >"$NOTES_FIXTURE/fj.gate"
  SO_FORGEJO_GATE_WAIT=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'item-line: added "Item: ship" to the body'
  assert_line --index -1 'landed #42'
  run grep -c '^curl PATCH pulls/42 ' "$LOG"
  assert_output 3
}

@test "a body edit the bouncer refuses every time fails at item-line naming the proxy, not Forgejo; nothing merged" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo 9 >"$NOTES_FIXTURE/fj.gate"
  SO_FORGEJO_GATE_WAIT=0 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'item-line failed: Forgejo pr edit: forgejo.example: the proxy in front of Forgejo refused pulls/42 4 times with a plain-text 403 "Forbidden", not Forgejo'"'"'s'
  assert_output --partial '(the CrowdSec bouncer in home-config apps/crowdsec: a banned IP, or a stale decision sync)'
  refute_output --partial 'curl: (22)'
  refute_output --partial 'Forgejo: Forbidden'
  run grep -c '^curl PATCH pulls/42 ' "$LOG"
  assert_output 4
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "a Forgejo dry run reads no token and calls nothing" {
  forgejo
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/rbw"
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 42 --item ship --dry-run
  assert_success
  assert_line --partial 'forge: Forgejo forgejo.example/o/r on remote origin'
  run grep -c '^curl ' "$LOG"
  assert_output 0
}

@test "a Forgejo-canonical checkout with no remote on a listed host stops before anything, never falling back to gh" {
  forgejo
  export SO_FORGEJO_HOSTS=elsewhere.example
  mkdir -p "$SANDBOX/hc/.forgejo/workflows"
  : >"$SANDBOX/hc/.forgejo/workflows/mirror-to-github.yaml"
  printf '%s\n' "$SANDBOX/hc" >"$NOTES_FIXTURE/toplevel"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'is Forgejo-canonical, but none of its remotes is on a host SO_FORGEJO_HOSTS lists'
  run grep -c '^gh \|^curl ' "$LOG"
  assert_output 0
}

@test "an open GitHub PR whose body names the item refuses a full Forgejo landing; --partial lands (ar-7279)" {
  # NEGATIVE CONTROL: before ar-7279 a Forgejo landing searched Forgejo only, so private #106 closed ar-7188
  # while public #4357, naming it, stayed open and its failed validate had no open item to return to (2026-12-01).
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":57,"repository":{"nameWithOwner":"o/p"},"body":"Docs.\r\nItem: ship\r\n"},{"number":7,"repository":{"nameWithOwner":"o/p"},"body":"Item: ship-two"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/p#57 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#57 with the full flags (agent-land 57 --repo o/p --item ship)'
  run grep -c '^gh search prs --owner o ' "$LOG"
  assert_output 1
  run grep -e '^curl POST pulls/42/merge' -e '^curl PATCH' "$LOG"
  assert_failure
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.pr // "")] | join("|")' <<<"$output")" 'running|'
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
}

@test "a Forgejo landing whose owner GitHub cannot search has no GitHub PRs, so the split search passes it (ar-7279)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/search.noowner" "$NOTES_FIXTURE/users.absent"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "a Forgejo landing whose owner exists on GitHub but cannot be searched refuses, since that is a permission gap (ar-7279)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/search.noowner"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: '
  run grep -e '^curl POST pulls/42/merge' -e '^curl PATCH' "$LOG"
  assert_failure
}

@test "a GitHub PR with the Forgejo PR's own number in a same-named repo is another PR, so it refuses (ar-7279)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/r#42 is open and names ship'
}

@test "a failed GitHub search refuses a full Forgejo landing with nothing touched (ar-7279)" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: gh: API rate limit exceeded (HTTP 403); re-run'
  run grep -e '^curl POST pulls/42/merge' -e '^curl PATCH' "$LOG"
  assert_failure
}

@test "git auth: a GitHub landing fetches its git@github.com origin over HTTPS, a Forgejo one keeps its remote (ar-7581)" {
  mv "$SANDBOX/bin/git" "$SANDBOX/bin/git.stub"
  # Each fetch's env-config, then the stub; the real git resolves the URL under it below.
  cat >"$SANDBOX/bin/git" <<'STUB'
#!/usr/bin/env bash
case " $* " in *' fetch '*) env | grep '^GIT_CONFIG_' | sort >"$NOTES_FIXTURE/fetch.env" ;; esac
exec "$(dirname "$0")/git.stub" "$@"
STUB
  chmod +x "$SANDBOX/bin/git"
  local real_git
  real_git=$(PATH="${PATH#"$SANDBOX/bin:"}" command -v git)
  run "$LAND" 42 --item ship
  assert_success
  mapfile -t cfg <"$NOTES_FIXTURE/fetch.env"
  run env "${cfg[@]}" "$real_git" ls-remote --get-url git@github.com:o/r.git
  assert_output https://github.com/o/r.git
  run env "${cfg[@]}" "$real_git" ls-remote --get-url ssh://git@github.com/o/r.git
  assert_output https://github.com/o/r.git
  # NEGATIVE CONTROL: a Forgejo landing's fetch carries no rewrite.
  rm -f "$NOTES_FIXTURE/fetch.env"
  item ship2 'board:dotfiles:ship it too' agent
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 42 --item ship2
  assert_success
  [ -e "$NOTES_FIXTURE/fetch.env" ] || fail "the Forgejo landing ran no fetch"
  run grep -c insteadOf "$NOTES_FIXTURE/fetch.env"
  assert_output 0
}
