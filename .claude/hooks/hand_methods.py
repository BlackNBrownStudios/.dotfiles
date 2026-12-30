#!/usr/bin/env python3
"""Hand methods: the command forms a skill replaces, and the PreToolUse(Bash) guard that denies them.

A skill that stands in for a command sequence lists the hand-typed forms it replaces in its own
frontmatter, so the process and the forms it retires have one home:

    metadata:
      replaces:
        - match: '\\s-executeMethod\\s'        # Python regex over the command as code
          use: scripts/authoring/unity-method.sh <Namespace.Class.Method>
          where: unity-core-playground         # optional regex over the working directory
          unless: 'cd [^;&|]*asset-library'    # optional regex over the command as code
          unless_live: dead-queue-ref          # optional: a LIVE_CHECKS name, run by the guard only
          panes: true                          # optional: also match a tmux pane payload
          inline: true                         # optional: match also reads each payload in its place
          why: a bare -batchmode skips the hold and the run slots

A row denies.

A row has `match` or `writes`. `writes: <dir>/<name glob>` names files no command may put there by
hand: it hits when a redirect or `tee` target, or the Write tool's path, resolves to a file in that
directory (not below it) whose name matches. It reads the real words through forge-guard's walk, so
a quoted path and a path relative to the cwd count, which a `match` over blanked text cannot see.
`cp`, `mv` and a script's own writes are not seen.

A row's `unless_live` names a check in LIVE_CHECKS below, run when the command carries its marker:
the guard runs it in full (network calls), matches()'s other reader (claude-recall's replay of past
calls) only its offline part. dead-queue-ref: `gh run cancel <id> -R <o>/<r>  # dead-queue-ref:
gh-readonly-queue/<base>/pr-<n>-<sha>` passes when `git ls-remote` shows that ref gone and the run
is the merge_group run of that ref, since such a run tests nothing GitHub will merge (20 of them
jammed the dotfiles queue on 2026-12-12, ar-9238).

Readers: this guard (a `deny` row is refused, naming `use` and the skill), claude-recall's
`bypass` stats kind (every matching call that ran, counted per skill from the commit that gave the
row's match its current form), and skill-drift's BYPASSED and RETIRE findings built on that count. 2026-11-09: 700 playground sessions in 30 days
typed the gate-and-land block by hand while the skill that covers it ran in 110; a report alone
had not moved that (skill-refine's propose-only run, retired 2026-11-05), so a form with a script
is denied, not reported.

The command is matched as code the way block-poll.py parses it (it owns that parse): heredoc
bodies dropped, quoted text blanked, `sh -c`/`eval`/`ssh` payloads kept. A row with `panes: true` also
reads the quoted command a tmux send-keys, new-window, split-window or respawn-pane hands a pane;
other rows do not, since a nudge typed into a peer's pane is prose that may name a denied form. A row also reads a second
parse that leaves each quoted plain word bare (the shell passes it bare), so a quoted kill target is
seen; the blanked parse stays, so no row loses a match. A grep for the pattern is not the pattern.
A payload is a text of its own, so a row cannot tell which command ran it; one with `inline: true`
is also matched on the command with each payload in its place, between \\x02 and \\x03
(`kubectl exec p -- sh -c \\x02python x\\x03`).

The rows are read from every deployed SKILL.md (CLAUDE_SKILLS, default ~/.claude/skills) and
cached in ~/.cache/claude-hooks/replaces-<root hash>.json, rebuilt when any SKILL.md or this file changes; this module is
the cache's one writer. `hand_methods.py --list` prints the rows; `--check <SKILL.md>` prints
what is wrong with one file's rows (skill-drift's BADMETA lint).
Fail-open: any error allows the call.
"""
import fnmatch
import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

import hooklib

