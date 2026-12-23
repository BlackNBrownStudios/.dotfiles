# shellcheck shell=bash
# agent-land lib/overlay.sh: overlay_gate, a public dotfiles PR waits for the private row it needs (hc-1859).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code") after
# lib/dotfiles-repos.sh, whose $PUB and $PRIV the defaults below read.

# The public repo whose landings are checked, the private checkout they are checked against, and the
# workflow that names the suites: the private repo calls it on every push to its main, with this repo's main.
OVERLAY_REPO="${AGENT_LAND_OVERLAY_REPO:-BlackNBrownStudios/.dotfiles}"
OVERLAY_PRIVATE="${AGENT_LAND_OVERLAY_PRIVATE:-$PRIV}"
OVERLAY_WORKFLOW=.github/workflows/queue-doc.yml
# A guard on one suite run, the workflow's own job timeout: a hung suite never holds the landing.
OVERLAY_SUITE_TIMEOUT="${AGENT_LAND_OVERLAY_SUITE_TIMEOUT:-300}" # mechanism: a guard on a hung run
# A guard on one fetch from the private forge, so an unreachable host falls back to the cached main (overlay_main) at
# once instead of waiting out a dead connection. measured: about 1.1s a fetch of private main (6 runs, 2026-12-16).
OVERLAY_FETCH_TIMEOUT="${AGENT_LAND_OVERLAY_FETCH_TIMEOUT:-30}" # mechanism: a guard on a hung fetch
# A guard on one agent-core build, counted from when it holds the host's build slot. The wait for the slot has no limit: it
# ends when the holder exits, and a limit on it failed a passed PR behind another session's 27 minute job (ar-11171). The
# wait for room in the user slice ends after BUILD_ROOM_SECS, and the landing is then refused, to be re-run (ar-11029).
# measured: a cold dev build took 22s, a no-op one 0s (workstation at load 4, 2026-12-19).
OVERLAY_BUILD_TIMEOUT="${AGENT_LAND_OVERLAY_BUILD_TIMEOUT:-600}" # mechanism: a guard on a hung build, about 27x the cold build

