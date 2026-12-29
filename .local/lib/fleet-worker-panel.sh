# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# fleet-worker-panel.sh - a checkout's git facts where the checkout is. fleet-sessions sources it for
# ahead_files and dirty_paths; fleet_host_panel (fleet-hosts.sh) sends this file's text plus `wp_main` to
# a fleet worker as `bash -c`, so the worker needs agent-panel, git and jq, never this file deployed: the
# script a pass runs there is always the workstation's.
#
# wp_main prints the worker's `agent-panel list --json` rows, each with `git`, its checkout's facts, and
# `wait`, its live processes (wp_wait), and `end`, how its transcript ended (claude_end), in the same ssh call. fleet-sessions turns them into the row's git
# facts (worker_git_facts) and live waits (src/fleet/src/sessions/probes.rs: live_wait, detached_gate, gate_log_idle) and looks its PR up in
# this machine's PR store. Its exit is agent-panel's: 3 is a read with a gap, whose rows still
# print; any other failure prints nothing. A row jq cannot read goes through as it came.
#
# git is {in: "gone"} when the cwd is missing, {in: 0} outside git, else {in: 1, main, origin, branch,
# head, upstream, unpushed, ahead, based, head_at, ahead_paths, dirty}: main is the repo's main checkout (a worker clones each repo at
# the path the workstation has it, so it names the clone there), unpushed the commits on HEAD that no
# remote ref holds, ahead and dirty as ahead_files and dirty_paths count them against origin's default
# branch (unlanded_files: in a submodule, off both its default branch and the superproject's pin), and
# ahead_paths names ahead_files' files and head_at is HEAD's committer epoch (superseded_here in fleet-sessions
# reads both).
#
# wp_base needs merge_proof_ref (agent-merge-proof.sh) and name_remote, and wp_git needs main_checkout
# (both origin-repo.sh) defined first: fleet-sessions sources all three files, and fleet_host_panel sends their texts.

# wp_base <dir> -> the default branch of the remote that names <dir>'s repo (name_remote), as a ref name
# (merge_proof_ref); nothing when it has none. Thinner than fleet-sessions' default_base, which needs gh
# and this machine's cache: a clone with both an origin and a Forgejo remote reads origin, so a repo
# whose canonical remote is not origin (a Forgejo mirror) can read more files ahead there.
wp_base() {
  MERGE_PROOF_REMOTE="$(name_remote "$1")" merge_proof_ref "$1" && echo
}

# ahead_files <dir> <base>: files the branch changed since the merge base whose content in
# HEAD the base has not had. A squash-merged branch, or a local merge commit
# whose content is already on origin, changed files that origin now has, so it counts 0.
# A branch that merged main while main merged it has two merge bases (a criss-cross); a file
# the branch only took in from the base differs from one of them, so it must differ from all.
# A file the base took and then changed again is landed too (not_landed), as is a submodule pin the
# base has moved past (ar-89: ucp agent-2 and agent-57 read STALLED after squash #1521 and #1580).
ahead_files() {
  ahead_paths "$@" | grep -c . || true
}

# ahead_paths <dir> <base>: the files ahead_files counts, one repo-relative path per line.
ahead_paths() {
  local d="$1" base="$2" mbs mb changed
  mbs="$(git -C "$d" merge-base --all "$base" HEAD 2>/dev/null)" && [ -n "$mbs" ] || return 0
  changed="$(git -C "$d" diff --name-only "$base" HEAD 2>/dev/null | sort)"
  while read -r mb; do
    [ -n "$changed" ] || break
    changed="$(comm -12 <(git -C "$d" diff --name-only "$mb" HEAD 2>/dev/null | sort) <(printf '%s\n' "$changed"))"
  done <<<"$mbs"
  [ -z "$changed" ] || not_landed "$d" "$base" "$mbs" "$changed"
}