SUBSTITUTION = re.compile(r"\$\([^()]*\)|`[^`]*`")
# A whole word that is only an operator in quotes; `"$a">"$b"` holds a real redirect.
QUOTED_OPERATOR = re.compile(r"""(?<!\S)(["'])[<>&|]+\1(?!\S)""")
COMMENT = re.compile(r"(?<![^\s;&|(])#")
HOOK = "hand-methods"
DEAD_REF = re.compile(r"#\s*dead-queue-ref:\s*(?:refs/heads/)?(gh-readonly-queue/[\w.-]+(?:/[\w.-]+)*/pr-\d+-[0-9a-f]{7,40})(?=\s|$)")
# One cancel: `gh run cancel <args>` (args up to the comment) or a gh api .../runs/<id>/cancel path.
CANCEL = re.compile(r"(?:^|[;&|(){}\s/])gh(?:\s+(?:-R|--repo)[\s=]\S+)*\s+(?:run\s+cancel(?![\w-])(?P<args>[^;&|\n#]*)"
                    r"|api\s[^;&|\n#]*actions/runs/(?P<id>[^/\s]+)/(?:force-)?cancel(?![\w-]))")
REPO_ARG = re.compile(r"(?:(?:^|\s)(?:-R|--repo)(?:\s+|=)?|(?:^|[\s\"'])GH_REPO=|(?:^|[\s\"'])/?repos/)"
                      r"([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)(?=[\s/;&|)\"']|$)")
# Each of the two calls; with the interpreter start and a cold row cache they stay under the
# hook's 10 s timeout in .claude/fleet/settings.json.
LIVE_TIMEOUT = 3


def _dead_queue_ref_spec(texts):
    """(repo, run id, ref) the marker names, or (None, note) when the command does not pin one run."""
    refs = {m for t in texts for m in DEAD_REF.findall(t)}
    if len(refs) != 1:
        return None, ("name one queue ref, # dead-queue-ref: gh-readonly-queue/<base>/pr-<n>-<sha>"
                      if not refs else "one queue ref per command")
    ids = set()
    for t in texts:
        for m in CANCEL.finditer(t):
            found = [m["id"]] if m["id"] is not None else re.findall(r"(?:^|\s)(\d+)(?=\s|$)", m["args"])
            if len(found) != 1 or not found[0].isdigit():
                return None, "the cancel must name its run id as a literal number"
            ids.add(found[0])
    if len(ids) != 1:
        return None, "one run cancel per command"
    if any(re.search(r"(?:^|\s)GH_HOST=", t) for t in texts):
        return None, "github.com only"
    repos = {m.lower() for t in texts for m in REPO_ARG.findall(t)}
    if len(repos) != 1:
        return None, "name the run's repo once, with -R <owner>/<repo>"
    return (repos.pop(), ids.pop(), refs.pop()), ""


def _run(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, timeout=LIVE_TIMEOUT, **kw)


def dead_queue_ref(texts, cwd, live):
    """(passed, note): the one run the command cancels is a merge_group run on the queue ref its
    `# dead-queue-ref:` marker names, and that ref is gone from github.com/<repo>.

    Offline (live=False) only the shape is checked: one marker ref, one cancel of a literal run id,
    one named repo. Live: `git ls-remote --exit-code` must exit 2 (no such ref; 0 is a live ref, 128
    no access), then the run read through the fleet's paced gh must be event merge_group with that
    head branch, so a dead ref never excuses cancelling some other run."""
    spec, note = _dead_queue_ref_spec(texts)
    if spec is None or not live:
        return spec is not None, note
    repo, run_id, ref = spec
    try:
        rc = _run(["git", "ls-remote", "--exit-code", f"https://github.com/{repo}", f"refs/heads/{ref}"],
                  env={**os.environ, "GIT_TERMINAL_PROMPT": "0"}).returncode
        if rc != 2:
            return False, f"git ls-remote exited {rc}" + (": the ref is live" if rc == 0 else "")
        got = _run(["gh", "api", f"repos/{repo}/actions/runs/{run_id}", "--jq", '[.event, .head_branch] | @tsv'])
    except (OSError, subprocess.SubprocessError) as e:
        return False, f"the check did not finish ({type(e).__name__})"
    if got.returncode != 0:
        return False, f"gh api could not read run {run_id} (exit {got.returncode})"
    if got.stdout.strip() != f"merge_group\t{ref}":
        return False, f"run {run_id} is not the merge_group run of {ref}"
    return True, ""


LIVE_CHECKS = {"dead-queue-ref": dead_queue_ref}


def skills_dir():
    return Path(os.environ.get("CLAUDE_SKILLS") or Path.home() / ".claude" / "skills")


