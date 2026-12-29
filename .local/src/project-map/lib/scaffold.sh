# shellcheck shell=bash disable=SC2154
# scaffold.sh - `project-map add --scaffold`: cut a new project's code from its
# type's template. Sourced by project-map, which supplies die, project_known, project_repo_path
# and cmd_add's locals: scaffold_plan and scaffold_cut assign the caller's repo, path, branch
# and repo_dir (bash dynamic scope), and check_repo_dir reads its $map.
#
# Templates are data, in .config/project-map/scaffold.json (PROJECT_MAP_SCAFFOLD overrides):
#   { "<type>": { "git": <url>, "dest": <dir> } }                    clone, drop history, git init
#   { "<type>": { "repo": <key>, "path": <rel>, "branch": <b>, "run": [<argv>...] } }
#                                          run a generator in that registered repo, register path
# {name} in path and run is the project name. A type with no entry is refused.

SCAFFOLD_FILE="${PROJECT_MAP_SCAFFOLD:-$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../../../.config/project-map/scaffold.json}"
# What a scaffold cut, so a later failure or an interrupt removes exactly that; cleared once
# the project is registered. The EXIT trap project-map sets runs undo_scaffold.
SCAFFOLD_CREATED=""
SC_GIT="" SC_DIR="" SC_TARGET="" SC_BRANCH="" SC_RUN=()

undo_scaffold() {
  [ -z "$SCAFFOLD_CREATED" ] || rm -rf -- "$SCAFFOLD_CREATED"
  SCAFFOLD_CREATED=""
  # A generator may also edit files outside its folder (lockfile, workspace list); those are
  # not ours to reset, so say so.
  if [ -n "$SC_DIR" ] && [ -z "$SC_GIT" ] && [ -n "$(git -C "$SC_DIR" status --porcelain 2>/dev/null)" ]; then
    echo "project-map: the generator left changes in $SC_DIR; review git -C $SC_DIR status" >&2
  fi
}

# check_repo_dir <dir> -- the checks a --repo-dir must pass; prints the resolved root.
check_repo_dir() {
  local dir="$1" top
  [ -d "$dir" ] || die "--repo-dir $dir is not a directory"
  dir="$(realpath "$dir")"
  top="$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null)" \
    || die "--repo-dir $dir is not a git checkout"
  [ "$(realpath "$top")" = "$dir" ] || die "--repo-dir $dir is inside $top; give the checkout root"
  if jq -e --arg p "$dir" '.paths // {} | has($p)' "$map" >/dev/null; then
    die "--repo-dir $dir is already registered as \"$(jq -r --arg p "$dir" '.paths[$p]' "$map")\""
  fi
  printf '%s\n' "$dir"
}

