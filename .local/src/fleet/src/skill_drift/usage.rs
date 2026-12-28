//! Use and registration: what the transcripts say each skill did (claude-recall), what the
//! deployed tree links, what CLAUDE.md bullets, and what the listing spends.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::statics::desc_bytes;
use super::{basename, dirname, expand, fm_has, fm_value, lines, read, sort_u, Ctx, USE_KINDS};
use crate::ere::Ere;
use crate::json::Value;

/// The SKILL.md files one or two directories under `root` (`find -mindepth 2 -maxdepth 3`), no
/// symlink followed, in the locale's order; none when `root` is not a directory or is a link.
pub(super) fn find_skills(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return out;
    }
    fn walk(dir: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let p = format!("{dir}/{}", e.file_name().to_string_lossy());
            let Ok(md) = fs::symlink_metadata(&p) else {
                continue;
            };
            if md.is_file() && depth >= 2 && e.file_name() == "SKILL.md" {
                out.push(p);
            } else if md.is_dir() && depth < 3 {
                walk(&p, depth + 1, out);
            }
        }
    }
    walk(root, 1, &mut out);
    sort_u(&mut out);
    out
}

/// A skill the listing never shows in full: scoped by `paths:` or never model-invoked.
pub(super) fn pinned(f: &str) -> bool {
    Path::new(f).is_file()
        && fm_has(
            &read(f).unwrap_or_default(),
            "^paths:|^disable-model-invocation:[[:space:]]*true",
        )
}

/// A count from claude-recall's JSON, 0 when it is not a number.
fn count(v: &Value) -> i64 {
    v.as_f64().map_or(0, |n| n as i64)
}

