# shellcheck shell=bash
# stub <name> <sh body>: $BIN/<name>, for an installer test whose PATH is a dir of stubs and no sandbox.
stub() {
  printf '#!/bin/sh\n%s\n' "$2" > "$BIN/$1"
  chmod +x "$BIN/$1"
}