# not_landed <dir> <base> <merge bases> <paths, one per line>: the paths whose HEAD content the base has
# not kept, one per line. A path is landed when the base tip differs from every merge base there (a base
# that reverted the path holds none of the branch's work) and one of these holds:
#   - a base commit the branch lacks (HEAD..base, a merge by its first-parent diff) gave it HEAD's mode and
#     blob or pin, so a squash the base then moved past counts 0;
#   - a submodule pin (G below): HEAD moved it forward from every merge base's to a commit the base's pin
#     descends from (checked only where the submodule is checked out);
#   - a file (F below): a base commit carries the branch's change to it, at the same place (patch_landed).
# Only the paths that differ from the base tip and every merge base get here, so the walk is bounded by
# them. A path git quotes (core.quotePath) matches no pathspec and still counts, as diff --name-only named it.
not_landed() {
  local d="$1" base="$2" mbs="$3" top kind sha p bpin mb fwd
  local -a ps
  top="$(git -C "$d" rev-parse --show-toplevel 2>/dev/null)" || { printf '%s\n' "$4"; return 0; }
  mapfile -t ps <<<"$4"
  {
    # P first: the awk below needs every path before a merge base closes.
    printf 'P\t%s\n' "${ps[@]}"
    git -C "$top" --literal-pathspecs log --no-renames --diff-merges=first-parent --format= --raw --no-abbrev \
      "HEAD..$base" -- "${ps[@]}" 2>/dev/null \
      | awk -F'\t' '/^:/ { split($1, f, " "); print "S\t" f[2] " " f[4] "\t" $2 }'
    # "<tag>\t<mode> <sha>\t<path>" for each path HEAD (H), the base tip (B) and each merge base (M) has.
    while read -r kind rev; do
      git -C "$top" --literal-pathspecs ls-tree -r "$rev" -- "${ps[@]}" 2>/dev/null \
        | awk -F'\t' -v t="$kind" '{ split($1, f, " "); print t "\t" f[1] " " f[3] "\t" $2 }'
      [ "$kind" != M ] || printf 'M\t-\t\n'
    done < <(printf 'H HEAD\nB %s\n' "$base"; sed 's/^/M /' <<<"$mbs")
  } | awk -F'\t' '
    # A path a tree lacks reads as the all-zero blob, which git log --raw gives a deletion.
    function ent(e) { return e == "" ? "000000 0000000000000000000000000000000000000000" : e }
    function sha(e) { split(ent(e), f, " "); return f[2] }
    $1 == "S" { seen[$3 "\t" $2] = 1; next }
    $1 == "H" { head[$3] = $2; next }
    $1 == "B" { tip[$3] = $2; next }
    # One M record with an empty path closes a merge base: a path it lacked compares as absent.
    $1 == "M" && $3 == "" { for (p in want) if (sha(tip[p]) == sha(mbe[p])) reverted[p] = 1; delete mbe; nmb++; next }
    $1 == "M" { mbe[$3] = $2; next }
    { want[$2] = 1; order[++n] = $2 }
    # Each path left: R the base reverted (counts), G a submodule pin, F a file, as "<kind>\t<pin or ->\t<path>".
    END {
      if (!nmb) for (p in want) reverted[p] = 1
      for (i = 1; i <= n; i++) {
        p = order[i]; h = head[p]; s = sha(h); split(h, f, " ")
        if (!(p in reverted) && ((p "\t" ent(h)) in seen)) continue
        if (p in reverted) print "R\t-\t" p; else if (f[1] == "160000") print "G\t" s "\t" p; else print "F\t-\t" p
      }
    }' \
  | while IFS=$'\t' read -r kind sha p; do
      if [ "$kind" = G ] && [ -e "$top/$p/.git" ] \
        && bpin="$(git -C "$top" rev-parse -q --verify "$base:$p" 2>/dev/null)" \
        && GIT_NO_LAZY_FETCH=1 git -C "$top/$p" merge-base --is-ancestor "$sha" "$bpin" 2>/dev/null; then
        # A pin moved back to an older commit is the branch's change, though the base descends from it.
        fwd=1
        while read -r mb; do
          GIT_NO_LAZY_FETCH=1 git -C "$top/$p" merge-base --is-ancestor "$sha" "$(git -C "$top" rev-parse -q --verify "$mb:$p" 2>/dev/null)" 2>/dev/null && fwd=0
        done <<<"$mbs"
        [ "$fwd" = 0 ] || continue
      fi
      if [ "$kind" = F ] && patch_landed "$top" "$base" "$mbs" "$p"; then continue; fi
      printf '%s\n' "$p"
    done
}

# patch_landed <top> <base> <merge bases> <path>: exit 0 when a first-parent commit in HEAD..<base> carries the
# branch's own change to <path> (its diff from a merge base) and no newer one there carries it reversed. A squash
# whose base had changed the file since the branch point gave it no blob HEAD has (2026-11-28 agent-7 and agent-16:
# #3887 moved .local/bin/fleet-bench before squash #3895, ar-7881). Diffs have no context (-U0), so a base edit next
# to the branch's hunk still matches; a -U0 patch-id ignores where a hunk sits, so each match must also pass
# patch_at. The commit list is read whole before any decision: a reader that stops early would SIGPIPE git under
# fleet-sessions' pipefail and read a landed squash as ahead.
# The diff patch_landed and patch_at take: no context, binary in full, no renames, no user diff driver or color.
WP_DIFF0=(-U0 --binary --no-renames --no-ext-diff --no-textconv --no-color)
patch_landed() {
  local top="$1" base="$2" p="$4" mb fwd rev ids id c
  local -a g=(git -C "$top" --literal-pathspecs) o=("${WP_DIFF0[@]}")
  # One list for every merge base, and none to read when no base commit touches the path.
  ids="$("${g[@]}" log -p "${o[@]}" --first-parent --topo-order --diff-merges=first-parent --format='commit %H' \
    "HEAD..$base" -- "$p" 2>/dev/null | git -C "$top" patch-id --stable 2>/dev/null)"
  [ -n "$ids" ] || return 1
  while read -r mb; do
    fwd="$("${g[@]}" diff "${o[@]}" "$mb" HEAD -- "$p" 2>/dev/null | git -C "$top" patch-id --stable 2>/dev/null | cut -d' ' -f1)"
    [ -n "$fwd" ] || continue
    rev="$("${g[@]}" diff "${o[@]}" HEAD "$mb" -- "$p" 2>/dev/null | git -C "$top" patch-id --stable 2>/dev/null | cut -d' ' -f1)"
    # Newest first: a reversal met before a match means the base took the change back out.
    while read -r id c; do
      [ "$id" != "$rev" ] || break
      if [ "$id" = "$fwd" ] && patch_at "$top" "$c" "$mb" "$p"; then return 0; fi
    done <<<"$ids"
  done <<<"$3"
  return 1
}

