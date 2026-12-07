"""The class of a CI run (ar-6126) and the runner kind and cost of each of its jobs (ar-1952): the one
place they are decided, for schedules-sync, the only writer of the run and job ledgers.

The rules are one ordered TOML list (dotfiles .config/ci/run-classes.toml): `classes` names the
classes, each `[[rule]]` a `class` and one or more of `repo`, `file` (the workflow path's base name),
`workflow` (the run's name) and `event`, each a glob or a list of globs, case-blind. The first rule
whose every key matches wins; a run no rule names is `unclassed`. A rule gone wrong never degrades to a
quiet `unclassed`: an unknown class or key, a rule with no match key or a malformed value raises
ClassRules, and the pass exits 2 before it writes a row.

A job takes a runner `kind` from the first `[[kind]]` rule whose keys match: `forge`, `label` (any
label of the job) and `runner` (the runner's name), globs as above; none matching is `unknown`. Its
`billed_min` is the minutes GitHub bills (start to end, each job rounded up to a whole minute; 0 for a
job that never started, none known for a job with no end time), and `cost_usd` is `billed_min` times the
kind's `[rate]` (USD a minute, list price: an upper bound, as a public repo's hosted minutes are free
and a larger runner has its own rate), none when the minutes are unknown. A kind and its rate must be
declared together, or the pass exits 2. A rate is
the file's, so a price change is an edit there and the next pass reprices every record on disk.

A run row carries `cost_min` and `cost_usd`, the sums of `billed_min` and `cost_usd` over the jobs of its
complete job record. Both are none while the run is not completed, its job record is missing, not
complete or empty, or any one job of it has no minutes (or, for the dollars, no price): a partial sum would read
as a whole one.

A run row carries `setup_only` from the same record (ar-8046): true for a failed run that never ran the code, so
a reader of a branch's red passes over it as undecided, as it does a cancelled run. That is a run with at least
one job whose first failed step is a `[setup] steps` glob (a later failed step is an `if: always()` one with
nothing to work on), no timed-out job, and no other failed job but a rollup: one whose first failed step is a
`[setup] rollup` glob and that started once every job that passed or failed in setup had finished, as a gate
job with `if: always()` over its needs does. The rollup is named, never inferred from its start alone: a job
that `needs:` a passing one starts after it too, and its test red is real. A failed job with no steps in its
record is a real red, since the exporter can record none for a job that ran for minutes. False for any other
completed run with a whole record; none while the record is not whole (the run not completed, its record
missing, incomplete or empty).
"""
import fnmatch
import math
import os
import tomllib
from datetime import datetime

UNCLASSED = "unclassed"
RULE_KEYS = ("repo", "file", "workflow", "event")  # what a rule may match on
KIND_KEYS = ("forge", "label", "runner")  # what a [[kind]] rule may match on
NO_KIND = "unknown"


class ClassRules(ValueError):
    """The class rule file cannot be used."""


def globs(where, rule, keys):
    """-> {key: [lowercase glob]} of the match keys a rule sets, refusing a malformed value or none."""
    match = {}
    for k in keys:
        if k in rule:
            v = [rule[k]] if isinstance(rule[k], str) else rule[k]
            if not isinstance(v, list) or not v or not all(isinstance(g, str) for g in v):
                raise ClassRules(f"{where}: {k} must be a glob or a list of globs")
            match[k] = [g.lower() for g in v]
    if not match:
        raise ClassRules(f"{where}: no match key ({', '.join(keys)})")
    return match


def read_kinds(doc, path):
    """-> ([(kind, {key: [glob]})], {kind: rate}) of the file's [[kind]] and [rate], naming what is wrong."""
    rates = doc.get("rate") or {}
    if not isinstance(rates, dict) or not all(isinstance(v, (int, float)) and not isinstance(v, bool) and v >= 0 for v in rates.values()):
        raise ClassRules(f"{path}: [rate] must map a kind to USD a minute, zero or more")
    kinds = []
    for i, rule in enumerate(doc.get("kind") or [], 1):
        where = f"{path}: kind rule {i}"
        if not isinstance(rule, dict) or not isinstance(rule.get("kind"), str):
            raise ClassRules(f"{where}: `kind` must be a name")
        extra = set(rule) - {"kind", *KIND_KEYS}
        if extra:
            raise ClassRules(f"{where}: unknown key {sorted(extra)[0]} (match on {', '.join(KIND_KEYS)})")
        kinds.append((rule["kind"], globs(where, rule, KIND_KEYS)))
    names = {k for k, _ in kinds}
    for k in sorted(names ^ set(rates)):  # a typo in either leaves a kind unpriced, which must not pass quietly
        raise ClassRules(f"{path}: {k} is in {'[rate]' if k in rates else '[[kind]]'} and not in {'[[kind]]' if k in rates else '[rate]'}")
    return kinds, rates


