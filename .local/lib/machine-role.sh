# shellcheck shell=bash
# machine-role.sh: this machine's role, read from one machine-local file that no repo tracks.
#
#   ~/.config/dotfiles/machine.env   DOTFILES_ROLE=work
#                                    CLAUDE_ORG="<work org name, as /status shows it>"
#                                    DOTFILES_COMPILE=no   (dotfiles-autopull installs CI's binaries here and never runs
#                                                          cargo; x86_64 Linux only: `compiles_here` in
#                                                          agent-core bins)
#
# No file, or any other role, is a personal machine: everything deploys as before. A work machine
# carries only what work-machine/manifest lists (docs/operations/work-machine.md); work-deploy links it,
# dotfiles-deploy and skill-deploy refuse to run there, and dotfiles-autopull hands over to work-deploy.

MACHINE_ENV="${DOTFILES_MACHINE_ENV:-$HOME/.config/dotfiles/machine.env}"

# machine_var <NAME> -> the value machine.env sets for NAME, empty when there is no file or none
machine_var() { [ -r "$MACHINE_ENV" ] || return 0; (. "$MACHINE_ENV" >/dev/null 2>&1; printf '%s' "${!1:-}"); }
# machine_role -> the DOTFILES_ROLE the file sets, empty when there is none
machine_role() { machine_var DOTFILES_ROLE; }
# machine_compiles -> false when machine.env says DOTFILES_COMPILE=no on a machine CI builds for (x86_64 Linux) and no --build
# asked: the bash twin of `compiles_here` (agent-core bins), for when agent-core cannot answer: dotfiles-autopull asks it with
# a broken or pre-`bins` agent-core, and must still never reach cargo on such a machine.
machine_compiles() { [ "$(machine_var DOTFILES_COMPILE)" != no ] || [ -n "${DOTFILES_AUTOPULL_BUILD_NAMES:-}" ] || [ "$(uname -sm)" != 'Linux x86_64' ]; }

is_work_machine() { [ "$(machine_role)" = work ]; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
