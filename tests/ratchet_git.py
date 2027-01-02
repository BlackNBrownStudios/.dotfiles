"""The git reads the ratchet lints (tests/lint-port-ratchet.py, tests/lint-old-names.py) share: a git
command's output in a checkout, the files renamed since a revision, a tracked file's text at head or at a revision, every tracked file's text at a
revision in three batched reads (texts_at), and the scratch repo their controls run in."""
import os
import subprocess
import sys


def ratchet_git(root, *args):
    return subprocess.run(["git", "-C", root, *args], check=True, capture_output=True, text=True).stdout


def renamed_since(root, base):
    """{old path: new path} for each file git pairs as renamed between BASE and the work tree."""
    out = {}
    for line in ratchet_git(root, "-c", "core.quotePath=false", "diff", "--name-status", "-M", base).splitlines():
        status, *paths = line.split("\t")
        if status.startswith("R") and len(paths) == 2:
            out[paths[0]] = paths[1]
    return out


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


# No bash file is near this size; the tree's fonts are, and reading them would only be thrown away.
BLOB_MAX = 1 << 20
# What CI's text-only sparse checkout leaves out of a blob:none clone (tests.yml's checkouts): a missing blob
# of one of these holds no code. A missing blob of any other file is a count read short, so texts_at fails it.
BINARY_SUFFIXES = (".ttf", ".jpeg", ".jpg", ".png", ".woff2", ".webp", ".wav", ".pb")


def texts_at(root, rev):
    """(path, text) of each tracked file at <rev> up to BLOB_MAX bytes, links and submodules left out, in three
    batched git calls: the tree, the sizes, the texts. Sizes come from cat-file, never `ls-tree -l`: in a partial
    clone (CI's blob:none sparse checkout) that needs every blob and exits 128 on one the checkout left out. A
    left-out binary is skipped; a left-out text file raises ValueError, since its lines would go uncounted."""
    files = []
    for ln in ratchet_git(root, "-c", "core.quotePath=false", "ls-tree", "-r", "--full-tree", rev).splitlines():
        meta, path = ln.split("\t", 1)
        mode, _, sha = meta.split()
        if mode in ("100644", "100755"):
            files.append((path, sha))
    env = {**os.environ, "GIT_NO_LAZY_FETCH": "1"}  # a left-out blob reads as missing, not a network fetch
    sizes = subprocess.run(["git", "-C", root, "cat-file", "--batch-check=%(objectsize)"], check=True, capture_output=True,
                           env=env, input="".join(f"{sha}\n" for _, sha in files).encode()).stdout.decode().splitlines()
    if len(sizes) != len(files):
        raise ValueError(f"cat-file sized {len(sizes)} of {len(files)} blobs at {rev}")
    missing = [p for (p, _), size in zip(files, sizes) if not size.isdigit() and not p.lower().endswith(BINARY_SUFFIXES)]
    if missing:
        raise ValueError(f"{len(missing)} text files at {rev} are not in this partial clone, so they cannot be counted: "
                         + " ".join(missing[:5]))
    blobs = [(p, sha) for (p, sha), size in zip(files, sizes) if size.isdigit() and int(size) <= BLOB_MAX]
    out = subprocess.run(["git", "-C", root, "cat-file", "--batch"], check=True, capture_output=True, env=env,
                         input="".join(f"{sha}\n" for _, sha in blobs).encode()).stdout
    i = 0
    for path, _ in blobs:
        nl = out.index(b"\n", i)
        size = int(out[i:nl].split()[2])
        yield path, out[nl + 1:nl + 1 + size].decode("utf-8", errors="replace")
        i = nl + 2 + size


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
