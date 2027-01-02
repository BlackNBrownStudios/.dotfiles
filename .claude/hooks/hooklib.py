"""Shared plumbing for the Python PreToolUse hooks: load a sibling hook, print the deny, record it, run decide().

A hook imports this as `import hooklib`. Python puts the script's real directory (the symlink
followed) on sys.path, so the import finds this file in the checkout the hook itself came from,
before stow has linked it into ~/.claude/hooks. A hook that cannot import it errors with exit 1,
which Claude and Codex read as a non-blocking error, so a missing file fails open (settings.json
also ends each command in `|| true`).
"""
import importlib.util
import json
import os
import re
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# a heredoc opener: `<<WORD`, `<<-'WORD'`, `<<\WORD`, never a `<<<` here-string; heredoc_end finds its last line
HEREDOC = re.compile(r"""(?<!<)<<(?!<)(-?)[ \t]*((?:\\.|'[^'\n]*'|"[^"\n]*"|[^\s\\'"<>()|;&`])+)""")
QUOTED = re.compile(r"""\\(.)|'([^']*)'|"([^"]*)\"""")


def heredoc_end(opener, lines):
    """The index in lines of the line that ends the heredoc a HEREDOC match opens, as bash finds it: the
    whole line is the unquoted word, after leading tabs for `<<-`. None when no line does: `$((1<<N))`
    opens none, and the lines after one cut short stay code."""
    word = QUOTED.sub(lambda q: q[1] or q[2] or q[3] or "", opener[2])
    return next((i for i, line in enumerate(lines) if (line.lstrip("\t") if opener[1] else line) == word), None)


def load(name):
    """The sibling hook file `<name>.py` (e.g. "forge-guard"), loaded as a module."""
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), os.path.join(HERE, name + ".py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def bash_command(data, words=()):
    """The Bash command of one PreToolUse payload, or None when the tool is not Bash or, given words,
    when the command holds none of them (the cheap prefilter every guard runs before its parse)."""
    if data.get("tool_name", "Bash") != "Bash":
        return None
    cmd = (data.get("tool_input") or {}).get("command") or ""
    return cmd if not words or any(w in cmd for w in words) else None


def cwd_of(data):
    """The directory the payload's command runs in."""
    return data.get("cwd") or os.getcwd()


# home-config ansible/inventory.yml, group desktop_workstations: the machine the person sits at.
WORKSTATIONS = {"cachyos-x8664-main"}
# Commands that run the command after their own options. forge-guard's walker drops env, sudo and nohup itself.
WRAPPERS = {"nice", "ionice", "chrt", "taskset", "timeout", "stdbuf", "setsid", "systemd-run", "systemd-inhibit", "xvfb-run"}


def on_workstation():
    """True on a WORKSTATIONS host; HOOK_HOSTNAME stands in for this host's name in tests."""
    import socket
    return (os.environ.get("HOOK_HOSTNAME") or socket.gethostname().split(".")[0]) in WORKSTATIONS


def program_argv(head, argv, programs):
    """argv from the first of programs (lowercase names) on, past any wrappers and their options; None when it runs none."""
    i = 0
    while head in WRAPPERS:
        i = next((j for j in range(i + 1, len(argv)) if os.path.basename(argv[j]).lower() in programs | WRAPPERS), None)
        if i is None:
            return None
        head = os.path.basename(argv[i]).lower()
    return argv[i:] if head.lower() in programs else None


_SCRATCH = None  # the scratch roots, normalised and resolved, built on first need


def scratch(p):
    """True when path p sits under a scratch root (the global scratch rule): /tmp, /var/tmp, /dev,
    ~/.cache, $TMPDIR and $XDG_CACHE_HOME, as written or resolved."""
    global _SCRATCH
    if _SCRATCH is None:
        roots = ["/tmp", "/var/tmp", "/dev", os.path.expanduser("~/.cache")]
        roots += [os.environ[k] for k in ("TMPDIR", "XDG_CACHE_HOME") if os.environ.get(k)]
        _SCRATCH = {f(r).rstrip("/") + "/" for r in roots for f in (os.path.normpath, os.path.realpath)}
    return any((c + "/").startswith(r) for c in (p, os.path.realpath(p)) for r in _SCRATCH)


def scratch_repo(d):
    """True when d is in a git repo whose common git dir is scratch. A linked worktree in /tmp of a
    real clone shares that clone's stash, config and hooks, so it is not; nor is a dir with no repo,
    or one git cannot answer for (fail closed: the guard keeps its deny)."""
    if not d or not os.path.isdir(d):
        return False
    import subprocess
    try:
        r = subprocess.run(["git", "-C", d, "rev-parse", "--path-format=absolute", "--git-common-dir"],
                           capture_output=True, text=True, timeout=3)
    except (OSError, subprocess.SubprocessError):
        return False
    common = r.stdout.strip() if r.returncode == 0 else ""
    return bool(common) and scratch(common)


CONFIG_VALUE_OPTS = {"-f", "--file", "--blob", "--type", "--default", "--comment", "--value"}
CONFIG_READ = {"--get", "--get-all", "--get-regexp", "--get-urlmatch", "-l", "--list"}


def config_write(args):
    """What `git config <args>` writes, or None for a read: (key, "set" or "unset"), the key
    lowercased as git reads it, ("<section>.", "section") when it removes or renames every key under
    that prefix, or ("", "edit") when it opens an editor, which can write any key."""
    words, kind, read, it = [], None, False, iter(args)
    for a in it:
        if a in ("-e", "--edit", "edit") and not words:
            return "", "edit"
        if a in CONFIG_VALUE_OPTS:
            next(it, None)
        elif a in ("--unset", "--unset-all"):
            kind = "unset"
        elif a in ("--add", "--replace-all"):
            kind = "set"
        elif a in ("--remove-section", "--rename-section"):
            kind = "section"
        elif a in CONFIG_READ:
            read = True
        elif not a.startswith("-"):
            words.append(a)
    if words[:1] in (["set"], ["unset"]):
        kind, words = words[0], words[1:]
    elif words[:1] in (["get"], ["list"]):
        return None
    elif words[:1] in (["remove-section"], ["rename-section"]):
        kind, words = "section", words[1:]
    if words and kind == "section":
        return words[0].lower() + ".", kind
    if not words or (not kind and (read or len(words) < 2)):
        return None
    return words[0].lower(), kind or "set"


def full_ref(name):
    """A push refspec's side with git's short `heads/<x>` and `tags/<x>` written out as `refs/...`."""
    return "refs/" + name if name.startswith(("heads/", "tags/")) else name


def forge_reason(guard, cmd, data):
    """forge-guard's walk of cmd through the guard's check. A guard passes its own globals(); FORGE
    there is loaded the first time: walker-guards.py sets it before decide, a hook run alone does not."""
    guard["FORGE"] = guard["FORGE"] or load("forge-guard")
    return guard["FORGE"].reason(cmd, cwd_of(data), guard["check"])


def deny(reason):
    """Print the PreToolUse deny that carries reason."""
    # Each hook that calls this names its own register row; this file is the plumbing.
    # gate: none
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason}}))


