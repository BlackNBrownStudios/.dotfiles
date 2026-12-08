#!/usr/bin/env python3
"""PostToolUse(Read|Bash) nudge: a read of lines an earlier numbered grep already located.

A grep -n that prints a hit, then a Read or `sed -n a,bp` of the lines around it, is two responses
where `rg -n -C 20 <pattern> <file>` is one. The rule saying so loads at session start and did not
move the count: locate_read_share (kind:hand) went 0.141 to 0.187 after it (ar-8074). So this hook
says it when the pair happens, with the same test the KPI counts: claude-recall's
`tool_calls.locate_pair`, which reads the transcript's tail. The read itself is never held up: once
the pair exists the read is still needed, and a deny would cost one more response.

hook.locate-read-nudge.MODE: deny (the default) prints the nudge, report logs it, off skips the
hook. Fail-open: any error prints nothing.
"""
import json
import os
import sys

import hooklib

NUDGE = (
    "locate-read-nudge: an earlier numbered grep already printed a hit within {near} lines of this read of "
    "{path}, so locating and reading took two calls. Next time print the hit with its lines in one: "
    "`rg -n -C 20 <pattern> {path}`."
)


def nudge_text(data):
    """The nudge for this call, or None when it reads nothing an earlier grep located."""
    lib = os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "..", ".local", "src", "claude-recall")
    if lib not in sys.path:
        sys.path.append(lib)
    from claude_recall.tool_calls import LOCATE_CONTEXT, locate_pair
    tool, tin = data.get("tool_name"), data.get("tool_input") or {}
    transcript = data.get("transcript_path")
    if tool not in ("Read", "Bash") or not transcript:
        return None
    path = locate_pair(transcript, data.get("tool_use_id"), tool, tin, data.get("cwd") or os.getcwd())
    return NUDGE.format(path=path, near=LOCATE_CONTEXT) if path else None


def main():
    try:
        mode = hooklib.hook_mode("locate-read-nudge")
        text = None if mode == "off" else nudge_text(json.load(sys.stdin))
        if text and mode == "report":
            hooklib.log_would_deny("locate-read-nudge", text)
        elif text:
            print(json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": text}}))
    except Exception:
        pass
    sys.exit(0)


if __name__ == "__main__":
    main()
