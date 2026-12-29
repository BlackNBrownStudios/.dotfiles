//! `--dry-run`: the lines that say what each step of this landing would do. Their text is `dry.txt`, `<key>\t<line>`;
//! which of them print, and with what, is here.

use std::collections::HashMap;

use super::{base, Gate, Land};
use crate::land::gate::{item, overlay, tree, Stop};
use crate::land::{outage, pr};

const LINES: &str = include_str!("../dry.txt");
/// A mirror-sync POST only queues the mirror's pull, and Forgejo sends no event when it ends, so the mirror is read for
/// the merge commit this many times, this many seconds apart.
pub(super) const MIRROR_TRIES: u32 = 7; // mechanism: bounds the wait for a queued pull to 30 s
pub(super) const MIRROR_POLL: u64 = 5; // mechanism: the one cadence of that wait

/// KEY's line, each `%name%` of it filled from VALUES.
fn line(key: &str, values: &HashMap<&str, String>) -> String {
    let text = LINES
        .lines()
        .find_map(|l| l.split_once('\t').filter(|(k, _)| *k == key))
        .map_or("", |(_, t)| t);
    values.iter().fold(text.to_string(), |t, (name, v)| {
        t.replace(&format!("%{name}%"), v)
    })
}

/// The mirror a merge in NAMED pushes to, none when the project map names none. A dry run reads no remote for the repo,
/// so it is known only from --repo or the item's PR: unknown, the line says when the step runs.
fn mirror_line(named: &str) -> Option<String> {
    match named {
        "" => Some(
            "<the forgejo_mirror the project map names for <owner>/<repo>; none, no step>".into(),
        ),
        named => pr::mirror_of(named),
    }
}

/// The lines every landing's dry run has once the checks are read, in its order.
const EACH_RUN: [&str; 10] = [
    "fetch",
    "overlay",
    "protected",
    "validate",
    "red-main",
    "merge",
    "body",
    "proof",
    "live",
    "prs",
];

/// The lines of KEYS that are on, onto OUT.
fn say(out: &mut Vec<String>, keys: &[(&str, bool)], values: &HashMap<&'static str, String>) {
    let on = keys.iter().filter(|(_, on)| *on);
    out.extend(on.map(|(key, _)| line(key, values)));
}

impl Land {
    /// The real run's one-PR-per-repo gate, on the repo --repo, the Forgejo remote or origin names, since a dry run reads
    /// no PR URL; with none of them it cannot tell the PR's repo and skips it. An item with no PR yet has nothing to
    /// gate. It runs on this landing as the real one has it after its first read, and leaves the landing as it found it:
    /// a ref under a moved repo's old name is this repo (ar-8457), and a superseded PR is no second one (ar-8808).
    fn dry_repo(&mut self) -> Gate<String> {
        if self.c.of("pr").is_empty() && self.c.of("state") != "done" {
            return Ok(String::new());
        }
        let own = self.c.fj.split_once('/').map(|(_, repo)| repo.to_string());
        let mut repo = own
            .filter(|_| self.c.repo.is_empty())
            .unwrap_or_else(|| self.c.repo.clone());
        if repo.is_empty() {
            repo = agent_core::forge::remote::origin_repo(".");
        }
        if repo.is_empty() {
            return Ok(repo);
        }
        let kept = (
            self.c.pr_ref.clone(),
            self.c.it.clone(),
            self.sup_ref.clone(),
        );
        self.c.pr_ref = format!("{repo}#{}", self.c.pr);
        self.canon_item_refs();
        if !self.sup.is_empty() {
            self.sup_ref = format!("{repo}#{}", self.sup);
            self.drop_sup();
        }
        let gate = self.item_pr_gate();
        (self.c.pr_ref, self.c.it, self.sup_ref) = kept;
        gate.map(|_| repo)
    }

