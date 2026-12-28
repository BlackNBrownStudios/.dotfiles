"""Shared plumbing for the Python PreToolUse hooks: load a sibling hook, print the deny, run decide().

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
# a heredoc opener: `<<WORD`, `<<-'WORD'`, never a `<<<` here-string
HEREDOC = re.compile(r"(?<!<)<<(?!<)-?\s*(['\"]?)([A-Za-z_]\w*)\1")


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


CONFIG_VALUE_OPTS = {"-f", "--file", "--blob", "--type", "--default", "--comment", "--value"}
CONFIG_READ = {"--get", "--get-all", "--get-regexp", "--get-urlmatch", "-l", "--list"}


def config_write(args):
    """What `git config <args>` writes, or None for a read: (key, "set" or "unset"), the key
    lowercased as git reads it, or ("", "edit") when it opens an editor, which can write any key."""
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
        elif a in CONFIG_READ:
            read = True
        elif not a.startswith("-"):
            words.append(a)
    if words[:1] in (["set"], ["unset"]):
        kind, words = words[0], words[1:]
    elif words[:1] in (["get"], ["list"]):
        return None
    if not words or (not kind and (read or len(words) < 2)):
        return None
    return words[0].lower(), kind or "set"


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


_STORE = {}
_WARNED = []


def _settings_store(name):
    """<settings store>/<name> through agent_store, or None when the helper or its registry cannot be
    read: the overrides then read as none, as for any unreadable file."""
    lib = os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "..", ".local", "lib")
    if lib not in sys.path:
        sys.path.append(lib)
    try:
        import agent_store
        return os.path.join(agent_store.store_dir("settings"), name)
    except Exception as e:  # ImportError, or agent_store.StoreError for a registry it cannot read
        if not _WARNED:
            _WARNED.append(1)
            print(f"hooklib: no settings store ({e})", file=sys.stderr)
        return None


def _store():
    """The registry's rows by key and the overrides file's lines, read once per process."""
    if not _STORE:
        home = os.path.expanduser("~")
        reg = os.environ.get("SETTINGS_REGISTRY") or os.path.join(home, ".config/agentctl/settings.json")
        ov = os.environ.get("SETTINGS_OVERRIDES") or _settings_store("overrides")
        try:
            with open(reg) as f:
                rows = {r.get("key"): r for r in json.load(f).get("settings", [])}
        except (OSError, ValueError, AttributeError):
            rows = {}
        try:
            with open(ov or "") as f:
                lines = [ln.rstrip("\n").split("|") for ln in f]
        except OSError:
            lines = []
        _STORE.update(rows=rows, lines=lines)
    return _STORE


def hook_mode(name):
    """deny or off for hook.<name>.MODE, the value `agent-core settings get` would give: a window running now,
    else the standing override, else the row's default. A hook with no row, a locked row or an unreadable
    value is deny: a hook never relaxes by accident. `agent-core settings hook-mode` is the shell side."""
    key = "hook.%s.MODE" % name
    st = _store()
    row = st["rows"].get(key)
    if not row or row.get("type") == "locked":
        return "deny"
    now = int(os.environ.get("SETTINGS_NOW") or time.time())
    std = win = None
    for p in st["lines"]:
        if len(p) < 4 or p[0] != key:
            continue
        try:
            if p[3] == "":
                std = p[1]
            elif int(p[2]) <= now < int(p[3]):
                win = p[1]
        except ValueError:
            continue
    v = win if win is not None else std if std is not None else row.get("default")
    return "off" if v == "off" else "deny"


def run(decide, name=None, emit=deny):
    """A hook's entry point: deny (or another `emit`, such as context) when decide(payload) returns a
    reason. Fail-open, always exit 0. With `name`, hook.<name>.MODE off skips decide."""
    try:
        if not (name and hook_mode(name) == "off"):
            r = decide(json.load(sys.stdin))
            if r:
                emit(r)
    except Exception:
        pass
    sys.exit(0)
