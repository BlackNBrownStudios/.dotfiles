"""The class of a CI run (ar-6126): the one place it is decided, for schedules-sync, the only writer
of the run and job ledgers.

The rules are one ordered TOML list (dotfiles .config/ci/run-classes.toml): `classes` names the
classes, each `[[rule]]` a `class` and one or more of `repo`, `file` (the workflow path's base name),
`workflow` (the run's name) and `event`, each a glob or a list of globs, case-blind. The first rule
whose every key matches wins; a run no rule names is `unclassed`. A rule gone wrong never degrades to a
quiet `unclassed`: an unknown class or key, a rule with no match key or a malformed value raises
ClassRules, and the pass exits 2 before it writes a row.
"""
import fnmatch
import os
import tomllib

UNCLASSED = "unclassed"
RULE_KEYS = ("repo", "file", "workflow", "event")  # what a rule may match on


class ClassRules(ValueError):
    """The class rule file cannot be used."""


def read_class_rules(path):
    """-> [(class, {key: [lowercase glob]})] in file order, naming the rule that is wrong."""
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
        match = {}
        for k in RULE_KEYS:
            if k in rule:
                v = [rule[k]] if isinstance(rule[k], str) else rule[k]
                if not isinstance(v, list) or not v or not all(isinstance(g, str) for g in v):
                    raise ClassRules(f"{where}: {k} must be a glob or a list of globs")
                match[k] = [g.lower() for g in v]
        if not match:
            raise ClassRules(f"{where}: no match key ({', '.join(RULE_KEYS)})")
        rules.append((rule["class"], match))
    return rules


class RunClasses:
    def __init__(self, path):
        self.rules, self.memo = read_class_rules(path), {}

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

    def stamp_jobs(self, recs, runs, key, kept):
        """Give each job record its run's class, from `runs` (run rows, any repo spelling). A record
        whose run is not among them (it left the 30-day run ledger) keeps the class `kept` (the job
        archive, by `key`) holds for it, else is UNCLASSED. `key` is the ledger's job key."""
        by = {key({**r, "run_id": r["id"]}): r["class"] for r in runs}
        for rec in recs:
            rec["class"] = by.get(key(rec)) or kept.get(key(rec), {}).get("class") or UNCLASSED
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
        return changed
