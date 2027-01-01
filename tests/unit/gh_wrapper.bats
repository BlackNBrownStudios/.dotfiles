#!/usr/bin/env bats
# gh (the wrapper, fleet/src/gh_wrap.rs) and gh-app (fleet/src/gh_app.rs): which calls leave on the App's token, which
# stay on the human's, and what the call log records. A read routed wrong fails an agent's
# command; a write routed to the App would post as the bot. The real gh, curl and the API are stubs.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WRAP="$BATS_TEST_DIRNAME/../../.local/bin/gh"
  GHAPP="$BATS_TEST_DIRNAME/../../.local/bin/gh-app"
  STUB="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$STUB"
  # The real gh: records the token it was given and its args, reads stdin when told to, exits $REAL_RC.
  cat > "$STUB/real-gh" <<'SH'
#!/usr/bin/env bash
printf '%s|%s\n' "${GH_TOKEN:-none}" "$*" >> "$BATS_TEST_TMPDIR/real.log"
case "$*" in *--body-file\ -*) cat >> "$BATS_TEST_TMPDIR/stdin.log" ;; esac
# rate_limit, whose core count is not the one reads spend: the file `spent`, the earliest reset of a small bucket at 0.
case "$*" in 'api rate_limit'*) [ -f "$BATS_TEST_TMPDIR/spent" ] && cat "$BATS_TEST_TMPDIR/spent"; exit 0 ;; esac
# A budget probe: the headers of a read that spends the bucket, from a file "<left> <reset>": `rate` for the user's
# core, served-<bucket> for the App's core and for GraphQL. gh exits 1 on a refusal, a 404 and a 304 alike.
served() { # <file> <bucket>
  [ ! -f "$BATS_TEST_TMPDIR/$1" ] || { read -r left reset < "$BATS_TEST_TMPDIR/$1"
    printf 'HTTP/2.0 403 Forbidden\r\nX-Ratelimit-Limit: 5000\r\nX-Ratelimit-Remaining: %s\r\nX-Ratelimit-Reset: %s\r\nX-Ratelimit-Resource: %s\r\n\r\n{}' "$left" "$reset" "$2"; }
  exit 1
}
case "$*" in
  'api -i repos/octocat/'*) served rate core ;;
  'api -i repos/acme/x') served served-core core ;;
  'api -i graphql -f query={rateLimit{remaining}}') served served-graphql graphql ;;
esac
# RATE=<n>: the first n reads fail on a rate limit (RATE_ERR replaces the message), on any token.
if [ -n "${RATE:-}" ] && [ "$(grep -vc "$PROBES" "$BATS_TEST_TMPDIR/real.log")" -le "$RATE" ]; then
  echo "${RATE_ERR:-GraphQL: API rate limit already exceeded for user ID 1.}" >&2; exit 1
fi
# FAIL5=<n>: the first n calls fail like a GitHub 5xx, body on stdout and status on stderr
# (FAIL5_ERR replaces that stderr line).
if [ -n "${FAIL5:-}" ] && [ "$(grep -vc "$PROBES" "$BATS_TEST_TMPDIR/real.log")" -le "$FAIL5" ]; then
  echo '{"message":"Server Error"}'; echo "${FAIL5_ERR:-gh: Server Error (HTTP ${FAIL5_CODE:-504})}" >&2; exit 1
fi
# A refusal: `gh api` prints the error body on stdout, unterminated, and the status on stderr.
if [ -n "${DENY:-}" ] && [ "${GH_TOKEN:-}" = tok-acme ]; then
  [ "$1" != api ] || printf '{"message":"%s"}' "$DENY"
  echo "HTTP 401: $DENY" >&2; exit 1
fi
[ -z "${REAL_OUT:-}" ] || echo "$REAL_OUT"
exit "${REAL_RC:-0}"
SH
  # gh-app: acme has an installation, broken fails to mint, anyone else has none; the login ignores case.
  cat > "$STUB/gh-app" <<'SH'
#!/usr/bin/env bash
echo "${XDG_CACHE_HOME:-}" >> "$BATS_TEST_TMPDIR/app-cache"
case "${2,,}" in acme) echo tok-acme ;; broken) echo 'gh-app: minting failed' >&2; exit 1 ;; *) exit 2 ;; esac
SH
  # The suite's throwaway HOME (helpers/suite_home.bash) as the account's home, so the wrapper's
  # sandboxed-HOME refusal lets it reach the stub real-gh above.
  printf '#!/usr/bin/env bash\necho "u:x:1000:1000::%s:/bin/bash"\n' "$HOME" > "$STUB/getent"
  chmod +x "$STUB/real-gh" "$STUB/gh-app" "$STUB/getent"
  export PATH="$STUB:$PATH" GH_REAL="$STUB/real-gh" GH_CALLS_DIR="$BATS_TEST_TMPDIR/calls" BATS_TEST_TMPDIR
  unset GH_TOKEN GITHUB_TOKEN GH_REPO GH_WRAPPED AGENT_QUEUE_ITEM GH_BUDGET_RESERVE
  export GH_RETRY_BASE_S=0 # a retry's backoff is a real sleep; the tests check the count, not the wait
  # The reserve programs the tests name, so a suite run under a real one (a night lane) still sees its waits.
  export GH_RESERVE_CALLERS="gh-run-wait night.sh agent-land"
  # The budget probes' rows of real.log, which are not reads.
  export PROBES='^[^|]*|api \(rate_limit\|-i repos/acme/x$\|-i repos/octocat/\|-i graphql\)'
  cd "$BATS_TEST_TMPDIR"
}