# patch_at <top> <commit> <merge base> <path>: exit 0 when the branch's change to <path> (merge base to HEAD), put on
# <commit>'s first parent, gives exactly <commit>'s <path>, and <commit> has HEAD's mode there when the branch changed
# it. A base commit that made the same text change on another line fails, as that line on the base still holds the
# old text. Two ways to put it, either one enough: a 3-way merge-file, which places a pure insertion the base has
# shifted, and the -U0 patch through git apply, which takes an edit next to one the base made (merge-file conflicts).
# Both run outside any repo and any user or system config (apply.whitespace, autocrlf), in a scratch dir.
patch_at() {
  local top="$1" c="$2" mb="$3" p="$4" d want got rc=1 m_mb m_head
  local -a g=(git -C "$top" --literal-pathspecs) iso=(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null)
  m_mb="$("${g[@]}" ls-tree "$mb" -- "$p" 2>/dev/null | cut -d' ' -f1)"
  m_head="$("${g[@]}" ls-tree HEAD -- "$p" 2>/dev/null | cut -d' ' -f1)"
  [ "$m_mb" = "$m_head" ] || [ "$("${g[@]}" ls-tree "$c" -- "$p" 2>/dev/null | cut -d' ' -f1)" = "$m_head" ] || return 1
  want="$(git -C "$top" rev-parse -q --verify "$c:$p" 2>/dev/null)"
  d="$(mktemp -d)" || return 1
  mkdir -p "$d/t/$(dirname -- "$p")"
  # A side that lacks the path is an empty file to merge-file; to git apply the parent's file is simply absent.
  git -C "$top" cat-file blob "$c^:$p" >"$d/parent" 2>/dev/null && cp -- "$d/parent" "$d/t/$p"
  git -C "$top" cat-file blob "$mb:$p" >"$d/mb" 2>/dev/null
  git -C "$top" cat-file blob "HEAD:$p" >"$d/head" 2>/dev/null
  # The repo's own hash, so a sha256 repo compares like for like.
  if [ -n "$want" ] && "${iso[@]}" git merge-file -p "$d/parent" "$d/mb" "$d/head" >"$d/merged" 2>/dev/null \
    && [ "$(git -C "$top" hash-object --no-filters -- "$d/merged" 2>/dev/null)" = "$want" ]; then
    rc=0
  elif "${g[@]}" diff "${WP_DIFF0[@]}" "$mb" HEAD -- "$p" >"$d/patch" \
    && (cd "$d/t" && "${iso[@]}" GIT_CEILING_DIRECTORIES="$d" git apply --unidiff-zero --whitespace=nowarn ../patch) 2>/dev/null; then
    got=''
    [ ! -f "$d/t/$p" ] || got="$(git -C "$top" hash-object --no-filters -- "$d/t/$p" 2>/dev/null)"
    [ "$got" != "$want" ] || rc=0
  fi
  rm -rf -- "$d"
  return "$rc"
}

# submodule_pin <dir> [<base reader>] -> the commit the superproject's default branch pins for <dir> (when
# <dir> is a submodule and this clone has that commit), else nothing. <base reader> names that branch for
# the superproject: wp_base by default, and the pass reader (fetch, then default_base) in a pass. A submodule's own default
# branch says nothing about what landed: the pin may sit on a pin-merge commit another session owns, off
# master by design (2026-11-16 unity-core-playground-agent-20 read STALLED "3 file(s) not on the default
# branch" with a clean tree and HEAD the pin on origin/main).
submodule_pin() {
  local d="$1" read_base="${2:-wp_base}" sup top rel base pin
  sup="$(git -C "$d" rev-parse --show-superproject-working-tree 2>/dev/null)"
  [ -n "$sup" ] || return 0
  top="$(git -C "$d" rev-parse --show-toplevel 2>/dev/null)"
  rel="${top#"$sup"/}"
  base="$("$read_base" "$sup")"
  [ -n "$base" ] || return 0
  pin="$(git -C "$sup" ls-tree "$base" -- "$rel" 2>/dev/null | awk '$2 == "commit" { print $3; exit }')"
  [ -n "$pin" ] && GIT_NO_LAZY_FETCH=1 git -C "$d" cat-file -e "$pin^{commit}" 2>/dev/null && echo "$pin"
  return 0
}

