#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a playbook runs through home-config's `ansible/play`, never a bare ansible-playbook.

A fresh home-config worktree (or a git archive) has no `ansible/collections/`, so a bare run exits 4
(hc-2262). `ansible/play` installs only the collections requirements.yml lists that are missing (never
--force, so a set already there is kept) and runs from ansible/, so ansible.cfg applies and paths are
relative to ansible/. requirements.yml pins floors only (`>=`), so clones still drift: to match the last
applies, point ANSIBLE_COLLECTIONS_PATH at the main checkout's collections (home-config#2580, #2613).
This was lesson 097bbd50 in home-config.md, seen in 6 sessions by 2026-12-28 (ar-11889).

Denied: a simple command whose program is ansible-playbook (any path), run in a tree that holds
`ansible/play` (its directory, after any cd, or a path argument such as `-i <tree>/ansible/inventory.yml`
lies under one), walked with forge-guard's walker (cd, subshells, `bash -c`, eval, env, sudo,
assignments) and through the wrappers remote-build-guard knows (nice, timeout, systemd-run, ...). Allowed: `ansible-playbook --version` or `--help`, the name in
quoted text that does not run (`rg ansible-playbook`, a commit message), `ansible/play` itself, and a
run in any other repo, whose collections are its own. Not covered: a run on another host over ssh, one inside a script, `uv run` or `uvx`, a command built by a
variable or $(...). Fail-open: any error allows the command.
"""
import os
import shlex

import hooklib

PROG = "ansible-playbook"
READS = {"--version", "-h", "--help"}
MSG = (
    "ansible-play-guard: a bare `ansible-playbook` misses the collections a fresh home-config worktree "
    "lacks, and exits 4 (hc-2262). Run the same arguments through `ansible/play` from the home-config "
    "checkout, with paths relative to ansible/: `ansible/play playbooks/site.yml --limit <host> --check "
    "--diff`. It installs only missing collections and runs from ansible/ so ansible.cfg applies. To match "
    "the last applies, set ANSIBLE_COLLECTIONS_PATH to the main checkout's ansible/collections."
)

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py
BUILD = None  # remote-build-guard, for its wrapper list


def play_tree(path):
    """The nearest directory at or above path that holds ansible/play, or None."""
    d = os.path.abspath(path)
    while True:
        if os.path.isfile(os.path.join(d, "ansible", "play")):
            return d
        if d == os.path.dirname(d):
            return None
        d = os.path.dirname(d)


def in_play_tree(argv, cwd):
    """Whether the run's directory or a path argument lies in a tree with ansible/play."""
    paths = [cwd] + [os.path.join(cwd, os.path.expanduser(a.split("=", 1)[-1])) for a in argv[1:] if "/" in a]
    return any(play_tree(p) for p in paths)


def bare_run(head, argv, env, cwd):
    """The deny reason for one simple command, or None."""
    if head in BUILD.WRAPPERS:
        inner = BUILD.wrapped(argv)
        return FORGE.reason(shlex.join(inner), cwd, bare_run) if inner else None
    if head != PROG or READS & set(argv[1:]) or not in_play_tree(argv, cwd):
        return None
    return MSG


# gate: hook-ansible-play-guard
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE, BUILD
    cmd = hooklib.bash_command(data, (PROG,))
    if not cmd:
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    BUILD = BUILD or hooklib.load("remote-build-guard")
    return FORGE.reason(cmd, hooklib.cwd_of(data), bare_run)


if __name__ == "__main__":
    hooklib.run(decide)