def cache_path(root):
    """One cache per skills root, so skill-drift's or a test's root never evicts the hook's."""
    import hashlib
    base = os.environ.get("XDG_CACHE_HOME") or str(Path.home() / ".cache")
    tag = hashlib.sha1(str(root).encode()).hexdigest()[:12]
    return Path(base) / "claude-hooks" / f"replaces-{tag}.json"


FRONTMATTER = re.compile(r"---[ \t]*\r?\n(.*?)\r?\n---[ \t]*(?:\r?\n|$)", re.S)


def frontmatter(text):
    """The YAML between the opening `---` line and the next line that is exactly `---`, or None."""
    m = FRONTMATTER.match(text)
    return m.group(1) if m else None


def row_problems(row):
    """What is wrong with one replaces row, as short strings (skill-drift's lint reads these)."""
    if not isinstance(row, dict):
        return ["a replaces row is not a mapping"]
    out = []
    if not isinstance(row.get("use"), str) or not row["use"].strip():
        out.append("replaces row needs a non-empty use")
    given = [k for k in ("match", "writes") if k in row]
    if len(given) != 1 or not isinstance(row[given[0]], str) or not row[given[0]].strip():
        out.append("replaces row needs one non-empty match or writes")
    for key in ("match", "where", "unless"):
        if isinstance(row.get(key), str):
            try:
                re.compile(row[key])
            except re.error as e:
                out.append(f"replaces {key} is not a valid regex: {e}")
    pattern = row.get("writes")
    if isinstance(pattern, str) and (not pattern.startswith(("/", "~/")) or set("*?[") & set(os.path.dirname(pattern))):
        out.append("replaces writes must be an absolute or ~/ folder, then a name glob")
    if "unless_live" in row and (not isinstance(row["unless_live"], str) or row["unless_live"] not in LIVE_CHECKS):
        out.append(f"replaces unless_live must be one of {'|'.join(LIVE_CHECKS)}")
    if "panes" in row and not isinstance(row["panes"], bool):
        out.append("replaces panes must be true or false")
    if "inline" in row and row["inline"] is not True:
        out.append("replaces inline must be true, or left out")
    unknown = set(row) - {"match", "writes", "use", "where", "unless", "unless_live", "panes", "inline", "why"}
    if unknown:
        out.append(f"replaces row has unknown keys: {', '.join(sorted(unknown))}")
    return out


def rows_of(skill_md):
    """The replaces rows one SKILL.md declares (raw dicts), [] when it declares none."""
    import yaml  # only on a cache miss: the import is the slow part of a call

    fm = frontmatter(Path(skill_md).read_text(errors="replace"))
    if fm is None:
        return []
    data = yaml.safe_load(fm)
    meta = data.get("metadata") if isinstance(data, dict) else None
    rows = meta.get("replaces") if isinstance(meta, dict) else None
    return rows if isinstance(rows, list) else []


def _fingerprint(root):
    files = sorted(root.glob("*/SKILL.md"))
    # This file too: a change to what a valid row is invalidates the cache.
    me = Path(__file__).stat()
    out = [["hand_methods.py", me.st_mtime_ns, me.st_size]]
    for f in files:
        try:
            st = f.stat()
        except OSError:
            continue
        out.append([f.parent.name, st.st_mtime_ns, st.st_size])
    return out


def load_rules(root=None):
    """Every valid replaces row of every deployed skill, as dicts with compiled regexes."""
    root = Path(root) if root else skills_dir()
    fp = _fingerprint(root)
    cache = cache_path(root)
    raw = None
    try:
        cached = json.loads(cache.read_text())
        if cached.get("root") == str(root) and cached.get("fingerprint") == fp:
            raw = cached["rows"]
    except (OSError, ValueError, KeyError, AttributeError):
        pass
    if raw is None:
        raw, failed = [], False
        for name, _, _ in fp[1:]:
            try:
                rows = rows_of(root / name / "SKILL.md")
            except Exception:
                # Unreadable now, or no yaml for this python3: use what parsed, cache nothing,
                # so the next call tries again rather than allowing everything until an edit.
                failed = True
                continue
            for i, row in enumerate(rows):
                if not row_problems(row):
                    raw.append({"skill": name, "id": f"{name}#{i + 1}", **row})
        try:
            if failed:
                raise OSError("partial rebuild, not cached")
            cache.parent.mkdir(parents=True, exist_ok=True)
            tmp = cache.with_suffix(".tmp.%d" % os.getpid())
            tmp.write_text(json.dumps({"root": str(root), "fingerprint": fp, "rows": raw}))
            os.replace(tmp, cache)
        except OSError:
            pass
    rules = []
    for r in raw:
        rules.append({**r,
                      "_match": re.compile(r["match"], re.S) if r.get("match") else None,
                      "_where": re.compile(r["where"]) if r.get("where") else None,
                      "_unless": re.compile(r["unless"], re.S) if r.get("unless") else None})
    return rules