token() { tail -n 1 "$BATS_TEST_TMPDIR/real.log" | cut -d'|' -f1; }
bucket() { tail -n 1 "$GH_CALLS_DIR"/*.tsv | cut -f2; }

@test "a run read with -R goes out on the owner's App token, args untouched, logged as app" {
  run "$WRAP" run view 5 -R acme/x --json status
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'tok-acme|run view 5 -R acme/x --json status'
  assert_equal "$(bucket)" app:acme
}

@test "writes, @me and the text views stay on the human's token" {
  for args in 'pr create -R acme/x --title t' 'pr merge 5 -R acme/x --squash' \
    'pr list --author @me -R acme/x --json number' 'pr view 5 -R acme/x' 'issue view 3 -R acme/x' \
    'search prs --owner acme' 'repo clone acme/x' 'pr checks 5 -R acme/x --watch'; do
    # shellcheck disable=SC2086
    "$WRAP" $args
    assert_equal "$(token)" none
    assert_equal "$(bucket)" user
  done
}

@test "gh api: a GET under repos/<owner>/ is routed; a write, graphql, rate_limit or user path is not" {
  "$WRAP" api repos/acme/x/actions/runs --paginate -q '.total_count'
  assert_equal "$(token)" tok-acme
  "$WRAP" api /repos/acme/x/pulls/5/files
  assert_equal "$(token)" tok-acme
  "$WRAP" api -X GET repos/acme/x/issues -f state=open
  assert_equal "$(token)" tok-acme
  for args in '-X POST repos/acme/x/issues' 'repos/acme/x/issues -f title=t' '--method=PATCH repos/acme/x' \
    'graphql -f query=q' 'rate_limit' 'user' 'orgs/acme/members' '--hostname ghe.example.com repos/acme/x'; do
    # shellcheck disable=SC2086
    "$WRAP" api $args
    assert_equal "$(token)" none
  done
}

@test "a GH_HOST other than github.com is never routed" {
  GH_HOST=ghe.example.com "$WRAP" run view 5 -R acme/x
  assert_equal "$(token)" none
}

@test "a read the App's token is refused for reruns on the user and is logged as app-denied; other errors show once" {
  DENY='Bad credentials' run "$WRAP" run view 5 -R acme/x
  assert_success
  assert_equal "$(tail -n 2 "$BATS_TEST_TMPDIR/real.log" | cut -d'|' -f1 | paste -sd,)" tok-acme,none
  assert_equal "$(bucket)" user:app-denied
  refute_output --partial 'Bad credentials'
  REAL_RC=1 run "$WRAP" run view 6 -R acme/x
  assert_failure 1
  assert_equal "$(grep -c 'run view 6' "$BATS_TEST_TMPDIR/real.log")" 1
  assert_equal "$(bucket)" app:acme
}

@test "an api read the App is refused prints only the user's answer, not the refusal's body (ar-4139)" {
  DENY='Resource not accessible by integration' REAL_OUT=1 run --separate-stderr "$WRAP" api repos/acme/x/actions/secrets -q length
  assert_success
  assert_output 1
  assert_equal "$(bucket)" user:app-denied
  REAL_OUT=2 run --separate-stderr "$WRAP" api repos/acme/x/actions/secrets -q length
  assert_output 2
  assert_equal "$(bucket)" app:acme
  REAL_RC=1 REAL_OUT='{"message":"Not Found"}' run --separate-stderr "$WRAP" api repos/acme/x/nope
  assert_failure 1
  assert_output '{"message":"Not Found"}'
  mkdir "$BATS_TEST_TMPDIR/t"
  TMPDIR="$BATS_TEST_TMPDIR/t" DENY=x "$WRAP" api repos/acme/x/runners >/dev/null
  assert_equal "$(ls -A "$BATS_TEST_TMPDIR/t")" ""
}

@test "a runner read goes on the user's token at once, never the App that is denied it (hc-2568)" {
  DENY='Resource not accessible by integration' REAL_OUT=1 run --separate-stderr "$WRAP" api 'repos/acme/x/actions/runners?name=m' -q length
  assert_success
  assert_output 1
  assert_equal "$(bucket)" user
}

@test "the log blanks bodies, fields and headers, keeps only the subcommand of secret, and is yours only" {
  "$WRAP" secret set TOKEN --body s3cr3t -R acme/x
  "$WRAP" api -X POST repos/acme/x/issues -f title=hunter2 -Fbody=x -H 'Authorization: token y' --raw-field=k=v
  "$WRAP" pr create -R acme/x -b 'the body' --title t
  run cut -f6 "$GH_CALLS_DIR/$(date +%F).tsv"
  assert_output $'secret set\napi -X POST repos/acme/x/issues -f _ -F_ -H _ --raw-field=_\npr create -R acme/x -b _ --title t'
  assert_equal "$(stat -c %a "$GH_CALLS_DIR/$(date +%F).tsv")" 600
}

@test "gh api {owner} placeholders take GH_REPO's owner, as gh fills them" {
  GH_REPO=acme/x "$WRAP" api 'repos/{owner}/{repo}/actions/runs'
  assert_equal "$(token)" tok-acme
}

@test "with no -R the directory's lone GitHub origin names the owner; a second GitHub remote or a set-default does not" {
  git init -q repo && cd repo
  git remote add origin git@github.com:acme/x.git
  "$WRAP" run list --limit 3
  assert_equal "$(token)" tok-acme
  git remote add upstream https://github.com/other/x.git
  "$WRAP" run list --limit 3
  assert_equal "$(token)" none
  git remote remove upstream
  git config remote.origin.gh-resolved base
  "$WRAP" run list --limit 3
  assert_equal "$(token)" none
}

@test "a PR URL names its repo over the directory's origin" {
  git init -q repo && cd repo
  git remote add origin git@github.com:other/x.git
  "$WRAP" pr view https://github.com/acme/x/pull/5 --json state
  assert_equal "$(token)" tok-acme
}

@test "an owner with no installation stays on the user; a failed mint is logged as user:app-error" {
  "$WRAP" run view 5 -R nobody/x
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user
  "$WRAP" run view 5 -R broken/x
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user:app-error
}

@test "a caller's own GH_TOKEN wins and is logged as env" {
  GH_TOKEN=mine "$WRAP" run view 5 -R acme/x
  assert_equal "$(token)" mine
  assert_equal "$(bucket)" env
}

@test "the exit code and stdin pass through; the log row carries rc, caller script and item" {
  printf '#!/usr/bin/env bash\n"%s" pr edit 5 -R acme/x --body-file -\n' "$WRAP" > "$BATS_TEST_TMPDIR/land-thing"
  chmod +x "$BATS_TEST_TMPDIR/land-thing"
  REAL_RC=3 AGENT_QUEUE_ITEM=ship run bash -c "echo body | '$BATS_TEST_TMPDIR/land-thing'"
  assert_failure 3
  assert_equal "$(cat "$BATS_TEST_TMPDIR/stdin.log")" body
  run cut -f2- "$GH_CALLS_DIR/$(date +%F).tsv"
  assert_output $'user\t3\tland-thing\tship\tpr edit 5 -R acme/x --body-file -\t-'
}

@test "with GH_REAL unset it runs the next gh on PATH, skipping itself" {
  unset GH_REAL
  mkdir -p "$BATS_TEST_TMPDIR/wrap" "$BATS_TEST_TMPDIR/real"
  ln -s "$WRAP" "$BATS_TEST_TMPDIR/wrap/gh"
  cp "$STUB/real-gh" "$BATS_TEST_TMPDIR/real/gh"
  PATH="$BATS_TEST_TMPDIR/wrap:$BATS_TEST_TMPDIR/real:$PATH" run gh run view 5 -R acme/x
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'tok-acme|run view 5 -R acme/x'
  # A PATH with no gh on it but the wrapper: only the tools it needs to get that far, so the skip is
  # what is tested, not a missing grep.
  local t tools="$BATS_TEST_TMPDIR/tools"
  mkdir -p "$tools"
  for t in id getent; do ln -s "$(command -v "$t")" "$tools/$t"; done
  PATH="$BATS_TEST_TMPDIR/wrap:$tools" run -127 "$BATS_TEST_TMPDIR/wrap/gh" --version
  assert_output --partial 'no gh on PATH besides this wrapper'
  # A second copy of the wrapper (a worktree's .local/bin ahead of ~/.local/bin) is skipped too, so neither
  # execs the other forever (ar-4949); `timeout` turns that loop into a failure here.
  local to; to=$(command -v timeout)
  mkdir -p "$BATS_TEST_TMPDIR/copy"
  cp "$WRAP" "$BATS_TEST_TMPDIR/copy/gh"
  : >"$BATS_TEST_TMPDIR/real.log"
  PATH="$BATS_TEST_TMPDIR/copy:$BATS_TEST_TMPDIR/wrap:$BATS_TEST_TMPDIR/real:$PATH" run "$to" 10 gh run view 6 -R acme/x
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'tok-acme|run view 6 -R acme/x'
  # NEGATIVE CONTROL: the two copies with no real gh after them find none rather than running each other
  PATH="$BATS_TEST_TMPDIR/copy:$BATS_TEST_TMPDIR/wrap:$tools" run -127 "$to" 10 "$BATS_TEST_TMPDIR/copy/gh" --version
  assert_output --partial 'no gh on PATH besides this wrapper'
  # An older copy, already past its own check, hands GH_REAL this one with GH_WRAPPED set: refused, not exec'd
  GH_WRAPPED=1 GH_REAL="$BATS_TEST_TMPDIR/copy/gh" run -127 "$to" 10 "$WRAP" --version
  assert_output --partial "GH_REAL ($BATS_TEST_TMPDIR/copy/gh) is a copy of this wrapper"
  # ... while a real GH_REAL under GH_WRAPPED still runs
  GH_WRAPPED=1 GH_REAL="$BATS_TEST_TMPDIR/real/gh" run "$to" 10 "$WRAP" run view 7 -R acme/x
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'none|run view 7 -R acme/x'
  # A bash copy from before the port (line 2 opens "# gh - the fleet's gh:") is a wrapper too, never the real gh
  mkdir -p "$BATS_TEST_TMPDIR/old"
  printf '#!/usr/bin/env bash\n# gh - the fleet'"'"'s gh: a copy from before the port\nexit 9\n' >"$BATS_TEST_TMPDIR/old/gh"
  chmod +x "$BATS_TEST_TMPDIR/old/gh"
  PATH="$BATS_TEST_TMPDIR/old:$BATS_TEST_TMPDIR/real:$PATH" run "$to" 10 "$WRAP" run view 8 -R acme/x
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'tok-acme|run view 8 -R acme/x'
}

# gh-app against a stub curl: the JWT is signed with a throwaway key, and the stub answers by URL.
app_setup() {
  openssl genrsa -out "$BATS_TEST_TMPDIR/key.pem" 2048 2>/dev/null
  printf 'GH_APP_ID=123\nGH_APP_KEY_FILE=%s\n' "$BATS_TEST_TMPDIR/key.pem" > "$BATS_TEST_TMPDIR/fleet.env"
  export GH_APP_CONFIG="$BATS_TEST_TMPDIR/fleet.env" GH_APP_CACHE="$BATS_TEST_TMPDIR/cache" GH_APP_API=https://api.test
  cat > "$STUB/curl" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/curl.log"
cat >> "$BATS_TEST_TMPDIR/curl.stdin"
case "${@: -1}" in
  */app/installations\?*) echo '[{"id":7,"account":{"login":"Acme"}},{"id":8,"account":{"login":"picky"}}]' ;;
  */installations/7/access_tokens) echo '{"token":"ghs_one","repository_selection":"all"}' ;;
  */installations/8/access_tokens) echo '{"token":"ghs_two","repository_selection":"selected"}' ;;
  */rate_limit) echo '{"resources":{"core":{"limit":5000,"remaining":4362}}}' ;;
  */repos/acme/x) printf 'HTTP/2 404\r\nx-ratelimit-limit: 5000\r\nx-ratelimit-remaining: 1392\r\nx-ratelimit-reset: 1798781198\r\nx-ratelimit-resource: core\r\n\r\n{}' ;;
  *) exit 22 ;;
