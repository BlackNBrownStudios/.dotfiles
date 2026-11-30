"""gate-report - every gate change that merged in a window, who or what passed it, and how to undo it.

Run as `gate-guard report` (it hands over its own functions, so there is one reader of a gate change).

  gate-guard report [--days N] [--until DATE] [--repos FILE] [--json | --line | --file]

For each repo in the list (~/.config/gate-report/repos, one `<owner/name> <checkout or ->` a line; the
private overlay holds it, since it names private repos; $GATE_REPORT_REPOS or --repos replaces it) it
reads the GitHub PRs merged in the last N days (default 7; --until DATE ends the window at the end of that UTC day, and
names the report's week by it, so a nightly for a Sunday files that week and a re-run of it revises the same one), re-runs gate-guard's check over each merge
commit (its first parent against the merge), and keeps the PRs that changed a gate. For each it prints
what passed it (the human's `gate-change` label, a success `review` commit status on the PR's head, or
neither), whether a `review` status ever failed, the revert command, and the merged PR that reverted it,
if any. `Passed by` reads the PR's labels when the report runs, so a label put on after the merge counts. A merged gate change that got reverted is flagged: its files belong in the root class that needs the
human's label (plan everything-should-wondrous-snail P10), because the review that let it through was wrong.

--json prints the whole record, --line the one-sentence count (fleet-bench gates), and --file files the
markdown as an inbox report (`notes report add`, slug gate-changes-<year>-w<week>, so a re-run revises it).
A repo with no checkout is cloned bare and blobless into $GATE_REPORT_CACHE (default
~/.cache/gate-report), and the blobs its PRs' checks read are fetched in two requests per repo; a repo that cannot be read is named in the report, never skipped quietly.
Only GitHub repos are read: a Forgejo one has no `gh` PR list. A rebase merge counts its last commit only.
Exit 0, 1 when a file or a repo could not be read, 2 on usage.
"""
import datetime
import json
import os
import re
import subprocess
import sys
import tempfile

REVIEW_CONTEXT = "review"  # pr-ci.sh's REVIEW_CONTEXT, the status agent-land requires
BAD = ("failure", "error")
NOTES = os.environ.get("GATE_REPORT_NOTES", "notes")
PR_FIELDS = "number,title,url,mergedAt,mergeCommit,headRefOid,baseRefName,labels"


def sh(args, cwd=None, check=True, stdin=None):
    r = subprocess.run(args, cwd=cwd, capture_output=True, text=True, errors="replace", input=stdin)
    if check and r.returncode != 0:
        raise RuntimeError("%s: %s" % (" ".join(args[:4]), (r.stderr or r.stdout).strip()[:200]))
    return r.stdout


def gate_repos(path):
    """[(owner/name, checkout path or None)] from the list."""
    out = []
    for raw in open(path).read().splitlines():
        parts = raw.split("#", 1)[0].split()
        if parts:
            out.append((parts[0], os.path.expanduser(parts[1]) if len(parts) > 1 and parts[1] != "-" else None))
    return out


def checkout(repo, path):
    """The directory to run git in for repo: its checkout, or a bare blobless clone kept in the cache."""
    if path:
        if not os.path.isdir(path):
            raise RuntimeError("no checkout at %s" % path)
        return path
    cache = os.path.expanduser(os.environ.get("GATE_REPORT_CACHE", "~/.cache/gate-report"))
    dest = os.path.join(cache, repo.replace("/", "__") + ".git")
    if not os.path.isdir(dest):
        os.makedirs(cache, exist_ok=True)
        sh(["gh", "repo", "clone", repo, dest, "--", "--bare", "--filter=blob:none", "--no-tags"])
    return dest


