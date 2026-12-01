#!/usr/bin/env python3
"""PreToolUse(Bash) guard: keep the checkouts stow deploys on their default branch.

Stow links $HOME at ~/.dotfiles and ~/.dotfiles-private, so whatever they have checked out is what
every session runs. 2026-11-06 13:47: a /code-review subagent (session 5d8358a8) reviewing PR 1240
ran `cd ~/.dotfiles; git checkout -q --detach origin/fix/budget-stop-triage-judge`. For nearly six
minutes every stowed script ran that branch's code, the fast-forward pulls could not advance main,
and all 16 sessions there read STALLED on its 9 files.

Denied in such a checkout: `git checkout` and `git switch` to anything but the default branch, a
new branch or --detach, and `gh pr checkout`. Going back to the default branch and restoring files
are allowed. A linked worktree is a different toplevel, so it is never touched. The directory each
command runs in comes from forge-guard's walker, which also sets what is not covered.
`fleet-sessions` CHECKOUT rows and the main-checkout-branch watch catch what gets past this.
Fail-open: any error allows the command.
"""
import os
import subprocess

import hooklib

# merge_proof_branch: the one reader of a repo's default branch (fleet-states.md Owners).
MERGE_PROOF_LIB = os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "..", ".local", "lib", "agent-merge-proof.sh")
NEW_BRANCH_SHORT = set("bBcCd")  # also inside a cluster: -qb
NEW_BRANCH_LONG = ("--orphan", "--detach")

MSG = (
    "checkout-guard: {top} is the checkout stow deploys, so {what} would make every session run "
    "that code and stop the fast-forward pulls. Read a ref without moving HEAD (`git show "
    "<ref>:<path>`, `git diff main...<ref>`) or use a worktree (`wt new`, or `git worktree add "
    "~/.worktrees/<repo>-<slug> <ref>`)."
)


FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py: it runs on every Bash call


def deployed(d):
    """The toplevel of directory d when it is a checkout stow deploys, else None."""
    if not d or not os.path.isdir(d):
        return None
    top = FORGE.git(d, "rev-parse", "--show-toplevel")
    roots = (os.environ.get("DOTFILES", "~/.dotfiles"), os.environ.get("DOTFILES_PRIVATE", "~/.dotfiles-private"))
    if top and os.path.realpath(top) in {os.path.realpath(os.path.expanduser(r)) for r in roots}:
        return top
    return None


def default_ref(top):
    """origin's default branch as <remote>/<branch>, as merge_proof_ref reads it (home-config:
    forgejo/master); "" when it cannot tell."""
    r = subprocess.run(["bash", "-c", '. "$1" && merge_proof_ref "$2"', "checkout-guard", MERGE_PROOF_LIB, top],
                       capture_output=True, text=True, timeout=3)
    return r.stdout.strip() if r.returncode == 0 else ""


def default_branch(top):
    """origin's default branch name, as merge_proof_branch reads it; "" when it cannot tell."""
    return default_ref(top).partition("/")[2]


def moves_head(top, verb, args):
    """True when `git <verb> <args>` would leave the default branch. Paths after `--` make a
    checkout a file restore, and so do two words or a word that names no commit or origin branch,
    which git would otherwise check out as a new tracking branch."""
    if verb == "checkout" and "--" in args[:-1]:
        return False
    if any(a.startswith(NEW_BRANCH_LONG) or (a[:2] != "--" and a[:1] == "-" and NEW_BRANCH_SHORT & set(a)) for a in args):
        return True
    words = [a for a in args if a == "-" or not a.startswith("-")]
    if not words or (verb == "checkout" and len(words) > 1):
        return False
    target = words[0]
    default = default_branch(top) or "main"
    if target == default:
        return False
    if target == "-" or verb == "switch":
        return True
    return any(FORGE.git(top, "rev-parse", "-q", "--verify", r + "^{commit}") for r in (target, "refs/remotes/origin/" + target))


def check(head, argv, env, cwd):
    if head == "gh" and FORGE.gh_words(argv)[:2] == ["pr", "checkout"]:
        top = deployed(cwd)
        return MSG.format(top=top, what="`gh pr checkout`") if top else None
    if head != "git":
        return None
    d, i = FORGE.git_verb(cwd, argv)
    if i >= len(argv) or argv[i] not in ("checkout", "switch"):
        return None
    top = deployed(d)
    if top and moves_head(top, argv[i], argv[i + 1 :]):
        return MSG.format(top=top, what="`git %s`" % " ".join(argv[i : i + 4]))
    return None


def decide(data):
    # gate: hook-checkout-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    if data.get("tool_name", "Bash") != "Bash":
        return None
    cmd = (data.get("tool_input") or {}).get("command") or ""
    if not any(w in cmd for w in ("checkout", "switch")):
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, data.get("cwd") or os.getcwd(), check)


if __name__ == "__main__":
    hooklib.run(decide, "checkout-guard")
