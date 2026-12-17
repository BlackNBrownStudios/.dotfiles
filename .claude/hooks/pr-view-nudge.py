#!/usr/bin/env python3
"""PostToolUse(Bash) nudge: a `gh pr view` that printed past 4 KB with no --jq to cut it down.

`gh pr view` prints the whole PR (body, comments), and `--json` without --jq prints every field it
names, `statusCheckRollup`, `body`, `files` and `commits` being the ones that carry the bytes. Hand
sessions made 71 raw `--json` calls (3.8 KB each, 92% of the characters with no --jq) and the gh
share of their tool output was 35% on 2026-12-08 (ar-8802). The skills now ask for projections;
this hook says so when a session types the raw form anyway. The call itself already ran, so it is
a note to the model, never a block.

hook.pr-view-nudge.MODE: deny (the default) prints the nudge, report logs it, off skips the hook.
Fail-open: any error prints nothing.
"""
import re

import hooklib

LIMIT = 4096  # characters of output past which a raw read is nudged
FIELDS = "state,mergeStateStatus,reviewDecision"  # a PR's merge readiness, the read the recipes project
PROJECT = "[.state,.mergeStateStatus,.reviewDecision]|@tsv"
NUDGE = (
    "pr-view-nudge: `gh pr view` printed {n:,} characters. Ask for the fields you use and project them: "
    "`gh pr view <n> --json " + FIELDS + " --jq '" + PROJECT + "'`; "
    "a PR's checks are `gh pr checks <n>` (statusCheckRollup prints every check with URLs and times); "
    "one body line is `--json body --jq .body | rg '^(Item|Task):'`."
)
VIEW = r"gh\s+(?:-R\s+\S+\s+)?pr\s+view\b"
SEGMENT = re.compile(r"(?:^|[;&\n]|\|\|)\s*(" + VIEW + r"[^;&|\n]*)(\|(?!\|))?")
CUT = re.compile(r"(?:^|\s)(?:(?:--jq|--template|--web)(?:[\s=]|$)|-[qtw])")
REDIRECT = re.compile(r"\d*>&\d+|&>")  # `2>&1` holds an `&` that would end a segment before its pipe
OTHER = re.compile(r"\s*(?:cd\s|" + VIEW + r")")  # the only commands that may sit beside the view


def raw_view(cmd):
    """True when cmd runs a `gh pr view` whose output nothing cuts (no --jq/--template, no pipe after it)
    and nothing else in cmd could have printed the characters (only `cd` and other views beside it)."""
    cmd = REDIRECT.sub("", cmd)
    if not all(OTHER.match(part) for part in re.split(r"&&|\|\||[;&\n]", cmd) if part.strip()):
        return False
    return any(not m.group(2) and not CUT.search(m.group(1)) for m in SEGMENT.finditer(cmd))


def output_size(resp):
    """Characters of a Bash tool_response: its stdout (a dict) or the string itself."""
    if isinstance(resp, dict):
        return len(resp.get("stdout") or "")
    return len(resp) if isinstance(resp, str) else 0


def raw_view_note(data):
    """The nudge for this call, or None when it is not a raw `gh pr view` that printed past LIMIT."""
    cmd = hooklib.bash_command(data, ("pr",))
    if not cmd or not raw_view(cmd):
        return None
    n = output_size(data.get("tool_response"))
    return NUDGE.format(n=n) if n > LIMIT else None


if __name__ == "__main__":
    hooklib.run(raw_view_note, "pr-view-nudge", emit=hooklib.context)
