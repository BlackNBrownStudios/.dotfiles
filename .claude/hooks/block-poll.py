#!/usr/bin/env python3
"""PreToolUse(Bash|Read) guard: deny the poll shapes that spend turns on waiting. walker-guards.py
runs it on Bash; settings.json runs this file on Read.

2026-11-03/04 overnight: 738 of the heavy sessions' turns (14%) were polls, `timeout 590 bash -c
"until grep ..."` loops and `gh run watch` on top of agent-land's own wait. Each pass blocks the
turn, and each re-check re-reads the whole context. A background command wakes the session once.

Denied: a foreground loop that sleeps: `until`, `while` (not `while
read`), or a `for` that breaks out. Allowed: the same loop with run_in_background or in the Monitor
tool, a loop inside a script file, a heredoc body, and text in quotes, except what a shell runs, which
is checked as code: a `-c` payload, a command sent by ssh or fleet-host-run, a heredoc or here-string a
shell reads. Also allowed: a bounded sample, a `for` over a counted list (`$(seq N)`,
`{1..N}`, literal words, `((i=0; i<N; i++))`) whose sleeps, literal or a `NAME=<number>` set in the
same command, total at most BOUNDED_WAIT_S. That is the shape ~/.claude/CLAUDE.md asks for when no
event exists, and 2026-12 sessions that wrote it were refused (ar-11898).
The Monitor tool reaches this hook as a Bash call carrying Monitor's own `timeout_ms`, not under its
own name: in 14 days 15 Monitor waits were refused as polls while LOOP_MSG itself named Monitor
(ar-11898). Its pgrep -f wait is still denied, since such a wait never ends there either.
`gh run watch` is a hand form with a replacement, so its deny is a `metadata.replaces` row of the
gh-workflows skill, enforced by hand_methods.py, which shares this file's parse.

Also denied: a foreground read of a background task's `tasks/<id>.output` while a process still
holds that file open, i.e. the run is live and its notice has not come. 2026-11-05: 243 such reads
re-read 27.7M tokens of context. The liveness test is the Stop hook's (fleet stop_hook Stop::inflight). The same
read in the background (an `until grep` wait) and any read after the run exits are allowed. The Read
tool on that file is checked the same way: after the Bash form was denied, 6 of the 11 early reads
left (2026-11-06/07, usage-cleanup pass 6) came through Read.
Also denied, foreground or background: a wait loop on `pgrep -f` (or `pidwait -f`), in a `-c` or ssh
payload or a heredoc body fed to a shell too. The full command line it matches holds the waiting
shell's own (the name is in it) and every other session's process of that name, so the loop never
ends and its session waits on it until someone reads the pane: shepherd/log.md has ten such stalls
from 2026-11-07 to 12-05, 3.3h of one stall alone (ar-5878). The LOOP_MSG background
advice above is what let them through.
Fail-open: any error allows the call.
"""
import os
import re
import subprocess

import hooklib

SEP = r"(?:^|[;&|(){}\s])"
END = r"(?=[;&|(){}\s]|$)"
KEYWORD = re.compile(SEP + r"(until|while|for)\s")
LOOP = re.compile(r"(until|while|for)\s+(.*?)" + SEP + r"do" + END + r"(.*)" + SEP + r"done" + END, re.S)
SLEEP = re.compile(SEP + r"sleep" + END)
BREAK = re.compile(SEP + r"(break|exit)" + END)
# a shell whose next quoted string is its code: a -c payload or a here-string
SHELL_C = re.compile(SEP + r"(?:[^\s;&|(){}]*/)?(?:ba|z|da|k)?sh(?:\s+-[a-z]*o\s+\w+|\s+-\S+)*(?:\s+-[a-z]*c|\s*<<<)\s*$")
TASK_OUTPUT = re.compile(r"""([^\s'"]*/tasks/([\w.-]+)\.output)""")
WRAPPER = re.compile(SEP + r"(?:eval|ssh|fleet-host-run|watch|xargs|su|parallel|pkexec|flock|env(?=\s(?:[^;&|(\n]*\s)?(?:-\w*S|--split-string)[\s=]*$))"
                     r"(?:\s[^;&|(\n]*)?$")
