//! File-backed joins for burn: registry bills, queue origins, landed PRs and dream nights.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fleet_base::json::{self, Value};

pub type Counters = BTreeMap<String, f64>;
pub type Groups = BTreeMap<String, Counters>;

pub fn members(v: &Value) -> &[(String, Value)] {
    match v {
        Value::Obj(x) => x,
        _ => &[],
    }
}
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub fn stamp(s: &str) -> Option<f64> {
    super::burn_scan::timestamp(s)
}
pub fn lines(path: &Path) -> Vec<Value> {
    std::fs::read(path)
        .ok()
        .map(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .filter_map(json::parse)
                .collect()
        })
        .unwrap_or_default()
}
pub fn files(root: &Path, extension: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                out.extend(files(&p, extension));
            } else if p.extension().is_some_and(|x| x == extension) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}
pub fn add(g: &mut Groups, group: &str, key: &str, n: f64) {
    *g.entry(group.into())
        .or_default()
        .entry(key.into())
        .or_default() += n;
}
pub fn counters(c: &Counters) -> Value {
    Value::Obj(c.iter().map(|(k, v)| (k.clone(), Value::Num(*v))).collect())
}

#[derive(Default)]
pub struct Sources {
    pub sessions: usize,
    pub cost: f64,
    pub accounts: Groups,
    pub projects: Groups,
    pub registry: BTreeMap<String, Value>,
    pub prs: usize,
    pub session_prs: BTreeMap<String, BTreeSet<String>>,
}