# scaffold_plan <type> <name> <in_paths> -- read the template and validate where its output
# lands, touching nothing. Sets the caller's repo/path/branch (run) or repo_dir (git).
scaffold_plan() {
  local type="$1" name="$2" tpl
  [ "$3" = 0 ] || die "--scaffold cuts a new project; \"$name\" is already a key in paths"
  [ -r "$SCAFFOLD_FILE" ] || die "--scaffold: no template file at $SCAFFOLD_FILE"
  tpl="$(jq -c --arg t "$type" '.[$t] // empty | select(type == "object")' "$SCAFFOLD_FILE" 2>/dev/null)" \
    || die "--scaffold: $SCAFFOLD_FILE is not valid JSON"
  [ -n "$tpl" ] || die "--scaffold: no template for type \"$type\" in $SCAFFOLD_FILE"
  SC_GIT="$(jq -r '.git // empty' <<<"$tpl")"
  if [ -n "$SC_GIT" ]; then
    [ -z "$repo" ] && [ -z "$path" ] || die "--scaffold: a $type template cuts a whole repo; --repo and --path do not apply"
    SC_DIR="${repo_dir:-$(jq -r '.dest // empty' <<<"$tpl")}"
    [ -n "$SC_DIR" ] || die "--scaffold: the $type template names no dest; give --repo-dir <new dir>"
    [ -n "$repo_dir" ] || SC_DIR="${SC_DIR/#\~/$HOME}/$name"
    case "$SC_DIR" in /*) ;; *) die "--scaffold: $SC_DIR must be an absolute path" ;; esac
    [ ! -e "$SC_DIR" ] || die "--scaffold: $SC_DIR already exists"
    [ -d "$(dirname "$SC_DIR")" ] || die "--scaffold: $(dirname "$SC_DIR") is not a directory"
    repo_dir="$SC_DIR"
    return 0
  fi
  mapfile -t SC_RUN < <(jq -r '.run // [] | .[]' <<<"$tpl")
  [ "${#SC_RUN[@]}" -gt 0 ] || die "--scaffold: the $type template has neither git nor run"
  [ -z "$repo" ] && [ -z "$path" ] && [ -z "$repo_dir" ] \
    || die "--scaffold: the $type template sets the repo and path; drop --repo, --path and --repo-dir"
  repo="$(jq -r '.repo // empty' <<<"$tpl")"
  path="$(jq -r '.path // empty' <<<"$tpl")"
  path="${path//\{name\}/$name}"
  [ -n "$repo" ] && [ -n "$path" ] || die "--scaffold: the $type template needs repo and path"
  SC_BRANCH="$(jq -r '.branch // empty' <<<"$tpl")"
  [ -n "$branch" ] || branch="$SC_BRANCH"
  project_known "$repo" || die "--scaffold: template repo \"$repo\" is not a registry key"
  SC_DIR="$(project_repo_path "$repo")"
  { [ -d "$SC_DIR/.git" ] || [ -f "$SC_DIR/.git" ]; } \
    || die "--scaffold: $repo is not checked out on this machine (${SC_DIR:-no path})"
  SC_TARGET="$SC_DIR/$path"
  [ ! -e "$SC_TARGET" ] || die "--scaffold: $SC_TARGET already exists"
  # The generator writes into the checkout, so the output must land on the branch the registry
  # says and on no one's unfinished work.
  [ -z "$SC_BRANCH" ] || [ "$(git -C "$SC_DIR" branch --show-current)" = "$SC_BRANCH" ] \
    || die "--scaffold: $SC_DIR is not on $SC_BRANCH (the template's branch)"
  [ -z "$(git -C "$SC_DIR" status --porcelain)" ] \
    || die "--scaffold: $SC_DIR has uncommitted changes; clean it first"
}

# scaffold_cut <name> -- cut the code; a failure dies, and the EXIT trap removes what was cut.
# Sets repo_dir (git).
scaffold_cut() {
  local name="$1" a run=()
  trap undo_scaffold EXIT
  if [ -n "$SC_GIT" ]; then
    SCAFFOLD_CREATED="$SC_DIR"
    git clone -q --depth 1 -- "$SC_GIT" "$SC_DIR" || { undo_scaffold; die "--scaffold: could not clone $SC_GIT"; }
    rm -rf -- "$SC_DIR/.git"
    [ -n "$(ls -A "$SC_DIR")" ] || { undo_scaffold; die "--scaffold: $SC_GIT is an empty tree"; }
    [ ! -e "$SC_DIR/.gitmodules" ] || { undo_scaffold; die "--scaffold: $SC_GIT uses submodules, which a history-free cut cannot keep"; }
    git -C "$SC_DIR" init -q -b main || { undo_scaffold; die "--scaffold: git init failed in $SC_DIR"; }
    repo_dir="$(check_repo_dir "$SC_DIR")" || { undo_scaffold; exit 2; }
    echo "scaffolded $name: $SC_GIT cut into $repo_dir (history dropped, nothing committed)"
    return 0
  fi
  SCAFFOLD_CREATED="$SC_TARGET"
  for a in "${SC_RUN[@]}"; do run+=("${a//\{name\}/$name}"); done
  ( cd "$SC_DIR" && "${run[@]}" ) || { undo_scaffold; die "--scaffold: ${run[*]} failed in $SC_DIR"; }
  [ -d "$SC_TARGET" ] || { SCAFFOLD_CREATED=""; die "--scaffold: ${run[*]} did not make $SC_TARGET"; }
  echo "scaffolded $name: ${run[*]} in $SC_DIR made $path (nothing committed)"
}

# scaffold_stage_check <name> -- a scaffold commits nothing, so the first commit is still ahead:
# print what the stage asks of it. A new project has declared no stage, so it is checked at the
# first rung of the ladder. A gap (exit 1) is the to-do list of a new project, not a failed add;
# a check that cannot run (missing, or exit 2 and up) fails it.
scaffold_stage_check() {
  local check="${STAGE_CHECK:-project-stage-check}" first rc=0
  command -v "$check" >/dev/null 2>&1 \
    || { echo "project-map: $check not found; $1 was not stage-checked (the entry stays)" >&2; return 1; }
  first="$(notes projects --stages 2>/dev/null | awk '{print $1; exit}')"
  "$check" "$1" ${first:+--stage "$first"} || rc=$?
  case "$rc" in
    0) ;;
    1) echo "project-map: $check found a gap or an error for $1 (rows above); fix it before its first commit" ;;
    *) echo "project-map: $check could not run for $1 (exit $rc; the entry stays)" >&2; return 1 ;;
  esac
}
# Rust or bash: Bash: git and template copies for the bash `project-map add --scaffold` | carried by: stays | system: notes
