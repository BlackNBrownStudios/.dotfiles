//! epic_plans (the store op `epic-plans`, which plan-phases.sh's epic_plans calls, and `fleet-bench
//! fleet-bench epics, which reads it in process, native/epics_run.rs): one JSON object per plan whose `epic:` line names
//! an epic, `{file, epic, phases}`, read from the colon-separated plan stores. fleet-bench epics and
//! fleet-dispatch's take_epic both read an epic's plans here.
//!
//! A store is read once however many entries reach it: an entry that links to one already read, or
//! sits inside one, adds nothing, and a store held inside another is pruned from it by its path, so
//! `_archive/_live` is read as its own store (ar-9942). The first file of a name wins, so a plan in
//! the first store that holds it is read once. A plan with no epic id may name one through its
//! `epic: new` verdict (planfile::verdicts), read once for every such plan (ar-7871).

use super::planfile::verdicts;
use super::story::Notes;
use crate::plans;
use fleet_base::json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Every regular `*.md` file under `dir` (a link inside it is skipped, as `find -type f` skips one;
/// `dir` itself may be a link), none under a path of `prune`.
fn walk(dir: &Path, prune: &[PathBuf], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() {
            if !prune.contains(&p) {
                walk(&p, prune, out);
            }
        } else if t.is_file() && p.to_string_lossy().ends_with(".md") {
            out.push(p);
        }
    }
}

/// The plan files of the stores in `dirs` that have an `epic:` line, each name once (the first
/// store's, files in byte order within a store), with their text.
fn files(dirs: &str) -> Vec<(String, String)> {
    let mut scanned: HashSet<PathBuf> = HashSet::new();
    let mut real: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for d in dirs.split(':').filter(|d| !d.is_empty()) {
        let d = Path::new(d);
        let Some(r) = d.is_dir().then(|| std::fs::canonicalize(d).ok()).flatten() else {
            continue;
        };
        if !scanned.insert(r.clone()) || real.iter().any(|e| r.starts_with(e)) {
            continue;
        }
        let prune: Vec<PathBuf> = real
            .iter()
            .filter_map(|e| e.strip_prefix(&r).ok())
            .map(|rel| d.join(rel))
            .collect();
        real.push(r);
        let mut found = Vec::new();
        walk(d, &prune, &mut found);
        let mut named: Vec<(String, String)> = found
            .into_iter()
            .filter_map(|p| {
                let f = p.to_string_lossy().into_owned();
                let t = plans::read(&f)?;
                let has = crate::text::records(&t).any(|l| l.starts_with("epic:"));
                has.then_some((f, t))
            })
            .collect();
        named.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (f, t) in named {
            let base = f.rsplit('/').next().unwrap_or(&f).to_string();
            if seen.insert(base) {
                out.push((f, t));
            }
        }
    }
    out
}