# a tmux verb whose quoted argument a pane runs or types: send-keys keys, a new window, split or respawn command
TMUX_RUN = re.compile(SEP + r"tmux\s(?:[^;&|(\n]*\s)?(?:send-keys|send|new-window|neww|split-window|splitw|respawn-pane|respawnp|respawn-window|respawnw|new-session|new)(?:\s[^;&|(\n]*)?$")
# a pgrep or pidwait on the full command line (-f, --full), unless -x/--exact pins it to one whole line
PGREP_F = re.compile(r"(?:^|[;&|(){}\s`])(?:pgrep|pidwait)(?![^;&|\n]*?\s(?:-[A-Za-z]*x|--exact))\s"
                     r"(?:[^;&|\n]*?\s)?(?:-[A-Za-z]*f[A-Za-z]*|--full)" + END)
# a shell that reads its script from stdin: `bash`, `bash -s args`, `/bin/sh -x`, quoted or not, never
# `bash -c` or `bash script`; or an ssh with no remote command (the remote login shell reads it)
STDIN_SHELL = re.compile(r"(?:^|[\s;&|('\"/])(?:ba|z|da|k)?sh(?:\s+-[a-z]*o\s+\w+|\s+-(?!-?\w*c\b)[\w-]+)*?"
                         r"(?:\s+-[a-bd-z]*s[a-bd-z]*(?=[\s'\"]|$)|(?:\s+(?:-|/dev/stdin))?\s*(?=['\";&|)<>]|\d[<>]|$))")
COMMENT = re.compile(r"(?<![^\s;&|(])#")
SSH_BARE = re.compile(r"(?:^|[\s;&|(])ssh(?:\s+-\S+)*\s+[\w.@-]+\s*(?=[;&|)]|$)")
# a quoted string that is one command substitution: its body runs, so it is code
SUBST_QUOTED = re.compile(r'"(\$\([^()"]*\)|`[^`"]*`)"')

# The Bash tool's foreground cap (timeout 600000 ms): a wait that fits it is one foreground call.
BOUNDED_WAIT_S = 600
SEQ = re.compile(r"\w+\s+in\s+(?:\$\(|`)\s*seq\s+(-?\d+)(?:\s+(-?\d+))?(?:\s+(-?\d+))?\s*(?:\)|`)\s*;?\s*$")
BRACE = re.compile(r"\w+\s+in\s+\{(\d+)\.\.(\d+)\}\s*;?\s*$")
WORDS = re.compile(r"\w+\s+in((?:\s+[\w.,:@%+=/-]+)+)\s*;?\s*$")
CSTYLE = re.compile(r"\(\(\s*(\w+)\s*=\s*(\d+)\s*;\s*\1\s*(<=?)\s*(\d+)\s*;\s*(?:\1\s*\+\+|\+\+\s*\1|\1\s*\+=\s*1)\s*\)\)\s*;?\s*$")
SLEEP_ARG = re.compile(SEP + r"sleep\s+([^\s;&|)}]+)")
SECONDS = re.compile(r"(\d+(?:\.\d+)?)([smh]?)")
UNIT = {"": 1, "s": 1, "m": 60, "h": 3600}

