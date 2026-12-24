#!/usr/bin/env python3
"""PostToolUseFailure(Bash) note: a failed command printed past the read-back limit, so its ending is missing.

`bashOutputMaxChars` is how much of a command's output Claude Code reads back, in bytes. A successful
command past it is saved to a file; a failed one is not, and the session gets the start with nothing
saying the end, often the real error, is gone. The saved output is already deleted when this hook runs
(checked live 2026-12-23), so the ending cannot be passed on: this is a note, never a block or a rerun.

hook.failed-output-note.MODE: deny (the default) prints the note, off skips the hook.
Fail-open: any error, or no cap in settings.json, prints nothing.
"""
import json
import os
import re

import hooklib

# Claude Code's own mark for a middle it left out of a failure; the count is of what it left out
MARK = re.compile(r"\n\n\.\.\. \[(\d+) characters truncated\] \.\.\.\n\n")
SLACK = 0.99  # the left-out middle is counted in characters, and trailing blank lines are trimmed
NOTE = (
    "failed-output-note: this command printed at least the {cap:,} bytes that are read back from a failed "
    "command, so the end of its output, often the real error, is probably missing and was not saved. If it is safe "
    "to run twice, rerun it with its output sent to a file and read the end of that file. If it is not (a "
    "merge, a deploy, a send), check its log or the live state instead."
)


def cap():
    """bashOutputMaxChars of this session's Claude settings, or None when it sets none."""
    home = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~/.claude")
    with open(os.path.join(home, "settings.json"), encoding="utf-8") as f:
        return json.load(f).get("bashOutputMaxChars")


def printed(error):
    """About how many bytes were read back: the ones shown, plus the left-out middle at their average width."""
    body = re.sub(r"\AExit code \d+\n", "", error)
    mark = MARK.search(body)
    if mark:
        body = body[:mark.start()] + body[mark.end():]
    size = len(body.encode("utf-8", "replace"))
    return size + (int(mark.group(1)) * size / len(body) if mark and body else 0)


def cut_note(data):
    """The note for this failure, or None when its ending arrived."""
    if hooklib.bash_command(data) is None:
        return None
    limit = cap()
    return NOTE.format(cap=limit) if limit and printed(data.get("error") or "") >= limit * SLACK else None


if __name__ == "__main__":
    hooklib.run(cut_note, "failed-output-note", emit=lambda text: hooklib.context(text, "PostToolUseFailure"))