# unlanded_files <dir> <base> [<base reader>] -> ahead_files against <base>, except that in a submodule
# work is landed once it is on <base> or pinned by the superproject's default branch (submodule_pin, with
# <base reader>): the files off both. The one count every reader of "not on the default branch" takes.
unlanded_files() {
  local d="$1" base="$2" ahead pin pahead
  ahead="$(ahead_files "$d" "$base")"
  if [ "$ahead" -gt 0 ]; then
    pin="$(submodule_pin "$d" "${3:-wp_base}")"
    if [ -n "$pin" ]; then
      pahead="$(ahead_files "$d" "$pin")"
      [ "$pahead" -lt "$ahead" ] && ahead="$pahead"
    fi
  fi
  echo "$ahead"
}

# base_unignored <dir> [<base>]: the NUL-separated status records on stdin, less each untracked one the
# .gitignore files on <base> cover. A branch cut before the base ignored a path holds it untracked until
# it merges the base, and that is build output, not dirt (ar-11625: dotfiles-agent-8 read STALLED on
# .local/src/target/, ignored on main since #6691). check-ignore runs on a scratch tree holding only the
# base's .gitignore files, so every level reads as the base has it; info/exclude and the user's still apply.
base_unignored() {
  local d="$1" base="${2:-}" t gd e p
  local -a recs=() untracked=()
  local -A gone=()
  mapfile -d '' recs
  for e in "${recs[@]}"; do [ "${e:0:3}" != '?? ' ] || untracked+=("${e:3}"); done
  # A branch whose .gitignore files match the base's already reads its rules: no scratch tree per tick.
  if [ -n "$base" ] && [ "${#untracked[@]}" -gt 0 ] \
    && ! git -C "$d" diff --quiet HEAD "$base" -- ':(glob)**/.gitignore' 2>/dev/null \
    && gd="$(git -C "$d" rev-parse --absolute-git-dir 2>/dev/null)" && t="$(mktemp -d)"; then
    while IFS= read -r -d '' p; do
      mkdir -p "$t/$(dirname -- "$p")" && git -C "$d" cat-file blob "$base:$p" >"$t/$p" 2>/dev/null
    done < <(git -C "$d" ls-tree -r -z --name-only "$base" 2>/dev/null | grep -zE '(^|/)\.gitignore$')
    while IFS= read -r -d '' p; do gone["$p"]=1; done \
      < <(printf '%s\0' "${untracked[@]}" | git --git-dir="$gd" --work-tree="$t" check-ignore --no-index -z --stdin 2>/dev/null)
    rm -rf -- "$t"
  fi
  for e in "${recs[@]}"; do [ "${e:0:3}" = '?? ' ] && [ -n "${gone[${e:3}]:-}" ] || printf '%s\0' "$e"; done
}

# dirty_paths <dir> <edited files, one absolute path per line> [<foreign>] [<base>]: the session's dirty
# files, one repo-relative path per line, less the untracked ones <base> ignores (base_unignored). In its
# own worktree (under ~/.worktrees/) every dirty file is its own. A repo's main checkout is shared with the human and other sessions, so there
# only the files this session edited count: the human's half-done config is not this
# session's to land. <foreign> (1) marks a worktree the session edited that is not its own
# cwd (edited_work_blockers): there a submodule pointer is another writer's (foreign_pin).
# -z: no quoting of odd names; --no-renames: one record per path.
dirty_paths() {
  local d="$1" edited="$2" foreign="${3:-}" base="${4:-}" top
  # Recursive status across many worktrees multiplies index reader and preload threads.
  # Keep these scans serial without changing the repo config or hiding submodule dirt. A read takes
  # no optional index.lock: a pass killed mid-scan would leave one and fail the repo's next commit.
  case "$d/" in
    "$HOME/.worktrees/"*)
      git --no-optional-locks -C "$d" -c index.threads=1 -c core.preloadIndex=false status --porcelain -z --no-renames 2>/dev/null \
        | base_unignored "$d" "$base" | while IFS= read -r -d '' e; do
            submodule_noise "$d" "$e" || { [ -n "$foreign" ] && foreign_pin "$d" "${e:3}" "$edited"; } || printf '%s\n' "${e:3}"
          done; return ;;
  esac
  [ -n "$edited" ] || return 0
  top="$(git -C "$d" rev-parse --show-toplevel 2>/dev/null)" || return 0
  # -uall: an untracked file inside a new dir is listed by name, as edited_files names it.
  git --no-optional-locks -C "$d" -c index.threads=1 -c core.preloadIndex=false status --porcelain -z --no-renames -uall 2>/dev/null \
    | base_unignored "$d" "$base" | while IFS= read -r -d '' e; do submodule_noise "$top" "$e" || printf '%s/%s\n' "$top" "${e:3}"; done \
    | grep -xFf <(printf '%s\n' "$edited" | xargs -r -d '\n' realpath -m -- 2>/dev/null | grep .) \
    | cut -c"$(( ${#top} + 2 ))"-
}