/// The queue's header reader owns parsing; these are only the fields this join needs.
#[derive(Debug, Default)]
pub struct Item {
    pub slug: String,
    pub mode: String,
    pub origin: String,
    pub project: String,
    pub sessions: Vec<String>,
    pub tmux: String,
    pub started: Option<f64>,
    pub finished: Option<f64>,
    pub size: String,
    pub outcome: String,
    /// its kind of work (burn_lanes::item_kind)
    pub kind: Option<String>,
    pub landed_by: Vec<String>,
}
pub fn items(root: &Path) -> Vec<Item> {
    files(root, "md")
        .into_iter()
        .filter_map(|p| {
            let header = fleet_store::queue::items::header_last(p.to_str()?)?;
            let f = |key| header.get(key).cloned().unwrap_or_default();
            let slug = f("slug");
            if slug.is_empty() {
                return None;
            }
            Some(Item {
                slug,
                mode: f("mode"),
                origin: f("origin"),
                project: f("project"),
                sessions: f("sessions")
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                tmux: f("session").rsplit(':').next().unwrap_or("").into(),
                started: stamp(&f("started")),
                finished: stamp(&f("finished")),
                size: f("size"),
                outcome: f("outcome"),
                kind: super::burn_lanes::item_kind(&f("type"), &fleet_store::queue::hold::body(&p)),
                landed_by: f("landed_by")
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
            })
        })
        .collect()
}
pub fn passes(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (name, col) in [("passes.tsv", 1), (".pass", 0)] {
        for line in std::fs::read_to_string(root.join(name))
            .unwrap_or_default()
            .lines()
        {
            if let Some(id) = line.split('\t').nth(col).filter(|s| !s.is_empty()) {
                out.insert(id.into());
            }
        }
    }
    out
}
pub fn origin<'a>(
    sid: &str,
    meta: &Value,
    items: &'a [Item],
    passes: &BTreeSet<String>,
) -> (String, Option<&'a Item>) {
    if passes.contains(sid) {
        return ("shepherd".into(), None);
    }
    let m = meta.at(sid).items();
    let kind = m.first().map(text).unwrap_or("?");
    let cwd = m.get(1).map(text).unwrap_or("");
    let first = m.get(2).and_then(Value::as_f64);
    let item = items
        .iter()
        .rev()
        .find(|i| i.sessions.iter().any(|s| s == sid))
        .or_else(|| {
            let name = Path::new(cwd).file_name()?.to_str()?;
            let first = first?;
            items.iter().find(|i| {
                i.tmux == name
                    && i.started.is_some_and(|s| s - 600.0 <= first)
                    && first <= i.finished.unwrap_or(f64::INFINITY)
            })
        });
    if let Some(i) = item {
        return (
            if i.mode == "plan" {
                "plan"
            } else if i.origin.is_empty() {
                "queue"
            } else {
                &i.origin
            }
            .into(),
            item,
        );
    }
    (
        if kind == "headless" {
            "runner"
        } else {
            "interactive"
        }
        .into(),
        None,
    )
}
/// Each registry file's newest row per session, file by file: a session in two files is in both.
pub fn registry_files(sessions: &Path) -> Vec<BTreeMap<String, Value>> {
    crate::session_registry::file::read(sessions, "", "agent-usage")
        .into_iter()
        .map(|(_, rows)| {
            let mut last = BTreeMap::new();
            for r in rows {
                if !text(r.at("session_id")).is_empty() {
                    last.insert(text(r.at("session_id")).to_owned(), r);
                }
            }
            last
        })
        .collect()
}
fn merge_key(reference: &str) -> (String, String) {
    let (repo, n) = reference.rsplit_once('#').unwrap_or(("", reference));
    (
        repo.rsplit('/').next().unwrap_or("").to_lowercase(),
        n.into(),
    )
}
impl Sources {
    pub fn read(start: f64, end: f64, items: &[Item]) -> Self {
        Self::read_at(
            start,
            end,
            items,
            &agent_core::store::env_dir("SESS_ROOT", "sessions"),
            &agent_core::store::env_dir("OUTCOMES_ROOT", "outcomes"),
        )
    }
    fn registry(&mut self, start: f64, end: f64, sessions: &Path) {
        for last in registry_files(sessions) {
            for (sid, r) in last {
                if r.at("updated")
                    .as_f64()
                    .is_some_and(|n| start <= n && n < end)
                {
                    let account = text(r.at("transcript"))
                        .split("/.")
                        .skip(1)
                        .find_map(|s| {
                            s.split_once("/projects/")
                                .map(|(a, _)| a)
                                .filter(|a| a.starts_with("claude") && !a.contains('/'))
                        })
                        .unwrap_or("?");
                    let project = text(r.at("project"));
                    let project = if project.is_empty() { "?" } else { project };
                    for (groups, key) in
                        [(&mut self.accounts, account), (&mut self.projects, project)]
                    {
                        add(groups, key, "sessions", 1.0);
                        add(groups, key, "cost_usd", r.at("cost_usd").f());
                        add(
                            groups,
                            key,
                            "cache_read",
                            r.at("tokens").at("cacheRead").f(),
                        );
                        add(groups, key, "output", r.at("tokens").at("output").f());
                    }
                    self.sessions += 1;
                    self.cost += r.at("cost_usd").f();
                }
                self.registry.insert(sid, r);
            }
        }
    }
    fn outcomes(outcomes: &Path) -> BTreeMap<String, Value> {
        let mut last = BTreeMap::new();
        let mut dirs: Vec<_> = std::fs::read_dir(outcomes)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let mut paths: Vec<_> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
                .collect();
            paths.sort();
            for f in paths {
                for r in lines(&f) {
                    if !text(r.at("session_id")).is_empty() {
                        last.insert(text(r.at("session_id")).to_owned(), r);
                    }
                }
            }
        }
        last
    }
    fn read_at(start: f64, end: f64, items: &[Item], sessions: &Path, outcomes: &Path) -> Self {
        let mut out = Self::default();
        out.registry(start, end, sessions);
        let last = Self::outcomes(outcomes);
        let mut keys = BTreeSet::new();
        let mut refs: BTreeMap<String, BTreeMap<(String, String), String>> = BTreeMap::new();
        let mut credit = |sid: &str, reference: String| {
            let key = merge_key(&reference);
            keys.insert(key.clone());
            refs.entry(sid.into())
                .or_default()
                .entry(key)
                .or_insert(reference);
        };
        for (sid, r) in last {
            if !(start <= r.at("updated_epoch").f() && r.at("updated_epoch").f() < end) {
                continue;
            }
            for p in r.at("prs").items() {
                if text(p.at("state")) == "MERGED"
                    && stamp(text(p.at("merged_at"))).is_some_and(|n| start <= n && n < end)
                {
                    credit(
                        &sid,
                        format!("{}#{}", p.at("repo").text(), p.at("number").text()),
                    );
                }
            }
        }
        for i in items {
            if !i.finished.is_some_and(|n| start <= n && n < end) {
                continue;
            }
            for pair in &i.landed_by {
                if let Some((sid, r)) = pair
                    .split_once('=')
                    .filter(|(s, r)| !s.is_empty() && r.contains('#'))
                {
                    credit(sid, r.into());
                }
            }
        }
        out.prs = keys.len();
        out.session_prs = refs
            .into_iter()
            .map(|(s, r)| (s, r.into_values().collect()))
            .collect();
        out
    }
}
pub fn dreams(start: f64, end: f64) -> Value {
    let path = std::env::var_os("DREAM_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/log/dream.log")
        });
    let mut nights = BTreeMap::<String, f64>::new();
    let mut at = None;
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        if let Some(t) = line
            .strip_prefix("=== ")
            .and_then(|s| s.strip_suffix(" ==="))
        {
            at = stamp(t);
        } else if line.starts_with("agent: dream") && line.contains("dry-run: 0") {
            if let Some(t) = at.filter(|&n| start <= n && n < end) {
                *nights
                    .entry(fleet_base::clock::local_day(t as i64))
                    .or_default() += 1.0;
            }
        }
    }
    counters(&nights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};
    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "the test renames a fixture directory"
    )]
    fn queue_headers_use_last_values_and_ignore_hidden_copies() {
        let d = Scratch::new("burn-queue-headers");
        write(&d.0.join("done/day/task.md"), "slug: task\norigin: old\norigin: run\nsessions: stale\nsessions: live\n---\norigin: body\n");
        write(&d.0.join("done/.hidden.md"), "slug: hidden-file\n");
        write(&d.0.join(".archive/copy.md"), "slug: hidden-directory\n");
        let rows = items(&d.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].slug, "task");
        assert_eq!(rows[0].origin, "run");
        assert_eq!(rows[0].sessions, ["live"]);
        std::fs::rename(d.0.join(".archive"), d.0.join("archive")).unwrap();
        assert_eq!(items(&d.0).len(), 2, "a visible copy is an input");
    }

    #[test]
    fn merged_refs_use_repo_and_number_and_only_window_landings() {
        let d = Scratch::new("burn-sources");
        write(
            &d.0.join("out/p/a.jsonl"),
            r#"{"session_id":"s","updated_epoch":50,"prs":[{"state":"MERGED","repo":"old/r","number":1,"merged_at":"1970-01-01T00:00:40Z"}]}"#,
        );
        let items = vec![
            Item {
                finished: Some(60.0),
                landed_by: vec!["s=new/r#1".into(), "other=o/r#2".into()],
                ..Item::default()
            },
            Item {
                finished: Some(100.0),
                landed_by: vec!["s=o/r#3".into()],
                ..Item::default()
            },
        ];
        let s = Sources::read_at(0.0, 100.0, &items, &d.0.join("sessions"), &d.0.join("out"));
        assert_eq!(s.prs, 2);
        assert_eq!(s.session_prs["s"], BTreeSet::from(["old/r#1".into()]));
    }
    #[test]
    fn origins_prefer_pass_then_session_then_matching_worktree_window() {
        let m = json::parse(r#"{"s":["headless","/w/agent-1",1000]}"#).unwrap();
        let items = vec![Item {
            slug: "one".into(),
            tmux: "agent-1".into(),
            started: Some(1200.0),
            origin: "run".into(),
            ..Item::default()
        }];
        assert_eq!(origin("s", &m, &items, &BTreeSet::new()).0, "run");
        assert_eq!(
            origin("s", &m, &items, &BTreeSet::from(["s".into()])).0,
            "shepherd"
        );
        assert_eq!(origin("s", &m, &[], &BTreeSet::new()).0, "runner");
    }
}
