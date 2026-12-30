#!/usr/bin/env python3
"""The tier cost listing: every bats file whose median case passes its tier's bar.

    tier-cost.py [--conf FILE] JUNIT_DIR

JUNIT_DIR is what the gate job of .github/workflows/tests.yml downloads: one `junit-<tier>-<n>`
directory per tier job, each holding bats `report.xml` files. The tier is the word after `junit-`
in that directory's name, as the gate's naming step reads it. Each testsuite is a test file; its
cost is the median `time` of its cases. The bars are `tier <name> <seconds>` lines of
.config/test-tiers/cost.conf (the shell-test-harness tier table links there).

Prints Markdown for the run's Summary page: per tier, how many files pass the bar, then a table of
them, costliest total first. A tier that ran with no bar in the conf is named as such, so a new tier
cannot hide. Exit 0 with the listing (over-bar files fail nothing: this is the forward check, the
full-run shard-time budget in ci.md is the watch that pages), 2 on a usage error, an unreadable conf
or report, or a JUNIT_DIR with no report in it. Why: the unit tier averaged 3.85 s a case against
its 1 s bar on 2026-12-07 and nothing showed it until the full run hit 183 shard minutes.
"""
import argparse
import collections
import os
import re
import statistics
import sys
import xml.etree.ElementTree as ET

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONF = os.path.join(ROOT, ".config", "test-tiers", "cost.conf")


def bars(path):
    out = {}
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.split("#", 1)[0].split()
            if not line:
                continue
            if len(line) != 3 or line[0] != "tier":
                raise ValueError(f"{path}:{n}: want `tier <name> <seconds>`")
            out[line[1]] = float(line[2])
    return out


def file_of(name, tier):
    """The test file a suite names, as tests/<tier>/ would: bats names it by path or basename,
    and the gate's naming step may have put `<tier>/` in front."""
    name = re.sub(r"^.*?tests/[^/]+/", "", name)
    return name[len(tier) + 1:] if name.startswith(tier + "/") else name


def cases(junit):
    """{(tier, file): [seconds, ...]} over every report under JUNIT_DIR."""
    by = collections.defaultdict(list)
    for d in sorted(os.listdir(junit)):
        m = re.match(r"junit-([^-]+)-", d)
        if not m or not os.path.isdir(os.path.join(junit, d)):
            continue
        tier = m.group(1)
        for base, _, files in os.walk(os.path.join(junit, d)):
            for x in files:
                if not x.endswith(".xml"):
                    continue
                for suite in ET.parse(os.path.join(base, x)).getroot().iter("testsuite"):
                    times = by[(tier, file_of(suite.get("name", ""), tier))]
                    for case in suite.iter("testcase"):
                        if case.find("skipped") is None:
                            times.append(float(case.get("time") or 0))
    return by


def listing(by, bar):
    tiers = collections.defaultdict(list)
    for (tier, name), times in by.items():
        if times:
            tiers[tier].append((sum(times), statistics.median(times), len(times), name))
    lines = ["### Tier cost (bars: `.config/test-tiers/cost.conf`)", ""]
    for tier in sorted(tiers):
        files = tiers[tier]
        if tier not in bar:
            lines += [f"- `{tier}`: {len(files)} files ran, and the conf has no bar for this tier", ""]
            continue
        over = sorted((f for f in files if f[1] > bar[tier]), reverse=True)
        lines.append(f"- `{tier}`: {len(over)} of {len(files)} files have a median case over {bar[tier]:g} s")
        if over:
            lines += ["", "<details><summary>the files, costliest first</summary>", "",
                      "| File | Cases | Median s | Total s |", "| --- | --- | --- | --- |"]
            lines += [f"| {n} | {k} | {m:.2f} | {t:.0f} |" for t, m, k, n in over]
            lines += ["", "</details>"]
        lines.append("")
    return "\n".join(lines)


def main(argv):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--conf", default=CONF)
    p.add_argument("junit")
    a = p.parse_args(argv)
    try:
        bar = bars(a.conf)
        by = cases(a.junit)
    except (OSError, ValueError, ET.ParseError) as e:
        print(f"tier-cost: {e}", file=sys.stderr)
        return 2
    if not by:
        print(f"tier-cost: no bats report under {a.junit}", file=sys.stderr)
        return 2
    print(listing(by, bar))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