def merged_since(repo, since, until):
    """The repo's PRs merged from since up to until (datetimes), oldest first."""
    day = since.strftime("%Y-%m-%d")
    out = sh(["gh", "pr", "list", "--repo", repo, "--state", "merged", "--search", "merged:>=" + day,
              "--limit", "1000", "--json", PR_FIELDS])
    prs = [p for p in json.loads(out or "[]") if p.get("mergedAt") and p.get("mergeCommit")
           and since <= datetime.datetime.fromisoformat(p["mergedAt"].replace("Z", "+00:00")) < until]
    return sorted(prs, key=lambda p: p["mergedAt"])


def review_states(repo, sha):
    """The `review` commit statuses on sha, newest first, as states."""
    out = sh(["gh", "api", "repos/%s/commits/%s/statuses?per_page=100" % (repo, sha)], check=False)
    try:
        rows = json.loads(out or "[]")
    except ValueError:
        return []
    return [r.get("state") for r in rows if isinstance(r, dict) and r.get("context") == REVIEW_CONTEXT]


def reverts_of(repo, num, sha, messages):
    """The sha of the oldest later commit that reverts PR num of repo or commit sha: a subject `Revert ...
    (#num)`, a `Reverts <repo>#num` line, or `This reverts commit <sha>`. messages are newest first."""
    pat = re.compile(r"(?im)^revert\b[^\n]*\(#%d\)\s*$|^reverts\s+%s#%d\b|^this reverts commit\s+%s" % (
        num, re.escape(repo), num, sha[:10]))
    return next((c for c, msg in reversed(messages) if pat.search(msg)), None)


def later_messages(cwd, sha, ref):
    out = sh(["git", "log", "--first-parent", "--format=%H%x1f%B%x1e", "%s..%s" % (sha, ref)], cwd=cwd, check=False)
    rows = (x.strip("\n").split("\x1f", 1) for x in out.split("\x1e"))
    return [(c, m) for c, m in (r for r in rows if len(r) == 2)]


def fetch_blobs(oids):
    """One request for oids (current directory): what git does per blob on a miss, in a single round trip."""
    if oids:
        sh(["git", "-c", "fetch.negotiationAlgorithm=noop", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head",
            "--filter=blob:none", "origin", "--stdin"], stdin="\n".join(sorted(oids)) + "\n")


def prefetch_blobs(gg, prs):
    """In a blobless clone (current directory), fetch the blobs gate-guard's checks read in two requests, not
    one lazy ssh fetch per blob (about 0.5 s each, 29 to 55 a day on unity-core-playground). First each base's
    gate-files list and caller workflows, which give the rules; then the two sides of each changed file that
    is read for content: a ratchet-mode file, a workflow file, a test file. A listed `edit` file, a binary or
    an asset is never read, so never fetched. A failure falls back to git's lazy fetch, which is slower and
    still right, and is said on stderr."""
    if sh(["git", "config", "--get", "remote.origin.promisor"], check=False).strip() != "true":
        return
    try:
        bases = [p["mergeCommit"]["oid"] + "^" for p in prs]
        fetch_blobs({o for mb in bases for path in (gg.LIST,) + gg.CALLERS
                     for o in [sh(["git", "rev-parse", "-q", "--verify", "%s:%s" % (mb, path)], check=False).strip()] if o})
        want = set()
        for mb in bases:
            rules = gg.parse_list(gg.show(mb, gg.LIST))
            fields = sh(["git", "diff", "--raw", "--no-abbrev", "--no-renames", "-z", mb, mb[:-1]], check=False).split("\0")
            for meta, path in zip(fields[0::2], fields[1::2]):
                mode = gg.mode_of(path, rules)
                if (mode and mode != "edit") or (path.startswith(gg.WORKFLOW_DIRS) and path.endswith((".yml", ".yaml"))) \
                        or any(k.path.search(path) for k in gg.TEST_KINDS):
                    old_mode, new_mode, old, new = meta.lstrip(":").split()[:4]
                    want.update(o for m, o in ((old_mode, old), (new_mode, new)) if m != "160000" and set(o) != {"0"})  # a submodule's commit is no blob
        fetch_blobs(want)
    except (RuntimeError, OSError, ValueError) as e:
        print("gate-report: blob prefetch failed, reading them one by one: %s" % str(e)[:200], file=sys.stderr)