# submodule_noise <dir> <status record>: a submodule entry that is not the session's work, by
# empty_submodule or moved_pin. Never a plain file.
submodule_noise() {
  local d="$1" e="$2"
  empty_submodule "$d" "${e:3}" || { [ "${e:0:2}" = " M" ] && moved_pin "$d" "${e:3}"; }
}

# foreign_pin <dir> <path> <edited files>: a submodule pointer in a worktree the session edited but
# does not sit in, with no edited path at or inside that submodule. The session that owns that tree,
# or a canary cut at an old commit, moved or staged the pin (a staged pin moved_pin keeps), so it is
# not this session's to land (ar-5937). Only a bare pointer: a working or untracked file inside the
# submodule, or a commit there no remote ref holds, is work a Bash edit (not in edited_files) may have
# made, so it stays dirt. -z and literal pathspecs: odd names match as status -z prints them.
foreign_pin() {
  local d="$1" path="$2" edited="$3" sub f mode=
  [ -e "$d/$path/.git" ] || return 1
  IFS= read -r -d ' ' mode < <(git --literal-pathspecs -C "$d" ls-files -s -z -- "$path" 2>/dev/null)
  [ "$mode" = 160000 ] || return 1
  sub="$(realpath -m -- "$d/$path")"
  while IFS= read -r f; do
    [[ "$f" == "$sub" || "$f" == "$sub"/* ]] && return 1
  done < <(printf '%s\n' "$edited" | xargs -r -d '\n' realpath -m -- 2>/dev/null)
  [ -z "$(git -C "$d/$path" rev-list -1 HEAD --not --remotes 2>/dev/null)" ] || return 1
  [ -z "$(git --no-optional-locks -C "$d/$path" -c index.threads=1 -c core.preloadIndex=false status --porcelain --ignore-submodules=none 2>/dev/null)" ]
}

# moved_pin <dir> <path>: a submodule whose checkout sits at another commit than the index pin
# (` M`, nothing staged) with its own tree clean. A canary worktree cut at an old commit reads it
# for the pointers the stow and the shared clones moved on (.local/src/android-suite, gungan:
# ar-4016, razer dotfiles-agent-17 and -18 read STALLED). A staged pin, a commit no remote ref
# holds, or any working or untracked file inside the submodule is still the session's work.
moved_pin() {
  local d="$1" path="$2" mode
  mode="$(git -C "$d" ls-tree HEAD -- "$path" 2>/dev/null)" && [ "${mode%% *}" = 160000 ] || return 1
  [ -e "$d/$path/.git" ] || return 1
  # A commit no remote ref holds is the session's own unpushed work, however the pin reads.
  [ -z "$(git -C "$d/$path" rev-list -1 HEAD --not --remotes 2>/dev/null)" ] || return 1
  [ -z "$(git --no-optional-locks -C "$d/$path" -c index.threads=1 -c core.preloadIndex=false status --porcelain --ignore-submodules=none 2>/dev/null)" ]
}

# empty_submodule <dir> <path>: a submodule cloned with --no-checkout has HEAD but no index entries
# or working files, so status reports every file as a staged deletion though nothing was touched
# (ar-1057: finished sessions read STALLED). Only at the unchanged pin; a populated index, a working
# file or a staged or content-dirty moved pin is still dirt (an unstaged clean one is moved_pin's).
empty_submodule() {
  local d="$1" path="$2" pin staged head gitdir files
  [ -e "$d/$path/.git" ] || return 1
  pin="$(git -C "$d" rev-parse "HEAD:$path" 2>/dev/null)" || return 1
  staged="$(git -C "$d" rev-parse ":$path" 2>/dev/null)" || return 1
  head="$(git -C "$d/$path" rev-parse HEAD 2>/dev/null)" || return 1
  [ "$pin" = "$head" ] && [ "$staged" = "$head" ] || return 1
  # No index file at all: a `git rm -r .` leaves an empty one, and that deletion is real dirt.
  gitdir="$(git -C "$d/$path" rev-parse --absolute-git-dir 2>/dev/null)" || return 1
  [ ! -e "$gitdir/index" ] || return 1
  files="$(find "$d/$path" -mindepth 1 -name .git -prune -o ! -type d -print -quit 2>/dev/null)" || return 1
  [ -z "$files" ] || return 1
  files="$(git -C "$d/$path" ls-files 2>/dev/null)" || return 1
  [ -z "$files" ]
}

# wp_git <dir> <edited files> -> the row's `git` object. `based` says HEAD shares history with the base,
# so an `ahead` of 0 was measured, not a count ahead_files could not make (no merge base reads 0).
wp_git() {
  local d="$1" edited="$2" main base up origin ahead apaths=""
  [ -n "$d" ] && [ -d "$d" ] || { echo '{"in":"gone"}'; return; }
  git -C "$d" rev-parse --git-dir >/dev/null 2>&1 || { echo '{"in":0}'; return; }
  # A credential in an https remote stays on the worker: the rows are published (worker-panel.json).
  origin="$(name_url "$d")"
  [[ "$origin" =~ ^([a-z+]+://)[^/@]+@(.*)$ ]] && origin="${BASH_REMATCH[1]}${BASH_REMATCH[2]}"
  main="$(main_checkout "$d")"
  base="$(wp_base "$d")"
  up="$(git -C "$d" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null)"
  ahead="$(unlanded_files "$d" "$base")"
  # The names only for a short list: superseded_here needs them for a draft branch, and a stale clone far
  # behind its base would ship thousands per row. Past the cap the list is empty, which holds the branch.
  [ "${ahead:-0}" = 0 ] || [ "$ahead" -gt "${WP_AHEAD_PATHS_MAX:-100}" ] || apaths="$(ahead_paths "$d" "$base")"
  dirty_paths "$d" "$edited" "" "$base" | jq -Rsc \
    --arg main "$main" \
    --arg origin "$origin" \
    --arg branch "$(git -C "$d" rev-parse --abbrev-ref HEAD 2>/dev/null)" \
    --arg head "$(git -C "$d" rev-parse -q --verify HEAD 2>/dev/null)" \
    --arg up "${up#*/}" \
    --arg unpushed "$(git -C "$d" rev-list --count HEAD --not --remotes 2>/dev/null)" \
    --arg ahead "$ahead" \
    --arg based "$(git -C "$d" merge-base HEAD "$base" >/dev/null 2>&1 && echo 1)" \
    --arg apaths "$apaths" \
    --arg hat "$(git -C "$d" log -1 --format=%ct HEAD 2>/dev/null)" \
    '{in: 1, $main, $origin, $branch, $head, upstream: $up, unpushed: ($unpushed | tonumber? // 0),
      ahead: ($ahead | tonumber? // 0), based: ($based == "1"), head_at: ($hat | tonumber? // null),
      ahead_paths: ($apaths | split("\n") | map(select(. != ""))), dirty: (split("\n") | map(select(. != "")))}'
}

# Files under a session's worktree a running gate writes to: a write within the transcript's idle minutes is
# activity (probes.rs gate_log_idle, ar-42). Here so a worker reads the same list (wp_wait).
: "${FLEET_GATE_LOGS:=Logs/gate.txt Logs/gate-and-land.out}"

# proc_snapshot <prefix>: every process's "pid<TAB>ppid" in <prefix>.ppid and "pid<TAB>cwd" in <prefix>.cwd, each
# moved into place whole and .cwd last, so a reader that sees .cwd (wp_procs, in another row shard) sees both. Its twin on
# this machine is probes.rs Snap, which reads and writes the same files: a change here changes both.
proc_snapshot() {
  local t="$1.$BASHPID"   # expanded here: a pipeline's redirection expands in its own process
  ps -e -o pid=,ppid= 2>/dev/null | awk '{ print $1 "\t" $2 }' > "$t.ppid"
  mv -f "$t.ppid" "$1.ppid"
  ls -l /proc/[0-9]*/cwd 2>/dev/null | sed -nE 's|^.* /proc/([0-9]+)/cwd -> (.*)$|\1\t\2|p' > "$t.cwd" || :   # ls fails on a process that exits mid-read, whatever it listed
  mv -f "$t.cwd" "$1.cwd"
}

# wp_procs <snapshot prefix|""> <cwd> [<claude pid>] -> "pid<TAB>command line" of each process running in <cwd> or
# below it, or below the claude whatever its cwd, less this shell's ancestors and a process with no argv. The
# snapshot is proc_snapshot's, taken on first use; with no prefix the call takes and drops its own. A worker sends
# these lines in its row's `wait` (wp_wait); fleet-sessions reads local rows with its twin, probes.rs procs_of.
wp_procs() {
  local snap="$1" cwd root="${3:-0}" own="" kind pid cmd pick
  cwd="$(realpath "$2" 2>/dev/null)" || return 0
  [[ "$root" =~ ^[0-9]+$ ]] && [ "$root" -gt 1 ] || root=0
  [ -n "$snap" ] || { own="$(mktemp)" || return 0; snap="$own"; }
  [ -f "$snap.cwd" ] || proc_snapshot "$snap"
  local -A skip=()
  # The ancestors (skip), then each process running in <cwd> or below it, or below the claude.
  # The cwd goes in by ENVIRON, not -v, which would read a backslash in it as an escape. FILENAME, not NR == FNR,
  # splits the two files: an empty ppid file (ps failed) must not swallow the cwd lines.
  pick="$({ awk -F'\t' -v me="$$" '{ up[$1] = $2 } END { for (p = me; p > 1; p = up[p]) { print "S\t" p; if (!(p in up)) break } }' "$snap.ppid"
    LW_CWD="$cwd" awk -F'\t' -v r="$root" '
      BEGIN { c = ENVIRON["LW_CWD"] }
      FILENAME == ARGV[1] { up[$1] = $2; next }
      { p = $1
        if (r > 1) { x = up[p]; n = 0; while (x > 1 && x != r && (x in up) && n++ < 64) x = up[x]; if (x == r) { print "P\t" p; next } }
        if ($2 == c || index($2, c "/") == 1) print "P\t" p }' "$snap.ppid" "$snap.cwd"
  } )"
  [ -z "$own" ] || rm -f "$own" "$own".*
  while IFS=$'\t' read -r kind pid; do [ "$kind" != S ] || skip[$pid]=1; done <<<"$pick"
  while IFS=$'\t' read -r kind pid; do
    [ "$kind" = P ] && [ -z "${skip[$pid]:-}" ] || continue
    cmd="$(tr '\0\n\t' '   ' 2>/dev/null < "/proc/$pid/cmdline")"   # one record a process, whatever its argv holds
    [ -z "$cmd" ] || printf '%s\t%s\n' "$pid" "$cmd"
  done <<<"$pick"
}

