//! The reads a row's tail makes of a live pass (`super::super::tail::Reads`): each over the
//! pass's caches, its ledger and the registry. The pass's restored panes are `$CACHE/restored`
//! and its queue `$CACHE/qall`; the project names are the registry's at `project_map::map_path()`.

use super::super::bucket::Rule;
use super::super::health::Rules;
use super::super::ledger::Ledger;
use super::super::pass::Pass;
use super::super::stops::{self, Edits};
use super::super::tail::{Cells, Reads};
use super::super::{facts, fills, landing, probes, prs, runs, wakes};
use crate::queue::redclose;
use project_map::Registry;
use std::path::PathBuf;
use std::sync::Arc;

/// The reads of a live pass, over one row shard's pass.
pub(super) struct Real<'a> {
    pub(super) p: &'a Pass<'a>,
    pub(super) rules: &'a Rules<'a>,
    pub(super) rule: &'a Rule,
    pub(super) ledger: &'a Ledger<'a>,
    pub(super) conf: &'a str,
    pub(super) tops: &'a str,
    pub(super) names: usize,
    pub(super) reg: Option<Arc<Registry>>,
    pub(super) sentinel: PathBuf,
}

pub(in crate::sessions) fn text_of(path: &std::path::Path) -> String {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

impl Reads for Real<'_> {
    fn wakes(&self, c: &Cells) -> String {
        let or = |name: &str, alt: &'static str| match c.v(name) {
            "" => alt,
            s => s,
        };
        let plan = wakes::Plan {
            idle: or("idle", "0"),
            phases: or("phases", "-"),
            done: or("pdone", "0"),
            total: or("ptotal", "0"),
            pq: or("pq", "-"),
        };
        let tx = probes::transcript(or("transcript", "-")).unwrap_or_default();
        let now = c
            .v("now")
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite());
        wakes::wake_facts(
            &tx,
            or("started", "-"),
            now.unwrap_or(0.0),
            self.rule.idle_min,
            &plan,
        )
    }

    fn stopped(&self, tx: &str, bucket: &str, red: &str, end: &str) -> Option<String> {
        let conf = || {
            std::fs::read(self.conf)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        stops::stopped_bucket(|| probes::transcript(tx), bucket, red, end, conf)
    }

    fn edited(&self, cwd: &str, edited: &str, sid: &str) -> String {
        let e = Edits {
            cwd,
            edited,
            sid,
            tops: self.tops,
            names: self.names,
        };
        stops::edited_work_blockers(self.p, self.rules, self.rule, &e)
    }

    fn repo_prs(&self, repo: &str) -> String {
        fills::repo_prs(self.p, repo).unwrap_or_default()
    }

    fn watch_wait(&self, item_of: &str, text: &str, items: &str) -> String {
        stops::watch_wait_text(item_of, text, items, &redclose::Real, &self.sentinel)
    }

    fn nudged(&self, sid: &str, fact: &str) -> bool {
        self.ledger.nudged(sid, fact)
    }

    fn escalated(&self, sid: &str, fact: &str) -> bool {
        self.ledger.escalated(sid, fact)
    }

    fn closed(&self, sid: &str) -> bool {
        self.ledger.closed.join(sid).exists()
    }

    fn labels(&self, sid: &str) -> String {
        self.ledger.labels_of(sid)
    }

    fn critical(&self, land: &str, irow: &str, gd: &str, pr: &str) -> String {
        if land.is_empty() || irow == "-" {
            return "-\t-".into();
        }
        // A set land_wait means pr_wait filled this repo's store this pass.
        let key = runs::prs_key(gd, self.p.cache).unwrap_or_default();
        fills::board_feed(self.p.cache);
        landing::critical_of(self.p.cache, &key, land, irow, pr)
    }

    fn pr_item(&self, gd: &str, pr: &str) -> String {
        let key = (pr != "-")
            .then(|| runs::prs_key(gd, self.p.cache))
            .flatten();
        let Some(key) = key else {
            return "-".into();
        };
        fills::prs_fill(self.p, gd, &key);
        prs::pr_item(&key, pr)
    }

    fn queue(&self) -> String {
        text_of(&self.p.file("qall"))
    }

    fn project_of(&self, path: &str) -> String {
        project_map::project_for_path(path)
    }

    fn project_named(&self, name: &str) -> Option<String> {
        self.reg.as_ref()?.lookup(name).map(str::to_string)
    }

    fn quiet_before(&self, host: &str, pane: &str, since: &str) -> String {
        facts::quiet_before(&text_of(&self.p.file("restored")), host, pane, since)
    }
}