def read_repo(gg, repo, path, since, until):
    """(changes, unread) for one repo: its merged gate changes, and each PR git could not compare."""
    cwd = checkout(repo, path)
    prs = merged_since(repo, since, until)
    bases = sorted({p["baseRefName"] for p in prs})
    for b in bases:
        sh(["git", "fetch", "--quiet", "origin", "+refs/heads/%s:refs/gate-report/%s" % (b, b)], cwd=cwd)
    cwd0 = os.getcwd()
    os.chdir(cwd)  # gate-guard's git helpers run in the current directory
    try:
        prefetch_blobs(gg, prs)
        out, unread = [], {}
        for p in prs:
            sha = p["mergeCommit"]["oid"]
            mb = sha + "^"
            try:
                rules = gg.parse_list(gg.show(mb, gg.LIST))
                reasons = gg.holds(mb, sha, rules)
                names = gg.run_git("diff", "--no-renames", "--name-only", mb, sha).splitlines() if reasons else []
            except RuntimeError as e:
                if all(subprocess.run(["git", "rev-parse", "-q", "--verify", r + "^{commit}"], capture_output=True).returncode == x
                       for r, x in ((sha, 0), (mb, 1))):
                    continue  # a root commit has no base to compare with; ^{commit}, since --verify of a bare hex sha passes for an object that is not there
                unread["%s#%d" % (repo, p["number"])] = str(e)[:200]
                continue
            if not reasons:
                continue
            files = sorted(f for f in names if any(f in r for r in reasons))
            states = review_states(repo, p["headRefOid"])
            labelled = any(l.get("name") == gg.LABEL for l in p.get("labels") or [])
            via = "human label" if labelled else ("agent review" if states[:1] == ["success"] else "neither")
            rev = reverts_of(repo, p["number"], sha, later_messages(cwd, sha, "refs/gate-report/" + p["baseRefName"]))
            out.append({"repo": repo, "pr": p["number"], "title": p["title"], "url": p["url"], "merged_at": p["mergedAt"],
                        "sha": sha, "via": via, "review_failed": any(s in BAD for s in states),
                        "reasons": reasons, "files": files,
                        "revert": "gh pr revert %d --repo %s" % (p["number"], repo),
                        "reverted_by": rev,
                        "flag": ("moves %s into the root class: the human's label, not a review, passes it" % ", ".join(files or [repo])) if rev else None})
        return out, unread
    finally:
        os.chdir(cwd0)


def counts(changes):
    return {"changes": len(changes),
            "human_label": sum(c["via"] == "human label" for c in changes),
            "agent_review": sum(c["via"] == "agent review" for c in changes),
            "neither": sum(c["via"] == "neither" for c in changes),
            "reviewer_fails": sum(c["review_failed"] for c in changes),
            "reverts": sum(bool(c["reverted_by"]) for c in changes),
            "flagged": sum(bool(c["flag"]) for c in changes)}


def line(rec):
    n, d = rec["counts"], rec["days"]
    if not n["changes"]:
        return "No gate change merged in %d days." % d
    return ("%d gate change%s merged in %d days: %d on the human's label, %d on an agent review, %d on neither; "
            "%d reviewer fail%s, %d revert%s%s." % (
                n["changes"], "" if n["changes"] == 1 else "s", d, n["human_label"], n["agent_review"], n["neither"],
                n["reviewer_fails"], "" if n["reviewer_fails"] == 1 else "s", n["reverts"], "" if n["reverts"] == 1 else "s",
                ", %d to move into root" % n["flagged"] if n["flagged"] else ""))


def cell(s, width=110):
    return re.sub(r"\s+", " ", str(s)).replace("|", "/")[:width]