LOOP_MSG = (
    "This foreground loop polls: it blocks the turn, and every re-check re-reads the whole "
    "context. Start the same wait with run_in_background: true (or the Monitor tool) and act on "
    "the completion notification; do not check its output, gh or git before the notice arrives. "
    "A loop inside a script file is not affected, nor is a bounded sample: a `for` over a counted "
    "list (`$(seq N)`, `{1..N}`) whose sleeps (a number, or a NAME=<number> set in this command) "
    "total at most %d s. For a CI run use `gh-run-wait <run-id> [label]` "
    "(in the foreground with timeout 600000 when the run is under 10 minutes), not a wrapper "
    "script of your own: fleet-sessions counts it as a gate, and "
    "reads a script of your own as STALLED."
) % BOUNDED_WAIT_S
PGREP_MSG = (
    "This loop waits on `pgrep -f`, which matches its own shell (the name is in that shell's command "
    "line) and any other session's process of that name: a wait for the process to end never ends, and "
    "a wait for it to start ends at once, so the session sits STALLED on it or runs on too early "
    "(ar-5878: ten such stalls since 2026-11-07). Wait on the one PID you started: "
    "`cmd & pid=$!; wait $pid`, or `tail --pid=<pid> -f /dev/null` (inside the same ssh on a remote "
    "host), or run the command itself with run_in_background and act on its completion notice."
)
LIVE_MSG = (
    "Background task {id} is still running, so this read polls it, and every look re-reads the "
    "whole context. Act on its completion notification, then read the output once (tail -n 40, "
    "or Read with offset and limit). "
    "To watch a long run as it goes use the Monitor tool; to end it, TaskStop."
)


def quote_flags(line, q):
    """Per index of line: is it inside quotes. Also the quote still open at the line's end."""
    flags, i, n = [False] * len(line), 0, len(line)
    while i < n:
        c = line[i]
        if q is None:
            if c == "\\":
                i += 2
                continue
            if c in "'\"":
                q, flags[i] = c, True
        else:
            flags[i] = True
            if q == '"' and c == "\\":
                if i + 1 < n:
                    flags[i + 1] = True
                i += 2
                continue
            if c == q:
                q = None
        i += 1
    return flags, q


def heredoc_lines(cmd):
    """(line, end, opener, body) for each line of cmd outside a heredoc body: end is where its comment
    starts (its length when it has none), opener its first `<<WORD` outside quoted text and the comment
    (None when it has none), body the lines it feeds."""
    lines, q, i = cmd.split("\n"), None, 0
    while i < len(lines):
        line = lines[i]
        flags, _ = quote_flags(line, q)
        end = next((m.start() for m in COMMENT.finditer(line) if not flags[m.start()]), len(line))
        _, q = quote_flags(line[:end], q)  # a quote mark in a comment opens nothing
        m = next((m for m in hooklib.HEREDOC.finditer(line[:end]) if not flags[m.start()]), None)
        body = []
        if m:
            for b in lines[i + 1:]:
                if b.strip() == m.group(2):
                    break
                body.append(b)
        yield line, end, m, body
        i += 1 + len(body) + (1 if m else 0)


def strip_heredocs(cmd):
    """Drop heredoc bodies. A `<<WORD` inside quoted text opens no heredoc."""
    return "\n".join(line for line, _, _, _ in heredoc_lines(cmd))


PLAIN_WORD = re.compile(r"[A-Za-z0-9_.,:@%+=-]+")