    fn dry_values(&self) -> HashMap<&'static str, String> {
        let (c, k) = (&self.c, &self.k);
        let ov = overlay::Conf::from_env(c);
        let sup = match self.sup.as_str() {
            "" => String::new(),
            sup => format!(", or replace closed #{sup} (--supersedes: #{sup} is the item's and opened before #{} merged; the record drops it from the item's pr:)", c.pr),
        };
        HashMap::from([
            ("pr", c.pr.clone()),
            ("R", self.r_words()),
            ("item", c.item.clone()),
            ("fj", c.fj.clone()),
            ("remote", c.remote.clone()),
            ("sup", sup),
            ("review", c.review.clone()),
            ("itemplan", c.of("plan")),
            (
                "dups",
                crate::var_or("AGENT_LAND_DUPS_REPOS", tree::DUPS_REPOS),
            ),
            ("pending", k.pending_poll.to_string()),
            ("firsttries", k.first_run_tries.to_string()),
            ("queued", k.queued_poll.to_string()),
            ("outagewait", k.outage_wait.to_string()),
            ("trailer", base::TRAILER.into()),
            ("ovrepo", ov.repo),
            ("ovflow", overlay::WORKFLOW.into()),
            ("ovpriv", ov.private),
            ("ovfetch", ov.fetch_timeout),
            ("share", c.review_share.clone()),
            ("queuepoll", k.queue_poll.to_string()),
            ("redwait", k.red_main_wait.to_string()),
            ("tempfail", crate::EX_TEMPFAIL.to_string()),
            ("method", c.method.clone()),
            ("admin", (if self.admin { " --admin" } else { "" }).into()),
            ("mtries", MIRROR_TRIES.to_string()),
            ("mpoll", MIRROR_POLL.to_string()),
            ("store", c.plan_store.clone()),
            ("phase", c.phase.clone()),
            ("plan", c.plan.clone()),
        ])
    }

    /// The whole dry run: nothing is touched, and it ends the run.
    pub(super) fn dry(&mut self) -> Gate {
        self.dry_lines()?.iter().for_each(|l| println!("{l}"));
        Err(Stop::Exit(0))
    }

    /// The dry run's lines, in the order the steps run.
    fn dry_lines(&mut self) -> Gate<Vec<String>> {
        let item = &self.c.item;
        if self.failing() {
            return Ok(vec![format!("verdict: gh api repos/<owner>/<repo>/statuses/<head> -X POST -f state=failure ..., then agent-queue move {item} queued with the findings; nothing merges, and no plan, split or one-PR-per-repo gate runs")]);
        }
        let repo = self.dry_repo()?;
        let mut values = self.dry_values();
        let (c, on_gh, whole) = (&self.c, self.c.fj.is_empty(), !self.c.partial);
        let mut out = Vec::new();
        say(
            &mut out,
            &[
                ("forge", !on_gh),
                ("item-line", true),
                ("head", true),
                ("verdict", !c.verdict.is_empty()),
                ("review", true),
                ("loose", whole && !c.of("plan").is_empty()),
                ("workflow", on_gh),
                ("pin", true),
                ("quarantine", whole),
                ("shape", true),
                ("dups", true),
                ("checks", true),
            ],
            &values,
        );
        if c.outage {
            out.push(outage::plan(&c.pr));
        }
        say(&mut out, &EACH_RUN.map(|k| (k, true)), &values);
        let mirror = mirror_line(if c.repo.is_empty() { &repo } else { &c.repo });
        values.insert("mirror", mirror.clone().unwrap_or_default());
        say(&mut out, &[("mirror", on_gh && mirror.is_some())], &values);
        say(
            &mut out,
            &[
                ("item-part", !whole),
                ("board-part", !whole),
                ("split", whole),
            ],
            &values,
        );
        if whole {
            self.dry_whole(&mut out, &mut values);
        }
        self.dry_plan(&mut out, &mut values);
        Ok(out)
    }

    /// The record of a landing that closes its item.
    fn dry_whole(&self, out: &mut Vec<String>, values: &mut HashMap<&'static str, String>) {
        let watch = crate::queue::TOOL
            .call(&["store", "json-watch"])
            .stdin(&self.c.it.to_json())
            .run();
        let watch = watch.out.trim().to_string();
        if !watch.is_empty() {
            values.insert("watch", watch);
            out.push(line("watch", values));
        }
        out.push(line("item", values));
        if let Some(words) = self.board_cmd() {
            values.insert("board", words.join(" "));
            out.push(line("board", values));
        }
    }

    fn dry_plan(&self, out: &mut Vec<String>, values: &mut HashMap<&'static str, String>) {
        if !self.c.plan.is_empty() {
            out.push(line("plan", values));
        }
        if self.c.partial {
            return;
        }
        for (key, rows) in [
            ("rows", self.taken_rows()),
            ("last-rows", item::last_phase_rows(&self.c)),
        ] {
            if !rows.is_empty() {
                values.insert("rows", rows.iter().map(|r| format!("{r} ")).collect());
                out.push(line(key, values));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_in_the_text_is_filled() {
        let l = super::super::tests::landing();
        let mut values = l.dry_values();
        for late in ["mirror", "watch", "board", "rows"] {
            values.insert(late, "x".into());
        }
        for (key, _) in LINES.lines().filter_map(|l| l.split_once('\t')) {
            assert!(
                !line(key, &values).contains('%'),
                "{key}: {}",
                line(key, &values)
            );
        }
    }

    /// The keys of LINES, in the order of OUT.
    fn keys(out: &[String]) -> Vec<&str> {
        out.iter()
            .map(|l| l.split(':').next().unwrap_or(""))
            .collect()
    }

    #[test]
    fn a_dry_run_says_every_step_in_order_and_runs_none() {
        let c = crate::test_util::calls::Script::new();
        c.ok("store json-watch", "");
        let mut l = super::super::tests::scripted(&c, "");
        l.c.item = "ship".into();
        l.c.it = crate::json::parse(r#"{"row":"dotfiles:ship it"}"#).unwrap();
        l.set_row();
        (l.c.plan, l.c.phase) = ("/x/p.md".into(), "6. agent-land".into());
        let out = l.dry_lines().unwrap();
        assert_eq!(
            keys(&out),
            [
                "item-line",
                "head",
                "review",
                "workflow",
                "pin",
                "quarantine",
                "shape",
                "dups",
                "checks",
                "fetch",
                "overlay",
                "protected",
                "validate",
                "red-main",
                "merge",
                "body",
                "proof",
                "live",
                "prs",
                "mirror",
                "split",
                "item",
                "board",
                "plan"
            ]
        );
        assert!(out[14].starts_with("merge: gh pr merge 42 "), "{}", out[14]);
        assert_eq!(out[21], "item: agent-queue set ship pr=42 merged=<sha> partial= beside earlier PRs && gh api repos/<owner>/<repo>/pulls/42/files | agent-queue attribute ship && agent-queue move ship done --status ok");
        assert_eq!(
            out[22],
            "board: notes ptask dotfiles --owner agent done ship it --proof pr:42"
        );
        // the one call is the watch read, which writes nothing
        assert_eq!(c.log(), ["agent-queue store json-watch"]);
        // an item with a plan: says the loose gate, unless the landing is --partial
        l.c.it = crate::json::parse(r#"{"row":"dotfiles:ship it","plan":"/x/p.md"}"#).unwrap();
        let out = l.dry_lines().unwrap();
        assert!(
            out.iter()
                .any(|o| o.starts_with("loose: the rows ship left loose of /x/p.md")),
            "{out:?}"
        );
        l.c.partial = true;
        assert!(!keys(&l.dry_lines().unwrap()).contains(&"loose"));
    }

    /// `--outage` says its gate, worker run and record where the checks wait would run, and runs none of them.
    #[test]
    fn an_outage_dry_run_says_the_worker_run_in_place_of_the_checks_and_runs_it_not() {
        let c = crate::test_util::calls::Script::new();
        c.ok("store json-watch", "");
        let mut l = super::super::tests::scripted(&c, "");
        (l.c.item, l.c.outage) = ("ship".into(), true);
        let out = l.dry_lines().unwrap();
        let at = keys(&out)
            .iter()
            .position(|k| *k == "outage")
            .expect("an outage line");
        assert_eq!(keys(&out)[at - 1..=at + 1], ["checks", "outage", "fetch"]);
        assert!(
            out[at].starts_with("outage: instead of checks: provider-status --json GitHub "),
            "{}",
            out[at]
        );
        assert!(out[at].contains(": fleet-host-run <worker> timeout 1800 agent-land store outage-worker --slug <owner>/<repo> --pr 42 "), "{}", out[at]);
        assert_eq!(c.log(), ["agent-queue store json-watch"]);
    }
}
