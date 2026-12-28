#!/usr/bin/env python3
"""PostToolUse(Read|Bash) nudge: a read of lines an earlier numbered grep already located, or lines an earlier read already printed.

A grep -n that prints a hit, then a Read or `sed -n a,bp` of the lines around it, is two responses
where `rgs <pattern> <dir or file>` (.local/bin/rgs) is one: it prints a few hits with 20 lines around
each, and a long list without, so it works over a tree too. The rule saying so loads at session start and did not
move the count: locate_read_share (kind:hand) went 0.141 to 0.187 after it (ar-8074). So this hook
says it when the pair happens, with the same test the KPI counts: claude-recall's
`tool_calls.locate_pair`, which reads the tail of the transcript that holds the call (a subagent's
own: `transcript`). The read itself is never held up: once the pair exists the read is still
needed, and a deny would cost one more response.

A read of lines an earlier Read, sed, cat, head or tail already printed in this stretch, with no write
to the file between, gets the second line, naming that call: the lines are already in context. The test
is `tool_calls.reread_pair`, the rule `reread_same_lines` counts (reread_share 0.039 against a 0.03
max, 2026-12-23: 1,889 re-reads in 7 days, 63.5% sed -n, ar-11608). A located read gets only the first line.

hook.locate-read-nudge.MODE: deny (the default) prints the nudge, off skips the hook. Fail-open: any error prints nothing.
"""
import os
import sys

import hooklib

NUDGE = (
    "locate-read-nudge: an earlier numbered grep already printed a hit within {near} lines of this read of "
    "{path}, so locating and reading took two calls. Next time print the hit with its lines in one: "
    "`rgs <pattern> <dir or file>` (rg with each hit's 20 lines around it when the hits are few)."
)

REREAD = (
    "locate-read-nudge: an earlier {tool} of lines {lines} of {path} already printed lines this read prints, and nothing "
    "wrote the file since, so they are in context. Use that output, and read only lines no call has printed yet."
)


def transcript(data):
    """The transcript holding this call: a subagent's own, else the session's.

    A subagent's payload carries agent_id, and its transcript_path names the main session's file,
    which holds none of the subagent's calls, so the pair was never found there. Subagents made
    41 to 47% of the fleet's locate pairs on 2026-12-07 and 08 (claude-recall tool-calls). Claude
    Code keeps every subagent's transcript flat beside the session's, `<session>/subagents/agent-<id>.jsonl`
    (seen on disk 2026-12-08, a subagent's own subagents at spawnDepth 3 included); a missing one reads as no pair.
    """
    main, agent = data.get("transcript_path") or "", data.get("agent_id")
    if not agent or not main.endswith(".jsonl"):
        return main
    own = os.path.join(main[:-6], "subagents", f"agent-{agent}.jsonl")
    return own if os.path.isfile(own) else ""


def nudge_text(data):
    """The nudge for this call, or None when it reads nothing an earlier grep located or an earlier read printed."""
    tin, name = data.get("tool_input") or {}, data.get("tool_name")
    path = transcript(data)
    if not path:
        return None
    sys.path.append(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "..", ".local", "src", "claude-recall"))
    from claude_recall.tool_calls import LOCATE_CONTEXT, locate_pair, read_shape, reread_pair
    args = (path, data.get("tool_use_id"), name, tin, data.get("cwd") or os.getcwd())
    located = locate_pair(*args)
    if located:
        return NUDGE.format(path=located, near=LOCATE_CONTEXT)
    pair = reread_pair(*args)
    if not pair:
        return None
    p, (_, lo, hi, (tool, inp)) = pair
    return REREAD.format(tool=read_shape(tool, inp, p), lines=f"{lo}-{hi if hi is not None else 'end'}", path=p)


if __name__ == "__main__":
    hooklib.run(nudge_text, "locate-read-nudge", emit=hooklib.context)
