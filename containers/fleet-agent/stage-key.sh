#!/usr/bin/env bash
# stage-key.sh os|base|tools -- the content key of one prebuilt stage of the fleet-agent image (Containerfile): 16 hex
# digits over the tracked files that stage is built from, so the image `fleet-agent-<stage>:<key>` is the stage
# for exactly this input and a pull of it replaces its build (build.sh). Names no file by content: git's own
# index (mode, blob, path) is hashed, so the key is the same on every clone of one tree.
#   os     debian, the user and the apt packages of the installer's catalogs: the Containerfile's `os` stage,
#          packages.conf and os-packages.sh. The installer's scripts are not inputs, so an edit to them reinstalls
#          no apt package (ar-11878).
#   base   the installer's fleet node (everything but the Rust tools) on os: the Containerfile's `os-in` and `base`
#          stages, the os key, the Debian installer and its package lists, say.sh, the patched tmux's patch. An OS
#          this image is not (mac, windows, android, arch, wsl) and the installer's README are not inputs.
#   tools  the Rust tools: the Containerfile's `base-in`, `tools-build` and `tools` stages, the base key (the
#          binaries are built on that base and run on it), every crate dir under .local/src (one with a
#          Cargo.toml; crates path-depend on one another), every file outside a crate that a crate embeds or
#          reads (tests/rust-inputs.txt, which integ/tree_scans.bats keeps whole; test fixtures are no input),
#          the installer's build functions, fleet-bootstrap (it builds agent-core, which builds the rest), crate-links.sh and the crate_links in .local/bin,
#          and collect-tools.sh.
# The Containerfile enters a key as its stage text without comments or blank lines, so an edit to the final
# `image` stage, an entrypoint line or a comment moves neither key.
set -euo pipefail
self=$(realpath "$0")
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
src=.local/src
containerfile=containers/fleet-agent/Containerfile

# stage_text <stage>...: the Containerfile's lines before its first FROM and in each named stage, comments out
stage_text() {
  awk -v want=" $* " '
    /^[[:space:]]*(#|$)/ { next }
    /^FROM / { seen = 1; n = $NF; on = index(want, " " n " ") > 0 }
    !seen || on { print }
  ' "$containerfile"
}

case ${1:-} in
  os)
    text=$(stage_text os)
    paths=("$src/installation_scripts/packages.conf" containers/fleet-agent/os-packages.sh)
    ;;
  base)
    text=$(stage_text os-in base; "$self" os)
    paths=("$src/installation_scripts" .local/lib/say.sh "$src/tmux/patched"
      ":(exclude)$src/installation_scripts/README.md" ":(exclude)$src/installation_scripts/mac"
      ":(exclude)$src/installation_scripts/windows" ":(exclude)$src/installation_scripts/android"
      ":(exclude)$src/installation_scripts/linux/install_arch.sh" ":(exclude)$src/installation_scripts/linux/install_wsl.sh"
      ":(exclude)$src/installation_scripts/linux/k8s-clusters-setup.sh" ":(exclude)$src/installation_scripts/brew-audit.sh")
    ;;
  tools)
    text=$(stage_text base-in tools-build tools; "$self" base)
    paths=(containers/fleet-agent/collect-tools.sh "$src/installation_scripts/base_functions.sh"
      .local/bin/fleet-bootstrap .local/lib/crate-links.sh .local/lib/say.sh "$src/Cargo.toml" "$src/Cargo.lock")
    for toml in "$src"/*/Cargo.toml; do paths+=("${toml%/Cargo.toml}"); done
    # what a crate embeds from outside its directory (a test fixture is read by its tests only)
    while read -r _ p _; do
      case $p in ''|'#'*|tests/*) ;; *) paths+=("${p%/}") ;; esac
    done < <(grep -v '^#' tests/rust-inputs.txt)
    # every .local/bin link into a crate build: where a binary lands is part of what the stage makes
    while IFS= read -r l; do paths+=("$l"); done < <(git ls-files -s -- .local/bin | awk '{print $4}' | while read -r f; do
      case $(readlink "$f" 2>/dev/null) in ../src/target/release/*) echo "$f" ;; esac
    done)
    ;;
  *) echo "usage: stage-key.sh os|base|tools" >&2; exit 2 ;;
esac
{ echo "$1"; echo "$text"; git ls-files -s -- "${paths[@]}"; } | sha256sum | cut -c1-16
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