def read_class_rules(path):
    """-> ([(class, {key: [lowercase glob]})] in file order, the kind rules, the rates, the [setup] steps
    and rollup globs), naming the rule that is wrong."""
    try:
        with open(path, "rb") as f:
            doc = tomllib.load(f)
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise ClassRules(f"{path}: {e}")
    classes = doc.get("classes")
    if not isinstance(classes, list) or not classes or not all(isinstance(c, str) for c in classes):
        raise ClassRules(f"{path}: `classes` must be a list of class names")
    rules = []
    for i, rule in enumerate(doc.get("rule") or [], 1):
        where = f"{path}: rule {i}"
        if not isinstance(rule, dict) or rule.get("class") not in classes:
            raise ClassRules(f"{where}: class {rule.get('class') if isinstance(rule, dict) else rule!r} is not one of {', '.join(classes)}")
        extra = set(rule) - {"class", *RULE_KEYS}
        if extra:
            raise ClassRules(f"{where}: unknown key {sorted(extra)[0]} (match on {', '.join(RULE_KEYS)})")
        rules.append((rule["class"], globs(where, rule, RULE_KEYS)))
    setup = doc.get("setup") or {}
    if not isinstance(setup, dict) or set(setup) - {"steps", "rollup"}:
        raise ClassRules(f"{path}: [setup] takes only `steps` and `rollup`")
    setup = globs(f"{path}: [setup]", setup, ("steps", "rollup")) if setup else {}
    return rules, *read_kinds(doc, path), setup.get("steps", []), setup.get("rollup", [])


def seconds(job):
    """-> the job's run time in seconds; 0 for a job skipped or cancelled before it started; None when
    unknown: no start on a job not skipped, no end, or a time that does not parse (a bad row prices
    as unknown, it never stops the pass)."""
    if not job.get("started_at"):
        return 0 if job.get("conclusion") in ("skipped", "cancelled") else None
    if not job.get("completed_at"):
        return None
    try:
        t0, t1 = (datetime.fromisoformat(job[k].replace("Z", "+00:00")) for k in ("started_at", "completed_at"))
        return max(0, (t1 - t0).total_seconds())
    except (ValueError, TypeError, AttributeError):
        return None