# checkout_alone <cwd> <target> <rows: agent-panel lines> -> exit 0 when <cwd> is in a git checkout other than $HOME that no
# other row (by its target) has its cwd in, above or below. A gate detached from its claude is tied to a session only by
# its cwd, so a checkout another live row shares, or $HOME, which holds every worktree, names nobody's gate (detached_gate).
# Twin: probes.rs checkout_alone, for local rows.
checkout_alone() {
  local top
  [ -n "$1" ] || return 1   # git -C "" reads the current directory
  top="$(git -C "$1" rev-parse --show-toplevel 2>/dev/null)" && [ "$top" != "$HOME" ] || return 1
  # -R and fromjson?: a line that is not a row is skipped, so it cannot fail the read and make every row alone.
  ! jq -eR --arg t "$2" --arg top "$top" 'fromjson? | objects | select(.target != $t and ((.cwd // "") as $c
    | $c == $top or ($c | startswith($top + "/")) or ($top | startswith($c + "/"))))' <<<"$3" >/dev/null 2>&1
}

# gate_log_min <root> [<file>...] -> the minutes since the newest write to a FLEET_GATE_LOGS file under <root> or to
# a <file>, or nothing when none exists (a write stamped in the future counts as none). Twin: probes.rs gate_log_min.
gate_log_min() {
  local root="$1" f m age now min=""; shift
  local -a logs=()
  read -ra logs <<<"$FLEET_GATE_LOGS"
  logs=("${logs[@]/#/$root/}" "$@")
  now="$(date +%s)"
  for f in "${logs[@]}"; do
    m="$(stat -c %Y "$f" 2>/dev/null)" || continue
    age=$(( (now - m) / 60 ))
    [ "$age" -ge 0 ] && { [ -z "$min" ] || [ "$age" -lt "$min" ]; } && min="$age"
  done
  [ -z "$min" ] || echo "$min"
}

