//! Session links: the PRs whose body names a due session's claude.ai/code link, and the sessions that
//! ran elsewhere, known only by a link no transcript here recorded.

use super::prs::merged_epoch;
use super::{
    due::{self, DAY},
    Inputs,
};
use crate::dispatch::sys::var;
use crate::session_outcomes::{pr, reads};
use fleet_base::json::{self, tonumber, Value};
use fleet_base::jsonl;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// A PR that names a session link, and when it merged.
pub struct Linked {
    link: String,
    pr: Value,
    merged: Option<i64>,
}

impl Inputs {
    /// A due session's PRs gain the ones that name its link. A link no local transcript recorded, with
    /// a PR merged in the band (every one with `--all`), gets a session line of its own.
    pub fn read_links(&mut self) {
        let linked = self.linked();
        self.join_links(&linked);
        match self.local_links() {
            Ok(local) => self.add_cloud(&linked, &local),
            Err(why) => {
                let said = format!("{why}, cloud sessions unread");
                self.notes.cloud.push(said);
            }
        }
    }

    /// Each PR that names a due session's link, added to that session's.
    pub fn join_links(&mut self, linked: &[Linked]) {
        for row in &mut self.due {
            let Some(mine) = self.links.get(&row.at("session_id").text()) else {
                continue;
            };
            if mine.is_empty() {
                continue;
            }
            let mut prs = row.at("prs").items().to_vec();
            let named = linked.iter().filter(|l| mine.contains(&l.link));
            prs.extend(named.map(|l| l.pr.clone()));
            row.put("prs", Value::Arr(prs));
        }
    }

    pub fn linked(&self) -> Vec<Linked> {
        let mut out = Vec::new();
        for (repo, prs) in &self.prs.index {
            let Value::Obj(prs) = prs else { continue };
            for (number, v) in prs {
                let number = tonumber(number).and_then(|n| n.as_f64());
                let merged = merged_epoch(v).ok().flatten();
                for link in v.at("links").items() {
                    out.push(Linked {
                        link: link.text(),
                        pr: pr(repo, number.unwrap_or_default()),
                        merged,
                    });
                }
            }
        }
        out
    }

    /// Every link a transcript here, or a due one read elsewhere, recorded. Refused when any transcript
    /// went unread, since a link it holds would read as a cloud session's.
    fn local_links(&self) -> Result<BTreeSet<String>, String> {
        let roots = roots();
        if roots.is_empty() {
            return Err("no transcript root".into());
        }
        if !self.unread.is_empty() {
            let hosts: Vec<&str> = self.unread.iter().map(String::as_str).collect();
            return Err(format!("transcripts on {} unread", hosts.join(",")));
        }
        let mut local = reads::links(&roots).map_err(|e| {
            crate::session_outcomes::warn(&e);
            "a transcript unreadable".to_string()
        })?;
        local.extend(self.links.values().flatten().cloned());
        Ok(local)
    }

    pub fn add_cloud(&mut self, linked: &[Linked], local: &BTreeSet<String>) {
        let mut by_link: BTreeMap<&str, Vec<&Linked>> = BTreeMap::new();
        for l in linked.iter().filter(|l| !local.contains(&l.link)) {
            by_link.entry(&l.link).or_default().push(l);
        }
        let band = (self.when.verify_days + self.when.days) * DAY;
        let row = |(link, prs): (&str, Vec<&Linked>)| {
            let last = prs.iter().filter_map(|l| l.merged).max()? as f64;
            let recent = self.all || self.when.now - last < band;
            let prs = json::unique(prs.iter().map(|l| l.pr.clone()).collect());
            recent.then(|| {
                Value::obj(vec![
                    ("session_id", Value::Str(link.to_string())),
                    ("project", Value::Null),
                    ("harness", Value::Str("claude-cloud".into())),
                    ("title", Value::Str(String::new())),
                    ("updated", Value::Num(last)),
                    ("edits", Value::Null),
                    ("prs", Value::Arr(prs)),
                ])
            })
        };
        let rows: Vec<Value> = by_link.into_iter().filter_map(row).collect();
        // the one due rule, for a session no registry holds too
        let text = jsonl::text(&rows);
        let cloud = due::due_rows(&text, &self.seen, self.all, &self.landed, &self.when);
        for row in &cloud {
            self.no_metrics(&row.at("session_id").text());
        }
        self.due.extend(cloud);
    }
}

/// Where transcripts are: `SO_TRANSCRIPT_ROOTS`, colon-separated, else every account's projects dir.
fn roots() -> Vec<PathBuf> {
    let named = var("SO_TRANSCRIPT_ROOTS");
    let mut all: Vec<PathBuf> = match &named {
        Some(list) => list.split(':').map(PathBuf::from).collect(),
        None => std::fs::read_dir(agent_core::session::home())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".claude"))
            .map(|e| e.path().join("projects"))
            .collect(),
    };
    all.retain(|d| d.is_dir());
    all.sort();
    all
}
