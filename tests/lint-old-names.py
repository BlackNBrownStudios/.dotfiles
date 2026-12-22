#!/usr/bin/env python3
"""Docs teach kblab (plan i-want-a-kblab-refactored-alpaca P7): a markdown file may not add a use of an old command a kblab leaf stands for, nor of a kblab form the grammar refuses.

    lint-old-names.py --base REV [--root DIR]
    lint-old-names.py --list [--root DIR]
    lint-old-names.py --count [--root DIR]
    lint-old-names.py --fix PATH... [--kblab BIN]
    lint-old-names.py --self-test

The old names are tests/fixtures/kblab-routes.tsv (`<old> TAB kblab <noun> <verb>`), which the kblab
crate's test `the_docs_lint_fixtures_are_the_trees` writes from its tree, so a leaf added or moved changes
what counts. A use is an old command at command position in a tracked markdown file (not under tests/,
not the kblab crate, not a CHANGELOG): inside an inline code span, or a line of a shell fence (bash, sh,
zsh, console, shell or no language), each `&&`, `||`, `|`, `;` or `$(` segment on its own, after any
`VAR=x`, `sudo`, `exec` or `command`, the program by its basename. Its words are matched in order,
skipping flags (and a `--flag`'s value), a `{target}` slot taking one word; the longest route wins. A
bare old name (`agent-land`, `fleet-sessions`) counts when nothing, a flag or a non-word follows it,
or it has no other route; never for a common word (BARE_SKIP). A line that also names the kblab form
(a mapping) is not a use, nor is a span holding `\\|` or `[^` (a pattern a lint greps for), nor a line of
an inventory (tests/doc_inventory.py), which names files and teaches no command.

A refused form (ar-11073) is a `kblab <noun> <verb>` at command position that is not a leaf in
tests/fixtures/kblab-verbs.tsv (the same test writes it), or one whose leaf is a row, which takes
key=value, given a flag other than the grammar's own (`kblab item bump --priority high`), or one whose
leaf is a tool in a row's place given that row's key=value (`kblab item add project=lab`). The base is
read with its own list, so a leaf that stops taking what the docs teach fails too, not only a doc that
teaches it wrong; every doc naming kblab is then counted, not only the changed ones.

The rule: with --base, each changed file's count may not rise over its count at REV (a rename counts
against its old path), so no PR edits a shared baseline; a rise fails and names each use with its kblab
form. --list prints every old-name use at head, `path:line: <old> -> <kblab form>`, then every refused form
(the cleanup item's list); --count prints the old-name total (the plan's kblab_old_name_uses). --fix rewrites in place each use whose
kblab form's --dry-run runs the same program with the same words (a backend leaf), and leaves the rest
(a row leaf, a --json swap, a bare name) to a person. Its output is a draft: a line that names the
program for what it is (a reader, a writer, what a unit or script calls) keeps the old name, so review
each rewrite by hand. Exit 0 clean, 1 on a rise, 2 on a usage or
read error. Why: P11 retires the old names, and a doc that still teaches one keeps sessions on it.
"""
import argparse
import collections
import functools
import os
import re
import shlex
import subprocess
import sys

from doc_inventory import blank_inventory
from ratchet_git import ratchet_git, read_at, scratch_commit, scratch_put, scratch_run

HERE = os.path.dirname(os.path.realpath(__file__))
ROUTES = os.path.join(HERE, "fixtures", "kblab-routes.tsv")
VERBS = "tests/fixtures/kblab-verbs.tsv"
SKIP_DIRS = ("tests/", ".local/src/kblab/")
BARE_SKIP = {"notes", "sessions", "settings", "lessons", "ticket"}
SHELL_FENCES = {"", "bash", "sh", "zsh", "console", "shell"}
FENCE = re.compile(r"^\s*(```+|~~~+)\s*([\w+-]*)")
SPAN = re.compile(r"(`+)(.+?)\1")
REGEX = re.compile(r"\\\||\[\^")  # a span with `\|` or `[^` is a pattern a lint greps for, not a command
SEGMENT = re.compile(r"&&|\|\||\||;|\$\(|\)")
ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
WORD = re.compile(r"^[a-z][a-z0-9-]*$")
PREFIX = {"sudo", "exec", "command", "!"}
BUILTINS = {"help", "completion", "gaps"}
ROW_FLAGS = {"--yes", "-y", "--json", "--dry-run", "--help", "-h"}


