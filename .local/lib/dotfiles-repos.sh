# shellcheck shell=bash disable=SC2034
# dotfiles-repos.sh: where the two stowed dotfiles repos are. The one owner of that: every script under .local/bin and .local/src sources it, and none
# spells $HOME/.dotfiles itself (tests/unit/dotfiles_repos_owner.bats). The exceptions run before the
# stow, or are not bash, and carry a comment saying so.
#
# $DOTFILES and $DOTFILES_PRIVATE are the one env name per repo: they point a script at a worktree
# or a test sandbox. PUB and PRIV are the resolved paths. PUB_STOWED and PRIV_STOWED are the checkouts
# stow links into $HOME, whatever $DOTFILES says. dotfiles-autopull reads only those two (ar-6970): a
# sandbox points it elsewhere through $HOME.

PUB_STOWED="$HOME/.dotfiles"
PRIV_STOWED="$HOME/.dotfiles-private"
PUB="${DOTFILES:-$PUB_STOWED}"
PRIV="${DOTFILES_PRIVATE:-$PRIV_STOWED}"
# SKILLS is where the skills of both repos are linked into Claude (skill-deploy writes it, skill-drift reads it); CLAUDE_SKILLS moves it for a test.
SKILLS="${CLAUDE_SKILLS:-$HOME/.claude/skills}"

# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
