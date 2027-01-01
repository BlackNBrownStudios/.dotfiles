#!/usr/bin/env bash
# check.sh <level> <dir> <manifest>: exit 1, with a ::<level>:: annotation, when the download in dir does
# not match manifest (a sha256sum file inside it, relative to dir) or lacks it; artifact-download's action.yml
# runs it after each try (ar-12659).
set -euo pipefail
level=$1 dir=${2:-.} manifest=$3
cd "$dir"
[ -f "$manifest" ] || { echo "::$level::artifact-download: $manifest is not in the download, so it came back short"; exit 1; }
sha256sum --check --strict --quiet "$manifest" || { echo "::$level::artifact-download: the download does not match $manifest, so it came back short"; exit 1; }
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