esac
SH
  chmod +x "$STUB/curl"
  rm -f "$STUB/gh-app"
}

@test "gh-app: no config is off (exit 2) and calls nothing" {
  GH_APP_CONFIG=/nonexistent run "$GHAPP" token acme
  assert_failure 2
  [ ! -f "$BATS_TEST_TMPDIR/curl.log" ]
}

@test "gh-app: mints once per owner and reuses the cached token; the JWT never reaches argv" {
  app_setup
  run "$GHAPP" token ACME
  assert_success
  assert_output ghs_one
  run "$GHAPP" token acme
  assert_output ghs_one
  assert_equal "$(grep -c access_tokens "$BATS_TEST_TMPDIR/curl.log")" 1
  refute grep -q Bearer "$BATS_TEST_TMPDIR/curl.log"
  grep -q '^header = "Authorization: Bearer ey' "$BATS_TEST_TMPDIR/curl.stdin"
  # the JWT names the App and is signed by its key
  jwt=$(grep -m1 -o 'Bearer [^"]*' "$BATS_TEST_TMPDIR/curl.stdin" | cut -d' ' -f2)
  body=$(cut -d. -f2 <<<"$jwt" | tr -- '-_' '+/')
  while [ $(( ${#body} % 4 )) -ne 0 ]; do body="$body="; done
  assert_equal "$(base64 -d <<<"$body" | jq -r .iss)" 123
}

@test "gh-app: an owner with no installation or a selected-repos one exits 2; a failed mint exits 1" {
  app_setup
  run "$GHAPP" token nobody
  assert_failure 2
  run "$GHAPP" token picky
  assert_failure 2
  assert_output --partial 'selected repos only'
  rm -rf "$GH_APP_CACHE"
  cp "$STUB/curl" "$BATS_TEST_TMPDIR/good-curl"
  printf '#!/bin/sh\nexit 22\n' > "$STUB/curl"
  run "$GHAPP" token acme
  assert_failure 1
  # inside the backoff a token call fails at once, without curl; status clears it
  cp "$BATS_TEST_TMPDIR/good-curl" "$STUB/curl"
  : > "$BATS_TEST_TMPDIR/curl.log"
  run "$GHAPP" token acme
  assert_failure 1
  assert_output --partial 'gh-app status retries now'
  [ ! -s "$BATS_TEST_TMPDIR/curl.log" ]
  run "$GHAPP" status
  run "$GHAPP" token acme
  assert_success
  assert_output ghs_one
}

@test "gh-app status: an installation's calls left are a repo read's headers, not rate_limit's count (ar-13294)" {
  app_setup
  run "$GHAPP" status
  assert_success
  assert_output --partial 'acme (installation 7): 1392/5000 REST calls left'
  refute grep -q 'rate_limit$' "$BATS_TEST_TMPDIR/curl.log"
}

@test "the wrapper and the real gh-app together: a routed read carries the minted token" {
  app_setup
  ln -s "$GHAPP" "$STUB/gh-app"
  "$WRAP" run view 5 -R acme/x
  assert_equal "$(token)" ghs_one
  assert_equal "$(bucket)" app:acme
}

@test "a sandboxed HOME never reaches GitHub, so a test that forgot its gh stub acts on nothing (ar-1892)" {
  mkdir -p "$BATS_TEST_TMPDIR/home"
  HOME="$BATS_TEST_TMPDIR/home" run "$WRAP" workflow run hd.yml -R acme/x
  assert_failure 3
  assert_output --partial "a sandboxed caller never reaches GitHub"
  [ ! -e "$BATS_TEST_TMPDIR/real.log" ]
  # NEGATIVE CONTROL: the account's own home reaches the real gh
  HOME="$(getent passwd "$(id -un)" | cut -d: -f6)" run "$WRAP" workflow run hd.yml -R acme/x
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/real.log")" 'none|workflow run hd.yml -R acme/x'
}

# The shared budget: under the reserve a read waits unless a gate, a merge or the night is above it.
# Each case runs the wrapper from a script named like the real one, stdin off any terminal.
as_caller() { # <script name> <gh args...>
  local name="$1"; shift
  printf '#!/usr/bin/env bash\n"%s" "$@"\n' "$WRAP" > "$BATS_TEST_TMPDIR/$name"
  chmod +x "$BATS_TEST_TMPDIR/$name"
  bash "$BATS_TEST_TMPDIR/$name" "$@" </dev/null
}
calls() { { grep -vc "$PROBES" "$BATS_TEST_TMPDIR/real.log" || true; } 2>/dev/null; }

@test "budget: under the reserve a read from a caller no list names waits, logged as deferred, and never reaches gh" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run -75 as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_output --partial 'ci-cost.py waits for the reset'
  assert_equal "$(calls)" 0
  assert_equal "$(bucket)" user:deferred
  # NEGATIVE CONTROL: the same read from a reserve caller spends it
  run as_caller gh-run-wait run download 5 -R other/x --pattern 'phase-times-*'
  assert_success
  assert_equal "$(calls)" 1
}

# 2026-12-31 21:20 PST: rate_limit said 4362 calls left, a repo read's own headers 1392 (ar-13294).
@test "budget: the reserve guards what a repo read's headers say is left, never what rate_limit says" {
  echo "1392 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  echo 4362 > "$BATS_TEST_TMPDIR/spent"
  GH_BUDGET_RESERVE=1500 run -75 as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_output --partial '1392 REST calls left, under the 1500 kept'
  run grep -c 'rate_limit' "$BATS_TEST_TMPDIR/real.log"
  assert_output 0
  # NEGATIVE CONTROL: a reserve under it lets the same read through
  GH_BUDGET_RESERVE=1300 run as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_success
}

@test "budget: the reserve is lib/gh-budget.sh's, GH_BUDGET_RESERVE wins, and one not a number defers nothing and says so" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  # the lib's 1000 holds when the env names none: 40 calls left is under it
  run -75 as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_output --partial 'under the 1000 kept'
  # the env wins: 10 puts 40 above the reserve, so the read goes through
  GH_BUDGET_RESERVE=10 run as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_success
  GH_BUDGET_RESERVE=100 run -75 as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_output --partial 'under the 100 kept'
  # not a number: no read waits, and stderr says why
  GH_BUDGET_RESERVE=lots run --separate-stderr as_caller ci-cost.py run download 5 -R other/x --pattern 'phase-times-*'
  assert_success
  [[ "$stderr" == *"GH_BUDGET_RESERVE is not a whole number"* ]] || fail "$stderr"
}

@test "budget: a reserve program anywhere above the read counts, through timeout, bash -c and bash -o" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  printf '#!/usr/bin/env bash\ntimeout 10 bash -c '\''"$0" run view 5 -R other/x --json status; :'\'' "%s"\n' "$WRAP" \
    > "$BATS_TEST_TMPDIR/night.sh"
  run bash -o pipefail "$BATS_TEST_TMPDIR/night.sh" </dev/null
  assert_success
  assert_equal "$(calls)" 1
  assert_equal "$(bucket)" user
  # NEGATIVE CONTROL: the same chain under a script no list names waits
  cp "$BATS_TEST_TMPDIR/night.sh" "$BATS_TEST_TMPDIR/ci-cost.sh"
  run bash -o pipefail "$BATS_TEST_TMPDIR/ci-cost.sh" </dev/null
  assert_equal "$(calls)" 1
  assert_equal "$(bucket)" user:deferred
}

granted() { tail -n 1 "$GH_CALLS_DIR"/*.tsv | cut -f7; }
parent() { tail -n 1 "$GH_CALLS_DIR"/*.tsv | cut -f4; }

@test "budget: a read the reserve lets through logs the ancestor that granted it, its parent column unchanged" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  printf '#!/usr/bin/env bash\ntimeout 10 bash -c '\''"$0" run view 5 -R other/x --json status; :'\'' "%s"\n' "$WRAP" \
    > "$BATS_TEST_TMPDIR/agent-land"
  run bash "$BATS_TEST_TMPDIR/agent-land" </dev/null
  assert_success
  assert_equal "$(bucket)" user
  assert_equal "$(granted)" agent-land
  assert_equal "$(parent)" bash
  # NEGATIVE CONTROL: the same chain under a script no list names logs a wait, with no granter
  cp "$BATS_TEST_TMPDIR/agent-land" "$BATS_TEST_TMPDIR/ci-cost.sh"
  run bash "$BATS_TEST_TMPDIR/ci-cost.sh" </dev/null
  assert_equal "$(bucket)" user:deferred
  assert_equal "$(granted)" -
}

@test "budget: a deferred read and a read above the reserve both log - as the granting ancestor" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run -75 as_caller ci-cost.py run view 5 -R other/x --json status
  assert_equal "$(bucket)" user:deferred
  assert_equal "$(granted)" -
  echo "4000 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  rm -f "$GH_CALLS_DIR/budget" # the shared reading would hold the old 40 for 30 s
  run as_caller agent-land run view 5 -R other/x --json status
  assert_success
  assert_equal "$(bucket)" user
  assert_equal "$(granted)" -
}

@test "budget: the human at a terminal never waits" {
  command -v script >/dev/null || skip "no script(1) to give the read a terminal"
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  script -qec "$WRAP run view 5 -R other/x --json status" /dev/null
  assert_equal "$(calls)" 1
  assert_equal "$(bucket)" user
  # NEGATIVE CONTROL: the same command with no terminal waits
  run -75 "$WRAP" run view 5 -R other/x --json status </dev/null
  assert_equal "$(bucket)" user:deferred
  # and so does a loop in a pane, which has the terminal on stdin but reads gh through a pipe
  script -qec "$WRAP run view 5 -R other/x --json status | cat" /dev/null
  assert_equal "$(calls)" 1
  assert_equal "$(bucket)" user:deferred
}

@test "budget: above the reserve, or once the reset has passed, the same read goes through" {
  echo "4000 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run as_caller ci-failures.py api repos/other/x/actions/runs/5
  assert_success
  assert_equal "$(calls)" 1
  rm -f "$GH_CALLS_DIR/budget"
  echo "40 $(( $(date +%s) - 5 ))" > "$BATS_TEST_TMPDIR/rate"
  run as_caller fleet-sessions repo view --json defaultBranchRef
  assert_success
}

@test "budget: writes, graphql, the reserve programs and the rate_limit probe never wait, however low the budget" {
  echo "0 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run as_caller schedules-sync pr merge 5 -R other/x --squash
  assert_success
  run as_caller schedules-sync api -X POST repos/other/x/issues -f title=t
  assert_success
  run as_caller schedules-sync api graphql -f query=q
  assert_success
  run as_caller schedules-sync api rate_limit
  assert_success
  run as_caller schedules-sync api -H 'Accept: application/json' rate_limit
  assert_success
  run as_caller gh-run-wait run view 5 -R other/x --json status
  assert_success
  run as_caller agent-land pr checks 5 -R other/x
  assert_success
}

@test "budget: one reading is shared, renewed only when older than GH_BUDGET_STALE_S, and an unreadable one never blocks" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run -75 as_caller fleet-assess run list -R other/x
  echo "4000 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run -75 as_caller fleet-assess run list -R other/x      # the reading is still fresh: no second probe
  GH_BUDGET_STALE_S=0 run as_caller fleet-assess run list -R other/x
  assert_success
  rm -f "$GH_CALLS_DIR/budget" "$BATS_TEST_TMPDIR/rate"  # the probe prints nothing: unknown, so let it through
  run as_caller fleet-assess run list -R other/x
  assert_success
  assert_equal "$(cut -d' ' -f1,2 "$GH_CALLS_DIR/budget")" '- -'
}

@test "budget: a call on the App's token spends another budget and is never deferred" {
  echo "0 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run as_caller schedules-sync run view 5 -R acme/x --json status
  assert_success
}

@test "budget: a conditional read (api -i) waits like any other; a process that loses the renewal lock uses the old reading" {
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  run -75 as_caller schedules-sync api -i repos/other/x/actions/runs/5
  mkdir -p "$GH_CALLS_DIR"
  echo "40 $(( $(date +%s) + 1800 )) 1 5000" > "$GH_CALLS_DIR/budget" # stale
  exec 8>"$GH_CALLS_DIR/budget.lock"; flock -n 8                    # another process holds the renewal
  run -75 as_caller schedules-sync api repos/other/x/pulls/5
  exec 8>&-
}

# ar-4701: a lone 5xx on a read must not fail the caller (schedules-sync.service failed 3 times on a 504).

@test "retry: a read that fails with a 5xx once is run again and answers once, on both tokens" {
  FAIL5=1 REAL_OUT=ok run --separate-stderr "$WRAP" api repos/acme/x/pulls
  assert_success
  assert_output ok
  assert_equal "$(calls)" 2
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=1 REAL_OUT=ok run --separate-stderr "$WRAP" pr list -R other/x --json number
  assert_success
  assert_output ok
  assert_equal "$(calls)" 2
}

# ar-4283: gh reports an empty or cut-off reply with no status; day-log's annotations read failed on one.
@test "retry: a read whose reply gh could not parse is run again; a 404 is not" {
  FAIL5=1 FAIL5_ERR='unexpected end of JSON input' REAL_OUT=ok run --separate-stderr "$WRAP" api repos/other/x/check-runs/9/annotations
  assert_success
  assert_output ok
  assert_equal "$(calls)" 2
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=99 FAIL5_ERR='unexpected end of JSON input' GH_RETRY_TRIES=2 run --separate-stderr "$WRAP" api repos/other/x/check-runs/9/annotations
  assert_failure 1
  assert_equal "$(calls)" 2
  [[ "$stderr" == *"still failing after 2 runs (a 5xx, a network error or an unparseable reply)"* ]]
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=99 FAIL5_ERR='gh: Not Found (HTTP 404)' run --separate-stderr "$WRAP" api repos/other/x/check-runs/9/annotations
  assert_failure 1
  assert_equal "$(calls)" 1
  [[ "$stderr" != *"still failing"* ]]
}

# ar-8614: a tag list that never got a reply failed a release-window pass with no cause named.
@test "retry: a read that never got a reply (a timeout, a reset, a failed DNS lookup) is run again" {
  for e in 'Get "https://api.github.com/repos/other/x/git/matching-refs/tags/v1": dial tcp 140.82.112.6:443: i/o timeout' \
    'Post "https://api.github.com/graphql": read tcp 10.0.0.2:5000->140.82.112.6:443: read: connection reset by peer' \
    'error connecting to api.github.com' 'gh: Get "https://api.github.com/repos/other/x": net/http: TLS handshake timeout'; do
    : > "$BATS_TEST_TMPDIR/real.log"
    FAIL5=1 FAIL5_ERR="$e" REAL_OUT=ok run --separate-stderr "$WRAP" api repos/other/x/git/matching-refs/tags/v1
    assert_success
    assert_output ok
    assert_equal "$(calls)" 2
  done
  # NEGATIVE CONTROL: a certificate error is not transient, and a write is never run again.
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=1 FAIL5_ERR='Get "https://api.github.com/repos/other/x": tls: failed to verify certificate: x509: certificate signed by unknown authority' \
    run "$WRAP" api repos/other/x
  assert_failure 1
  assert_equal "$(calls)" 1
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=1 FAIL5_ERR='error connecting to api.github.com' run "$WRAP" api -X POST repos/other/x/issues
  assert_equal "$(calls)" 1
}

@test "retry: it is bounded by GH_RETRY_TRIES and then fails with gh's own status, body and message once" {
  FAIL5=99 GH_RETRY_TRIES=3 run --separate-stderr "$WRAP" api repos/other/x/pulls
  assert_failure 1
  assert_equal "$(calls)" 3
  assert_output '{"message":"Server Error"}'
  [[ "$stderr" == *"Server Error (HTTP 504)"* ]]
  FAIL5=99 GH_RETRY_TRIES=1 run "$WRAP" api repos/other/x/pulls
  assert_equal "$(calls)" 4
}

@test "retry: a write, a 4xx and a --watch are never run again" {
  FAIL5=99 run "$WRAP" pr merge 5 -R other/x --squash
  assert_equal "$(calls)" 1
  FAIL5=99 run "$WRAP" api -X POST repos/other/x/issues
  assert_equal "$(calls)" 2
  FAIL5=99 FAIL5_CODE=404 run "$WRAP" api repos/other/x/pulls/9
  assert_equal "$(calls)" 3
  FAIL5=99 run "$WRAP" pr checks 5 -R other/x --watch
  assert_equal "$(calls)" 4
}

@test "retry: a read on a terminal, a download and a --log read are never run again" {
  FAIL5=99 run script -qec "$WRAP api repos/other/x/pulls" /dev/null
  assert_equal "$(calls)" 1
  FAIL5=99 run script -qec "$WRAP api repos/acme/x/pulls" /dev/null # routed: gh's stdout is a file there
  assert_equal "$(calls)" 2
  FAIL5=99 run "$WRAP" run download 9 -R other/x
  assert_equal "$(calls)" 3
  FAIL5=99 run "$WRAP" run view 9 -R other/x --log
  assert_equal "$(calls)" 4
}

@test "retry: a recovered read prints nothing extra on stderr, a failed one says it gave up" {
  FAIL5=1 REAL_OUT=ok run --separate-stderr "$WRAP" api repos/other/x/pulls
  assert_equal "$stderr" ""
  : > "$BATS_TEST_TMPDIR/real.log"
  FAIL5=99 GH_RETRY_TRIES=2 run --separate-stderr "$WRAP" api repos/other/x/pulls
  [[ "$stderr" == *"still failing after 2 runs"* ]]
}

@test "retry: a routed read is rerun on the same App token and stays logged as app" {
  FAIL5=1 run "$WRAP" run view 5 -R acme/x --json status
  assert_success
  assert_equal "$(calls)" 2
  assert_equal "$(token)" tok-acme
  assert_equal "$(bucket)" app:acme
}

@test "retry: a failed read leaves no temp directory behind" {
  export TMPDIR="$BATS_TEST_TMPDIR/tmp"
  mkdir -p "$TMPDIR"
  FAIL5=99 run "$WRAP" api repos/acme/x/pulls
  assert_equal "$(ls "$TMPDIR" | wc -l)" 0
}

# ar-6683: split gate's `gh search prs` failed 20 agent-land runs on a spent GraphQL budget (2026-11-27).
# sleep is a stub (GH_SLEEP) that logs its seconds, so each wait is checked without being slept.
rate_setup() {
  printf '#!/usr/bin/env bash\necho "$1" >> "$BATS_TEST_TMPDIR/slept"\n' > "$STUB/sleep"
  chmod +x "$STUB/sleep"
  export GH_SLEEP="$STUB/sleep"
  export GH_RATE_JITTER_S=0
}
slept() { paste -sd' ' "$BATS_TEST_TMPDIR/slept" 2>/dev/null; }

@test "rate: a GraphQL limit under a reserve caller waits for the graphql reset, then answers once" {
  rate_setup
  echo "3 $(( $(date +%s) + 120 ))" > "$BATS_TEST_TMPDIR/served-graphql"
  RATE=1 REAL_OUT=ok run --separate-stderr as_caller agent-land search prs --owner other --state open --json number -- 'Item: ar-1'
  assert_success
  assert_output ok
  assert_equal "$stderr" ""
  assert_equal "$(calls)" 2
  [ "$(slept)" -ge 118 ]
  [ "$(slept)" -le 121 ]
  refute grep -q 'rate_limit' "$BATS_TEST_TMPDIR/real.log"
  # GH_RETRY_TRIES=1 turns off the 5xx retry only, never this wait.
  : > "$BATS_TEST_TMPDIR/real.log"
  GH_RETRY_TRIES=1 RATE=1 REAL_OUT=ok run as_caller agent-land search prs --owner other -- x
  assert_success
  assert_equal "$(calls)" 2
}

@test "rate: a REST limit waits for core's reset by a repo read's headers, or an earlier one of a small bucket at 0" {
  rate_setup
  rest() {
    : > "$BATS_TEST_TMPDIR/real.log"; rm -f "$BATS_TEST_TMPDIR/slept"
    RATE=1 RATE_ERR='HTTP 403: API rate limit exceeded for user ID 1.' REAL_OUT=ok run as_caller agent-land api repos/other/x/pulls
  }
  # core is spent by its own headers, while rate_limit shows no bucket at 0
  echo "0 $(( $(date +%s) + 300 ))" > "$BATS_TEST_TMPDIR/rate"
  echo 0 > "$BATS_TEST_TMPDIR/spent"
  rest
  assert_success
  [ "$(slept)" -ge 290 ]
  [ "$(slept)" -le 301 ]
  # a small bucket (search), which no repo read shows, resets sooner
  echo $(( $(date +%s) + 60 )) > "$BATS_TEST_TMPDIR/spent"
  rest
  assert_success
  [ "$(slept)" -ge 50 ]
  [ "$(slept)" -le 61 ]
  # NEGATIVE CONTROL: with neither readable there is no reset to wait for
  rm "$BATS_TEST_TMPDIR/rate" "$BATS_TEST_TMPDIR/spent"
  rest
  assert_failure 1
  assert_output --partial 'GitHub gave no reset to wait for'
  assert_equal "$(slept)" ""
}

@test "rate: a spent budget fails at once for a caller no reserve list names, and past GH_RATE_WAIT_CAP_S" {
  rate_setup
  echo "3 $(( $(date +%s) + 120 ))" > "$BATS_TEST_TMPDIR/served-graphql"
  RATE=99 run --separate-stderr as_caller fleet-bench search prs --owner other -- x
  assert_failure 1
  assert_equal "$(calls)" 1
  [[ "$stderr" == *"only GH_RESERVE_CALLERS wait for the reset"* ]]
  : > "$BATS_TEST_TMPDIR/real.log"
  GH_RATE_WAIT_CAP_S=60 RATE=99 run --separate-stderr as_caller agent-land search prs --owner other -- x
  assert_failure 1
  assert_equal "$(calls)" 1
  [[ "$stderr" == *"past the 60s GH_RATE_WAIT_CAP_S"* ]]
  assert_equal "$(slept)" ""
  # NEGATIVE CONTROL: the same read inside the cap waits and goes through
  RATE=1 REAL_OUT=ok run as_caller agent-land search prs --owner other -- x
  assert_success
}

# 2026-12-31 23:37: a deploy step's read of the repo's runners, which the App is denied, hit the user's spent
# budget with an hour's deadline set and failed the whole step (hc-2643).
@test "rate: before GH_APP_WAIT_UNTIL any caller's read on the user's spent budget waits for the reset; past it, it fails" {
  rate_setup
  local now; now=$(date +%s)
  echo $((now + 120)) > "$BATS_TEST_TMPDIR/spent"
  GH_APP_WAIT_UNTIL=$((now + 600)) RATE=1 RATE_ERR='HTTP 403: API rate limit exceeded for user ID 1.' REAL_OUT=ok \
    run --separate-stderr as_caller AnsiballZ_command.py api 'repos/other/x/actions/runners?name=m'
  assert_success
  assert_output ok
  assert_equal "$(calls)" 2
  [ "$(slept)" -ge 110 ]
  [ "$(slept)" -le 121 ]
  # NEGATIVE CONTROL: a reset past the deadline is not waited for
  : > "$BATS_TEST_TMPDIR/real.log"
  rm -f "$BATS_TEST_TMPDIR/slept"
  GH_APP_WAIT_UNTIL=$((now + 60)) RATE=99 RATE_ERR='HTTP 403: API rate limit exceeded for user ID 1.' \
    run --separate-stderr as_caller AnsiballZ_command.py api 'repos/other/x/actions/runners?name=m'
  assert_failure 1
  assert_equal "$(calls)" 1
  assert_equal "$(slept)" ""
  [[ "$stderr" == *"past its GH_APP_WAIT_UNTIL"* ]] || fail "$stderr"
}

@test "budget: under the reserve a read waits for a reset before its GH_APP_WAIT_UNTIL, and exits 75 for one past it" {
  rate_setup
  local now; now=$(date +%s)
  echo "40 $((now + 120))" > "$BATS_TEST_TMPDIR/rate"
  GH_APP_WAIT_UNTIL=$((now + 60)) run -75 as_caller ci-cost.py run list -R other/x --json status
  assert_equal "$(slept)" ""
  GH_APP_WAIT_UNTIL=$((now + 600)) REAL_OUT=ok run --separate-stderr as_caller ci-cost.py run list -R other/x --json status
  assert_success
  assert_output ok
  [ "$(slept)" -ge 110 ]
  [ "$(slept)" -le 122 ]
}

@test "rate: a secondary limit or a 429 pauses GH_RATE_PAUSE_S, doubling, for any caller, at most GH_RATE_TRIES runs" {
  rate_setup
  GH_RATE_PAUSE_S=5 RATE=99 RATE_ERR='HTTP 403: You have exceeded a secondary rate limit.' run --separate-stderr as_caller fleet-bench api repos/other/x/pulls
  assert_failure 1
  assert_equal "$(calls)" 3
  assert_equal "$(slept)" "5 10"
  [[ "$stderr" == *"still rate limited after 3 runs"* ]]
  # the pause doubles no further than GH_RATE_WAIT_CAP_S
  : > "$BATS_TEST_TMPDIR/real.log"
  rm -f "$BATS_TEST_TMPDIR/slept"
  GH_RATE_TRIES=4 GH_RATE_WAIT_CAP_S=8 GH_RATE_PAUSE_S=5 RATE=99 RATE_ERR='HTTP 429' run as_caller fleet-bench api repos/other/x/pulls
  assert_equal "$(slept)" "5 8 8"
  : > "$BATS_TEST_TMPDIR/real.log"
  GH_RATE_PAUSE_S=5 RATE=1 RATE_ERR='gh: Too Many Requests (HTTP 429)' REAL_OUT=ok run --separate-stderr as_caller fleet-bench run list -R other/x --json status
  assert_success
  assert_output ok
  assert_equal "$(calls)" 2
}

@test "rate: a read with a human at the terminal (stdin) never waits; a search is never deferred on the core budget" {
  rate_setup
  GH_RATE_PAUSE_S=5 RATE=99 RATE_ERR='HTTP 429' run --separate-stderr script -qec "$WRAP api repos/other/x/pulls >/dev/null" /dev/null
  assert_equal "$(calls)" 1
  assert_equal "$(slept)" ""
  : > "$BATS_TEST_TMPDIR/real.log"
  rm -f "$GH_CALLS_DIR/budget" # the run above cached an unreadable reading
  echo "40 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  REAL_OUT=ok run as_caller fleet-bench search prs --owner other -- x
  assert_success
  assert_equal "$(calls)" 1
  # NEGATIVE CONTROL: a REST read from the same caller under the same budget waits
  run -75 as_caller fleet-bench api repos/other/x/pulls
}

@test "rate: a write is never run again, and a routed read the App's budget refuses reruns on the user at once for a reserve caller" {
  rate_setup
  RATE=99 run as_caller agent-land pr merge 5 -R other/x --squash
  assert_equal "$(calls)" 1
  : > "$BATS_TEST_TMPDIR/real.log"
  RATE=1 REAL_OUT=ok run as_caller agent-land run view 5 -R acme/x --json status
  assert_success
  assert_equal "$(calls)" 2
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user:app-denied
  assert_equal "$(slept)" ""
}

# 2026-12-08 PST: the kblack0610-lab installation spent its 5000 and every routed read reran on the human's
# token, which then ran out too. The App's budget is never the human's overflow.
@test "app budget: a read the App's rate limit refuses exits 75 for a non-reserve caller, never reaching the user's token" {
  rate_setup
  reset=$(( $(date +%s) + 1800 ))
  echo "0 $reset" > "$BATS_TEST_TMPDIR/served-core"
  # rate_limit reads another counter and still shows calls left (2026-12-31: 3901 of 5050, ar-13215)
  echo 3901 > "$BATS_TEST_TMPDIR/spent"
  RATE=99 RATE_ERR='HTTP 403: API rate limit exceeded for installation ID 1.' run -75 --separate-stderr as_caller fleet-bench run view 5 -R acme/x --json status
  assert_equal "$(grep -c '^none|' "$BATS_TEST_TMPDIR/real.log")" 0
  assert_equal "$(grep -c '^tok-acme|run view 5' "$BATS_TEST_TMPDIR/real.log")" 1
  grep -q '^tok-acme|api -i repos/acme/x$' "$BATS_TEST_TMPDIR/real.log"
  assert_equal "$(cat "$GH_CALLS_DIR/app-spent-acme-core")" "$reset"
  assert_equal "$(bucket)" deferred:app
  [[ "$stderr" == *"GitHub App's budget for acme is spent until $(date -d "@$reset" +%H:%M)"* ]]
  assert_equal "$(slept)" ""
}

@test "app budget: while app-spent-<owner> is live the App is not tried; a non-reserve read exits 75, a reserve or terminal read uses the user" {
  mkdir -p "$GH_CALLS_DIR"
  echo $(( $(date +%s) + 1800 )) > "$GH_CALLS_DIR/app-spent-acme-core"
  run -75 as_caller fleet-bench run view 5 -R acme/x --json status
  [ ! -e "$BATS_TEST_TMPDIR/real.log" ]
  assert_equal "$(bucket)" deferred:app
  REAL_OUT=ok run as_caller agent-land run view 5 -R acme/x --json status
  assert_success
  assert_output ok
  assert_equal "$(grep -c '^tok-acme|' "$BATS_TEST_TMPDIR/real.log")" 0
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user:app-denied
  assert_equal "$(granted)" agent-land
  REAL_OUT=ok run script -qec "$WRAP run view 6 -R acme/x --json status" /dev/null
  assert_success
  assert_equal "$(token)" none
  # NEGATIVE CONTROLS: another owner's App is untouched, and a reset already past tries the App again
  "$WRAP" run view 7 -R other/x --json status
  assert_equal "$(bucket)" user
  echo $(( $(date +%s) - 5 )) > "$GH_CALLS_DIR/app-spent-acme-core"
  run as_caller fleet-bench run view 8 -R acme/x --json status
  assert_success
  assert_equal "$(token)" tok-acme
  assert_equal "$(bucket)" app:acme
}

# 2026-12-31: the App was spent for half of every hour, the ledger sync waited with everyone else, and the ledger's
# readers failed on its age (playground-gate-spread, ar-13215).
@test "app budget: while the App is spent schedules-sync reads on the user's token, and under the user's reserve it waits" {
  rate_setup
  local reset; reset=$(( $(date +%s) + 1800 ))
  echo "0 $reset" > "$BATS_TEST_TMPDIR/served-core"
  echo "4000 $reset" > "$BATS_TEST_TMPDIR/rate"
  # refused by the App, then held by app-spent: both go on to the user
  RATE=1 RATE_ERR='HTTP 403: API rate limit exceeded for installation ID 1.' REAL_OUT=ok \
    run --separate-stderr as_caller schedules-sync api repos/acme/x/actions/runs
  assert_success
  assert_output ok
  assert_equal "$(token)" none
  assert_equal "$(cat "$GH_CALLS_DIR/app-spent-acme-core")" "$reset"
  REAL_OUT=ok run --separate-stderr as_caller schedules-sync api repos/acme/x/actions/runs
  assert_success
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user:app-denied
  # under the reserve it exits 75 at once, with no read and no wait
  rm -f "$GH_CALLS_DIR/budget"
  echo "40 $reset" > "$BATS_TEST_TMPDIR/rate"
  local before; before=$(calls)
  run -75 as_caller schedules-sync api repos/acme/x/actions/runs
  assert_equal "$(calls)" "$before"
  assert_equal "$(bucket)" deferred:app
  assert_equal "$(slept)" ""
}

@test "app budget: a GraphQL limit on the App marks its graphql bucket only, so a REST read for the owner still goes to the App" {
  rate_setup
  reset=$(( $(date +%s) + 900 ))
  echo "4000 $reset" > "$BATS_TEST_TMPDIR/served-core"
  echo "0 $reset" > "$BATS_TEST_TMPDIR/served-graphql"
  RATE=1 run -75 as_caller fleet-bench pr view 5 -R acme/x --json state
  grep -q '^tok-acme|api -i graphql ' "$BATS_TEST_TMPDIR/real.log"
  assert_equal "$(cat "$GH_CALLS_DIR/app-spent-acme-graphql")" "$reset"
  [ ! -e "$GH_CALLS_DIR/app-spent-acme-core" ]
  : > "$BATS_TEST_TMPDIR/real.log"
  run -75 as_caller fleet-bench pr list -R acme/x --json number
  [ ! -s "$BATS_TEST_TMPDIR/real.log" ]
  REAL_OUT=ok run as_caller fleet-bench run list -R acme/x --json status
  assert_success
  assert_equal "$(token)" tok-acme
}

# 2026-12-22 03:08 to 03:30 PST: a secondary limit wrote no file, so every caller kept hitting the App (ar-11281).
SECONDARY='HTTP 403: You have exceeded a secondary rate limit.'
stamp() { cat "$GH_CALLS_DIR/app-spent-acme-core"; }
refused() { RATE=99 RATE_ERR="$SECONDARY" run -75 --separate-stderr as_caller fleet-bench run view 5 -R "${1:-acme/x}" --json status; }

@test "app budget: a secondary limit on the App writes a back-off, and the next non-reserve read exits 75 without calling the App" {
  rate_setup
  echo "4000 $(( $(date +%s) + 1800 ))" > "$BATS_TEST_TMPDIR/rate"
  before=$(date +%s)
  refused
  after=$(date +%s)
  read -r until pause <<<"$(stamp)"
  assert_equal "$pause" 60
  [ "$until" -ge $((before + 60)) ]
  [ "$until" -le $((after + 60)) ]
  assert_equal "$(grep -c '^none|run view' "$BATS_TEST_TMPDIR/real.log")" 0
  [[ "$stderr" == *"GitHub App's budget for acme is rate limited, backing off until $(date -d "@$until" +%H:%M:%S)"* ]]
  : > "$BATS_TEST_TMPDIR/real.log"
  # any spelling of the owner, as fleet-bench writes it lowercased
  for repo in acme/x ACME/x; do
    REAL_OUT=ok run -75 --separate-stderr as_caller fleet-bench run view 6 -R "$repo" --json status
    [ ! -s "$BATS_TEST_TMPDIR/real.log" ]
    assert_equal "$(bucket)" deferred:app
    [[ "$stderr" == *"backing off until"* ]]
  done
  # a reserve caller reads on the user's token meanwhile
  REAL_OUT=ok run as_caller agent-land run view 6 -R acme/x --json status
  assert_success
  assert_equal "$(token)" none
  # NEGATIVE CONTROL: the graphql bucket is not held
  REAL_OUT=ok run as_caller fleet-bench pr list -R acme/x --json number
  assert_success
  assert_equal "$(token)" tok-acme
}

@test "app budget: the back-off doubles while the App keeps refusing, up to GH_RATE_WAIT_CAP_S, and an answered read ends it" {
  rate_setup
  mkdir -p "$GH_CALLS_DIR"
  past=$(( $(date +%s) - 5 ))
  echo "$past 60" > "$GH_CALLS_DIR/app-spent-acme-core"
  refused ACME/x
  assert_equal "$(stamp | cut -d' ' -f2)" 120
  echo "$past 3000" > "$GH_CALLS_DIR/app-spent-acme-core"
  refused
  assert_equal "$(stamp | cut -d' ' -f2)" 3600
  # a spent budget's reset that has passed is no back-off to double
  echo "$past" > "$GH_CALLS_DIR/app-spent-acme-core"
  refused
  assert_equal "$(stamp | cut -d' ' -f2)" 60
  echo "$past 480" > "$GH_CALLS_DIR/app-spent-acme-core"
  REAL_OUT=ok run as_caller fleet-bench run view 5 -R acme/x --json status
  assert_success
  [ ! -e "$GH_CALLS_DIR/app-spent-acme-core" ]
}

@test "app budget: a back-off written while a read was in flight is kept, whether the App refuses or answers that read" {
  rate_setup
  mkdir -p "$GH_CALLS_DIR"
  live="$(( $(date +%s) + 600 )) 120"
  # the App call itself writes the file, as another process does between this read's check and its answer
  printf '#!/usr/bin/env bash\necho "%s" > "$GH_CALLS_DIR/app-spent-acme-core"\nexec "%s" "$@"\n' "$live" "$STUB/real-gh" > "$STUB/racing-gh"
  chmod +x "$STUB/racing-gh"
  export GH_REAL="$STUB/racing-gh"
  refused
  assert_equal "$(stamp)" "$live"
  rm "$GH_CALLS_DIR/app-spent-acme-core"
  REAL_OUT=ok run as_caller fleet-bench run view 5 -R acme/x --json status
  assert_success
  assert_equal "$(stamp)" "$live"
}

@test "app budget: a spent-budget refusal whose probe gives no reset backs off too" {
  rate_setup
  RATE=99 RATE_ERR='HTTP 403: API rate limit exceeded for installation ID 1.' run -75 as_caller fleet-bench run view 5 -R acme/x --json status
  assert_equal "$(stamp | cut -d' ' -f2)" 60
}

@test "app budget: a permission refusal writes no back-off and still reruns on the user" {
  DENY='Resource not accessible by integration' run as_caller fleet-bench run view 5 -R acme/x --json status
  assert_success
  assert_equal "$(token)" none
  assert_equal "$(bucket)" user:app-denied
  [ -z "$(ls "$GH_CALLS_DIR"/app-spent-* 2>/dev/null)" ]
}

# app_wait_setup: rate_setup whose sleep also lets the back-off it slept through pass.
app_wait_setup() {
  rate_setup
  printf 'read -r _ p < "$GH_CALLS_DIR/app-spent-acme-core"\necho "1 $p" > "$GH_CALLS_DIR/app-spent-acme-core"\n' >> "$STUB/sleep"
}

# 2026-12-22: one refusal of a failed job's log left the nightly's `store ci` partial (ar-11280).
@test "app budget: before GH_APP_WAIT_UNTIL a refused read waits the back-off out and is answered by the App" {
  app_wait_setup
  export XDG_CACHE_HOME="$BATS_TEST_TMPDIR/xdg"
  local args
  for args in 'run view -R acme/x --job 7 --log-failed' 'run list -R acme/x -w test.yml' 'api repos/acme/x/pulls'; do
    rm -f "$BATS_TEST_TMPDIR/real.log" "$BATS_TEST_TMPDIR/slept" "$BATS_TEST_TMPDIR/app-cache"
    # $args unquoted: each is a command line of plain words
    GH_APP_WAIT_UNTIL=$(( $(date +%s) + 600 )) RATE=1 RATE_ERR="$SECONDARY" REAL_OUT=ok run --separate-stderr as_caller ci-failures.py $args
    assert_success
    assert_output ok
    assert_equal "$stderr" ""
    [ "$(slept)" -ge 58 ]
    [ "$(slept)" -le 60 ]
    assert_equal "$(grep -c '^none|' "$BATS_TEST_TMPDIR/real.log")" 0
    assert_equal "$(bucket)" app:acme
    [ ! -e "$GH_CALLS_DIR/app-spent-acme-core" ]
    # both tokens come from the caller's cache, never a run log read's private one
    assert_equal "$(sort -u "$BATS_TEST_TMPDIR/app-cache")" "$XDG_CACHE_HOME"
  done
}

@test "app budget: a read held by another's back-off waits before GH_APP_WAIT_UNTIL; past it or on a bad value it exits 75" {
  app_wait_setup
  mkdir -p "$GH_CALLS_DIR" "$BATS_TEST_TMPDIR/mine"
  local f="$GH_CALLS_DIR/app-spent-acme-core" now; now=$(date +%s)
  echo "$((now + 300)) 480" > "$f"
  # a caller's own exported names are not the wrapper's temps
  out="$BATS_TEST_TMPDIR/mine" err="$BATS_TEST_TMPDIR/mine" lcache="$BATS_TEST_TMPDIR/mine" GH_APP_WAIT_UNTIL=$((now + 600)) REAL_OUT=ok \
    run as_caller ci-failures.py run view 5 -R acme/x --json status
  assert_success
  assert_output ok
  [ -d "$BATS_TEST_TMPDIR/mine" ]
  rm "$BATS_TEST_TMPDIR/slept" "$BATS_TEST_TMPDIR/real.log"
  local row
  for row in "$((now + 900)) 960|$((now + 600))" "$((now + 900))|$((now + 600))" "$((now + 300)) 480|10m" "$((now + 300))|10m"; do
    echo "${row%|*}" > "$f"
    GH_APP_WAIT_UNTIL="${row#*|}" run -75 as_caller ci-failures.py run view 5 -R acme/x --json status
  done
  assert_equal "$(slept)" ""
  [ ! -e "$BATS_TEST_TMPDIR/real.log" ]
}

# 2026-12-23 03:25: the App's budget was spent until 03:41, inside the nightly's deadline, and the read
# still exited 75 (ar-11280 again).
@test "app budget: before GH_APP_WAIT_UNTIL a read on a spent budget waits for its reset and is answered by the App" {
  app_wait_setup
  mkdir -p "$GH_CALLS_DIR"
  local how now
  for how in refused held; do
    rm -f "$BATS_TEST_TMPDIR/real.log" "$BATS_TEST_TMPDIR/slept" "$BATS_TEST_TMPDIR/served-core" "$GH_CALLS_DIR/app-spent-acme-core"
    now=$(date +%s)
    # refused: the App says so and the probe reads the reset; held: another read wrote the reset
    case "$how" in
      refused) echo "0 $((now + 300))" > "$BATS_TEST_TMPDIR/served-core" ;;
      held) echo "$((now + 300))" > "$GH_CALLS_DIR/app-spent-acme-core" ;;
    esac
    GH_APP_WAIT_UNTIL=$((now + 600)) RATE=$([ "$how" = held ] && echo 0 || echo 1) \
      RATE_ERR='HTTP 403: API rate limit exceeded for installation ID 1.' REAL_OUT=ok \
      run --separate-stderr as_caller ci-failures.py run view 5 -R acme/x --json status
    assert_success
    assert_output ok
    # a second past the reset, never before it
    [ "$(slept)" -ge 295 ]
    [ "$(slept)" -le 301 ]
    assert_equal "$(grep -c '^none|run view' "$BATS_TEST_TMPDIR/real.log")" 0
    assert_equal "$(bucket)" app:acme
  done
}

# gh trusts any run-log zip in XDG_CACHE_HOME/gh and writes it non-atomically, so one interrupted
# write failed that run for every reader (ar-3133, ar-3387). The stub is gh as it behaves.
@test "a run log read gets a private gh cache, removed at exit; a poisoned shared entry is never read" {
  cat > "$STUB/cache-gh" <<'SH'
#!/usr/bin/env bash
case "$*" in 'run view '*) ;; *) exit 0 ;; esac # a budget probe is not the read
echo "${XDG_CACHE_HOME:-unset}" >> "$BATS_TEST_TMPDIR/cache-dirs"
case "$*" in *--log*) ;; *) exit 0 ;; esac
[ -e "$XDG_CACHE_HOME/gh/run-log-7-1.zip" ] && { echo "failed to get run log: opening cache entry: zip: not a valid zip file" >&2; exit 1; }
mkdir -p "$XDG_CACHE_HOME/gh" && echo zip > "$XDG_CACHE_HOME/gh/run-log-7-1.zip"
echo "the log"
SH
  chmod +x "$STUB/cache-gh"
  export GH_REAL="$STUB/cache-gh" TMPDIR="$BATS_TEST_TMPDIR/tmp" XDG_CACHE_HOME="$BATS_TEST_TMPDIR/xdg"
  mkdir -p "$TMPDIR" "$XDG_CACHE_HOME/gh"
  : > "$XDG_CACHE_HOME/gh/run-log-7-1.zip"
  local flag
  for flag in --log-failed --log; do
    run "$WRAP" run view 7 -R other/x "$flag"
    assert_success
    assert_output "the log"
  done
  run grep -c "^$XDG_CACHE_HOME\$" "$BATS_TEST_TMPDIR/cache-dirs"
  assert_output 0
  assert_equal "$(ls "$TMPDIR" | wc -l)" 0
  # Negative control: any other read keeps the caller's cache.
  run "$WRAP" run view 7 -R other/x --json status
  assert_success
  assert_equal "$(tail -n 1 "$BATS_TEST_TMPDIR/cache-dirs")" "$XDG_CACHE_HOME"
}

# A caller's timeout signals the wrapper's whole group mid-download; the bash wrapper's EXIT trap removed the
# cache then, and nothing sweeps gh-cache.* later. The stub says its group on a fifo once the entry is written,
# then blocks until the signal ends it.
@test "a run log read killed mid-download by its caller's timeout still removes its private gh cache" {
  mkfifo "$BATS_TEST_TMPDIR/ready"
  cat > "$STUB/slow-gh" <<'SH'
#!/usr/bin/env bash
case "$*" in 'run view '*) ;; *) exit 0 ;; esac # a budget probe is not the read
mkdir -p "$XDG_CACHE_HOME/gh" && echo zip > "$XDG_CACHE_HOME/gh/run-log-7-1.zip"
ps -o pgid= $$ | tr -d ' ' > "$BATS_TEST_TMPDIR/ready"
exec sleep 300
SH
  chmod +x "$STUB/slow-gh"
  export GH_REAL="$STUB/slow-gh" TMPDIR="$BATS_TEST_TMPDIR/tmp"
  mkdir -p "$TMPDIR"
  local sig pg rc
  for sig in TERM HUP; do # INT: bash starts a background job with it ignored, so the stub would not die
    setsid "$WRAP" run view 7 -R other/x --log > /dev/null &
    read -r pg < "$BATS_TEST_TMPDIR/ready"
    assert_equal "$(ls "$TMPDIR" | wc -l)" 1
    kill -"$sig" -- "-$pg"
    rc=0; wait "$!" || rc=$?
    assert_equal "$rc" "$((128 + $(kill -l "$sig")))"
    assert_equal "$(ls "$TMPDIR" | wc -l)" 0
  done
}

# --- the shared answer (gh_wrap/share.rs, ar-13295) ---

asked() { grep -c "$1" "$BATS_TEST_TMPDIR/real.log"; }

@test "share: a caller that sets GH_SHARE_S takes an answer that young from another one, and no request leaves" {
  export GH_SHARE_S=45 REAL_OUT='the runs'
  run "$WRAP" api repos/acme/x/actions/runs --jq .a
  assert_output 'the runs'
  assert_equal "$(bucket)" app:acme
  REAL_OUT='never read' run "$WRAP" api repos/acme/x/actions/runs --jq .a
  assert_success
  assert_output 'the runs'
  assert_equal "$(asked actions/runs)" 1
  assert_equal "$(bucket)" shared
  # Another question, or the same one of another repo, is its own.
  "$WRAP" api repos/acme/x/actions/runs --jq .b
  "$WRAP" api repos/acme/y/actions/runs --jq .a
  assert_equal "$(asked actions/runs)" 3
  # A read on the human's token shares the same way.
  "$WRAP" run list -R other/x
  "$WRAP" run list -R other/x
  assert_equal "$(asked 'run list')" 1
  assert_equal "$(stat -c %a "$GH_CALLS_DIR/shared")" 700
}

@test "share: an old answer, a fresh read asked for, and a caller that sets nothing each make the request" {
  GH_SHARE_S=45 "$WRAP" api repos/acme/x/actions/runs
  "$WRAP" api repos/acme/x/actions/runs
  assert_equal "$(asked actions/runs)" 2
  # 0 takes none, and leaves its own for the next one
  GH_SHARE_S=0 REAL_OUT=fresh "$WRAP" api repos/acme/x/actions/runs
  assert_equal "$(asked actions/runs)" 3
  GH_SHARE_S=45 run "$WRAP" api repos/acme/x/actions/runs
  assert_output fresh
  assert_equal "$(asked actions/runs)" 3
  find "$GH_CALLS_DIR/shared" -type f -exec touch -d '46 seconds ago' {} +
  GH_SHARE_S=45 "$WRAP" api repos/acme/x/actions/runs
  assert_equal "$(asked actions/runs)" 4
}

@test "share: a failed read, a write, and a read that names no repo are never kept" {
  export GH_SHARE_S=45
  REAL_RC=1 run "$WRAP" api repos/acme/x/actions/runs
  assert_failure
  run "$WRAP" api repos/acme/x/actions/runs
  assert_success
  assert_equal "$(asked actions/runs)" 2
  "$WRAP" api -X POST repos/acme/x/dispatches
  "$WRAP" api -X POST repos/acme/x/dispatches
  assert_equal "$(asked dispatches)" 2
  "$WRAP" run view 5 --json status
  "$WRAP" run view 5 --json status
  assert_equal "$(asked 'run view 5')" 2
}

@test "share: callers asking one question at once make one request" {
  export GH_SHARE_S=45 REAL_OUT='the runs'
  for n in 1 2 3 4 5; do "$WRAP" api repos/acme/x/actions/runs > "$BATS_TEST_TMPDIR/out.$n" & done
  wait
  assert_equal "$(asked actions/runs)" 1
  assert_equal "$(cat "$BATS_TEST_TMPDIR"/out.* | sort | uniq -c | xargs)" '5 the runs'
}

@test "share: an answer is served while the App is backed off, when a new read would be refused" {
  export GH_SHARE_S=45
  REAL_OUT='the runs' "$WRAP" api repos/acme/x/actions/runs
  echo "$(( $(date +%s) + 600 )) 60" > "$GH_CALLS_DIR/app-spent-acme-core"
  run "$WRAP" api repos/acme/x/actions/runs
  assert_success
  assert_output 'the runs'
  run "$WRAP" api repos/acme/x/actions/jobs
  assert_equal "$status" 75
}
