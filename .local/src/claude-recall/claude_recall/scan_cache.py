"""claude-recall, the per-transcript event cache `stats` reads through: what each transcript held, and how far it was read.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import hashlib
import json
import multiprocessing
import os
import sys
import time
from pathlib import Path

from .base import HOME


# The events of a transcript do not depend on the window, so a run reads each transcript once and
# keeps them, with how far it read; the next run reads only what a transcript has gained. A stats
# run over a month of transcripts is gigabytes of lines, almost none of them new.
CACHE_KEEP_S = 14 * 86400   # a cache file no run has written in this long is for a skill set that is gone
SCAN_WORKERS = 8   # processes for a first run; a run that gained little reads inline
SCAN_CHUNK = 16    # transcripts a worker takes at a time
HEAD_BYTES = 256   # a transcript's first bytes, kept to tell a rewrite from an append


def source_digest():
    """A digest of the package's own code: what a scan keeps depends on every part of it, so a
    change to any part starts a new cache."""
    h = hashlib.sha1()
    for f in sorted(Path(__file__).parent.glob("*.py")):
        h.update(f.read_bytes())
    return h.hexdigest()


def cache_dir():
    env = os.environ.get("CLAUDE_RECALL_CACHE")
    if env:
        return Path(env)
    return Path(os.environ.get("XDG_CACHE_HOME") or HOME / ".cache") / "claude-recall"


def read_lines(path, resume=None):
    """The lines of a transcript, as bytes. With resume, a dict {"offset"}, it starts at that
    byte offset, stops before a half-written last line (one that is not yet a whole JSON
    record), and leaves the offset after the last line read."""
    with path.open("rb") as fh:
        if resume:
            fh.seek(resume["offset"])
        for raw in fh:
            if resume:
                if not raw.endswith(b"\n") and not whole_record(raw):
                    return
                resume["offset"] += len(raw)
            yield raw


def whole_record(raw):
    try:
        json.loads(raw)
    except ValueError:
        return False
    return True


def head_of(path):
    with path.open("rb") as fh:
        return hashlib.sha1(fh.read(HEAD_BYTES)).hexdigest()


_scan_shape = ()


def _scan_init(scan, kinds, names):
    global _scan_shape
    _scan_shape = (scan, kinds, names)


def _scan(job):
    """One worker's read of one transcript: (path, size, events, offset, session origin, head,
    whole), or None when it cannot be read, so the cache keeps what it had. whole is False when
    the events are only what the transcript gained; a transcript whose first bytes changed was
    rewritten, not appended to, and is read from the start (whole)."""
    path, size, offset, auto, head = job
    scan, kinds, names = _scan_shape
    try:
        now = head_of(path)
        whole = bool(offset) and head != now
        state = {"offset": 0 if whole else offset, "auto": None if whole else auto}
        events = [list(ev) for ev in scan(path, "", kinds, names, None, state)]
    except OSError:
        return None
    return path, size, events, state["offset"], state["auto"], now, whole or not offset


class EventCache:
    """Per transcript: [size, offset, session origin, events, head, project label], kept in one file per scan shape
    (the use kinds asked for and the skill names they match), so a different shape never reads
    another's events, and so does a change to the code or to rules, the config tables the scan reads.
    scan is stats.stats_events; cli_heads the names a `mention` matches."""

    def __init__(self, scan, kinds, names, cli_heads, rules):
        tools = sorted({"read", "script", "mention"} & set(kinds))
        shape = (source_digest(), rules, tools, "body" in kinds, sorted(names) if tools else [],
                 sorted(cli_heads) if "mention" in tools else [])
        self.scan = scan
        self.kinds = tuple(tools) + (("body",) if "body" in kinds else ())
        self.names = names
        self.path = cache_dir() / f"stats-{hashlib.sha1(repr(shape).encode()).hexdigest()[:12]}.json"
        self.dirty = False
        try:
            self.files = json.loads(self.path.read_text())
        except (OSError, ValueError):
            self.files = {}

    def entry(self, path, size):
        """The transcript's entry, [0, 0, None, [], ""] when it is new or shorter than it was (not
        an append, so read it again)."""
        ent = self.files.get(str(path))
        return [0, 0, None, [], ""] if ent is None or size < ent[0] else ent

    def fill(self, found):
        """Bring the cache up to date for found, [(path, size)]: each transcript that gained bytes
        is read from where the cache stopped. A first run has thousands to read, so they are read
        in worker processes; the entries come back and are stored here."""
        jobs = [(p, n, *self.entry(p, n)[1:3], self.entry(p, n)[4]) for p, n in found if self.entry(p, n)[0] != n]
        if not jobs:
            return
        workers = int(os.environ.get("CLAUDE_RECALL_WORKERS") or min(SCAN_WORKERS, (os.cpu_count() or 2) // 2))
        workers = min(workers, len(jobs) // SCAN_CHUNK)
        init = (self.scan, self.kinds, self.names)
        if workers > 1:
            with multiprocessing.get_context("fork").Pool(workers, _scan_init, init) as pool:
                done = list(pool.imap_unordered(_scan, jobs, SCAN_CHUNK))
        else:
            _scan_init(*init)
            done = [_scan(j) for j in jobs]
        for path, size, events, offset, auto, head, whole in filter(None, done):
            ent = self.entry(path, size)
            label = None if whole or len(ent) < 6 else ent[5]   # the first records, and so the label, stay in an append
            self.files[str(path)] = [size, offset, auto, events if whole else ent[3] + events, head, label]
            self.dirty = True

    def project(self, path, label_of):
        """The project label of a transcript: label_of(path), kept once it has one (None until
        then, so a read retries), so a read after a warm run opens no transcript."""
        ent = self.files.get(str(path))
        if ent is None or (len(ent) > 5 and ent[5] is not None):
            return ent[5] if ent is not None else label_of(path)
        label = label_of(path)
        if label is not None:
            ent[5:] = [label]
            self.dirty = True
        return label

    def events(self, path):
        return self.files.get(str(path), (0, 0, None, []))[3]

    def save(self, live):
        """Write the cache, less the transcripts that are gone, when a run changed it. False when
        that write failed (it says why), True otherwise."""
        gone = [k for k in self.files if k not in live]
        if not self.dirty and not gone:
            return True
        for k in gone:
            del self.files[k]
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            tmp = self.path.with_name(f"{self.path.name}.{os.getpid()}.tmp")
            # the prompts it holds are the human's words: mode 0600
            with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as fh:
                json.dump(self.files, fh, ensure_ascii=False, separators=(",", ":"))
            os.replace(tmp, self.path)
        except OSError as e:
            print(f"claude-recall stats: cache not written ({e})", file=sys.stderr)
            return False
        now = time.time()
        for old in self.path.parent.glob("stats-*"):
            try:
                if now - old.stat().st_mtime > CACHE_KEEP_S:
                    old.unlink()
            except OSError:
                pass   # a concurrent run removed it first
        return True