_BP = None


def _parse(cmd, keep_words, panes=False, inline=False):
    """block-poll's strict parse of cmd plus each $(...) or backtick body in it."""
    texts = _BP.code_texts(cmd, True, keep_words, panes, inline)
    # Inside single quotes `...` and $(...) are literal (a commit message, a PR body), so only
    # substitutions outside them run. Single-quoted spans are blanked to find the bodies, and the
    # bodies are cut from the original, so a quoted word inside one is still there to read.
    blanked = re.sub(r"'[^']*'", lambda m: "'" + " " * (len(m.group()) - 2) + "'", cmd)
    for m in re.finditer(r"\$\(([^()]*)\)|`([^`]*)`", blanked):
        g = 1 if m.group(1) is not None else 2
        texts += _BP.code_texts(cmd[m.start(g):m.end(g)], True, keep_words, panes, inline)
    return texts


def code_texts(cmd, keep_words=False, panes=False, inline=False):
    """The command as code, block-poll's strict parse plus each $(...) body.

    keep_words=True adds the same parse with each quoted plain word left bare (a quoted kill
    target is that word to the shell). The blanked parse stays too: rows written around its
    ` Q ` (a quoted gh api endpoint, FILES='x.bats') keep matching, so this only adds matches.
    inline=True returns only the parse with each payload in its place, for a row's `inline`.
    """
    global _BP
    if _BP is None:
        _BP = hooklib.load("block-poll")
    cmd = _BP.strip_heredocs(cmd)
    # A backslash-newline outside quotes is one command line to the shell, and so to a row.
    cmd = cmd.replace("\\\n", " ")
    if inline:
        return _parse(cmd, keep_words, panes, True)
    texts = _parse(cmd, False, panes)
    if keep_words:
        texts += [t for t in _parse(cmd, True, panes) if t not in texts]
    return texts


def uncommented(cmd):
    """cmd without its comments: the walk would lex an apostrophe or a `>` inside one."""
    quote_flags = hooklib.load("block-poll").quote_flags
    out, quote = [], None
    for line in cmd.split("\n"):
        flags, _ = quote_flags(line, quote)
        cut = next((m.start() for m in COMMENT.finditer(line) if not flags[m.start()]), len(line))
        _, quote = quote_flags(line[:cut], quote)
        out.append(line[:cut])
    return "\n".join(out)


def shell_outputs(cmd, cwd):
    """(directory, name) of each file cmd writes by redirect or tee, the directory resolved against
    the cwd at that point; one the shell would have to compute is left out."""
    forge = hooklib.load("forge-guard")
    out = []

    def check(head, argv, env, here):
        if head in (">", "tee"):
            for arg in argv[1:]:
                folder = forge.resolve(here, os.path.dirname(arg) or ".")
                if folder:
                    out.append((os.path.realpath(folder), os.path.basename(arg)))

    # A quoted ">" is an argument. A substitution splits the walk's words, so a second pass holds
    # each as one name: pr-$(date).md is still a .md.
    cmd = QUOTED_OPERATOR.sub("Q", uncommented(cmd)).replace(")>", ") >")  # the lexer reads `)>` as a word
    for text in dict.fromkeys((cmd, SUBSTITUTION.sub("$SUB", cmd))):
        try:
            forge.reason(text, cwd or None, check, redirects=True)
        except ValueError:  # an unbalanced quote: the other rows still run
            pass
    return out


