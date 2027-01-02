#!/usr/bin/env bash
# mem0.sh - the config and key readers that agentctl-dream and agentctl-nightly-sync (private repo) still
# source, until they run `mem0 run` and this file goes (ar-12993). The mem0 client is the Rust program `mem0`
# (.local/src/fleet/src/mem0), which reads the same config: client.rs there says what it holds.

# mem0_load [env file]: source the env file and export the three names. Fails with the reason.
mem0_load() {
  local f="${1:-${MEM0_ENV:-$HOME/.config/agentctl/mem0.env}}"
  [ -r "$f" ] || { echo "no mem0 config at $f" >&2; return 1; }
  # shellcheck source=/dev/null
  . "$f"
  [ -n "${MEM0_BASE_URL:-}" ] && [ -n "${MEM0_USER_ID:-}" ] && [ -n "${MEM0_SECRET:-}" ] ||
    { echo "$f needs MEM0_BASE_URL, MEM0_USER_ID and MEM0_SECRET" >&2; return 1; }
  export MEM0_BASE_URL MEM0_USER_ID MEM0_SECRET
}

# mem0_secret_field <NAME>: print one value of the sops file MEM0_SECRET names, or nothing (run mem0_load
# first). sops stays quiet: a missing age key and a wrong path both read as an empty value.
mem0_secret_field() {
  [ -n "${MEM0_SECRET:-}" ] || return 0
  sops -d "$MEM0_SECRET" 2>/dev/null | awk -v k="$1:" '$1 == k {print $2}' | tr -d '"'
}

# mem0_cred <NAME>: print one credential (MEM0_API_KEY, CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET): the
# exported value when there is one, so a process that holds them all never runs sops; else the sops file.
mem0_cred() {
  if [ -n "${!1:-}" ]; then printf '%s\n' "${!1}"; else mem0_secret_field "$1"; fi
}

# mem0_key: print the m0sk_ client key, from the environment or the sops file MEM0_SECRET names (run
# mem0_load first). The message names the source. Only a key that looks like one is printed, so a partial
# read cannot pass as a credential and bring back a silent 401.
mem0_key() {
  local key src="${MEM0_API_KEY:+the exported MEM0_API_KEY}"
  [ -n "$src" ] || src="${MEM0_SECRET:-}"
  [ -n "$src" ] || { echo "no mem0 key: MEM0_API_KEY and MEM0_SECRET are unset (run mem0_load)" >&2; return 1; }
  key="$(mem0_cred MEM0_API_KEY)"
  case "$key" in
    m0sk_*) printf '%s\n' "$key" ;;
    *) echo "no mem0 key could be read from $src" >&2; return 1 ;;
  esac
}

# Rust or bash: Rust, `mem0 run` has taken its place; it waits only on its two private callers | carried by: ar-12993 | system: notes