class RunClasses:
    def __init__(self, path):
        (self.rules, self.kinds, self.rates, self.setup, self.rollup), self.memo, self.kmemo = read_class_rules(path), {}, {}

    def of(self, row):
        """The class of a run row (or anything with repo, path, workflow and event). Memoised on the
        facts a rule reads, so a ledger of tens of thousands of rows costs one walk per distinct workflow."""
        facts = {"repo": row.get("repo"), "file": os.path.basename(row.get("path") or ""),
                 "workflow": row.get("workflow"), "event": row.get("event")}
        at = tuple(facts.values())
        if at not in self.memo:
            low = {k: (v or "").lower() for k, v in facts.items()}
            self.memo[at] = next((c for c, m in self.rules
                                  if all(any(fnmatch.fnmatchcase(low[k], g) for g in gs) for k, gs in m.items())), UNCLASSED)
        return self.memo[at]

    def kind(self, rec, job):
        """The runner kind of one job of a job record (anything with forge; the job's labels and runner_name)."""
        facts = {"forge": rec.get("forge"), "label": tuple(job.get("labels") or ()), "runner": job.get("runner_name")}
        at = tuple(facts.values())
        if at not in self.kmemo:
            def hit(k, gs):
                vals = facts[k] if k == "label" else (facts[k],)
                return any(fnmatch.fnmatchcase((v or "").lower(), g) for v in vals for g in gs)
            self.kmemo[at] = next((c for c, m in self.kinds if all(hit(k, gs) for k, gs in m.items())), NO_KIND)
        return self.kmemo[at]

    def price(self, rec):
        """Put kind, billed_min and cost_usd on every job of a job record -> whether any changed."""
        changed = False
        for j in rec.get("jobs") or []:
            kind, secs = self.kind(rec, j), seconds(j)
            mins = None if secs is None else math.ceil(secs / 60)
            rate = self.rates.get(kind)
            new = {"kind": kind, "billed_min": mins, "cost_usd": None if mins is None or rate is None else round(mins * rate, 4)}
            changed |= any(j.get(k) != v for k, v in new.items())
            j.update(new)
        return changed

    def cost(self, run, rec):
        """-> {cost_min, cost_usd} of a run row from its job record (None when the record is not the whole run)."""
        if run.get("status") != "completed" or not rec or not rec.get("complete") or not rec.get("jobs"):  # no jobs is no answer, not a free run
            return {"cost_min": None, "cost_usd": None}
        total = lambda k: None if any(j.get(k) is None for j in rec.get("jobs") or []) else sum(j[k] for j in rec.get("jobs") or [])
        usd = total("cost_usd")
        return {"cost_min": total("billed_min"), "cost_usd": None if usd is None else round(usd, 4)}

    @staticmethod
    def failed_in(job, gs):
        """Whether a job failed with its first failed step one of the globs `gs`."""
        step = next((s for s in job.get("steps") or [] if s.get("conclusion") == "failure"), None)
        return (job.get("conclusion") == "failure" and step is not None
                and any(fnmatch.fnmatchcase((step.get("name") or "").lower(), g) for g in gs))

    def setup_only(self, run, rec):
        """-> {setup_only} of a run row from its job record (None when the record is not the whole run)."""
        if run.get("status") != "completed" or not rec or not rec.get("complete") or not rec.get("jobs"):
            return {"setup_only": None}
        setup = [self.failed_in(j, self.setup) for j in rec["jobs"]]
        done = max((j.get("completed_at") or "" for j, s in zip(rec["jobs"], setup) if s or j.get("conclusion") == "success"), default="")
        return {"setup_only": run.get("conclusion") == "failure" and any(setup)
                and all(j.get("conclusion") != "timed_out" for j in rec["jobs"])
                and all(self.failed_in(j, self.rollup) and (j.get("started_at") or "") >= done
                        for j, s in zip(rec["jobs"], setup) if j.get("conclusion") == "failure" and not s)}

    def facts(self, run, rec):
        """-> what a run row takes from its job record: cost_min, cost_usd and setup_only."""
        return {**self.cost(run, rec), **self.setup_only(run, rec)}

    def price_runs(self, runs, jlast, key):
        """-> the rows of `runs` whose facts (cost, setup_only) differ from the ones they hold, each a new dict
        with them from its job record in `jlast` (by `key`); a row missing a fact's key yet differs."""
        out = []
        for r in runs:
            new = {**r, **self.facts(r, jlast.get(key({**r, "run_id": r["id"]})))}
            if new != r:
                out.append(new)
        return out

    def stamp_jobs(self, recs, runs, key, kept):
        """Give each job record its run's class, from `runs` (run rows, any repo spelling). A record
        whose run is not among them (it left the 30-day run ledger) keeps the class `kept` (the job
        archive, by `key`) holds for it, else is UNCLASSED. `key` is the ledger's job key."""
        by = {key({**r, "run_id": r["id"]}): r["class"] for r in runs}
        for rec in recs:
            rec["class"] = by.get(key(rec)) or kept.get(key(rec), {}).get("class") or UNCLASSED
            self.price(rec)
        return recs

    def reclass(self, last, jlast, key):
        """Bring every row the ledgers hold to the rules' answer -> whether any changed (the caller
        then rewrites the file whole, as a row edited in place is not one `last` would append). The
        same call is the backfill of a ledger written before class existed, and what an edit to the
        rule file does to the rows already on disk."""
        changed = False
        for r in last.values():
            c = self.of(r)
            changed |= r.get("class") != c
            r["class"] = c
        by = {key({**r, "run_id": r["id"]}): r["class"] for r in last.values()}
        for j in jlast.values():
            c = by.get(key(j)) or j.get("class") or UNCLASSED
            changed |= j.get("class") != c
            j["class"] = c
            changed |= self.price(j)
        for r in last.values():
            new = self.facts(r, jlast.get(key({**r, "run_id": r["id"]})))
            changed |= any(k not in r or r[k] != v for k, v in new.items())
            r.update(new)
        return changed
