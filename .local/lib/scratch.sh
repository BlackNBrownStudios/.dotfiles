# shellcheck shell=bash
# scratch.sh: one scratch dir per process for the temp files a fleet tool makes, removed however the process ends.
# A temp that only a trailing rm removes leaks when a timeout or a systemd stop ends the process first, and where /tmp
# is tmpfs that leak is RAM the user slice cannot get back: razer's /tmp held 11 GiB and its slice took 21 OOM kills
# (2026-12-11 to 12-17, ar-10135). Only a SIGKILL (oomd, the kernel OOM killer, systemd's final kill) skips the EXIT
# trap; the tool's next scratch_open removes the dir it left (scratch_sweep). Not a RETURN trap: a traced test run
# owns that one (tests/lint.sh rule 8). tests/lint.sh rule 10 holds every mktemp to an owner: this dir, a trap, or a
# move into place.
# Left to their default, TERM, INT and HUP run the EXIT trap for one signal only: a second one (coreutils timeout sends
# TERM to the child and then to its group) or a HUP often ended bash with no EXIT trap run, and killed listings left
# 9 of 15 agent-queue scratch dirs full (ar-10335). So exit_trap_add traps each one to an exit (signal_exit): a
# trapped signal only marks a trap pending, never ends bash at once. The EXIT trap catches all three with a no-op, so a
# later signal does not cut the cleanup short, while each command the cleanup starts gets their default back: one
# that hangs (store-sync's git or ssh) still stops on a TERM. Only the rm of the scratch dir ignores them, so a group
# kill does not stop it halfway.

# signal_exit [sig...] -- trap each of HUP, INT and TERM (all three by default) to `exit 128+n`, which runs the EXIT
# trap. A tool that traps one of them for a while puts it back with this, never `trap - <sig>`, which brings back the
# default and with it the second signal that skips the EXIT trap (stop_work alone takes that, for a TERM it must
# not lose). A trapped signal waits for a foreground child to end; a group kill (timeout, a systemd stop) ends that
# child too.
signal_exit() {
  local sig
  [ "$#" -gt 0 ] || set -- HUP INT TERM
  for sig in "$@"; do
    case "$sig" in
      HUP) trap 'exit 129' HUP ;;
      INT) trap 'exit 130' INT ;;
      TERM) trap 'exit 143' TERM ;;
    esac
  done
}

# stop_work <cmd> -- run <cmd> if this shell ends, by a TERM or an exit, before `stop_work ''` clears it. Its own exit
# hook (exit_trap_add) runs it, so before a scratch dir opened earlier goes, and with none (scratch_open failed) too.
# <cmd> reads how the shell ended in EXIT_RC: an exit's code, or for a TERM the last command's status, never 143.
# Never a TERM trap that does the work: bash 5.2 runs a trap that lands while it parses a `$(...)` inside that parse,
# where every trap string fails ("trap: line 2: unexpected EOF while looking for matching `)'"), so the TERM was lost
# and the tool ran on, or bash aborted (134); 5.3 does not (ar-11138, ar-11638). A TERM left to its default ends the
# shell from there too, its EXIT trap run, and does not wait for a foreground child. So TERM is at its default while
# <cmd> is set, and an exit again after.
STOP_WORK='' STOP_WORK_SHELL=''
stop_work() {
  STOP_WORK=$1
  if [ -n "$1" ] && [ "$STOP_WORK_SHELL" != "$BASHPID" ]; then
    STOP_WORK_SHELL=$BASHPID
    exit_trap_add 'eval "$STOP_WORK"'
  fi
  if [ -n "$1" ]; then trap - TERM; else signal_exit TERM; fi
}

# exit_trap_add <cmd> -- run <cmd> on exit, then the EXIT trap already set: a second `trap ... EXIT` replaces the first.
# In the entry shell it also traps HUP, INT and TERM to an exit (signal_exit), each one that has no trap yet. In a
# subshell it keeps none: there `trap -p` prints the parent's trap, which would run the parent's cleanup (its
# SCRATCH removed) when the subshell ends. EXIT_RC is the status the shell ended with, for a <cmd> that asks.
unset EXIT_RC
exit_trap_add() {
  local was='' sig
  # shellcheck disable=SC2064 # the command is fixed now
  [ "$BASHPID" = "$$" ] || { trap "$1" EXIT; return; }
  was=$(trap -p EXIT); was=${was#"trap -- "}; was=${was%" EXIT"}
  # shellcheck disable=SC2064 # the command and the kept trap are fixed now
  trap "EXIT_RC=\${EXIT_RC-\$?}; trap : TERM INT HUP; $1${was:+; eval $was}" EXIT
  for sig in HUP INT TERM; do [ -n "$(trap -p "$sig")" ] || signal_exit "$sig"; done
}

# scratch_sweep <tool> -- remove the scratch dirs of <tool> that a SIGKILL left, no EXIT trap having run: this user's
# dirs whose pid file names a process that is gone. A dir with no pid file is kept: a run inside scratch_open, or one
# started before scratch_open wrote pids. kill -0, not /proc, so it holds on the mac-mini too.
scratch_sweep() {
  local d pid
  for d in "${TMPDIR:-/tmp}/$1."??????; do
    [ -d "$d" ] && [ -O "$d" ] && [ "$d" != "${SCRATCH:-}" ] || continue
    { read -r pid <"$d/pid"; } 2>/dev/null || pid=''
    [ -n "$pid" ] || continue
    kill -0 "$pid" 2>/dev/null && continue
    rm -rf -- "$d" || :
  done
}

# scratch_open <tool> -- make SCRATCH, this process's scratch dir, removed on exit (exit_trap_add). The entry point
# calls it once, in its own shell (a subshell's trap would remove the dir when the subshell ends) and before any
# later plain `trap ... EXIT`, which would replace its trap: a later one goes through exit_trap_add.
# It also removes the dirs a SIGKILL left this tool (scratch_sweep).
scratch_open() {
  SCRATCH=$(mktemp -d "${TMPDIR:-/tmp}/$1.XXXXXX") || return 1
  printf '%s\n' "$$" 2>/dev/null >"$SCRATCH/pid" || { rm -rf -- "$SCRATCH"; SCRATCH=''; return 1; }
  scratch_sweep "$1"
  exit_trap_add "(trap '' TERM INT HUP; exec rm -rf -- $(printf %q "$SCRATCH"))"
}

# scratch_mktemp [-d] -- a temp file (a dir with -d) under SCRATCH. With no SCRATCH (a separate process that never
# ran scratch_open, or one whose scratch_open failed) it fails and makes nothing: a fallback to a bare
# TMPDIR/tmp.XXXXXX was a temp only the caller's trailing rm removed, which a kill skips (#6089 review, ar-10220).
scratch_mktemp() {
  [ -n "${SCRATCH:-}" ] || { echo "scratch_mktemp: no SCRATCH; the entry point calls scratch_open first (scratch.sh)" >&2; return 1; }
  mktemp "$@" "$SCRATCH/tmp.XXXXXX"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
