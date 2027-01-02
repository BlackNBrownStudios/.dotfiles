# shellcheck shell=bash
# schedules-sync: the one writer of GitHub scheduled-run facts and of the CI run ledger. gh and
# curl (Forgejo) are stubs that serve files from $GHD and $FJD by API path and log each call, so
# a test can count what a pass asked for.
# One file of the setup and fixtures every tests/unit/schedules_sync/*.bats file loads; the old tests/unit/schedules_sync.bats is split by concern so CI shards can spread it.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/schedules-sync"
  GHD="$SANDBOX/gh"; mkdir -p "$GHD"
  FJD="$SANDBOX/fj"; mkdir -p "$FJD"
  unset FORGEJO_TOKEN
  export PROJECT_MAP="$SANDBOX/project-map.json" SCHEDULES_NOW=1762430400  # 2025-11-06T12:00Z
  export SCHEDULES_CURL=curl-stub SCHEDULES_RBW=rbw-stub SCHEDULES_KUBECTL=kube-stub
  export SCHEDULES_RUN_CLASSES="$REPO_ROOT/.config/ci/run-classes.toml"  # the worktree's rules, not the stowed ones
  KD="$SANDBOX/kube"; mkdir -p "$KD"
  JOBS="$XDG_STATE_HOME/ci/jobs.jsonl"
  STATE="$XDG_STATE_HOME/schedules/state.json"
  LEDGER="$XDG_STATE_HOME/ci/runs.jsonl"
  PRS="$HOME/.agent/prs"
  # gh api [-i] [-H "If-None-Match: <etag>"] <path>: serves $GHD/<path with / ? & = as _>,
  # with -i behind an ETag of the file's md5 (and a 304, exit 1, when the caller already has it).
  # A missing file is GitHub's 404; $GHD/fail-<owner>_<name> fails every call for that repo
  # with its content as the error, HTTP 502 when empty; $GHD/<path>.fail fails that one path.
  # gh api graphql -f query=... -f owner=<o> -f name=<n>: logged as "graphql <o>/<n>", serves
  # $GHD/graphql-<o>_<n>, else a repo with no merge queue; $GHD/graphql-<o>_<n>.fail fails it.
  gh_script <<EOF
shift; inc=; inm=
if [ "\$1" = graphql ]; then
  o=; n=; for a; do case "\$a" in owner=*) o="\${a#owner=}" ;; name=*) n="\${a#name=}" ;; esac; done
  echo "graphql \$o/\$n" >> "$GHD/calls"
  [ -e "$GHD/graphql-\${o}_\$n.fail" ] && { echo "HTTP 502" >&2; exit 1; }
  [ -f "$GHD/graphql-\${o}_\$n" ] && exec cat "$GHD/graphql-\${o}_\$n"
  echo '{"data":{"repository":{"mergeQueue":null}}}'; exit 0
fi
while [ \$# -gt 1 ]; do case "\$1" in -i) inc=1 ;; -H) shift; inm="\${1#If-None-Match: }" ;; esac; shift; done
echo "\$1\${inm:+ (conditional)}" >> "$GHD/calls"
r="\$(echo "\$1" | cut -d/ -f2-3 | tr / _)"
[ -s "$GHD/defer" ] && { cat "$GHD/defer" >&2; exit 75; }
[ -e "$GHD/defer" ] && { echo "gh: 528 REST calls left, under the 1000 kept for gates and merges; schedules-sync waits for the reset at 21:00" >&2; exit 75; }
[ -e "$GHD/fail-\$r" ] && { [ -s "$GHD/fail-\$r" ] && cat "$GHD/fail-\$r" >&2 || echo "HTTP 502" >&2; exit 1; }
f="$GHD/\$(echo "\$1" | tr '/?&=' '____')"
[ -e "\$f.fail" ] && { echo "HTTP 502" >&2; exit 1; }
if [ -f "\$f" ]; then
  if [ -n "\$inc" ]; then
    tag="W/\\"\$(md5sum < "\$f" | cut -c1-32)\\""
    [ "\$inm" = "\$tag" ] && { printf 'HTTP/2.0 304 Not Modified\\r\\nEtag: %s\\r\\n\\r\\n' "\$tag"; echo "gh: HTTP 304" >&2; exit 1; }
    printf 'HTTP/2.0 200 OK\\r\\nEtag: %s\\r\\n\\r\\n' "\$tag"
  fi
  exec cat "\$f"
fi
[ -n "\$inc" ] && printf 'HTTP/2.0 404 Not Found\\r\\n\\r\\n'
echo '{"message":"Not Found","status":"404"}'; exit 1
EOF
  # curl-stub ... <url>: serves $FJD/<path after /api/v1/ with / ? & = as _>, else curl -f's 22.
  # It logs argv and its stdin config apart, so a test can see where the token went. A call with
  # -w (the anonymous run-page reads) is answered as curl -w "\n%{http_code}" does, from
  # $FJD/<url without https:// as above>: its code is 200 for a file, else 404, or what <file>.code
  # holds; a POST that asks a step's log (a "step" in its body) is served <file>.logs when it exists.
  # An API path with <file>.forbid holding N > 0 is refused N more times as the bouncer refuses (a
  # plain-text 403 "Forbidden"); with $FJD/down no call gets an answer, as from a host that is off;
  # <file>.403 is Forgejo's own JSON 403, served every time.
  cat > "$SANDBOX/bin/curl-stub" <<EOF
#!/usr/bin/env bash
url="\${@: -1}"
echo "argv: \$* | stdin: \$(cat)" >> "$FJD/calls"
[ -f "$FJD/down" ] && { echo "curl: (28) Connection timed out after 30001 milliseconds" >&2; exit 28; }
case " \$* " in *" -w "*)
  f="$FJD/\$(echo "\${url#https://}" | tr '/?&=' '____')"
  case "\$*" in *'"step"'*) [ -f "\$f.logs" ] && f="\$f.logs" ;; esac
  code=404; [ -f "\$f" ] && code=200; [ -f "\$f.code" ] && code="\$(cat "\$f.code")"
  case " \$* " in *" -o /dev/null "*) ;; *) [ -f "\$f" ] && cat "\$f" ;; esac
  printf '\\n%s' "\$code"; exit 0 ;;
