#!/usr/bin/env bash
# os-packages.sh <packages.conf> <CATEGORY>... -- the Debian apt names of those packages.conf catalogs, one a line, for
# the fleet-agent image's `os` stage (Containerfile): PACKAGES_<C> and PACKAGES_<C>_DEBIAN, through PACKAGE_NAME_DEBIAN,
# as the installer's install_catalog resolves them. A name with no apt candidate (the logical `openssh`) is left
# out, as install_apt_package warns past it. Run after apt-get update.
# The stage only installs ahead of the installer: `base` runs it on top and skips each package already there, so a
# catalog missing here costs time, never a package.
set -euo pipefail
conf=${1:?usage: os-packages.sh <packages.conf> <CATEGORY>...}
shift
# shellcheck source=/dev/null
source "$conf"
for c in "$@"; do
  common="PACKAGES_$c" own="PACKAGES_${c}_DEBIAN"
  for p in ${!common:-} ${!own:-}; do
    p=${PACKAGE_NAME_DEBIAN[$p]:-$p}
    if grep -q '^ *Candidate: [^(]' <<<"$(apt-cache policy "$p" 2>/dev/null)"; then echo "$p"; fi
  done
done | awk '!seen[$0]++'
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