def code_texts(cmd, guard=False, keep_words=False, panes=False, inline=False):
    """The command with quoted text blanked, plus each `-c '<payload>'`, recursively.

    guard=True is for a guard that must not miss a search: the quoted string after eval, ssh,
    watch, xargs or su is code too, and an unterminated quote stays visible instead of
    swallowing the rest of the command.

    panes=True (with guard) also reads the quoted string after a tmux send-keys, new-window,
    split-window, respawn-pane or new-session as code, which the pane runs or types; off by
    default, since a nudge typed into a peer's pane is prose that names forms it must not run.

    keep_words=True also leaves a quoted string that is one plain word as that bare word, which
    is what the shell passes (a quoted kill target is the bare one); a row sees it. A string with
    a space, `/`, `$`, a backtick or a backslash stays blanked.

    inline=True leaves each payload's own parse where it stood, between \\x02 and \\x03, so one
    regex can read the command around a payload together with it.
    """
    texts, out, i, n = [], [], 0, len(cmd)
    while i < n:
        c = cmd[i]
        if c == "\\" and i + 1 < n:
            out.append(cmd[i : i + 2])
            i += 2
            continue
        if c in "'\"":
            j, body = i + 1, []
            while j < n and cmd[j] != c:
                if c == '"' and cmd[j] == "\\" and j + 1 < n:
                    body.append(cmd[j + 1])
                    j += 2
                    continue
                body.append(cmd[j])
                j += 1
            if guard and j >= n:
                out.append(c + "".join(body))
                i = j + 1
                continue
            prefix = "".join(out)
            if SHELL_C.search(prefix) or (guard and (WRAPPER.search(prefix) or (panes and TMUX_RUN.search(prefix)))):
                inner = code_texts("".join(body), guard, keep_words, panes, inline)
                texts.extend(inner)
                out.append(f" \x02{inner[0]}\x03 " if inline else " Q ")
            elif keep_words and PLAIN_WORD.fullmatch(cmd[i + 1 : j]):
                out.append(cmd[i + 1 : j])
            else:
                out.append(" Q ")
            i = j + 1
            continue
        out.append(c)
        i += 1
    texts.insert(0, "".join(out))
    return texts