def load_routes(path=ROUTES):
    """bin -> [(old words after bin, [kblab forms])]."""
    by_old = collections.OrderedDict()
    with open(path, encoding="utf-8") as f:
        for line in f:
            old, _, new = line.rstrip("\n").partition("\t")
            if old and new:
                by_old.setdefault(old, []).append(new)
    routes = collections.defaultdict(list)
    for old, news in by_old.items():
        words = old.split()
        routes[words[0]].append((words[1:], news))
    return routes


def tail_matches(tail, rest):
    """The indexes in rest of tail's words, the target's included, or None."""
    i, at = 0, []
    for want in tail:
        while i < len(rest) and rest[i].startswith("-") and rest[i] != want:
            takes_value = rest[i].startswith("--") and "=" not in rest[i] and i + 1 < len(rest) and not rest[i + 1].startswith("-")
            i += 2 if takes_value else 1
        if i >= len(rest):
            return None
        if want == "{target}":
            if rest[i].startswith("-"):
                return None
        elif rest[i] != want:
            return None
        at.append(i)
        i += 1
    return at


def match(routes, tokens):
    """The route a command's tokens run: (old, [kblab forms], index of the program, indexes of the
    route's words after it), or None."""
    p = 0
    while p < len(tokens) and (ASSIGN.match(tokens[p]) or tokens[p] in PREFIX):
        p += 1
    if p >= len(tokens):
        return None
    prog = os.path.basename(tokens[p]) if "/" in tokens[p] else tokens[p]
    rest = tokens[p + 1:]
    best = None
    for tail, news in routes.get(prog, ()):
        at = []
        if not tail:
            if prog in BARE_SKIP:
                continue
            nxt = rest[0] if rest else ""
            if len(routes[prog]) > 1 and nxt and not nxt.startswith("-") and WORD.match(nxt):
                continue
        else:
            at = tail_matches(tail, rest)
            if at is None:
                continue
        score = (len(tail), sum(w != "{target}" for w in tail))
        if best is None or score > best[0]:
            best = (score, " ".join([prog, *tail]), news, p, [p + 1 + i for i in at])
    return best and best[1:]


def command_pieces(text):
    """(line number, line, offset in the line, command text) for each command-position piece."""
    fence = None
    for n, line in enumerate(text.split("\n"), 1):
        m = FENCE.match(line)
        if m:
            if fence is None:
                fence = m.group(2).lower()
            elif not m.group(2):
                fence = None
            continue
        if fence is not None:
            if fence not in SHELL_FENCES:
                continue
            s = line.lstrip()
            if s.startswith("#"):
                continue
            off = len(line) - len(s) + (2 if s.startswith("$ ") else 0)
            pieces = [(off, line[off:])]
        else:
            pieces = [(m.start(2), m.group(2)) for m in SPAN.finditer(line) if not REGEX.search(m.group(2))]
        for off, p in pieces:
            start = 0
            for sep in [*SEGMENT.finditer(p), None]:
                stop = sep.start() if sep else len(p)
                if p[start:stop].strip():
                    yield n, line, off + start, p[start:stop]
                start = sep.end() if sep else stop


def words(seg):
    """(start, end, value) of each shell word of seg, up to a comment."""
    out, i, n = [], 0, len(seg)
    while i < n:
        while i < n and seg[i].isspace():
            i += 1
        if i >= n or seg[i] == "#":
            break
        s, q = i, None
        while i < n and (q or not seg[i].isspace()):
            c = seg[i]
            if q:
                if c == q:
                    q = None
                elif c == "\\" and q == '"':
                    i += 1
            elif c in "'\"":
                q = c
            elif c == "\\":
                i += 1
            i += 1
        raw = seg[s:i]
        try:
            v = shlex.split(raw)
            v = v[0] if v else ""
        except ValueError:
            v = raw
        out.append((s, i, v))
    return out


def old_hits(routes, text):
    """(line number, line, offset, words, match) of each use in a markdown text."""
    for n, line, off, seg in command_pieces(blank_inventory(text)):
        ws = words(seg)
        hit = match(routes, [w[2] for w in ws])
        if hit and not any(new in line for new in hit[1]):
            yield n, line, off, seg, ws, hit


def uses(routes, text):
    """[(line number, old, [kblab forms])] of a markdown text."""
    return [(n, hit[0], hit[1]) for n, _, _, _, _, hit in old_hits(routes, text)]


