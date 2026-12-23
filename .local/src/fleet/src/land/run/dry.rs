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
        self.canon_item_refs(&repo);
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
            ("ovrepo", overlay::repo()),
            ("ovflow", overlay::WORKFLOW.into()),
            ("ovpriv", overlay::private(c)),
            ("ovfetch", overlay::fetch_timeout()),
            ("share", c.review_share.clone()),
            ("queuepoll", k.queue_poll.to_string()),
            ("redwait", k.red_main_wait.to_string()),
            ("tempfail", crate::EX_TEMPFAIL.to_string()),
            ("method", c.method.clone()),
            ("admin", ["", " --admin"][usize::from(self.admin)].into()),
            ("mtries", MIRROR_TRIES.to_string()),
            ("mpoll", MIRROR_POLL.to_string()),
            ("store", c.plan_store.clone()),
            ("phase", c.phase.clone()),
            ("plan", c.plan.clone()),
        ])
    }

    /// The whole dry run: nothing is touched, and it ends the run.
    pub(super) fn dry(&mut self) -> Gate {
        let item = &self.c.item;
        if self.failing() {
            println!("verdict: gh api repos/<owner>/<repo>/statuses/<head> -X POST -f state=failure ..., then agent-queue move {item} queued with the findings; nothing merges, and no plan, split or one-PR-per-repo gate runs");
            return Err(Stop::Exit(0));
        }
        let repo = self.dry_repo()?;
        let mut values = self.dry_values();
        let (c, on_gh, whole) = (&self.c, self.c.fj.is_empty(), !self.c.partial);
        let say = |keys: &[(&str, bool)], values: &HashMap<&str, String>| {
            for (key, _) in keys.iter().filter(|(_, on)| *on) {
                println!("{}", line(key, values));
            }
        };
        say(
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
            println!("{}", outage::plan(&c.pr));
        }
        say(
            &[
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
            ]
            .map(|k| (k, true)),
            &values,
        );
        // The repo is known only from --repo or the item's PR (a dry run reads no remote for it): unknown, the line says
        // when the step runs.
        let named = if c.repo.is_empty() { &repo } else { &c.repo };
        let mirror = match named.as_str() {
            "" => Some(
                "<the forgejo_mirror the project map names for <owner>/<repo>; none, no step>"
                    .into(),
            ),
            named => pr::mirror_of(named),
        };
        say(
            &[("mirror", on_gh && mirror.is_some())],
            &HashMap::from([("mirror", mirror.unwrap_or_default())])
                .into_iter()
                .chain(values.clone())
                .collect(),
        );
        say(
            &[
                ("item-part", !whole),
                ("board-part", !whole),
                ("split", whole),
            ],
            &values,
        );
        if whole {
            self.dry_whole(&mut values);
        }
        self.dry_plan(&mut values);
        Err(Stop::Exit(0))
    }

    /// The record of a landing that closes its item.
    fn dry_whole(&self, values: &mut HashMap<&'static str, String>) {
        let watch = crate::queue::TOOL
            .call(&["store", "json-watch"])
            .stdin(&self.c.it.to_json())
            .run();
        let watch = watch.out.trim().to_string();
        if !watch.is_empty() {
            values.insert("watch", watch);
            println!("{}", line("watch", values));
        }
        println!("{}", line("item", values));
        if let Some(words) = self.board_cmd() {
            values.insert("board", words.join(" "));
            println!("{}", line("board", values));
        }
    }

    fn dry_plan(&self, values: &mut HashMap<&'static str, String>) {
        if !self.c.plan.is_empty() {
            println!("{}", line("plan", values));
        }
        for (plan, n) in &self.land_phases {
            println!("plan: tick phase {n} of {plan}, the item's (landed_phases), when still open");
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
                println!("{}", line(key, values));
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
}
