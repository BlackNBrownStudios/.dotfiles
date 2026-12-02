#!/usr/bin/env python3
"""Batch-only reds in one Tests run: classes that did not pass in their batch and passed alone.

Reads the suite folders `suite.sh` leaves in a run's `test-runs-playmode-*` artifacts
(`batch-N.txt` says which classes did not pass in batch N; `summary.txt` has each class's
last word). Give it a run id to fetch them from the home artifact store (the `artifactStore`
lister the repo's project-map tracker declares, in the clone its `paths` names; GitHub holds
none since playground #3063), or `--dir` for folders already fetched.

  batch-only.py --run 41615761653          # from inside the repo; --repo OWNER/NAME elsewhere
  batch-only.py --dir ./downloaded --json
"""
import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

MAP = os.environ.get("PROJECT_MAP_FILE") or os.path.expanduser("~/.config/shared-hooks/project-map.json")

LEFT = re.compile(r"^\s+(\S+) did not pass in batch (\S+); running it alone")
LEFT_FIRST = re.compile(r"^\s+(\S+) did not pass in batch (\S+); running it alone, the other")
RESULT = re.compile(r"^(ok|FAIL|SKIPPED|UNCONFIRMED)\s+(\S+)")


def read(root):
    """Per class short name: the batch it did not pass in, and its last result."""
    left, last = {}, {}
    for suite in sorted(p.parent for p in root.rglob("summary.txt") if p.parent.name.startswith("suite-")):
        for batch in sorted(suite.glob("batch-*.txt")):
            for line in batch.read_text(errors="replace").splitlines():
                m = LEFT_FIRST.match(line) or LEFT.match(line)
                if m:
                    left.setdefault(m.group(1).rsplit(".", 1)[-1], m.group(2))
        for line in (suite / "summary.txt").read_text(errors="replace").splitlines():
            m = RESULT.match(line)
            if m:
                last[m.group(2)] = m.group(1)
    return left, last


def origin_repo():
    """OWNER/NAME of the current checkout's GitHub origin."""
    url = subprocess.run(["git", "remote", "get-url", "origin"], stdout=subprocess.PIPE, text=True, check=True).stdout.strip()
    m = re.search(r"github\.com[:/](.+?)(?:\.git)?$", url)
    if not m:
        sys.exit(f"batch-only.py: origin {url} is not on GitHub; give --repo")
    return m.group(1)


def lister(repo):
    """The repo's home-store lister: its project-map tracker's artifactStore, in the clone `paths` names."""
    with open(MAP) as f:
        pmap = json.load(f)
    for name, t in (pmap.get("trackers") or {}).items():
        if isinstance(t, dict) and t.get("artifactStore") and str(t.get("github") or "").lower() == repo.lower():
            clone = next((p for p, n in (pmap.get("paths") or {}).items() if n == name), None)
            if clone:
                return os.path.join(clone, t["artifactStore"])
    sys.exit(f"batch-only.py: {repo} has no artifactStore and clone in {MAP}; give --dir")


def fetch_test_runs(repo, run, dest):
    """Each test-runs-playmode-* artifact of the run into dest/<name>."""
    script, env = lister(repo), {**os.environ, "GITHUB_REPOSITORY": repo}
    ls = subprocess.run([sys.executable, "-I", script, "ls", "test-runs-playmode-", "--run", run],
                        env=env, stdout=subprocess.PIPE, text=True, check=True).stdout
    names = sorted({f[0] for f in (l.split() for l in ls.splitlines()) if f})
    if not names:
        sys.exit(f"batch-only.py: the store holds no test-runs-playmode-* artifact for run {run} of {repo}")
    for name in names:
        d = pathlib.Path(dest, name)
        d.mkdir(parents=True)
        subprocess.run([sys.executable, "-I", script, "get", name, "--run", run, "--dir", str(d)],
                       env=env, stdout=subprocess.DEVNULL, check=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", help="OWNER/NAME; default: the current checkout's origin")
    ap.add_argument("--run", help="a Tests run id; its test-runs-playmode-* artifacts are fetched from the home store")
    ap.add_argument("--dir", help="folders already fetched")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()
    if not a.run and not a.dir:
        ap.error("give --run or --dir")
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(a.dir or tmp)
        if a.run:
            fetch_test_runs(a.repo or origin_repo(), a.run, tmp)
        left, last = read(root)
    total = len(last)
    rows = [{"class": c, "batch": b, "alone": last.get(c, "missing")} for c, b in sorted(left.items())]
    only = [r for r in rows if r["alone"] == "ok"]
    if a.json:
        json.dump({"classes": total, "not_passed_in_batch": len(rows), "batch_only": len(only), "rows": rows}, sys.stdout, indent=1)
        print()
        return
    print(f"classes {total}, did not pass in batch {len(rows)}, of them passed alone (batch-only) {len(only)}")
    for r in rows:
        print(f"  {r['alone']:<11} {r['class']}  (batch {r['batch']})")


if __name__ == "__main__":
    main()
