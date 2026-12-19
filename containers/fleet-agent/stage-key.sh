#!/usr/bin/env bash
# stage-key.sh base|tools -- the content key of one prebuilt stage of the fleet-agent image (Containerfile): 16 hex
# digits over the tracked files that stage is built from, so the image `fleet-agent-<stage>:<key>` is the stage
# for exactly this input and a pull of it replaces its build (build.sh). Names no file by content: git's own
# index (mode, blob, path) is hashed, so the key is the same on every clone of one tree.
#   base   the OS layer and the installer's fleet node (everything but the Rust tools): the Containerfile, the
#          Debian installer and its package lists, say.sh, the patched tmux's patch. An OS this image is not
#          (mac, windows, android, arch, wsl) and the installer's README are not inputs.
#   tools  the Rust tools: every crate dir under .local/src (one with a Cargo.toml; crates path-depend on one
#          another), the installer's build functions, build-scope.sh, crate-links.sh and the crate_links
#          in .local/bin, and collect-tools.sh.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
src=.local/src
case ${1:-} in
  base)
    paths=(containers/fleet-agent/Containerfile "$src/installation_scripts" .local/lib/say.sh "$src/tmux/patched"
      ":(exclude)$src/installation_scripts/README.md" ":(exclude)$src/installation_scripts/mac"
      ":(exclude)$src/installation_scripts/windows" ":(exclude)$src/installation_scripts/android"
      ":(exclude)$src/installation_scripts/linux/install_arch.sh" ":(exclude)$src/installation_scripts/linux/install_wsl.sh"
      ":(exclude)$src/installation_scripts/linux/k8s-clusters-setup.sh" ":(exclude)$src/installation_scripts/brew-audit.sh")
    ;;
  tools)
    paths=(containers/fleet-agent/Containerfile containers/fleet-agent/collect-tools.sh "$src/installation_scripts/base_functions.sh"
      .local/lib/build-scope.sh .local/lib/crate-links.sh .local/lib/say.sh)
    for toml in "$src"/*/Cargo.toml; do paths+=("${toml%/Cargo.toml}"); done
    # every .local/bin link into a crate build: where a binary lands is part of what the stage makes
    while IFS= read -r l; do paths+=("$l"); done < <(git ls-files -s -- .local/bin | awk '{print $4}' | while read -r f; do
      case $(readlink "$f" 2>/dev/null) in ../src/*/target/release/*) echo "$f" ;; esac
    done)
    ;;
  *) echo "usage: stage-key.sh base|tools" >&2; exit 2 ;;
esac
{ echo "$1"; git ls-files -s -- "${paths[@]}"; } | sha256sum | cut -c1-16