def iterations(cond):
    """How many times a for loop's list runs it, or None when the list is not counted in the text."""
    if m := SEQ.match(cond.strip()):
        a, b, c = (int(g) if g else None for g in m.groups())
        first, step, last = (1, 1, a) if b is None else (a, 1, b) if c is None else (a, b, c)
        return max(0, (last - first) // step + 1) if step else None
    if m := BRACE.match(cond.strip()):
        return abs(int(m.group(2)) - int(m.group(1))) + 1
    if m := CSTYLE.match(cond.strip()):
        first, op, last = int(m.group(2)), m.group(3), int(m.group(4))
        return max(0, last - first + (op == "<="))
    if m := WORDS.match(cond.strip()):
        return len(m.group(1).split())
    return None


def sleep_seconds(body, text):
    """The seconds one pass of body sleeps, or None when a sleep's length is not in the text. A
    `$NAME` or `${NAME}` length counts when text sets NAME to one number and changes it nowhere."""
    total = 0.0
    for arg in SLEEP_ARG.findall(body):
        var = re.fullmatch(r"\$\{?(\w+)\}?", arg)
        if var:
            name = var.group(1)
            sets = re.findall(r"(?:^|[;&|\s])" + name + r"=(\S+?)(?=[;&|\s]|$)", text)
            changed = re.search(r"\b%s\s*(?:[-+*/%%]=|\+\+|--)|(?:\+\+|--)\s*%s\b|\blet\b[^;&|\n]*\b%s\b"
                                r"|\(\([^)]*\b%s\s*=|\bread\b[^;&|\n]*\b%s\b" % ((name,) * 5), text)
            arg = sets[-1] if len(set(sets)) == 1 and not changed else ""
        m = SECONDS.fullmatch(arg)
        if not m:
            return None
        total += float(m.group(1)) * UNIT[m.group(2)]
    return total


def bounded_sample(cond, body, text):
    """True when a for loop's whole wait is counted in the text and fits BOUNDED_WAIT_S. A loop
    nested in the body multiplies the wait, so it is not counted."""
    if KEYWORD.search(body):
        return False
    n, each = iterations(cond), sleep_seconds(body, text)
    return n is not None and each is not None and n * each <= BOUNDED_WAIT_S


def polls(text):
    for k in KEYWORD.finditer(text):
        m = LOOP.match(text, k.start(1))
        if not m:
            continue
        kind, cond, body = m.group(1), m.group(2), m.group(3)
        if not SLEEP.search(body):
            continue
        if kind == "while" and re.match(r"\s*read" + END, cond):
            continue
        if kind == "for" and (not BREAK.search(body) or bounded_sample(cond, body, text)):
            continue
        return True
    return False


def pgrep_waits(text):
    """True when a loop in text waits (its body sleeps) on a full-command-line pgrep: in a while or
    until condition, or in its body beside a break or exit. A for over `$(pgrep -f ...)` that kills or
    lists each match waits on nothing."""
    for k in KEYWORD.finditer(text):
        m = LOOP.match(text, k.start(1))
        if not m or not SLEEP.search(m.group(3)):
            continue
        kind, cond, body = m.group(1), m.group(2), m.group(3)
        if (kind != "for" and PGREP_F.search(cond)) or (PGREP_F.search(body) and BREAK.search(body)):
            return True
    return False


def scripts(cmd):
    """cmd with its heredoc bodies dropped, then each body a shell or ssh reads as code (`ssh host bash
    -s <<EOF`), nested ones too; a body written to a file (`cat > x.sh <<EOF`) is not run here."""
    out = [strip_heredocs(cmd)]
    for line, end, m, body in heredoc_lines(cmd):
        rest = line[: m.start()] + " " + line[m.end() : end] if m else ""
        if m and (STDIN_SHELL.search(rest) or SSH_BARE.search(line[: m.start()])):
            out += scripts("\n".join(body))
    return out


def shell_texts(cmd):
    """code_texts of each text cmd runs as shell code."""
    return [t for s in scripts(cmd) for t in code_texts(SUBST_QUOTED.sub(r" \1 ", s), True)]


def live_outputs(found):
    """The ids whose tasks/<id>.output some process still holds open: the run is still going."""
    if not os.path.isdir("/proc"):
        return lsof_live(found)
    ids = {i for _, i in found}
    ends = {"/tasks/%s.output" % i: i for i in ids}
    live = set()
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            fds = os.listdir("/proc/%s/fd" % pid)
        except OSError:
            continue
        for fd in fds:
            try:
                target = os.readlink("/proc/%s/fd/%s" % (pid, fd))
            except OSError:
                continue
            for end, i in ends.items():
                if target.endswith(end):
                    live.add(i)
    return live


def lsof_live(found):
    """No /proc (macOS): ask lsof whether anything holds each named output file open."""
    live = set()
    for path, i in found:
        path = os.path.expanduser(os.path.expandvars(path))
        if not os.path.isfile(path):
            continue
        try:
            r = subprocess.run(["lsof", "-t", "--", path], capture_output=True, text=True, timeout=3)
        except (OSError, subprocess.TimeoutExpired):
            continue
        if r.stdout.strip():
            live.add(i)
    return live


def live_reason(text):
    """The deny reason when text names a tasks/<id>.output that a live run still holds, else None."""
    found = set(TASK_OUTPUT.findall(text))
    live = live_outputs(found) if found else set()
    return LIVE_MSG.format(id=sorted(live)[0]) if live else None


# gate: hook-block-poll
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this for Bash;
    run as a script it serves the Read hook, which walker-guards does not run on."""
    tool = data.get("tool_name", "Bash")
    tin = data.get("tool_input") or {}
    monitor = tool == "Monitor" or (tool == "Bash" and "timeout_ms" in tin)
    if tool == "Read":
        reason = live_reason(tin.get("file_path") or "")
    elif tool not in ("Bash", "Monitor"):
        return None
    elif any(pgrep_waits(t) for t in shell_texts(tin.get("command") or "")):
        reason = PGREP_MSG
    elif tin.get("run_in_background") or monitor:
        return None
    elif any(polls(t) for t in shell_texts(tin.get("command") or "")):
        reason = LOOP_MSG
    else:
        reason = live_reason(tin.get("command") or "")
    return "block-poll: " + reason if reason else None


if __name__ == "__main__":
    hooklib.run(decide)