def context(text, event="PostToolUse"):
    """Print the event's additionalContext that carries text: a note to the model, never a block."""
    print(json.dumps({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}}))


# a guard's name, as every deny reason leads with it (README, "<hook-name>: ")
LEAD = re.compile(r"([a-z][a-z0-9-]+): ")


def denials_path():
    """The one denial record every guard appends to; `fleet-bench guards` (BENCH_DENIALS) reads it."""
    state = os.environ.get("XDG_STATE_HOME") or os.path.join(os.path.expanduser("~"), ".local", "state")
    return os.path.join(state, "guards", "denials.jsonl")


def record_denial(data, reason, guards=()):
    """Append one line per guard the reason names: {ts, guard, session, tool}. The reason's own lead is
    one guard (its file's name when it has none); a later paragraph's lead counts only when it is one of
    `guards`, the hooks a joining hook (walker-guards) ran, so a blank line in a quoted command never
    reads as a guard. One write of whole lines with O_APPEND, so concurrent hooks never interleave.
    Fail-open: a record that cannot be written leaves the deny as it was."""
    m = LEAD.match(reason)
    names = [m.group(1) if m else os.path.splitext(os.path.basename(sys.argv[0]))[0] or "unnamed"]
    for part in reason.split("\n\n")[1:]:
        m = LEAD.match(part)
        if m and m.group(1) in guards and m.group(1) not in names:
            names.append(m.group(1))
    ts, sid, tool = int(time.time()), data.get("session_id") or "", data.get("tool_name") or ""
    lines = "".join(json.dumps({"ts": ts, "guard": g, "session": sid, "tool": tool}) + "\n" for g in names)
    try:
        path = denials_path()
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
        try:
            os.write(fd, lines.encode())
        finally:
            os.close(fd)
    except OSError:
        pass


def run(decide, emit=deny, refuses=None, guards=()):
    """A hook's entry point: deny (or another `emit`, such as context) when decide(payload) returns a
    reason, and record it as a denial when it refuses (deny, or `refuses=True` for an emit of another
    shape; `guards` as record_denial reads it). Fail-open, always exit 0."""
    try:
        data = json.load(sys.stdin)
        r = decide(data)
        if r:
            emit(r)
            if refuses or (refuses is None and emit is deny):
                record_denial(data, r, guards)
    except Exception:
        pass
    sys.exit(0)


if __name__ == "__main__":
    # `hooklib.py record REASON`, the payload on stdin: a shell hook's deny records through the same writer.
    if sys.argv[1:2] == ["record"] and len(sys.argv) == 3:
        try:
            payload = json.load(sys.stdin)
        except ValueError:
            payload = {}
        record_denial(payload if isinstance(payload, dict) else {}, sys.argv[2])
    sys.exit(0)