# overlay_gate: the private queue doc job runs this repo's main against private main, so a public PR that
# adds what only a private row satisfies (an admission id, a QUEUE.md-checked fact, a settings or flow row)
# turns private main red from its merge until that row lands. Why: 13716a44 went red between public #4298,
# which named aq-pull-plan, and private #92, its row (2026-12-01); adopt-prs the same way on 2026-11-28.
# So before the merge, the suites OVERLAY_WORKFLOW names at the head run here with the head against private
# main, and a case red there that is green with <base> refuses, naming the open private PR for the item,
# which lands first. A fact checked both ways (the private PR is red against <base> too, and the head is
# green against it) cannot land private first, so the two land back to back and the line says so. Private main is
# fetched live, and read from the checkout's cached origin/main when the private forge cannot be reached (overlay_main).
# A gate that cannot run (no private checkout, no cached main, a clone or private PR fetch that failed) refuses
# (die, nothing recorded) and never passes unchecked; the refusal says to re-run, or to land from a machine with the private checkout.
overlay_gate() {
  local me=${pr_ref%#*} new ppr ov_main ov_ppr mb rev
  [ "${me,,}" = "${OVERLAY_REPO,,}" ] || return 0
  ov_suites=$(git show "$head:$OVERLAY_WORKFLOW" 2>/dev/null | grep -oE 'public/tests/[A-Za-z0-9_/.-]+\.bats' | sed 's#^public/##' | sort -u) || true
  [ -n "$ov_suites" ] || die "overlay: $OVERLAY_WORKFLOW at ${head:0:8} names no public/tests/*.bats suite to run against private main"
  [ -d "$OVERLAY_PRIVATE" ] && [ "$(git -C "$OVERLAY_PRIVATE" rev-parse --show-toplevel 2>/dev/null)" = "$(realpath -q "$OVERLAY_PRIVATE")" ] ||
    die "overlay: no private checkout at $OVERLAY_PRIVATE, so #$pr cannot be checked against private main; land it from a machine that has one"
  mb=$(git merge-base HEAD "$remote/$base" 2>&1) || fail overlay "the merge base of HEAD and $remote/$base: $(lastline "$mb")"
  overlay_setup
  # Both builds, and any wait for the build slot, come before private main is read, so a row that lands meanwhile counts.
  for rev in "$mb" "$head"; do overlay_core "$rev"; done
  overlay_main
  overlay_new "$mb" "$ov_main" "$head" "$ov_main"
  new=$ov_new
  if [ -z "$new" ]; then
    echo "overlay: the queue doc suites pass with #$pr against private main ${ov_main:0:8}"
    overlay_done
    return 0
  fi
  ppr=$(overlay_private_pr) || { overlay_done; pair_held_requeue "the search for private PRs naming $item"; die "overlay: the search for open PRs naming $item failed, nothing touched: $(lastline "$ppr"); re-run"; }
  # gate: al-overlay-gate
  [ -n "$ppr" ] || { overlay_done; die "overlay: #$pr is red against private main ${ov_main:0:8}, where a private row is missing or one it drops is still listed: $(overlay_list "$new"); no open Forgejo .dotfiles-private PR names ${item:-its item} on its first Item: line, so open one that adds or drops that row, land it (agent-land <N> --repo <owner>/.dotfiles-private --item ${item:-<item>} --partial), then re-run this landing"; }
  ov_ppr=$(overlay_fetch "refs/pull/${ppr##*#}/head") || { overlay_done; pair_held_requeue "fetching $ppr's head"; die "overlay: fetching $ppr's head failed, nothing touched: $(lastline "$ov_ppr"); re-run"; }
  overlay_new "$mb" "$ov_main" "$head" "$ov_ppr"
  # gate: al-overlay-gate
  [ -z "$ov_new" ] || { overlay_done; die "overlay: #$pr is red against private main ${ov_main:0:8} and still red with $ppr applied: $(overlay_list "$ov_new"); fix $ppr or this head so the two pass together, then re-run"; }
  overlay_new "$mb" "$ov_main" "$mb" "$ov_ppr"
  if [ -n "$ov_new" ]; then
    echo "overlay: #$pr and $ppr each need the other (a fact checked both ways), so private main is red from this merge until $ppr lands: land it next (agent-land ${ppr##*#} --repo ${ppr%#*} --item $item), once its queue doc check has run again against the new public main (dotfiles-land: sync the mirror, push a new head)"
    overlay_done
    return 0
  fi
  overlay_done
  # gate: al-overlay-gate
  die "overlay: #$pr is red against private main ${ov_main:0:8} until $ppr lands: $(overlay_list "$new"); land it first (agent-land ${ppr##*#} --repo ${ppr%#*} --item $item --partial), then re-run this landing"
}

# overlay_main: ov_main, private main as the private checkout's origin has it, fetched live. When that fetch fails, it is
# the checkout's cached origin/main (every fetch of it and dotfiles-autopull's pull move that ref), with a line naming the
# failure and the commit read; no cached ref refuses. Why: the private forge answered 403 from 2026-12-12 to 12-14 and every
# public dotfiles landing stopped here, though the cached main answers the same question (ar-9726). The cache has no age
# bound: private main cannot move while its forge is down, so the cache lags only by what landed after this checkout's
# last fetch, and dotfiles-autopull fetches every 15 minutes.
overlay_main() {
  local out date
  ov_main=$(overlay_fetch main) && return 0
  out=$ov_main
  ov_main=$(git -C "$OVERLAY_PRIVATE" rev-parse -q --verify 'refs/remotes/origin/main^{commit}') ||
    { pair_held_requeue "fetching private main"; die "overlay: fetching private main failed and $OVERLAY_PRIVATE has no cached origin/main, nothing touched: $(lastline "$out"); re-run"; }
  date=$(git -C "$OVERLAY_PRIVATE" log -1 --format=%cI "$ov_main" 2>/dev/null) || date=unknown
  echo "overlay: fetching private main failed ($(lastline "$out")), so the gate reads the cached origin/main ${ov_main:0:8}, committed $date"
}

# overlay_fetch REF -> the commit REF is on the private checkout's origin, fetched into its objects (a fetch of main also moves its origin/main).
overlay_fetch() {
  local out
  out=$(repo_fetch "$OVERLAY_PRIVATE" "$OVERLAY_FETCH_TIMEOUT" origin "$1") || { printf '%s' "$out"; return 1; }
  git -C "$OVERLAY_PRIVATE" rev-parse FETCH_HEAD 2>&1
}

# overlay_setup: two clones that share their repo's objects (no worktree to register or reap) under the
# cache, and the bats the suites load. A clone is removed on every exit (overlay_done, or the EXIT trap).
# A gate killed past its trap (SIGKILL, an OOM kill, a reboot) leaves its overlay.<pid>, a 1G build with
# overlay_core's target, so every overlay entry that is not a live gate's overlay.<pid> goes first (ar-10933).
overlay_setup() {
  local out v d pid
  ov_dir="${XDG_CACHE_HOME:-$HOME/.cache}/agent-land/overlay.$$"
  for d in "${ov_dir%/*}"/overlay*; do
    pid=${d##*/overlay.}; [[ $pid =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null || rm -rf -- "$d"
  done
  declare -gA ov_memo=()
  { rm -rf "$ov_dir" && mkdir -p "$ov_dir"; } || fail overlay "making $ov_dir"
  # Added to the EXIT trap scratch_open set, which keeps it (lib/scratch.sh).
  exit_trap_add "rm -rf -- $(printf %q "$ov_dir")"
  out=$(git clone -q --shared --no-checkout "$(git rev-parse --path-format=absolute --git-common-dir)" "$ov_dir/pub" 2>&1 &&
    git clone -q --shared --no-checkout "$OVERLAY_PRIVATE" "$ov_dir/priv" 2>&1) || fail overlay "cloning the two trees: $(lastline "$out")"
  for v in "${AGENT_LAND_OVERLAY_VENDOR:-}" "$(git rev-parse --show-toplevel)/tests/vendor" "$PUB/tests/vendor"; do
    [ -n "$v" ] && [ -x "$v/bats-core/bin/bats" ] && [ -d "$v/bats-support" ] && [ -d "$v/bats-assert" ] || continue
    ov_vendor=$v
    return 0
  done
  ov_vendor="$ov_dir/vendor"
  out=$(git -C "$ov_dir/pub" checkout -q --detach "$head" 2>&1 && cd "$ov_dir/pub" && tests/bootstrap.sh 2>&1 && mv tests/vendor "$ov_vendor" 2>&1) ||
    fail overlay "vendoring bats: $(lastline "$out")"
}

overlay_done() { rm -rf "$ov_dir"; }

# overlay_new BASE BASE_PRIV HEAD HEAD_PRIV: ov_new, the cases red with HEAD against HEAD_PRIV and green with
# BASE against BASE_PRIV. Run in this shell, never in $(...), so the memo keeps each run and a fail exits.
# The grep's no-match (status 1) is the usual case, never a failure under agent-land's pipefail; its status 2 still is.
overlay_new() {
  overlay_reds "$1" "$2"
  overlay_reds "$3" "$4"
  # A suite that skips, did not run or is missing at the head is never the base's: it ran nothing, so it counts.
  ov_new=$({ comm -13 <(printf '%s\n' "${ov_memo[$1 $2]}") <(printf '%s\n' "${ov_memo[$3 $4]}")
    grep -E ' \(skipped\)$|: did not run |: missing$' <<<"${ov_memo[$3 $4]}" || [ $? -eq 1 ]; } | sed '/^$/d' | sort -u)
}

# overlay_reds PUB PRIV: ov_memo["PUB PRIV"], "<suite>: <case>" for each case that fails or skips with the public
# tree at PUB and the private one at PRIV (the workflow fails a skip too), and a line for a suite that did not run; sorted.
overlay_reds() {
  local key="$1 $2" s tap out
  [ -z "${ov_memo[$key]+x}" ] || return 0
  overlay_core "$1"
  out=$(git -C "$ov_dir/priv" checkout -qf --detach "$2" 2>&1 && git -C "$ov_dir/priv" clean -qfd 2>&1) ||
    fail overlay "checking out private ${2:0:8}: $(lastline "$out")"
  [ -e "$ov_dir/pub/tests/vendor" ] || ln -s "$ov_vendor" "$ov_dir/pub/tests/vendor"
  ov_memo[$key]=$(for s in $ov_suites; do
    [ -f "$ov_dir/pub/$s" ] || { echo "$s: missing"; continue; }
    tap=$(cd "$ov_dir/pub" && QUEUE_DOC_PRIVATE_REPO="$ov_dir/priv" SETTINGS_PRIVATE_REPO="$ov_dir/priv" DOTFILES_PRIVATE="$ov_dir/priv" \
      timeout "$OVERLAY_SUITE_TIMEOUT" nice tests/vendor/bats-core/bin/bats --tap "$s" 2>&1) || true
    grep -qE '^1\.\.[0-9]+$' <<<"$tap" || { echo "$s: did not run ($(lastline "$tap"))"; continue; }
    sed -nE 's/^not ok [0-9]+ (.*)$/\1/p; s/^ok [0-9]+ (.*) # skip.*$/\1 (skipped)/p' <<<"$tap" | sed "s|^|$s: |"
  done | sort -u)
}

# overlay_core REV: the public clone is checked out at REV and gets REV's agent-core where its .local/bin/agent-core link
# points, built in the dev profile as queue-doc.yml builds it. Why: the tests' sandbox runs that link (P170, P187), the clone
# has no build, and every `agent-core settings` call there exited 127, so settings_registry.bats read red on both sides (ar-10754).
# The build runs in the host's one build slot and scope (build-scope.sh) into $ov_dir/target, which goes with the clones,
# and the binary is copied out, never linked. Each REV builds once per gate ($ov_dir/core.REV), and the base and head builds
# of one gate share the clone's path, so the second reuses the first's deps. A tree with no fleet crate builds nothing, and
# the copy an earlier REV left (the ignored target/ outlives `git clean -fd`) is removed first, so it never runs another
# REV's build; a failed build fails. Why no target kept across landings: the clone's path holds the PID, and fleet's path
# deps (../agent-core) sat outside its workspace before the one workspace (ar-10965; into is where the REV's own agent-core link points), so cargo hashes their absolute path and no landing reused another's
# build; each left about 1G nothing removed, 80G on hp-victus and 206G on razer-laptop in two days (ar-10933).
overlay_core() {
  local crate="$ov_dir/pub/.local/src/fleet" kept="$ov_dir/core.$1" out rc=0 into
  out=$(git -C "$ov_dir/pub" checkout -qf --detach "$1" 2>&1 && git -C "$ov_dir/pub" clean -qfd -e tests/vendor 2>&1) ||
    fail overlay "checking out ${1:0:8}: $(lastline "$out")"
  # Read after the checkout: the link is REV's own, and a REV from before the one workspace points elsewhere.
  into="$ov_dir/pub/.local/bin/$(readlink "$ov_dir/pub/.local/bin/agent-core" 2>/dev/null || echo ../src/target/release/agent-core)" && rm -f "$into"
  [ -f "$crate/Cargo.toml" ] || return 0
  if [ ! -x "$kept" ]; then
    # cargo's stderr is kept for fail; build_run's own is the landing's, so its waiting line shows while it waits.
    out=$(CARGO_TARGET_DIR="$ov_dir/target" build_run '' "$OVERLAY_BUILD_TIMEOUT" sh -c 'exec "$@" 2>&1' sh \
      cargo build --profile dev --locked --quiet --manifest-path "$crate/Cargo.toml" --bin agent-core &&
      cp "$ov_dir/target/debug/agent-core" "$kept.new" 2>&1 && mv -f "$kept.new" "$kept" 2>&1) || rc=$?
    case $rc in
      0) ;;
      75 | 76) overlay_done; die "overlay: $(build_slot_why "$rc") past ${BUILD_ROOM_SECS}s, so agent-core at ${1:0:8} was not built, nothing touched; re-run" ;;
      124) fail overlay "building agent-core at ${1:0:8}: timed out after ${OVERLAY_BUILD_TIMEOUT}s" ;;
      *) fail overlay "building agent-core at ${1:0:8}: $(lastline "${out:-exit $rc}")" ;;
    esac
  fi
  out=$(mkdir -p "${into%/*}" 2>&1 && cp "$kept" "$into" 2>&1) ||
    fail overlay "copying agent-core into the clone at ${1:0:8}: $(lastline "$out")"
}

# overlay_list LINES -> the red cases on one line, "; " between them.
overlay_list() { sed ':a;N;$!ba;s/\n/; /g' <<<"$1"; }

# overlay_private_pr -> <owner>/<repo>#<n> of the open Forgejo .dotfiles-private PR whose first "Item:" line names the item, or
# nothing. Forgejo only: the private repo lives there, under the owner of its checkout's origin (not the public PR's), and GitHub's copy is a mirror whose PR numbers differ;
# a failed search returns 1 with its error.
overlay_private_pr() {
  local hits owner
  [ -n "$item" ] || return 0
  owner=$(checkout_origin_owner "$OVERLAY_PRIVATE")
  [ -n "$owner" ] || { printf 'the origin of %s names no owner' "$OVERLAY_PRIVATE"; return 1; }
  hits=$(pr_open_naming "$item" "$owner") || { printf '%s' "$hits"; return 1; }
  jq -r --arg s "$item" "$FIRST_ITEM_JQ"' [.[] | select(first_item == $s)
    | select(.forge == "fj" and (.repository.nameWithOwner | ascii_downcase | endswith("/.dotfiles-private")))][0] // empty
    | .repository.nameWithOwner + "#" + (.number | tostring)' <<<"$hits"
}