def load_verbs(text):
    """`<noun> <verb>` -> row, or tool and the row keys it refuses, of a kblab-verbs.tsv text; empty when there is none."""
    return dict(ln.split("\t", 1) for ln in (text or "").splitlines() if "\t" in ln)


def refused(verbs, text):
    """[(line number, the form, why)] of each kblab use the grammar refuses in a markdown text."""
    out = []
    nouns = {leaf.split()[0] for leaf in verbs}
    for n, _, _, seg in command_pieces(blank_inventory(text)):
        ws = [w[2] for w in words(seg)]
        while ws and (ASSIGN.match(ws[0]) or ws[0] in PREFIX):
            ws.pop(0)
        if len(ws) < 3 or os.path.basename(ws[0]) != "kblab" or not WORD.match(ws[1]) or not WORD.match(ws[2]):
            continue
        leaf = f"{ws[1]} {ws[2]}"
        if ws[1] not in nouns:
            if ws[1] not in BUILTINS:
                out.append((n, f"kblab {leaf}", ["no such noun: kblab help"]))
        elif leaf not in verbs:
            out.append((n, f"kblab {leaf}", [f"no such verb: kblab {ws[1]}"]))
        elif verbs[leaf] == "row":
            for flag in (w.strip("[]").split("=")[0] for w in ws[3:]):
                if flag.startswith("-") and flag not in ROW_FLAGS:
                    out.append((n, f"kblab {leaf} {flag}", [f"it takes key=value: kblab {leaf} --help"]))
                    break
        else:
            keys = verbs[leaf].split()[1:]
            for key in (w.strip("[]").split("=")[0] for w in ws[3:ws.index("--") if "--" in ws else None] if "=" in w):
                if key in keys:
                    out.append((n, f"kblab {leaf} {key}=", [f"it takes flags: kblab {leaf} --help"]))
                    break
    return out


def positionals(argv):
    """argv's words that are not a flag or a `--flag`'s value, in order."""
    out, skip = [], False
    for i, w in enumerate(argv):
        if skip:
            skip = False
        elif w.startswith("-"):
            skip = w.startswith("--") and "=" not in w and i + 1 < len(argv) and not argv[i + 1].startswith("-")
        else:
            out.append(w)
    return out


@functools.lru_cache(maxsize=None)
def slots(kblab, new):
    """How many positionals the kblab form's usage line takes: its `<name>` words, or None for no limit
    (a `...`). A passthrough leaf runs whatever follows it, so the same argv alone would let
    `agentctl budget <n> raise` read as `kblab budget list <n> raise`; its usage says list takes none."""
    r = subprocess.run([kblab, *new.split()[1:], "--help"], capture_output=True, text=True)
    usage = next((ln for ln in r.stdout.splitlines() if ln.startswith("usage:")), "")
    return None if "..." in usage else len(re.findall(r"<[^>]+>", usage))


def kblab_rewrite(seg, ws, hit, kblab):
    """seg with its old command as the kblab form whose dry run runs the same program and words
    (flags may move, positionals keep their order) and whose usage takes that many positionals, or None:
    a row leaf (no argv to compare), a --json swap, a dropped --yes, a missing target or a word past the
    usage leaves it to a person, and so does a bare name: `fleet-sessions` alone most often names the
    program (what reads a file, what a unit runs), which keeps its name."""
    old, news, p, at = hit
    if p + 1 == len(ws):
        return None
    prog = old.split()[0]
    target = [i for i, w in zip(at, old.split()[1:]) if w == "{target}"]
    keep = [i for i in range(p + 1, len(ws)) if i not in at]
    want = [w[2] for w in ws[p + 1:]]
    for new in news:
        args = [ws[i][2] for i in target + keep]
        room = slots(kblab, new)
        if room is not None and len(positionals(args)) > room:
            continue
        r = subprocess.run([kblab, *new.split()[1:], *args, "--dry-run"], capture_output=True, text=True)
        got = r.stdout.strip().split(" ")
        if r.returncode or got[:2] != ["would", "run"] or len(got) < 3 or got[2] != prog:
            continue
        ran = " ".join(got[3:]).split()
        flat = " ".join(want).split()
        if sorted(ran) != sorted(flat) or positionals(ran) != positionals(flat):
            continue
        raw = [new] + [seg[ws[i][0]:ws[i][1]] for i in target + keep]
        return seg[:ws[p][0]] + " ".join(raw) + seg[ws[-1][1]:]
    return None


