"""claude-recall, what a transcript record is: who typed a prompt (the fleet or the human), a session's kind, and the config tables those read.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import functools
import os
import re
import sys

from .base import ROOT


@functools.lru_cache(maxsize=None)
def hook_module(name):
    """The hook <name>.py from this checkout's .claude/hooks, loaded by hooklib with that dir on sys.path
    only for the load, so the hook's own `import hooklib` resolves as it does when the hook runs and no
    hook file shadows a module name afterwards (hooklib stays cached in sys.modules for later loads)."""
    hooks = str(ROOT / ".claude" / "hooks")
    sys.path.insert(0, hooks)
    try:
        import hooklib
        return hooklib.load(name)
    finally:
        sys.path.remove(hooks)


BODY_RE = re.compile(r"\ABase directory for this skill: (\S+)")


# A typed command record opens with its tag; one quoted inside a summary or paste does not.
CMD_RE = re.compile(r"\A\s*<command-(?:name|message)>(?:.*?<command-name>)?/?([^<\s]+)</command-name>", re.S)


def user_text(rec):
    """Typed text of a user record, or None for tool results."""
    content = (rec.get("message") or {}).get("content")
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        if any(isinstance(b, dict) and b.get("type") == "tool_result" for b in content):
            return None
        return "\n".join(b.get("text", "") for b in content
                         if isinstance(b, dict) and b.get("type") == "text")
    return None


def user_origin(rec):
    """interactive or auto. turnOrigin is authoritative where present (human, scheduled for
    a /loop fire, peer, sdk, task_notification, system); older records lack it, so a headless
    entrypoint or an isMeta injection (skill bodies, hook feedback) counts as auto.
    interactive is not proof a person typed it: a session fleet-dispatch starts gets its
    task as the opening interactive turn."""
    o = rec.get("turnOrigin")
    if isinstance(o, str):
        return "interactive" if o == "human" else "auto"
    if rec.get("entrypoint") == "sdk-cli" or rec.get("isMeta"):
        return "auto"
    return "interactive"


def panel_conf_lines(name):
    """The lines of .config/agent-panel/<name> beside this checkout, trimmed, past its comments
    and blank lines."""
    path = os.path.join(ROOT, ".config", "agent-panel", name)
    with open(path, encoding="utf-8") as f:
        return [ln.strip() for ln in f if ln.strip() and not ln.lstrip().startswith("#")]


@functools.cache
def harness_prefixes():
    """The lines of .config/agent-panel/harness-prefixes.conf, the one table of text the harness
    puts in a user turn (older transcripts give it no turnOrigin). None of it is a request anyone
    typed."""
    p = tuple(panel_conf_lines("harness-prefixes.conf"))
    if not p:  # an empty tuple matches nothing, and every notice would count as typed
        sys.exit("claude-recall: no entries in harness-prefixes.conf")
    return p


@functools.cache
def typed_prefixes():
    """(kind, text) rows of .config/agent-panel/typed-prefixes.conf, the one table of prompts the
    fleet types into a session as if the human had: `task` a new request, `resume` a carry-on."""
    rows = [ln.split(None, 1) for ln in panel_conf_lines("typed-prefixes.conf")]
    return tuple((r[0], r[1].strip()) for r in rows if len(r) == 2)


def fleet_typed(text, kinds=("task", "resume"), indented=True):
    """True when a line of text, leading whitespace aside, starts with a table text of one of kinds
    followed by whitespace or the end of the line: agent-panel's fleet_typed, held to the same
    tests/fixtures/typed-prompts.tsv. indented=False takes only a line at column 0."""
    entries = [e for k, e in typed_prefixes() if k in kinds]
    for line in text.split("\n"):
        if indented:
            line = line.lstrip()
        for e in entries:
            if line.startswith(e) and (len(line) == len(e) or line[len(e)].isspace()):
                return True
    return False


def stats_repo(label):
    """dotfiles-agent-6 (a fleet worktree) and dotfiles-agent-a70248... (an Agent-tool worktree)
    -> dotfiles: a worktree counts toward its repo."""
    return re.sub(r"-agent-(?:\d+(?:-[a-z])?|a[0-9a-f]{12,})$", "", label)


def human_prompt(rec, text):
    """A prompt typed as a new request, which closes a skill span: interactive, not meta, none of our
    harness text or the fleet's resumes, and either plain text or a slash command (a typed skill's
    body follows it and opens the next span). A task notification or a system reminder opens with a
    tag and is not typed."""
    s = text.lstrip()
    return (user_origin(rec) == "interactive" and not rec.get("isMeta")
            and (not s.startswith("<") or CMD_RE.match(text) is not None)
            and not s.startswith(harness_prefixes()) and not fleet_typed(text, ("resume",)))


# fleet-overseer was split into fleet-lead (#771, 2026-11-03); it stays so its sessions still read as runner.
RUNNER_COMMANDS = ("fleet-lead", "fleet-overseer")


def session_kind(path, entrypoint, prompt):
    # The card's kind comes from its own transcript, not the queue item's `by` (agent-queue): a card is
    # built once per transcript and cached by mtime, the item's `sessions:` id is written after the
    # session starts, and subagent and runner sessions have no item at all.
    if "subagents" in path.parts:
        return "subagent"
    m = re.match(r"\s*<command-message>([\w:-]+)", prompt or "")
    if entrypoint == "sdk-cli" or (m and m.group(1) in RUNNER_COMMANDS):
        return "runner"
    # A session the fleet opened on a typed task is dispatched: /one-shot, or a brief with a task line
    # of typed-prefixes.conf (fleet-dispatch's rescue, resume and verify briefs, a canary's eval). The
    # line must start at column 0: a brief writes it there, while a terminal dump or plan the human
    # pastes wraps such a line indented (11 hand sessions read dispatched until this, 2026-12-17).
    if (m and m.group(1) == "one-shot") or fleet_typed(prompt or "", ("task",), indented=False):
        return "dispatched"
    return "hand"


@functools.cache
def edit_tools():
    """The Claude tools that write a file: .config/agent-panel/edit-tools.conf, the one list."""
    return frozenset(panel_conf_lines("edit-tools.conf"))
