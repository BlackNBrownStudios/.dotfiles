"""The git reads the ratchet lints (tests/lint-port-ratchet.py, tests/lint-old-names.py) share: a git
command's output in a checkout, a tracked file's text at head or at a revision, and the scratch repo their controls run in."""
import os
import subprocess
import sys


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


def scratch_put(d, path, text):
    """Write a file into a lint's scratch repo d, its directories made."""
    os.makedirs(os.path.dirname(os.path.join(d, path)), exist_ok=True)
    with open(os.path.join(d, path), "w", encoding="utf-8") as f:
        f.write(text)


def scratch_run(d, script, *args):
    """(exit code, stdout plus stderr) of the lint script run on scratch repo d, its tree staged first."""
    ratchet_git(d, "add", "-A")
    p = subprocess.run([sys.executable, script, "--root", d, *args], capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def scratch_commit(d, msg="c"):
    ratchet_git(d, "add", "-A")
    ratchet_git(d, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)
