//! The reads a row's tail makes of a live pass (`super::super::tail::Reads`): each over the
//! pass's caches, its ledger and the registry. The pass's restored panes are `$CACHE/restored`
//! and its queue `$CACHE/qall`; the project names are the registry's at `project_map::map_path()`.

use super::super::bucket::Rule;
use super::super::health::Rules;
use super::super::pass::Pass;
use super::super::stops::{self, Edits};
use super::super::tail::{Cells, Reads};
use super::super::{facts, fills, probes, wakes};
use crate::queue::redclose;
use crate::shepherd::marks::Ledger;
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
        };
        stops::edited_work_blockers(self.p, self.rules, self.rule, &e)
    }

    fn repo_prs(&self, repo: &str) -> String {
        fills::ref_prs(self.p, repo).unwrap_or_default()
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

    fn labels(&self, sid: &str) -> String {
        self.ledger.labels_of(sid)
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

#[cfg(test)]
mod tests {
    use super::super::tests::cfg;
    use super::*;
    use crate::sessions::fills::tests::pass;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_fact_is_nudged_or_escalated_only_when_the_ledger_holds_that_fact_for_the_session() {
        let s = Scratch::new("reads-ledger");
        let dir = s.0.to_string_lossy().into_owned();
        write(
            &s.0.join("s1"),
            "fact: PR 7 is red\nescalated: PR 8 is red\n",
        );
        let c = cfg(pass(&dir, ""), &s.0);
        let real = Real {
            p: &c.pass,
            rules: &c.rules,
            rule: &c.rule,
            ledger: &c.ledger,
            conf: "",
            tops: "",
            reg: None,
            sentinel: PathBuf::new(),
        };
        assert!(real.nudged("s1", "PR 7 is red"));
        assert!(!real.nudged("s1", "PR 8 is red"));
        assert!(!real.nudged("s2", "PR 7 is red"));
        assert!(real.escalated("s1", "PR 8 is red"));
        assert!(!real.escalated("s1", "PR 7 is red"));
    }
}