# wp_wait <cwd> <claude pid> <target> <rows: agent-panel lines> <snapshot prefix> -> the row's `wait`, the process facts
# fleet-sessions reads on this machine from /proc, read where the session runs: {procs: [[pid, seconds running,
# command line], ...] (wp_procs, each line cut at 500 characters), alone (checkout_alone), log_min (gate_log_min, or
# null)}. A worker row's gate was never seen without them: 2026-11-29 razer unity-core-playground-agent-10 read STALLED
# 1.7h while its gate-and-land.sh ran (ar-7461).
wp_wait() {
  local cwd="$1" root="" alone=false lines="" pids
  if [ -n "$cwd" ] && [ -d "$cwd" ]; then
    if checkout_alone "$cwd" "$3" "$4"; then alone=true; fi
    root="$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null)" || root="$cwd"
    lines="$(wp_procs "$5" "$cwd" "$2")"
  fi
  pids="$(cut -f1 <<<"$lines" | paste -sd, -)"
  # "pid<TAB>age<TAB>cmd": one ps for the ages; a process gone since the snapshot drops out.
  [ -z "$pids" ] || lines="$(awk -F'\t' 'FILENAME == ARGV[1] { split($0, a, " "); age[a[1]] = a[2]; next }
      ($1 in age) { print $1 "\t" age[$1] "\t" substr($2, 1, 500) }' <(ps -o pid=,etimes= -p "$pids" 2>/dev/null) - <<<"$lines")"
  # bounded: a number, flag or timestamp
  jq -Rsc --argjson alone "$alone" --arg log "$([ -z "$root" ] || gate_log_min "$root")" '
    {procs: (split("\n") | map(select(. != "") | split("\t") | [(.[0] | tonumber), (.[1] | tonumber), (.[2:] | join("\t"))])),
     alone: $alone, log_min: ($log | tonumber? // null)}' <<<"$lines"
}

# The rows are built in WP_ROW_SHARDS shards at once, in the panel's order: one at a time, the workstation's 71 rows took
# 22.8 s of a razer pass, and every remote row waits on this read before a shard there builds it, so razer's ticks ran
# past fleet-state.service's 120 s timeout (2026-12-08, ar-8353).
: "${WP_ROW_SHARDS:=4}"   # mechanism: how a pass fits its unit's timeout, not a policy; 1 is the serial loop
# wp_main -> this machine's agent-panel rows, each with its `git` (wp_git) and `wait` (wp_wait); agent-panel's exit.
wp_main() {
  local out rc=0 snap dir k pids=()
  out="$(agent-panel list --json)" || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || return "$rc"
  # One /proc read for every row's wait.
  snap="$(mktemp)" && proc_snapshot "$snap" || snap=""
  if [[ "$WP_ROW_SHARDS" =~ ^[1-9][0-9]*$ ]] && [ "$WP_ROW_SHARDS" -gt 1 ] && dir="$(mktemp -d)"; then
    for (( k = 0; k < WP_ROW_SHARDS; k++ )); do wp_rows "$dir" "$out" "$snap" & pids+=("$!"); done
    wait "${pids[@]}"   # the shards only: a caller's own jobs are not this read's
    cat "$dir"/[0-9]* 2>/dev/null   # zero-padded names: the glob's order is the panel's
    rm -rf "$dir"
  else
    wp_rows - "$out" "$snap"
  fi
  [ -z "$snap" ] || rm -f "$snap" "$snap".*
  return "$rc"
}

# wp_rows <dir|-> <agent-panel lines> <snapshot prefix> -> each row with its `git` and `wait` (wp_row), on stdout for -.
# As one of wp_main's shards, it claims the next row no shard has by mkdir <dir>/.<n> (atomic on any worker, where flock
# may be missing) and moves it whole to <dir>/<n, zero-padded>, so a shard that dies mid-row leaves no half row for the join.
wp_rows() {
  local i=0 row name
  while IFS= read -r row; do
    i=$((i + 1))
    [ -n "$row" ] || continue
    if [ "$1" = - ]; then wp_row "$row" "$2" "$3"; continue; fi
    mkdir "$1/.$i" 2>/dev/null || continue
    printf -v name '%s/%08d' "$1" "$i"
    wp_row "$row" "$2" "$3" > "$1/.$i/row" && mv -f "$1/.$i/row" "$name"
  done <<<"$2"
}

# wp_row <row> <agent-panel lines> <snapshot prefix> -> the row with its `git` (wp_git), `wait` (wp_wait) and `end` (claude_end's line, only when the transcript ended on one).
wp_row() {
  local row="$1" f g w e=""
  # One jq: the cwd, the claude pid, the target, the transcript, then each edited file on its own line. A row it cannot read reads as
  # gone, and the merge below passes it through as it came.
  mapfile -t f < <(jq -r '.cwd // "", (.pid // 0 | tostring), .target // "", .transcript // "", (.edited_files // [])[]' <<<"$row" 2>/dev/null)
  g="$(wp_git "${f[0]:-}" "$(printf '%s\n' "${f[@]:4}")")"
  w="$(wp_wait "${f[0]:-}" "${f[1]:-0}" "${f[2]:-}" "$2" "$3")" || w=null
  # `end`: how the transcript ended (claude_end, sent with this file), for the one fact only the worker can read: the transcript is there.
  if declare -F claude_end >/dev/null; then e="$(claude_end "${f[3]:-}")" || e=""; fi
  jq -c --slurpfile g <(printf '%s\n' "$g") --slurpfile w <(printf '%s\n' "${w:-null}") --arg e "$e" \
    '. + {git: $g[0], wait: $w[0]} + (if $e != "" then {end: $e} else {} end)' <<<"$row" 2>/dev/null || printf '%s\n' "$row"
}
# Rust or bash: Rust, `src/sessions/gitfacts.rs`: the git facts fleet-sessions' Rust sources it for (`dirty_paths`, `unlanded_files`, `ahead_paths`) move there and the panel calls them | carried by: are-we-positivel-all-glittery-sutherland P8 | system: sessions