/// epic_plans over the plan stores in `dirs` (colon-separated): `{file, epic, phases}` for each plan
/// that names an epic on its `epic:` line, or through its `epic: new` verdict once filed or joined.
/// `phases` are the plan's checklist numbered (plans::phase_list_text).
pub fn read(n: &dyn Notes, dirs: &str) -> Vec<Value> {
    let found = files(dirs);
    let mut epic: HashMap<&str, String> = HashMap::new();
    let mut noid = Vec::new();
    for (f, t) in &found {
        match plans::epic_id(t) {
            Some(id) => {
                epic.insert(f, id);
            }
            None => noid.push(f.clone()),
        }
    }
    for line in verdicts(n, None, None, &noid) {
        if let Some((f, id)) = line
            .split_once('\t')
            .and_then(|(f, v)| Some((f, v.strip_prefix("epic ")?)))
        {
            if let Some((k, _)) = found.iter().find(|(p, _)| p == f) {
                epic.insert(k, id.to_string());
            }
        }
    }
    found
        .iter()
        .filter_map(|(f, t)| {
            let id = epic.get(f.as_str())?;
            Some(Value::obj(vec![
                ("file", Value::Str(f.clone())),
                ("epic", Value::Str(id.clone())),
                ("phases", Value::Arr(plans::phase_list_text(t))),
            ]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::storytest::Fake;
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn plan(s: &Scratch, rel: &str, body: &str) {
        write(&s.0.join(rel), body);
    }

    /// `<name> <epic> <phase states>` per plan read, `/`-free names.
    fn said(vs: &[Value], s: &Scratch) -> Vec<String> {
        let d = format!("{}/", s.0.display());
        vs.iter()
            .map(|v| {
                let ph: String = v
                    .at("phases")
                    .items()
                    .iter()
                    .map(|p| p.at("state").text().chars().next().unwrap())
                    .collect();
                format!(
                    "{} {} {ph}",
                    v.at("file").text().replace(&d, ""),
                    v.at("epic").text()
                )
            })
            .collect()
    }

    fn dirs(s: &Scratch, rels: &[&str]) -> String {
        rels.iter()
            .map(|r| s.0.join(r).to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(":")
    }

    #[test]
    fn a_store_is_read_once_however_many_entries_reach_it_and_a_nested_one_in_full() {
        let s = Scratch::new("epicplans-stores");
        plan(&s, "agent/p.md", "# p\nepic: ar-1\n## Phases\n- [x] a\n");
        plan(
            &s,
            "agent/_live/l.md",
            "# l\nepic: ar-2\n## Phases\n- [ ] a\n",
        );
        plan(&s, "agent/_archive/a.md", "# a\nepic: ar-3\n");
        plan(&s, "agent/_archive/_live/z.md", "# z\nepic: ar-4\n");
        // a link to a store, a link to a file, and a dir named like a plan
        std::os::unix::fs::symlink(s.0.join("agent/_live"), s.0.join("claude-plans")).unwrap();
        std::os::unix::fs::symlink(s.0.join("agent/p.md"), s.0.join("agent/link.md")).unwrap();
        std::fs::create_dir_all(s.0.join("agent/dir.md")).unwrap();
        let n = Fake::new(&[]);
        let all = read(&n, &dirs(&s, &["claude-plans", "agent/_live", "agent"]));
        assert_eq!(
            said(&all, &s),
            [
                "claude-plans/l.md ar-2 o",
                "agent/_archive/_live/z.md ar-4 ",
                "agent/_archive/a.md ar-3 ",
                "agent/p.md ar-1 d"
            ]
        );
        // the bigger store first reads the ones inside it in its own pass, and the links to them add nothing
        let some = read(
            &n,
            &dirs(&s, &["agent", "claude-plans", "agent/_live", "nowhere"]),
        );
        assert_eq!(
            said(&some, &s),
            [
                "agent/_archive/_live/z.md ar-4 ",
                "agent/_archive/a.md ar-3 ",
                "agent/_live/l.md ar-2 o",
                "agent/p.md ar-1 d"
            ]
        );
        assert!(
            n.calls.borrow().is_empty(),
            "no `epic: new` plan, no notes read"
        );
    }

    #[test]
    fn the_first_file_of_a_name_wins_and_a_plan_with_no_epic_is_skipped() {
        let s = Scratch::new("epicplans-first");
        plan(
            &s,
            "p1/x.md",
            "# x\nepic: ar-1\n## Phases\n- [x] one\n- [ ] two\n",
        );
        plan(&s, "p2/x.md", "# x\nepic: ar-9\n");
        plan(&s, "p2/y.md", "# y\nno epic here\n");
        plan(&s, "p2/fenced.md", "# f\n```\nepic: ar-5\n```\n");
        plan(
            &s,
            "p2/sup.md",
            "# s\n\nSuperseded by other.md\n\nepic: ar-7\n## Phases\n- [x] a\n- [ ] b\n- [-] c\n",
        );
        let n = Fake::new(&[]);
        let v = read(&n, &dirs(&s, &["p1", "p2"]));
        assert_eq!(said(&v, &s), ["p1/x.md ar-1 do", "p2/sup.md ar-7 ddd"]);
        assert_eq!(v[0].at("phases").items()[1].at("n").text(), "2");
    }

    #[test]
    fn an_epic_new_plan_takes_its_epic_from_one_read_of_its_verdicts() {
        let s = Scratch::new("epicplans-verdict");
        for k in ["a", "b", "c"] {
            plan(
                &s,
                &format!("p/{k}.md"),
                &format!("# {k}\nepic: new epic(ui): {k}\n"),
            );
        }
        plan(&s, "p/d.md", "# d\nepic: gm-1\n");
        let trace = r#"{"action":"dup","id":"gm-5","text":"epic(ui): a #plan/a"}
{"action":"dropped","text":"epic(ui): b #plan/b","why":"no"}
"#;
        let n = Fake::new(&[("board --json --epics", 0, ""), ("log --trace", 0, trace)]);
        let v = read(&n, &dirs(&s, &["p"]));
        assert_eq!(said(&v, &s), ["p/a.md gm-5 ", "p/d.md gm-1 "]);
        assert_eq!(n.count("board --json --epics"), 1);
        assert_eq!(n.count("log --trace #plan/ --json"), 1);
    }
}