impl Ctx {
    /// The skills each session used in the last `days` (every kind of use), and with `bypass`
    /// the hand-typed forms, denials and pre-row work its metadata.replaces names.
    pub(super) fn load_usage(&mut self, days: i64, bypass: bool) {
        let mut kinds = USE_KINDS.to_string();
        if bypass {
            kinds.push_str(",bypass,denied,prerow");
        }
        let o = crate::output(
            Command::new(&self.recall)
                .args([
                    "stats",
                    "--days",
                    &days.to_string(),
                    "--kind",
                    &kinds,
                    "--top",
                    "0",
                    "--json",
                ])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        let text = o
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let Some(v) = crate::json::parse(&text) else {
            self.since.clear();
            self.covered.clear();
            return;
        };
        self.since = text_or_empty(v.at("since"));
        self.covered = text_or_empty(v.at("covered_from"));
        for (k, n) in v.at("skill_sessions").entries() {
            if !k.is_empty() && n.as_f64().is_some_and(|n| n > 0.0) {
                self.used.insert(k.clone(), count(n));
            }
        }
        for r in v.at("rows").items() {
            let key = r.at("key").text();
            if key.is_empty() || key == "null" {
                continue;
            }
            let n = count(r.at("sessions"));
            match r.str_at("kind") {
                "bypass" => {
                    self.bypass.insert(key.clone(), n);
                    self.bypass_covered
                        .insert(key, count(r.at("covered_sessions")));
                }
                "denied" => {
                    self.denied.insert(key, n);
                }
                "prerow" => {
                    self.prerow.insert(key, n);
                }
                _ => {}
            }
        }
    }

    /// The transcripts reach back over the whole window asked for.
    pub(super) fn usage_covered(&self) -> bool {
        !self.since.is_empty() && !self.covered.is_empty() && self.covered <= self.since
    }

    pub(super) fn usage_note(&self, days: i64, what: &str) -> String {
        let cov = if self.covered.is_empty() {
            "nothing"
        } else {
            &self.covered
        };
        let since = if self.since.is_empty() {
            "an unknown start"
        } else {
            &self.since
        };
        format!("the transcripts are covered from {cov}, not the {days}d window from {since}, so {what}")
    }

    /// The settings file's `.skillOverrides`, `{}` when it has none; None when it does not parse.
    pub(super) fn overrides_of(&self) -> Option<Value> {
        let v = crate::json::parse(&read(&self.settings)?)?;
        Some(match v.at("skillOverrides") {
            Value::Null | Value::Bool(false) => Value::Obj(Vec::new()),
            o => o.clone(),
        })
    }

    pub(super) fn load_nameonly(&mut self) {
        if !Path::new(&self.settings).is_file() {
            return;
        }
        let Some(o) = self.overrides_of() else { return };
        for (k, v) in o.entries() {
            if !k.is_empty() && v.as_str() == Some("name-only") {
                self.nameonly.insert(k.clone());
            }
        }
    }

    /// How many metadata.replaces rows each skill has (hand_methods.py, their one owner).
    pub(super) fn load_replaces(&mut self) {
        let o = crate::output(
            Command::new("python3")
                .arg(&self.hand_methods)
                .arg("--list")
                .env("CLAUDE_SKILLS", &self.skills)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        let text = o
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        for l in lines(&text) {
            let id = l.split('\t').next().unwrap_or("");
            if id.is_empty() {
                continue;
            }
            let id = id.rsplit_once('#').map_or(id, |(a, _)| a);
            *self.replaces.entry(id.to_string()).or_insert(0) += 1;
        }
    }

    pub(super) fn check_undeployed(&mut self, repo: &str, name: &str) {
        let root = format!("{repo}/.claude/skills");
        if !Path::new(&root).is_dir() {
            return;
        }
        for m in find_skills(&root) {
            let skill = basename(&dirname(&m)).to_string();
            if fs::metadata(format!("{}/{skill}", self.skills)).is_err() {
                self.add(
                    "UNDEPLOYED",
                    &skill,
                    name,
                    &format!("in the {name} repo but not linked into ~/.claude/skills"),
                );
            }
        }
    }

    pub(super) fn check_stale(&mut self, skill: &str, text: &str) {
        let rev = fm_value(text, "^  reviewed:[[:space:]]*")
            .unwrap_or_default()
            .replace([' ', '"'], "");
        if rev.is_empty() {
            return;
        }
        let then = crate::clock::local_epoch(&format!("{rev} 00:00")).unwrap_or(0);
        let age = (crate::clock::now() - then) / 86400;
        if age > self.stale_days {
            let d = format!("{age}d since last verified (limit {}d)", self.stale_days);
            self.add("STALE", skill, &rev, &d);
        }
    }

    /// No use in the window: RETIRE when the hand-typed forms it replaces went unused too, else
    /// UNUSED, which drives the name-only listing, never a delete.
    pub(super) fn check_unused(&mut self, skill: &str) {
        if self.used.is_empty() || !self.usage_covered() {
            return;
        }
        if self.used.get(skill).copied().unwrap_or(0) > 0 {
            return;
        }
        let zero =
            |m: &std::collections::HashMap<String, i64>| m.get(skill).copied().unwrap_or(0) == 0;
        let u = self.usage_days;
        if self.replaces.contains_key(skill)
            && zero(&self.bypass)
            && zero(&self.denied)
            && zero(&self.prerow)
        {
            self.add(
                "RETIRE",
                skill,
                &format!("{u}d"),
                &format!("no use and no hand-typed form of its work in the last {u}d"),
            );
        } else if !pinned(&format!("{}/{skill}/SKILL.md", self.skills))
            && !self.nameonly.contains(skill)
        {
            self.add(
                "UNUSED",
                skill,
                &format!("{u}d"),
                &format!("no use in the last {u}d of transcripts"),
            );
        }
    }

    /// A draft skill used past the toggle's bar is ready to list.
    pub(super) fn check_promote(&mut self) {
        let mut drafts = Vec::new();
        for d in expand(&format!("{}/*", self.skills)) {
            let f = format!("{d}/SKILL.md");
            if Path::new(&f).exists()
                && fm_has(
                    &read(&f).unwrap_or_default(),
                    "^status:[[:space:]]*draft[[:space:]]*$",
                )
            {
                drafts.push(basename(&d).to_string());
            }
        }
        if drafts.is_empty() {
            return;
        }
        self.used.clear();
        self.load_usage(self.toggle_days, false);
        if self.used.is_empty() {
            return;
        }
        let (t, max) = (self.toggle_days, self.toggle_max);
        for s in drafts {
            let n = self.used.get(&s).copied().unwrap_or(0);
            if n > max {
                self.add(
                    "PROMOTE",
                    &s,
                    &format!("{t}d"),
                    &format!("draft used in {n} sessions in the last {t}d, past the toggle's bar of {max}: list it"),
                );
            }
        }
    }

    pub(super) fn check_bypass(&mut self, skill: &str) {
        let n = self.bypass.get(skill).copied().unwrap_or(0);
        let cov = self.bypass_covered.get(skill).copied().unwrap_or(0);
        if n - cov > 0 {
            let u = self.usage_days;
            self.add(
                "BYPASSED",
                skill,
                &format!("{u}d"),
                &format!("{} of {n} sessions typed a form its metadata.replaces names, without the skill", n - cov),
            );
        }
    }

    /// A skill CLAUDE.md bullets (outside its Retired list) is on disk.
    pub(super) fn check_registration(&mut self) {
        let Some(text) = read(&self.claude_md).filter(|_| Path::new(&self.claude_md).is_file())
        else {
            let item = self.tilde(&self.claude_md);
            self.add("DEADPATH", "CLAUDE.md", &item, "CLAUDE.md not found");
            return;
        };
        let bullet = Ere::new("^- `[a-z][a-z0-9:-]*`");
        let mut skip = false;
        let mut names = Vec::new();
        for l in lines(&text) {
            if l.starts_with("**Retired") {
                skip = true;
                continue;
            }
            if l.starts_with("**") || l.starts_with("##") {
                skip = false;
            }
            if skip {
                continue;
            }
            if let Some((a, b)) = bullet.captures(l).and_then(|g| g[0]) {
                let n = l[a + 3..b - 1].to_string();
                if !n.contains(':') {
                    names.push(n);
                }
            }
        }
        sort_u(&mut names);
        for n in names {
            if fs::metadata(format!("{}/{n}", self.skills)).is_err() {
                self.add(
                    "GHOST",
                    &n,
                    "CLAUDE.md",
                    "bulleted in CLAUDE.md but not on disk",
                );
            }
        }
    }

    /// What the listed skills and commands spend of the listing, a name-only one its name alone.
    pub(super) fn check_listing(&mut self) {
        let mut rows = Vec::new();
        for f in expand(&format!("{}/*/SKILL.md", self.skills)) {
            if fs::metadata(&f).is_ok() {
                rows.push((basename(&dirname(&f)).to_string(), f));
            }
        }
        if Path::new(&self.commands).is_dir() {
            let mut files = Vec::new();
            super::refs::walk(std::slice::from_ref(&self.commands), true, &[], &mut files);
            for f in files.into_iter().filter(|f| f.ends_with(".md")) {
                let rel = f.strip_prefix(&format!("{}/", self.commands)).unwrap_or(&f);
                let name = rel.strip_suffix(".md").unwrap_or(rel).replace('/', ":");
                rows.push((name, f));
            }
        }
        let mut total: i64 = 0;
        for (name, f) in rows {
            if pinned(&f) {
                continue;
            }
            let n = if self.nameonly.contains(&name) {
                0
            } else {
                read(&f).and_then(|t| desc_bytes(&t)).unwrap_or(0)
            };
            total += (name.chars().count() + 5 + n) as i64;
        }
        if total > self.listing_max {
            let d = format!(
                "listed skills and commands are over the {}-byte budget, so the last ones arrive as a bare name",
                self.listing_max
            );
            self.add("LISTBUDGET", "listing", &format!("{total}B"), &d);
        }
    }

    /// The skill names a shell `"$SKILLS"/*/` loop sees, a dir name per existing SKILL.md.
    pub(super) fn deployed_skill_dirs(&self) -> Vec<String> {
        expand(&format!("{}/*", self.skills))
            .into_iter()
            .filter(|d| Path::new(d).is_dir() && Path::new(&format!("{d}/SKILL.md")).exists())
            .collect()
    }
}

/// jq's `"\(.x // "")"`: the value as text, empty for null and false.
fn text_or_empty(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_skills_reads_two_and_three_deep() {
        let d = std::env::temp_dir().join(format!("sd-find-{}", std::process::id()));
        let _ = fs::create_dir_all(d.join("ops/a"));
        let _ = fs::create_dir_all(d.join("b"));
        let _ = fs::create_dir_all(d.join("x/y/z"));
        for f in ["ops/a/SKILL.md", "b/SKILL.md", "SKILL.md", "x/y/z/SKILL.md"] {
            let _ = fs::write(d.join(f), "---\n");
        }
        let root = d.to_string_lossy().into_owned();
        let got: Vec<String> = find_skills(&root)
            .iter()
            .map(|p| p[root.len()..].to_string())
            .collect();
        let _ = fs::remove_dir_all(&d);
        let mut want = vec!["/b/SKILL.md".to_string(), "/ops/a/SKILL.md".to_string()];
        want.sort_by(|a, b| crate::ere::collate(a, b));
        assert_eq!(got, want);
    }
}