esac
f="$FJD/\$(echo "\${url#*/api/v1/}" | tr '/?&=' '____')"
if [ -f "\$f.forbid" ] && [ "\$(cat "\$f.forbid")" -gt 0 ]; then
  echo \$((\$(cat "\$f.forbid") - 1)) > "\$f.forbid"; printf Forbidden
  echo "curl: (22) The requested URL returned error: 403" >&2; exit 22
fi
[ -f "\$f.403" ] && { echo '{"message":"user should have a permission"}'; echo "curl: (22) The requested URL returned error: 403" >&2; exit 22; }
[ -f "\$f" ] && exec cat "\$f"
echo "curl: (22) The requested URL returned error: 404" >&2; exit 22
EOF
  # rbw-stub get <entry>: a fake token, or nothing when $FJD/locked exists (rbw locked)
  cat > "$SANDBOX/bin/rbw-stub" <<EOF
#!/usr/bin/env bash
[ -e "$FJD/locked" ] && exit 1
[ "\$2" = forgejo_repo_admin ] && echo fjtok
EOF
  # kube-stub get --raw <path>: the exporter feed. Serves $KD/feed-<cursor>, else a feed that stays
  # at cursor 0, collects $KD/repos (GitHub) and $KD/forgejo_repos and serves the job records in
  # $KD/records-* and the runs in $KD/runs-*;
  # $KD/down fails every call, $KD/down-<cursor> that page's. Calls are logged to $KD/calls.
  cat > "$SANDBOX/bin/kube-stub" <<EOF
#!/usr/bin/env bash
echo "\$3" >> "$KD/calls"
c="\$(echo "\$3" | sed -n 's/.*cursor=\([0-9]*\).*/\1/p')"
[ -e "$KD/down" ] || [ -e "$KD/down-\$c" ] && { echo "Error from server (ServiceUnavailable): no endpoints available" >&2; exit 1; }
[ -f "$KD/feed-\$c" ] && exec cat "$KD/feed-\$c"
printf '{"epoch":"e0","next":0,"more":false,"repos":%s,"forgejo_repos":%s,"window_secs":86400,"records":%s,"runs":%s}' \
  "\$(cat "$KD/repos")" "\$(cat "$KD/forgejo_repos")" "\$(cat "$KD"/records-* 2>/dev/null | jq -sc 'add // []')" \
  "\$(cat "$KD"/runs-* 2>/dev/null | jq -sc 'add // []')"
EOF
  chmod +x "$SANDBOX/bin/curl-stub" "$SANDBOX/bin/rbw-stub" "$SANDBOX/bin/kube-stub"
  # The repo list: the feed names the CI repos, the project map their base, host, clone and prs-only.
  echo '["o/game","o/empty"]' > "$KD/repos"; echo '[]' > "$KD/forgejo_repos"
  cat > "$PROJECT_MAP" <<'EOF'
{"forges": {"forgejo": "fj.test"},
 "trackers": {"game": {"github": "o/game", "ciCost": true},
              "fj": {"forgejo": "o/fj", "branch": "develop"}, "private": {"forgejo": "o/private", "branch": "develop"},
              "gone": {"forgejo": "o/gone", "branch": "develop"}},
 "paths": {"/home/u/x": "game"}}
EOF
  # Every listed repo's PRs are read into the PR store each pass: none, unless a test serves some.
  for r in o/game o/empty; do echo '[]' | serve "$(pulls "$r" 1)"; done
  echo '[]' > "$FJD/$(key "$(fj_pulls o/fj 1)")"
}

