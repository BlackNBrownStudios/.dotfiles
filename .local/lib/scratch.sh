# shellcheck shell=bash
# scratch.sh: one scratch dir per process for the temp files a fleet tool makes, removed however the process ends.
# A temp that only a trailing rm removes leaks when a timeout, a systemd stop or oomd's TERM ends the process first,
# and where /tmp is tmpfs that leak is RAM the user slice cannot get back: razer's /tmp held 11 GiB and its slice took
# 21 OOM kills (2026-12-11 to 12-17, ar-10135). bash runs the EXIT trap on TERM, INT and HUP too; only SIGKILL skips
# it. Not a RETURN trap: a traced test run owns that one (tests/lint.sh rule 8). tests/lint.sh rule 10 holds every
# mktemp to an owner: this dir, a trap, or a move into place.

# exit_trap_add <cmd> -- run <cmd> on exit, then the EXIT trap already set: a second `trap ... EXIT` replaces the first.
# In a subshell it keeps none: there `trap -p` prints the parent's trap, which would run the parent's cleanup (its
# SCRATCH removed) when the subshell ends.
exit_trap_add() {
  local was=''
  # shellcheck disable=SC2064 # the command is fixed now
  [ "$BASHPID" = "$$" ] || { trap "$1" EXIT; return; }
  was=$(trap -p EXIT); was=${was#"trap -- "}; was=${was%" EXIT"}
  # shellcheck disable=SC2064 # the command and the kept trap are fixed now
  trap "$1${was:+; eval $was}" EXIT
}

# scratch_open <tool> -- make SCRATCH, this process's scratch dir, removed on exit (exit_trap_add). The entry point
# calls it once, in its own shell (a subshell's trap would remove the dir when the subshell ends) and before any
# later plain `trap ... EXIT`, which would replace its trap: a later one goes through exit_trap_add.
scratch_open() {
  SCRATCH=$(mktemp -d "${TMPDIR:-/tmp}/$1.XXXXXX") || return 1
  exit_trap_add "rm -rf -- $(printf %q "$SCRATCH")"
}

# scratch_mktemp [-d] -- a temp file (a dir with -d) under SCRATCH. With no SCRATCH (a separate process that never
# ran scratch_open, or one whose scratch_open failed) it fails and makes nothing: a fallback to a bare
# TMPDIR/tmp.XXXXXX was a temp only the caller's trailing rm removed, which a kill skips (#6089 review, ar-10220).
scratch_mktemp() {
  [ -n "${SCRATCH:-}" ] || { echo "scratch_mktemp: no SCRATCH; the entry point calls scratch_open first (scratch.sh)" >&2; return 1; }
  mktemp "$@" "$SCRATCH/tmp.XXXXXX"
}