def fix(routes, text, kblab):
    """text with each use kblab runs the same way rewritten; (text, rewritten, left)."""
    edits = collections.defaultdict(list)
    done = left = 0
    for n, _, off, seg, ws, hit in old_hits(routes, text):
        new = kblab_rewrite(seg, ws, hit, kblab)
        if new is None:
            left += 1
            continue
        edits[n].append((off, off + len(seg), new))
        done += 1
    lines = text.split("\n")
    for n, es in edits.items():
        line = lines[n - 1]
        for a, b, new in sorted(es, reverse=True):
            line = line[:a] + new + line[b:]
        lines[n - 1] = line
    return "\n".join(lines), done, left


def in_scope(path):
    return path.endswith(".md") and not path.startswith(SKIP_DIRS) and not os.path.basename(path).upper().startswith("CHANGELOG")


def head_files(root):
    return [p for p in ratchet_git(root, "ls-files", "-z").split("\0") if p and in_scope(p)]


def changed_docs(root, base):
    """[(head path, base path or None)] of the in-scope files changed since base, renames paired."""
    out = []
    fields = ratchet_git(root, "diff", "--name-status", "-z", "-M", base).split("\0")
    i = 0
    while i < len(fields) and fields[i]:
        status = fields[i]
        if status.startswith(("R", "C")):
            old, new = fields[i + 1], fields[i + 2]
            i += 3
        else:
            old = new = fields[i + 1]
            i += 2
        if status.startswith("D") or not in_scope(new):
            continue
        out.append((new, old if not status.startswith(("A", "C")) else None))
    tracked = set(ratchet_git(root, "ls-files", "-z").split("\0"))
    known = {p for p, _ in out}
    in_base = set(ratchet_git(root, "ls-tree", "-r", "-z", "--name-only", base).split("\0"))
    for p in tracked - in_base - known:
        if p and in_scope(p):
            out.append((p, None))
    return out


def form(news):
    return " or ".join(news)


def rise(root, base, files, now_uses, was_uses, what):
    """1 when a file's count of uses rose over its count at base, each new one named; else 0."""
    rc = 0
    for path, was in sorted(files):
        now = now_uses(read_at(root, path) or "")
        before = was_uses(read_at(root, was, base) or "") if now and was else []
        if len(now) <= len(before):
            continue
        rc = 1
        left = collections.Counter(use for _, use, _ in before)
        print(f"old-names: {path} has {len(now)} {what[0]}, {len(before)} at {base[:12]}; {what[1]}:", file=sys.stderr)
        for n, use, news in now:
            if left[use]:
                left[use] -= 1
                continue
            print(f"  {path}:{n}: {use} -> {form(news)}", file=sys.stderr)
    return rc


def docs_ratchet(root, base, routes):
    docs = changed_docs(root, base)
    old = functools.partial(uses, routes)
    rc = rise(root, base, docs, old, old, ("old command uses", "teach the kblab form"))
    head = load_verbs(read_at(root, VERBS))
    was = load_verbs(read_at(root, VERBS, base)) or head
    if was != head:
        moved = {p for p, _ in docs}
        docs = docs + [(p, p) for p in head_files(root) if p not in moved]
    rc |= rise(root, base, docs, functools.partial(refused, head), functools.partial(refused, was),
               ("kblab forms the grammar refuses", "write one it takes, or give the leaf what they pass"))
    if rc == 0:
        print(f"old-names: no doc adds an old command use or a refused kblab form since {base[:12]}")
    return rc


