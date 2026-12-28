# shellcheck shell=bash
# The shell a project-stage-check predicate runs in (stages.md, "Requirements"): the project's facts
# NAME TYPE REPO ROOT LAB STAGE, DOC_REF and DOC_SUB come in the environment, project-name.sh and
# lab-feed.sh are sourced for project_release_version and the like, and the doc and repo helpers
# below read the tree the check judges. stage_check/judge.rs runs `bash -c` on this text with the
# predicate in PSC_PRED, from PSC_DIR, its output dropped; the exit status is the verdict.
# A predicate is plain shell: `ls a b | grep -q .` must not fail on pipefail, so only -u is set.
set -u
# shellcheck source=/dev/null
. "${PROJECT_NAME_LIB:-$HOME/.config/shared-hooks/project-name.sh}"
# shellcheck source=/dev/null
. "$PSC_LAB_FEED_LIB"

# The doc helpers a predicate calls, each relative to the docs folder (`trackers.<name>.docs`,
# else ROOT).
doc_dir() { local d="${REPO:+$REPO${DOC_SUB:+/$DOC_SUB}}"; printf %s "${d:-.}"; }
doc_path() { printf '%s%s' "${DOC_SUB:+$DOC_SUB/}" "$1"; }
doc() {
  local p
  for p; do
    if [ -n "$DOC_REF" ]; then git -C "$REPO" cat-file -e "$DOC_REF:$(doc_path "$p")" 2>/dev/null || return 1
    else [ -f "$(doc_dir)/$p" ] || return 1; fi
  done
}
doc_text() {
  if [ -n "$DOC_REF" ]; then git -C "$REPO" show "$DOC_REF:$(doc_path "$1")"; else cat -- "$(doc_dir)/$1"; fi
}
doc_files() {
  if [ -n "$DOC_REF" ]; then
    git -C "$REPO" ls-tree -r --name-only --full-tree "$DOC_REF" -- ${DOC_SUB:+"$DOC_SUB"} | sed "s#^${DOC_SUB:+$DOC_SUB/}##"
  else
    (cd "$(doc_dir)" && { git ls-files --cached --others --exclude-standard 2>/dev/null || find . -type f -not -path './.git/*' -printf '%P\n'; })
  fi
}
doc_grep() {
  local pat="$1" p ps=()
  shift
  if [ -n "$DOC_REF" ]; then
    # A pathspec `*` crosses `/`, so `<dir>/*.md` is every doc under it, as --include is below.
    for p; do case "$p" in *.md) ps+=("$(doc_path "$p")") ;; *) ps+=("$(doc_path "$p")/*.md") ;; esac; done
    git -C "$REPO" grep -qiE -e "$pat" "$DOC_REF" -- "${ps[@]}"
  else
    (cd "$(doc_dir)" && grep -rqiE --include='*.md' -e "$pat" -- "$@")
  fi
}

# budget <global|repo|memory>: the context budget in bytes, read from the file the guard reads
# (.config/context-budget/budget.conf of this binary's checkout), the one home of those numbers.
budget() { sed -n "s/^CONTEXT_BUDGET_${1^^}=//p" "$PSC_BUDGET_CONF"; }

# The repo helpers, the same tree as the doc helpers but from the repo root, whatever ROOT is, for a
# predicate that reads a file outside the project's folder: repo_files (every tracked file),
# repo_text <path> (prints one) and repo_grep <ERE> <path>... (any match under those pathspecs).
repo_files() {
  [ -n "$REPO" ] || return 1
  if [ -n "$DOC_REF" ]; then git -C "$REPO" ls-tree -r --name-only --full-tree "$DOC_REF"
  else git -C "$REPO" ls-files --cached --others --exclude-standard 2>/dev/null || (cd "$REPO" && find . -type f -not -path './.git/*' -printf '%P\n'); fi
}
repo_text() {
  [ -n "$REPO" ] || return 1
  if [ -n "$DOC_REF" ]; then git -C "$REPO" show "$DOC_REF:$1" 2>/dev/null; else cat -- "$REPO/$1" 2>/dev/null; fi
}
repo_grep() {
  local pat="$1"
  shift
  [ -n "$REPO" ] || return 1
  if [ -n "$DOC_REF" ]; then git -C "$REPO" grep -qiE -e "$pat" "$DOC_REF" -- "$@" 2>/dev/null
  else (cd "$REPO" && grep -rqiE -e "$pat" -- "$@" 2>/dev/null); fi
}

cd "$PSC_DIR" || exit 1
eval "$PSC_PRED"
