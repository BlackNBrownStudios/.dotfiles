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
    "bash-prompt-guard: Claude Code would have stopped this command on a permission prompt, usually because its rm "
    "check could not read it, even with no rm in it. Nobody is asked: rewrite it and carry on. "
    "An rm on a variable or $(...): print the path first, then rm the literal path as its own command. "
    "A script inside bash -c or eval: run its commands directly. "
    "A zsh ${(f)x} loop: pipe into while IFS= read -r x. "
    "A sed or awk read of a file under .claude: use the Read tool. "
    "Anything else: split it into separate calls. "
    "Do not send the same command again. If no rewrite works, say in the chat what you need to run and why."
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
    hooklib.run(decide, emit=refuse_prompt)
