"""The git reads the ratchet lints (tests/lint-port-ratchet.py, tests/lint-old-names.py) share: a git
command's output in a checkout, and a tracked file's text at head or at a revision."""
import os
import subprocess


def ratchet_git(root, *args):
    return subprocess.run(["git", "-C", root, *args], check=True, capture_output=True, text=True).stdout


def read_at(root, path, rev=None):
    """The file's text, None for a symlink (git keeps a link as its target path) or an unreadable file."""
    try:
        if rev:
            if ratchet_git(root, "ls-tree", rev, "--", path).startswith("120000"):
                return None
            return ratchet_git(root, "show", f"{rev}:{path}")
        if os.path.islink(os.path.join(root, path)):
            return None
        with open(os.path.join(root, path), encoding="utf-8", errors="replace") as f:
            return f.read()
    except (OSError, subprocess.CalledProcessError):
        return None