def report_md(rec):
    out = [line(rec), "",
           "Window: %s to %s. Each row is a merged PR whose diff gate-guard reports; the hold is off, so \"neither\" is a "
           "merge nobody reviewed. Undo one with its revert command, which opens a revert PR." % (rec["since"][:10], rec["until"][:10]), ""]
    if rec["changes"]:
        out += ["| PR | Merged | Passed by | Review fail | Gate change | Revert | Reverted by |", "|---|---|---|---|---|---|---|"]
        for c in rec["changes"]:
            out.append("| [%s#%d](%s) %s | %s | %s | %s | %s | `%s` | %s |" % (
                c["repo"].split("/")[-1], c["pr"], c["url"], cell(c["title"], 60), c["merged_at"][:10], c["via"],
                "yes" if c["review_failed"] else "no", cell("; ".join(c["reasons"][:3])), c["revert"],
                c["reverted_by"][:9] if c["reverted_by"] else "-"))
        out.append("")
    flagged = [c for c in rec["changes"] if c["flag"]]
    if flagged:
        out += ["## Move into root", ""] + ["- %s#%d reverted (%s): %s." % (c["repo"].split("/")[-1], c["pr"], c["reverted_by"][:9], c["flag"])
                                           for c in flagged] + [""]
    if rec["unread"]:
        out += ["## Not read", ""] + ["- %s: %s" % (r, why) for r, why in rec["unread"].items()] + [""]
    return "\n".join(out).encode("ascii", "replace").decode()


def file_report(rec, text):
    last = datetime.datetime.fromisoformat(rec["until"]) - datetime.timedelta(seconds=1)  # the window's last second
    year, week, _ = last.isocalendar()
    summary = line(rec) + (" Not read: %s." % ", ".join(rec["unread"]) if rec["unread"] else "")
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
        f.write(text)
    try:
        sh([NOTES, "report", "add", "--title", "Gate changes merged, week %d of %d" % (week, year), "--summary", summary,
            "--body", f.name, "--slug", "gate-changes-%d-w%02d" % (year, week)])
    finally:
        os.unlink(f.name)


def report_main(gg, argv):
    days, mode, it, end = 7, "text", iter(argv), None
    repos_file = os.environ.get("GATE_REPORT_REPOS") or os.path.expanduser("~/.config/gate-report/repos")
    for a in it:
        if a == "--days":
            v = next(it, "")
            if not v.isdigit() or int(v) < 1:
                print("gate-guard report: --days takes a whole number of days, 1 or more", file=sys.stderr)
                return 2
            days = int(v)
        elif a == "--until":
            try:
                end = datetime.date.fromisoformat(next(it, ""))
            except ValueError:
                print("gate-guard report: --until takes a date, YYYY-MM-DD", file=sys.stderr)
                return 2
        elif a == "--repos":
            repos_file = next(it, "")
        elif a in ("--json", "--line", "--file"):
            mode = a[2:]
        else:
            print(__doc__.split("\n\n")[2], file=sys.stderr)
            return 2
    if not os.path.isfile(repos_file):
        print("gate-guard report: no repo list at %s" % repos_file, file=sys.stderr)
        return 2
    now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
    until = now if end is None else min(now, datetime.datetime.combine(end + datetime.timedelta(days=1), datetime.time(), datetime.timezone.utc))
    since = until - datetime.timedelta(days=days)
    changes, unread = [], {}
    for repo, path in gate_repos(repos_file):
        try:
            got, bad = read_repo(gg, repo, path, since, until)
            changes += got
            unread.update(bad)
        except (RuntimeError, OSError, ValueError) as e:
            unread[repo] = str(e)[:200]
    rec = {"since": since.isoformat(), "until": until.isoformat(), "days": days, "changes": changes,
           "unread": unread, "counts": counts(changes)}
    if mode == "json":
        print(json.dumps(rec))
    elif mode == "line":
        print(line(rec))
    elif mode == "file":
        try:
            file_report(rec, report_md(rec))
        except (RuntimeError, OSError) as e:
            print("gate-guard report: %s" % e, file=sys.stderr)
            return 1
        print(line(rec))
    else:
        print(report_md(rec))
    return 1 if unread else 0
