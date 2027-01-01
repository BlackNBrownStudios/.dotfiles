"""What the tree checks (fact-owners, agent-store-check, store-verbs-check) read in common: this
repo's root, the code trees of this repo, the private overlay's checkout, whether a file is shell, and a file's
lines without its comment lines."""
import os
import re
import subprocess

HOME = os.path.expanduser("~")
# The checkout this file is in: .local/lib/../..
REPO = os.path.realpath(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", ".."))
# The code trees: every tracked file there but docs is code (hooks, skill scripts, settings).
TREES = [".local/bin/", ".local/lib/", ".local/src/", ".config/shared-hooks/", ".claude/"]
_COMMENT = re.compile(r"^\s*(#|//)")


def private_root():
    """The private overlay's checkout ($DOTFILES_PRIVATE, else ~/.dotfiles-private), None where it
    is not a checkout (public CI)."""
    p = os.environ.get("DOTFILES_PRIVATE") or os.path.join(HOME, ".dotfiles-private")
    r = subprocess.run(["git", "-C", p, "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    return p if r.returncode == 0 and os.path.realpath(r.stdout.strip()) == os.path.realpath(p) else None


def is_shell(path, text):
    """Whether the file is a shell one, by its name or its `#!` line."""
    if path.endswith((".sh", ".bash")):
        return True
    first = text.split("\n", 1)[0]
    return first.startswith("#!") and re.search(r"\b(?:ba)?sh\b", first) is not None


def code_lines(lines):
    """The lines that are not a `#` or `//` comment."""
    return [ln for ln in lines if not _COMMENT.match(ln)]
