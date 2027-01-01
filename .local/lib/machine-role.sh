# shellcheck shell=bash
# machine-role.sh: this machine's role, read from one machine-local file that no repo tracks.
#
#   ~/.config/dotfiles/machine.env   DOTFILES_ROLE=work
#                                    CLAUDE_ORG="<work org name, as /status shows it>"
#                                    DOTFILES_COMPILE=no   (dotfiles-autopull installs CI's binaries here and never runs
#                                                          cargo; x86_64 Linux only: compiles_here,
#                                                          src/dotfiles-autopull/lib/ci-bins.sh)
#
# No file, or any other role, is a personal machine: everything deploys as before. A work machine
# carries only what work-machine/manifest lists (docs/operations/work-machine.md); work-deploy links it,
# dotfiles-deploy and skill-deploy refuse to run there, and dotfiles-autopull hands over to work-deploy.

MACHINE_ENV="${DOTFILES_MACHINE_ENV:-$HOME/.config/dotfiles/machine.env}"

# machine_role -> the DOTFILES_ROLE the file sets, empty when there is none
machine_role() {
  [ -r "$MACHINE_ENV" ] || return 0
  (. "$MACHINE_ENV" >/dev/null 2>&1; printf '%s' "${DOTFILES_ROLE:-}")
}

is_work_machine() { [ "$(machine_role)" = work ]; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