# pulls <repo> <page> / fj_pulls <repo> <page>: the PR list page a pass asks GitHub / Forgejo for
pulls() { echo "repos/$1/pulls?state=all&sort=updated&direction=desc&per_page=100&page=$2"; }

fj_pulls() { echo "repos/$1/pulls?state=all&sort=recentupdate&limit=50&page=$2"; }

key() { echo "$1" | tr '/?&=' '____'; }

serve() { cat > "$GHD/$(key "$1")"; }

# blob <repo> <sha> <yaml>: the git/blobs answer for one workflow file
blob() { printf '{"content":"%s"}' "$(printf '%s' "$3" | base64 -w0)" | serve "repos/$1/git/blobs/$2"; }

NIGHTLY='name: Tests
# Names the scope, not the purpose.
run-name: Tests (all)

# Nightly on main: every class.
# 10:00 UTC is 03:00 at the desk.
on:
  schedule:
    - cron: "0 10 * * *"
  workflow_dispatch:
jobs:
  plan:
    timeout-minutes: 10
  play:
    name: PlayMode ${{ matrix.n }}
    needs: plan
    timeout-minutes: 120
  report:
    needs: [play]
  lint:
    timeout-minutes: 5'

PUSHONLY='name: Checks
on: [push]
jobs:
  a:
    timeout-minutes: 5'

# gh_run <id> <path> <created> <status> <conclusion> [attempt] [event] [pr] [title] [started] [updated]; both times default to <created>
gh_run() {
  printf '{"id":%s,"run_attempt":%s,"name":"T","path":"%s","html_url":"https://gh/r/%s","head_sha":"abc","head_branch":"main","display_title":"%s","event":"%s","pull_requests":[%s],"created_at":"%s","run_started_at":"%s","updated_at":"%s","status":"%s","conclusion":%s}' \
    "$1" "${6:-1}" "$2" "$1" "${9:-t$1}" "${7:-schedule}" "${8:+{\"number\":$8\}}" "$3" "${10:-$3}" "${11:-$3}" "$4" "$( [ "$5" = null ] && echo null || echo "\"$5\"")"
}

runs() { local IFS=,; printf '{"workflow_runs":[%s]}' "$*"; }

game_files() {
  serve 'repos/o/game/contents/.github/workflows?ref=main' <<'EOF'
[{"name":"test.yml","path":".github/workflows/test.yml","sha":"s1","type":"file"},
 {"name":"checks.yml","path":".github/workflows/checks.yml","sha":"s2","type":"file"},
 {"name":"README.md","path":".github/workflows/README.md","sha":"s3","type":"file"}]
EOF
  blob o/game s1 "$NIGHTLY"
  blob o/game s2 "$PUSHONLY"
  fedjobs 30 2025-11-06T10:01:00Z '{"name":"PlayMode 2","conclusion":"failure"}' '{"name":"Plan","conclusion":"success"}' \
    '{"name":"PlayMode 8","conclusion":"timed_out"}'
}

# fedjobs <run> <created> <job json>...: the feed's finished record of o/game's run, attempt 1
fedjobs() { local r=$1 at=$2; shift 2; echo "[$(frec "$r" 1 true "$at" "$@")]" > "$KD/records-$r"; }

# fed <repo>: the runs page on stdin ({"workflow_runs": [...]}) is that repo's runs in the feed;
# page1 is o/game's. fj_list <repo>...: the feed collects those Forgejo repos and no GitHub one.
fed() { jq -c --arg r "$1" '[.workflow_runs[] | {forge: "github", repo: $r, run: .}]' > "$KD/runs-${1//\//_}"; }

page1() { fed o/game; }

fj_list() { echo '[]' > "$KD/repos"; printf '%s\n' "$@" | jq -Rsc 'split("\n") | map(select(length > 0))' > "$KD/forgejo_repos"; }

# ---- Forgejo ----

# fj_task <id> <run> <status> <created> [workflow] [updated]
fj_task() {
  printf '{"id":%s,"name":"job%s","head_branch":"develop","head_sha":"f00","run_number":%s,"event":"push","display_title":"r%s","status":"%s","workflow_id":"%s","url":"https://git.x/o/fj/actions/runs/%s","created_at":"%s","updated_at":"%s","run_started_at":"%s"}' \
    "$1" "$1" "$2" "$2" "$3" "${5:-ci.yml}" "$2" "$4" "${6:-$4}" "$4"
}

