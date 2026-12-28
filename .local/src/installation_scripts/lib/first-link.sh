#!/usr/bin/env bash
# first-link.sh - the installer's first links, for a host whose dotfiles-deploy and skill-deploy
# (Rust, fleet crate) are not built yet: a fresh install links before any build runs. Sourced by
# base_functions.sh beside it. It only adds a link where nothing is; every repair and
# every conflict is the Rust tools' job, and dotfiles-autopull runs both after its first build.
#
#   first_link_submodules <repo> <sub>...   each submodule path with nothing in $HOME, as one
#                                           directory link (stow would lay it out per file)
#   first_link_skills <repo>...             each skill (.claude/skills/[<category>/]<name>/SKILL.md)
#                                           whose name has nothing in ~/.claude/skills, linked flat
# Why bash: it runs before a Rust binary can exist on the machine (a fresh install).

# shellcheck source=../../../lib/stow-link.sh
. "$(dirname -- "${BASH_SOURCE[0]}")/../../../lib/stow-link.sh"

first_link_submodules() {
  local repo=$1 sub
  shift
  for sub; do
    [ -e "$HOME/$sub" ] || [ -L "$HOME/$sub" ] && continue
    mkdir -p -- "$HOME/$(dirname -- "$sub")" && stow_link "$HOME/$sub" "$repo/$sub" || return 1
  done
}

first_link_skills() {
  local skills="${CLAUDE_SKILLS:-$HOME/.claude/skills}" repo m dir name
  mkdir -p -- "$skills" || return 1
  for repo; do
    [ -d "$repo/.claude/skills" ] || continue
    while IFS= read -r m; do
      dir=$(dirname -- "$m") name=$(basename -- "$dir")
      [ -e "$skills/$name" ] || [ -L "$skills/$name" ] && continue
      stow_link "$skills/$name" "$dir" || return 1
    done < <(find "$repo/.claude/skills" -mindepth 2 -maxdepth 3 -name SKILL.md -type f | sort)
  done
}