def controls():
    """The negative controls: each kind of command position and match the rule counts, the forms it
    must not count, and in a scratch repo a rise fails naming the kblab form while a shrink, a rename
    and an untouched doc pass, and no --base refuses."""
    import shutil
    import tempfile
    routes = load_routes()
    fails = []

    def expect(text, want, why):
        got = [old for _, old, _ in uses(routes, text)]
        if got != want:
            fails.append(f"{why}: counted {got}, want {want}")

    expect("```bash\nagent-queue list --project dotfiles\n```\n", ["agent-queue list"], "a shell fence line")
    expect("Run `agent-queue show foo` first.\n", ["agent-queue show"], "an inline span")
    expect("`notes ptask agent-runtime --owner agent add \"x\"`\n", ["notes ptask {target} add"], "a target slot past a flag's value")
    expect("`notes ptask inbox drop 3`\n", ["notes ptask inbox drop"], "a literal word beats a target slot")
    expect("`cd x && agent-land 12 --item y`\n", ["agent-land"], "a bare name after &&")
    expect("`FOO=1 ~/.local/bin/agent-queue list`\n", ["agent-queue list"], "an assignment and a path")
    expect("`fleet-sessions --json`\n", ["fleet-sessions"], "a bare name before a flag")
    expect("```console\n$ agentctl stop sentinel\n```\n", ["agentctl stop"], "a prompt in a console fence")
    expect("`x=$(agent-queue list)`\n", ["agent-queue list"], "a command substitution")
    expect("`fleet-sessions nosuchverb`\n", [], "a bare name before a word it has no route for")
    expect("```python\nagent-queue list\n```\n", [], "a python fence")
    expect("```bash\n# agent-queue list\n```\n", [], "a shell comment")
    expect("`agent-queue list` is now `kblab item list`.\n", [], "a mapping line")
    expect("`kblab item list`\n", [], "the kblab form")
    expect("`settings`\n", [], "a common word bare")
    expect("agent-queue list in prose\n", [], "prose outside code")
    expect("`agent-notify (list\\|held)`\n", [], "a pattern a lint greps for")
    expect("`fleet-sessions [^ ]*`\n", [], "a pattern with a negated class")
    expect("<!-- inventory -->\n| `agent-land` |\n# Next\n`agent-land`\n", ["agent-land"], "an inventory, up to its next heading")

    leaves = load_verbs("item add\ttool project task\nitem bump\trow\n")

    def refuses(text, want, why):
        got = [use for _, use, _ in refused(leaves, text)]
        if got != want:
            fails.append(f"{why}: refused {got}, want {want}")

    refuses("`kblab item bump x --priority high`\n", ["kblab item bump --priority"], "a flag on a row")
    refuses("`kblab item bump x [--priority=high]`\n", ["kblab item bump --priority"], "an optional flag on a row")
    refuses("```bash\nA=1 kblab item nosuch x\n```\n", ["kblab item nosuch"], "a verb the noun lacks")
    refuses("`kblab nosuch list`\n", ["kblab nosuch list"], "a noun the tree lacks")
    refuses("`kblab item bump x priority=high --yes --dry-run`\n", [], "a row's key=value and the grammar's flags")
    refuses("`kblab item add --running \"x\"`\n", [], "a tool's own flag")
    refuses("`kblab item add project=lab task=\"x\"`\n", ["kblab item add project="], "a row's key=value on the tool in its place")
    refuses("`kblab item add --project lab -- \"task=x\"`\n", [], "task text after --")
    refuses("`kblab <noun> <verb>`, `kblab completion zsh`, `kblab item`\n", [], "the grammar, a built-in and a noun")

    d = tempfile.mkdtemp(prefix="old-names.")
    me = os.path.abspath(__file__)
    try:
        def put(path, text):
            scratch_put(d, path, text)

        def run(*args):
            return scratch_run(d, me, *args)

        def commit():
            scratch_commit(d)

        ratchet_git(d, "init", "-q")
        put("docs/a.md", "`agent-queue list`\n")
        put("docs/b.md", "`agentctl stop x`\n")
        put("tests/t.md", "")
        commit()
        put("docs/a.md", "`agent-queue list`\n`agent-queue show x`\n")
        rc, out = run("--base", "HEAD")
        if rc != 1 or "agent-queue show -> kblab item show" not in out or "agent-queue list ->" in out:
            fails.append(f"a rise fails naming only the new use: rc {rc}: {out}")
        put("tests/t.md", "`agent-queue list`\n")
        put("docs/a.md", "")
        rc, out = run("--base", "HEAD")
        if rc != 0:
            fails.append(f"a shrink, and a use under tests/, pass: rc {rc}: {out}")
        put("docs/a.md", "`agent-queue list`\n")
        ratchet_git(d, "add", "-A")
        ratchet_git(d, "mv", "docs/b.md", "docs/c.md")
        rc, out = run("--base", "HEAD")
        if rc != 0:
            fails.append(f"a rename with its uses passes: rc {rc}: {out}")
        put("docs/new.md", "`agent-land 5`\n")
        rc, out = run("--base", "HEAD")
        if rc != 1 or "agent-land -> kblab land merge" not in out:
            fails.append(f"a new doc with a use fails: rc {rc}: {out}")
        rc, out = run("--count")
        if rc != 0 or out.strip() != "3":
            fails.append(f"--count counts head: rc {rc}: {out}")
        put("docs/new.md", "")
        put(VERBS, "item add\ttool\nitem bump\trow\n")
        put("docs/k.md", "`kblab item add --running`\n")
        commit()
        put("docs/new.md", "`kblab item bump --priority high`\n")
        rc, out = run("--base", "HEAD")
        if rc != 1 or "kblab item bump --priority -> it takes key=value" not in out:
            fails.append(f"a new refused form fails: rc {rc}: {out}")
        put("docs/new.md", "")
        put(VERBS, "item add\trow\nitem bump\trow\n")
        rc, out = run("--base", "HEAD")
        if rc != 1 or "docs/k.md:1: kblab item add --running" not in out:
            fails.append(f"a leaf that stops taking what an unchanged doc teaches fails: rc {rc}: {out}")
        rc, _ = run()
        if rc != 2:
            fails.append(f"no mode refuses: rc {rc}")
        fake = os.path.join(d, "kblab")
        put("kblab", '#!/bin/sh\nfor a; do last=$a; done\nif [ "$last" = --help ]; then case "$1 $2" in\n'
            '"item list") echo "usage: kblab item list [--project P]";;\n"board add") echo "usage: kblab board add <project> <text>";;\n'
            '*) echo "usage: kblab $1 $2";;\nesac; exit 0; fi\n'
            'case "$1 $2" in\n"budget list") shift 2; echo "would run agentctl budget $(echo "$@" | sed "s/ --dry-run$//")";;\n"item list") shift 2; set -- "$@"; n=$#; echo "would run agent-queue list $(echo "$@" | sed "s/ --dry-run$//")";;\n'
            '"board add") shift 3; echo "would run notes ptask p add $(echo "$@" | sed "s/ --dry-run$//")";;\n'
            '"session list") echo "would run fleet-sessions";;\n*) echo "would run action row x";;\nesac\n')
        os.chmod(fake, 0o755)
        text = ("```bash\nFOO=1 agent-queue list --project 'a b'  # all\n```\n"
                "Then `notes ptask p --owner agent add \"row\"` and `agentctl stop x`; `agentctl budget dream raise`.\n"
                "`fleet-sessions` writes it.\n")
        got, done, left = fix(routes, text, fake)
        want = ("```bash\nFOO=1 kblab item list --project 'a b'  # all\n```\n"
                "Then `kblab board add p --owner agent \"row\"` and `agentctl stop x`; `agentctl budget dream raise`.\n"
                "`fleet-sessions` writes it.\n")
        if (got, done, left) != (want, 2, 3):
            fails.append(f"--fix rewrites what kblab runs the same way, keeping quotes and comments, and leaves a row, a word past a passthrough's usage and a bare name: {done} done, {left} left: {got!r}")
    finally:
        shutil.rmtree(d, ignore_errors=True)
    for f in fails:
        print(f"old-names self-test: {f}", file=sys.stderr)
    return 1 if fails else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--base")
    ap.add_argument("--root", default=os.path.dirname(HERE))
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--count", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--fix", nargs="+", metavar="PATH", help="rewrite each use kblab runs the same way, in place")
    ap.add_argument("--kblab", default="kblab", help="the kblab binary --fix dry-runs")
    a = ap.parse_args()
    if a.self_test:
        return controls()
    try:
        routes = load_routes()
        if a.fix:
            for path in a.fix:
                with open(path, encoding="utf-8") as f:
                    text = f.read()
                new, done, left = fix(routes, text, a.kblab)
                if done:
                    with open(path, "w", encoding="utf-8") as f:
                        f.write(new)
                print(f"{path}: {done} rewritten, {left} left")
            return 0
        if a.base:
            ratchet_git(a.root, "rev-parse", "--verify", "-q", a.base + "^{commit}")
            return docs_ratchet(a.root, a.base, routes)
        if a.list or a.count:
            total, verbs = 0, load_verbs(read_at(a.root, VERBS))
            for path in sorted(head_files(a.root)):
                for n, old, news in uses(routes, read_at(a.root, path) or ""):
                    total += 1
                    if a.list:
                        print(f"{path}:{n}: {old} -> {form(news)}")
                if a.list:
                    for n, use, news in refused(verbs, read_at(a.root, path) or ""):
                        print(f"{path}:{n}: {use} -> {form(news)}")
            if a.count:
                print(total)
            return 0
    except (OSError, subprocess.CalledProcessError) as e:
        print(f"old-names: {e}", file=sys.stderr)
        return 2
    print("old-names: give --base REV, --list, --count or --self-test", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
