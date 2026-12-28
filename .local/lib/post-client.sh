# shellcheck shell=bash
# post-client.sh: what the one-provider post clients (bluesky-post, discord-post, mastodon-post)
# share: a private work dir for the curl config and the response, one post at a time per machine,
# and reading the response's headers and retry waits, and the arguments of the two text posters. The
# caller sets MAX_WAIT, and defines die and usage.

# The rbw folder of the studio's marketing accounts (bluesky, mastodon): discord-post keeps its own.
MARKETING_FOLDER=marketing

# post_args "$@": the arguments bluesky-post and mastodon-post share. Sets $dry from --dry-run, and $text from
# what follows the flags, or from stdin when nothing does; -h and --help print usage, and any other flag is an
# error. A flag of one poster's own is taken off first, before the call.
post_args() {
  dry=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) dry=1; shift ;;
      -h|--help) usage ;;
      --) shift; break ;;
      -*) die "unknown flag $1" 2 ;;
      *) break ;;
    esac
  done
  if [ $# -gt 0 ]; then text="$*"; else text="$(cat)"; fi
  [ -n "${text//[[:space:]]/}" ] || die "empty text" 2
}

# post_begin <name>: $work, a mode-700 dir removed on exit (the curl config there holds the
# token), then the machine's <name>.lock, held until exit so a second post waits its turn.
post_begin() {
  work="$(umask 077; mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  local lockdir="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}"
  if command -v flock >/dev/null; then
    exec 9>"$lockdir/$1.lock"
    flock 9
  fi
}

# header <name>: the last value of that response header in $work/headers, matched case-blind.
header() { tr -d '\r' <"$work/headers" | awk -v h="$(tr 'A-Z' 'a-z' <<<"$1"):" 'tolower($1) == h { print $2 }' | tail -n1; }

# too_long <secs>: true when a retry wait is over MAX_WAIT, so the caller fails instead of blocking.
too_long() { awk -v s="$1" -v m="$MAX_WAIT" 'BEGIN { exit !(s + 0 > m + 0) }'; }
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