fj_page() { local IFS=,; printf '{"total_count":0,"workflow_runs":[%s]}' "$*"; }

fj_serve() { cat > "$FJD/$(echo "repos/o/fj/actions/tasks?limit=50&page=$1" | tr '/?&=' '____')"; }

# fj_run <run> <stopped> [status]: serves o/fj's actions/runs?run_number=<run>&page=1
fj_run() {
  printf '{"total_count":1,"workflow_runs":[{"index_in_repo":%s,"status":"%s","stopped":"%s"}]}' "$1" "${3:-success}" "$2" \
    > "$FJD/$(echo "repos/o/fj/actions/runs?run_number=$1&page=1" | tr '/?&=' '____')"
}

# feed <cursor> <epoch> <next> <more> <records json> [<run json>...]: one page of the exporter feed,
# collecting $KD/repos; each run json is one of o/game's runs as GitHub lists it
feed() {
  local c=$1 e=$2 n=$3 m=$4 recs=$5; shift 5
  local IFS=, runs=() r
  for r in "$@"; do runs+=("{\"forge\":\"github\",\"repo\":\"O/Game\",\"run\":$r}"); done
  printf '{"epoch":"%s","next":%s,"more":%s,"repos":%s,"window_secs":86400,"records":[%s],"runs":[%s]}' "$e" "$n" "$m" "$(cat "$KD/repos")" "$recs" "${runs[*]}" > "$KD/feed-$c"
}

# frec <run> <attempt> <complete> <created> <job json>...: one feed record
frec() {
  local run=$1 att=$2 done=$3 at=$4; shift 4
  local IFS=,
  printf '{"forge":"github","repo":"O/Game","run_id":%s,"attempt":%s,"complete":%s,"run":{"id":%s,"created_at":"%s"},"jobs":[%s]}' "$run" "$att" "$done" "$run" "$at" "$*"
}

JOB='{"id":7,"name":"Feed fail","conclusion":"failure","runner_name":"hp-victus-1","labels":["self-hosted"],"created_at":"2025-11-06T10:01:00Z","started_at":"2025-11-06T10:02:00Z","completed_at":"2025-11-06T10:30:00Z","html_url":"https://gh/j/7","steps":[{"number":1,"name":"Set up job","conclusion":"success","started_at":"2025-11-06T10:02:00Z","completed_at":"2025-11-06T10:02:05Z","log":"x"}]}'

# ---- run classes (ar-6126) ----

# rules <toml>: the rule file a pass reads, in place of the repo's own
rules() { printf '%s\n' "$1" > "$SANDBOX/classes.toml"; export SCHEDULES_RUN_CLASSES="$SANDBOX/classes.toml"; }

# ---- the job archive's memory (ar-9664) ----

# seed_archive <n>: a job archive of n complete records of 6 jobs with 20 steps each, 2,000 of them about 20 MB:
# the shape of the live archive, where steps are most of the bytes
seed_archive() {
  mkdir -p "$(dirname "$JOBS")"
  python3 -I - "$1" > "$JOBS" <<'PY'
import json, sys
step = lambda i: {"number": i, "name": f"Run step {i}", "conclusion": "success", "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:01:00Z"}
job = lambda i: {"id": i, "name": f"job {i}", "conclusion": "success", "runner_name": "r1", "labels": ["self-hosted"], "created_at": "2025-11-06T09:00:00Z",
                 "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:20:00Z", "url": f"https://gh/j/{i}", "steps": [step(s) for s in range(20)]}
for r in range(int(sys.argv[1])):
    print(json.dumps({"forge": "github", "repo": "o/game", "run_id": 1000 + r, "attempt": 1, "created_at": "2025-11-06T09:00:00Z", "source": "github",
                      "complete": True, "fetched_at": "2025-11-06T09:30:00Z", "jobs": [job(j) for j in range(6)]}, separators=(",", ":")))
PY
}

# peak_kb <command>...: the most memory it held
peak_kb() {
  python3 -I -c 'import resource, subprocess, sys; subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, check=True); print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)' "$@"
}

# holds_archive_packed <command>...: fails unless its peak memory over an archive of 2,000 records is less than half
# the archive's size above its peak over one record (a parsed archive takes 3x its size). Leaves the 2,000 in $JOBS.
holds_archive_packed() {
  local base full size_kb
  seed_archive 1
  base=$(peak_kb "$@")
  seed_archive 2000
  size_kb=$(( $(stat -c %s "$JOBS") / 1024 ))
  [ "$size_kb" -gt 15000 ] || return 1
  full=$(peak_kb "$@")
  echo "archive ${size_kb} KB, peak ${base} -> ${full} KB" >&3
  [ $(( full - base )) -lt $(( size_kb / 2 )) ]
}