def writes_into(pattern, files):
    folder, name = os.path.split(os.path.expanduser(pattern))
    folder = os.path.realpath(folder)
    return any(d == folder and fnmatch.fnmatchcase(n, name) for d, n in files)


def matches(cmd, cwd, rules, live=False):
    """The rules one Bash command hits, in rule order.

    A row's unless_live check runs when the command carries its marker: live=False (claude-recall's
    replay) checks only what the command says, live=True (the guard) the live state too; a failed
    check keeps the row, with the check's note."""
    if not rules or not cmd:
        return []
    texts = code_texts(cmd, True)
    pane_texts = texts + [t for t in code_texts(cmd, True, True) if t not in texts] if any(r.get("panes") for r in rules) else texts
    wants_files = any(r.get("writes") for r in rules) and (">" in cmd or "tee" in cmd)
    files = shell_outputs(cmd, cwd) if wants_files else []
    # an inline row reads the parse with each payload in its place, with or without tmux panes
    inlined = {p: code_texts(cmd, True, p, True) for p in {bool(r.get("panes")) for r in rules if r.get("inline")}}
    hit = []
    for r in rules:
        if r["_where"] and not r["_where"].search(cwd or ""):
            continue
        seen = pane_texts if r.get("panes") else texts
        if r["_match"]:
            if not any(r["_match"].search(t) for t in seen + (inlined[bool(r.get("panes"))] if r.get("inline") else [])):
                continue
        elif not writes_into(r["writes"], files):
            continue
        if r["_unless"] and any(r["_unless"].search(t) for t in seen):
            continue
        check = r.get("unless_live")
        if check and any(re.search(rf"#\s*{re.escape(check)}:", t) for t in texts):
            ok, note = LIVE_CHECKS[check](texts, cwd, live)
            if ok:
                continue
            r = {**r, "_note": f"{check}: {note}"}
        hit.append(r)
    return hit


def reason(rule):
    why = f" Why: {rule['why']}" if rule.get("why") else ""
    note = f" (# {rule['_note']}.)" if rule.get("_note") else ""
    return (f"{HOOK}: this is the hand-typed form of a process skill `{rule['skill']}` owns. "
            f"Use: {rule['use']}{why}{note} (rule {rule['id']}; the rule lives in that skill's "
            f"metadata.replaces, fix it there if it is wrong).")


def decide(data):
    tool, given = data.get("tool_name", "Bash"), data.get("tool_input") or {}
    if tool == "Bash":
        cmd, rules = given.get("command") or "", load_rules()
    elif tool == "Write":  # the same file rows, the path read as a redirect to it
        cmd, rules = "> " + shlex.quote(given.get("file_path") or ""), [r for r in load_rules() if r.get("writes")]
    else:
        return None
    hit = next(iter(matches(cmd, data.get("cwd") or os.getcwd(), rules, live=True)), None)
    # gate: hook-hand-methods
    return reason(hit) if hit else None


def list_rows():
    for r in load_rules():
        scope = f" where={r['where']}" if r.get("where") else ""
        print(f"{r['id']}{scope}\t{r.get('match') or 'writes ' + r['writes']}\t-> {r['use']}")


def check_file(skill_md):
    """`--check <SKILL.md>`: one line per problem in its metadata.replaces (skill-drift's lint)."""
    import yaml

    try:
        data = yaml.safe_load(frontmatter(Path(skill_md).read_text(errors="replace")) or "")
    except Exception as e:
        return ["frontmatter does not parse: " + " ".join(str(e).split())[:80]]
    meta = data.get("metadata") if isinstance(data, dict) else None
    if not isinstance(meta, dict) or "replaces" not in meta:
        return []
    rows = meta["replaces"]
    if not isinstance(rows, list) or not rows:
        return ["metadata.replaces must be a non-empty list of rows"]
    return [f"row {i}: {p}" for i, row in enumerate(rows, 1) for p in row_problems(row)]


if __name__ == "__main__":
    if sys.argv[1:] == ["--list"]:
        list_rows()
        sys.exit(0)
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        for line in check_file(sys.argv[2]):
            print(line)
        sys.exit(0)
    hooklib.run(decide)
