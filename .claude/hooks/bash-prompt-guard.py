#!/usr/bin/env python3
"""PermissionRequest(Bash) guard: a Bash permission prompt goes back to the session, never to the human.

Claude Code runs this only when it is about to ask. Nearly every ask is its own rm check
(dangerousRemoval), which stops on a command it cannot read, one with no rm in it included, in every
permission mode; an allow rule or a PreToolUse allow cannot answer it. In the 4 days to 2026-12-29 it and
its siblings asked 17 times in 14 sessions, 7 of them for over 30 minutes, and every one was approved.

Its answer carries the rewrites that check can read. It never approves, so an unsafe rm still does not
run. A Codex session (CODEX_THREAD_ID set) gets nothing. Fail-open: on any error the prompt shows.
"""
import json
import os

import hooklib

MSG = (
    "bash-prompt-guard: Claude Code stopped this command to ask for permission, and this prompt is not shown to the "
    "human. Usually its rm check could not read the command, even with no rm in it. Then write the same work in a form it can read: "
    "an rm on a variable or $(...): print the path first, then rm the literal path as its own command; "
    "a script inside bash -c or eval: run its commands directly; "
    "a zsh ${(f)x} loop: pipe into while IFS= read -r x; "
    "a sed or awk read of a file under .claude: use the Read tool; "
    "a long command: split it into separate calls. "
    "If it was stopped for what it does (an ask rule, a protected path, a delete that is really dangerous), do not reach the same "
    "effect another way: it needs the human's yes. Then, or when no rewrite works, say in the chat what is needed and why, file it "
    "with `kblab ask add`, and give the human the bare command to run. Do not send the same command again."
)


def decide(data):
    """The rewrites, for a Bash command Claude Code is about to ask about."""
    if os.environ.get("CODEX_THREAD_ID") or hooklib.bash_command(data) is None:
        return None
    return MSG


# gate: hook-bash-prompt-guard
def refuse_prompt(message):
    """Print the PermissionRequest deny, whose shape is not the PreToolUse one."""
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": message}}}))


if __name__ == "__main__":
    hooklib.run(decide, emit=refuse_prompt, refuses=True)
