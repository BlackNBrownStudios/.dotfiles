//! `agent-land <pr>` from its words to its exit: what it lands and where, the gates and the merge. The record of a
//! merged PR is `super::finish`.

use std::any::Any;
use std::collections::HashMap;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::time::Instant;

use agent_core::forge::remote::{url_host, url_repo};

use super::args::{self, Args};
use super::{outage, place, Gate, Knobs, Land};
use crate::land::gate::ctx::{cut, last, run, Ctx};
use crate::land::gate::{die, fail, handoff, item, review, tree, validate, Stop};
use crate::land::plumb::lastline;
use crate::land::queue::HAND_REMOVED;
use crate::plans;
use crate::queue::planscan::realpath_m;
use fleet_base::signals;

/// The PR as the landing first reads it, the branch name last: it may hold a space.
const PR_FIELDS: &str = "state,baseRefName,url,headRefOid,isCrossRepository,headRefName";
const PR_QUERY: &str = r#".state + " " + .baseRefName + " " + .url + " " + .headRefOid + " " + (.isCrossRepository | tostring) + " " + .headRefName"#;
/// The tier an item whose own cannot be read is held to: the strictest.
const TIER_UNREAD: &str = "3"; // mechanism: fails toward the review
/// pr-merge's exit for a PR the queue read conflicting with its base.
const CONFLICTED: i32 = 3; // mechanism: as queue.rs CONFLICT
/// A signal's exit is this and its number.
const BY_SIGNAL: i32 = 128; // mechanism: the shell's convention
/// `https://github.com/` for each way a remote names GitHub over ssh: a dispatched session has no ssh-agent key, and
/// git asks gh for the token over HTTPS.
const GITHUB_SSH: [&str; 3] = [
    "git@github.com:",
    "ssh://git@github.com/",
    "ssh://git@github.com:22/",
];

/// The variables that set git's config PAIRS after the N a caller set.
pub(super) fn config_env(n: usize, pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let of = |(i, (key, value)): (usize, &(&str, &str))| {
        [
            (format!("GIT_CONFIG_KEY_{i}"), key.to_string()),
            (format!("GIT_CONFIG_VALUE_{i}"), value.to_string()),
        ]
    };
    let count = (
        "GIT_CONFIG_COUNT".to_string(),
        (n + pairs.len()).to_string(),
    );
    (n..).zip(pairs).flat_map(of).chain([count]).collect()
}

/// Set git's config KEY to VALUE for this run and every git it starts, beside what the caller set.
fn git_config(pairs: &[(&str, &str)]) {
    let n = fleet_base::var("GIT_CONFIG_COUNT").parse().unwrap_or(0);
    for (key, value) in config_env(n, pairs) {
        std::env::set_var(key, value);
    }
}

/// The git config a landing on Forgejo repo FJ (empty: GitHub) runs with: GitHub's ssh urls go over https, and no fetch
/// recurses into submodules.
pub(super) fn forge_config(fj: &str) -> Vec<(&'static str, &'static str)> {
    let mut pairs = Vec::new();
    if fj.is_empty() {
        pairs.extend(GITHUB_SSH.map(|from| ("url.https://github.com/.insteadOf", from)));
    }
    pairs.push(("fetch.recurseSubmodules", "false"));
    pairs
}

/// Land ARGV's PR; the exit code. The run's marks (its locks, its trees, a queued merge) are taken off however it ends,
/// a signal included: [`signals::stop_if_caught`] unwinds to here.
pub fn main(argv: &[String]) -> i32 {
    let mut argv = argv.to_vec();
    let args = match Args::read(&mut argv) {
        Ok(a) => a,
        Err(stop) => return Ctx::default().stopped(stop),
    };
    signals::catch(&[signals::SIGHUP, signals::SIGINT, signals::SIGTERM]);
    let mut land = match Land::new(&args, argv) {
        Ok(l) => l,
        Err(why) => {
            eprintln!("agent-land: {why}");
            return 1;
        }
    };
    let ended = catch_unwind(AssertUnwindSafe(|| match land.run(&args) {
        Ok(()) => 0,
        Err(stop) => land.c.stopped(stop),
    }));
    signals::ending();
    land.disarm();
    land.leave();
    ended.unwrap_or_else(by_signal)
}

/// The exit of a run a signal stopped; a panic goes on.
fn by_signal(payload: Box<dyn Any + Send>) -> i32 {
    match payload.downcast::<i32>() {
        Ok(n) => BY_SIGNAL + *n,
        Err(panic) => resume_unwind(panic),
    }
}

impl Land {
    pub(super) fn new(a: &Args, argv: Vec<String>) -> Result<Land, String> {
        let k = Knobs::new();
        let mut c = args::places(a, k.queue_tries)?;
        if !a.dry {
            c.scratch = place::scratch().ok_or_else(|| {
                format!(
                    "no scratch dir in {}, so nothing was landed",
                    crate::var_or("TMPDIR", "/tmp")
                )
            })?;
        }
        Ok(Land::of(c, k, a, argv))
    }

    /// The landing before its first step.
    pub(super) fn of(c: Ctx, k: Knobs, a: &Args, argv: Vec<String>) -> Land {
        Land {
            c,
            k,
            argv,
            t0: Instant::now(),
            admin: a.admin,
            ran_checks: a.ran_checks,
            had_checks: false,
            unlisted: 0,
            dead_seen: None,
            stale_done: false,
            landed_at: Default::default(),
            net: 0,
            policy: None,
            live_said: String::new(),
            before_waits: 0,
            turn_t0: None,
            turn_spent: false,
            outage: outage::Outage::default(),
            handoff_off: false,
            armed: false,
            start_dir: std::env::current_dir().map_or(String::new(), |d| d.display().to_string()),
            clone_dir: String::new(),
            home_dir: String::new(),
            cut_tree: String::new(),
            locked: None,
            code: place::code_sum(),
            sup: a.sup.clone(),
            sup_ref: String::new(),
            repo_from: String::new(),
            implied: String::new(),
            state: String::new(),
            url: String::new(),
            oid: String::new(),
            prior_oid: HashMap::new(),
            canon_seen: HashMap::new(),
            row: None,
            part_row: None,
            def: None,
        }
    }

    fn run(&mut self, a: &Args) -> Gate {
        self.setup(a)?;
        self.read_pr()?;
        self.own()?;
        self.merge_or_record()?;
        self.finish()
    }

    /// The merge, behind its gates and checks; a PR already merged is only recorded, never merged again.
    fn merge_or_record(&mut self) -> Gate {
        if self.state != "MERGED" {
            let pre = self.before_merge();
            self.restart_if_moved(&pre)?;
            pre?;
            return self.merge();
        }
        self.mark_partial()?;
        let recall = self.queue_op("outage-recall", &[]);
        self.outage.line = recall.out.trim_end_matches('\n').into();
        println!("merge: #{} already MERGED, recording it", self.c.pr);
        Ok(())
    }

    /// The gates and checks ahead of the merge, in the factory definition's order: where a rebuilt agent-core can fail a
    /// step the old code runs.
    // gate: none
    fn before_merge(&mut self) -> Gate {
        item::record_open(&self.c, &self.sup_ref);
        let tool = format!("{}/fleet-dispatch", self.c.land_bin);
        let (rc, tier, _) = run(std::process::Command::new(tool).args(["item-tier", &self.c.item]));
        self.c.tier = if rc == 0 { tier } else { TIER_UNREAD.into() };
        self.ordered_gates()?;
        if self.c.outage {
            self.outage_note()?;
        }
        self.c.method = tree::merge_method(&self.c)?;
        Ok(())
    }

    /// Everything read before the PR: the item, the checkout, the forge and the plan. A dry run ends here.
    // gate: none
    fn setup(&mut self, a: &Args) -> Gate {
        if self.c.plan_store.is_empty() {
            return die("the plan store cannot be resolved (planlinks), so no plan could be ticked: nothing was landed");
        }
        let returned = self.find_item(&a.item)?;
        self.find_repo(&a.repo)?;
        self.admin_human()?;
        if !a.dry {
            self.checkout()?;
        }
        if returned {
            self.reopen_returned()?;
        }
        self.c.project = self.c.of("project");
        self.read_definition()?;
        self.on_forge()?;
        self.set_row();
        self.check_plan()?;
        if self.c.of("state") == "done" {
            let item = &self.c.item;
            if self.c.partial {
                // gate: none
                return die(format!(
                    "--partial needs an open item; {item} is already done"
                ));
            }
            if self.failing() {
                // gate: none
                return die(format!("--verdict fail needs an open item; {item} is already done, so there is nothing to send back to the queue"));
            }
        }
        if a.dry {
            return self.dry();
        }
        Ok(())
    }

    /// Every git step below reads this checkout, so a landing starts in one of the PR's repo, or goes to one.
    // gate: none
    pub(super) fn checkout(&mut self) -> Gate {
        let (rc, _, err) =
            run(std::process::Command::new("git").args(["rev-parse", "--show-toplevel"]));
        if rc == 0 {
            if !self.c.repo.is_empty() {
                self.home(None)?;
            }
            return Ok(());
        }
        let why = format!(
            "{} is not a usable git checkout ({}): agent-land reads the checkout for the head, the forge remote and the merge proof",
            fleet_base::var("PWD"),
            lastline(&err)
        );
        if self.c.repo.is_empty() {
            // gate: none
            return die(format!("{why}, and --repo only picks the repo gh reads. Run it from a checkout of the PR repo"));
        }
        if self.home(Some(&why))? {
            return Ok(());
        }
        self.clone(&why)
    }

    /// Which forge the PR is on, and how git and the API reach it.
    // gate: none
    fn on_forge(&mut self) -> Gate {
        self.find_forge()?;
        if self.c.fj.is_empty() {
            std::env::set_var("GIT_TERMINAL_PROMPT", "0");
        }
        git_config(&forge_config(&self.c.fj));
        Ok(())
    }

    /// The checkout's forge (fj-detect) and, on Forgejo, the token its API calls send; a dry run reads none.
    // gate: none
    fn find_forge(&mut self) -> Gate {
        let found = self.c.op("fj-detect", &[], &[]).or_else(die)?;
        if !self.c.fj.is_empty()
            && found.split_once(' ').map(|(_, fj)| fj) != Some(self.c.fj.as_str())
        {
            return die(format!("the item's PR is on {}, but fleet-forge names {found:?} canonical; run from its canonical Forgejo checkout", self.c.fj));
        }
        if let Some((remote, fj)) = found.split_once(' ') {
            (self.c.remote, self.c.fj) = (remote.into(), fj.into());
            let own = fj.split_once('/').map_or("", |(_, r)| r);
            if !self.c.repo.is_empty() && !self.c.repo.eq_ignore_ascii_case(own) {
                let (pr, repo) = (&self.c.pr, &self.c.repo);
                // gate: none
                return die(format!("#{pr} is in {repo} ({}), but this checkout's Forgejo repo is {own}: run from a checkout of {repo}", self.repo_from));
            }
        }
        if !self.c.fj.is_empty() && !self.c.dry {
            // gate: none
            self.c.token = crate::forge::client_for(&self.c.fj, "")
                .or_else(|f| die(f.err))?
                .token;
        }
        Ok(())
    }

    /// `--plan` and `--phase` name one open phase, read before the merge so the tick after it cannot miss.
    // gate: none
    pub(super) fn check_plan(&mut self) -> Gate {
        let c = &mut self.c;
        if c.plan.is_empty() && c.phase.is_empty() {
            return Ok(());
        }
        if c.plan.is_empty() || c.phase.is_empty() {
            // gate: none
            return die("--plan and --phase go together");
        }
        if !std::path::Path::new(&c.plan).is_file() {
            // gate: none
            return die(format!("no plan file: {}", c.plan));
        }
        if let Some((canon, _)) = plans::pointer(&c.plan, &fleet_base::var("HOME")) {
            c.stub = std::mem::replace(&mut c.plan, realpath_m(&canon));
            println!(
                "plan: {} is a pointer stub; its phases are in {}",
                c.stub, c.plan
            );
        }
        let pr = format!("#{}", c.pr);
        let r = c.aq(&["plan-tick", &c.plan, &pr, "--phase", &c.phase, "--dry-run"]);
        if r.rc != 0 {
            // gate: none
            return die(format!(
                "plan: {}",
                format!("{}{}", r.out, r.err).trim_end()
            ));
        }
        Ok(())
    }

    /// The PR's state, base and head, with the checkout put on that head and held.
    // gate: none
    fn read_pr(&mut self) -> Gate {
        let api = self.api();
        let read = self
            .c
            .view(PR_FIELDS, PR_QUERY)
            .or_else(|e| fail("fetch", format!("{api} pr view {}: {e}", self.c.pr)))?;
        let mut words = read.splitn(6, ' ').map(str::to_string);
        let mut next = || words.next().unwrap_or_default();
        self.state = next();
        self.c.base = next();
        self.url = next();
        self.c.head = next();
        self.c.cross = next() == "true";
        self.c.head_ref = next();
        self.head_wt()?;
        self.hold();
        if self.c.pr_ref.is_empty() {
            self.c.pr_ref = pr_ref(&self.url).unwrap_or_else(|| self.c.pr.clone());
        }
        Ok(())
    }

    /// The PR is this item's, and what it is to an item that already records PRs. From own_item on, a run that ends with
    /// it unmerged disarms its auto-merge.
    // gate: none
    fn own(&mut self) -> Gate {
        self.canon_item_refs();
        self.own_repo()?;
        if !self.sup.is_empty() {
            self.supersedes_mine()?;
        }
        self.own_item()?;
        self.armed = true;
        let merged = self.state == "MERGED";
        if !self.c.verdict.is_empty() {
            if merged {
                // gate: none
                return die(format!(
                    "#{} is merged already, so --verdict has nothing to gate",
                    self.c.pr
                ));
            }
            self.own_head()?;
            review::verdict(&mut self.c, self.k.queue_poll)?;
            self.item_again()?;
        }
        self.c.done_as = self.item_pr_gate()?;
        if self.c.done_as.is_empty() {
            self.settle_prior()?;
            self.owned_gates()?;
        }
        if merged {
            self.own_merged()?;
        } else if self.c.verdict.is_empty() {
            self.own_head()?;
        }
        self.c.landed = merged;
        self.stamp_item()?;
        self.link_task_row()
    }

    // gate: none
    fn merge(&mut self) -> Gate {
        // The queue wait is one op, so wait_handoff cannot run on its polls: the op exits 6 at --handoff, still queued.
        // A refused handoff is tried once, so the second run has no --handoff: queued already, it waits for the merge, a
        // removal or the cap, reading its entry from the first run's --since. A --partial landing waits on: handed off,
        // its PR would merge with partial: unset (mark_partial), and reap would close the item (ar-11411).
        let since = (fleet_base::clock::now_f64() as i64).to_string();
        let r = loop {
            let handoff = (!self.c.partial && self.handoff_armed())
                .then(|| self.waited())
                .transpose()?
                .map(|w| (self.k.handoff_after as i64 - w as i64).to_string());
            let r = self.merge_op(&since, handoff.as_deref());
            if r.rc != super::handoff::HANDED_OFF {
                break r;
            }
            self.wait_handoff("merge queue entry")?;
            self.handoff_off = true; // tried once: the next run waits on
        };
        match r.rc {
            0 => {}
            CONFLICTED => {
                let why = match super::base::paths_in(&self.base_conflicts()) {
                    paths if paths.is_empty() => last(&r),
                    paths => format!("{}; with {} it conflicts{paths}", last(&r), self.c.onto()),
                };
                return handoff::conflicted(&self.c, &why);
            }
            HAND_REMOVED => return handoff::hand_removed(&self.c, &last(&r)),
            _ => return handoff::failed(&self.c, &last(&r)),
        }
        self.mark_partial()?;
        match self.c.view("state", ".state") {
            Ok(s) if s == "MERGED" => {}
            Ok(s) => {
                return handoff::failed(&self.c, &format!("#{} reads {s}, not MERGED", self.c.pr))
            }
            Err(e) => return handoff::failed(&self.c, &format!("{} pr view: {e}", self.api())),
        }
        self.c.landed = true;
        println!("merge: #{} MERGED at {}", self.c.pr, cut(&self.c.head));
        self.rerun_if_moved()
    }

    /// The protected-file gate: when it asks or holds the PR, its auto-merge comes off and its queue entry out now,
    /// whoever set them (an earlier run, a push GitHub queued), so nothing merges it before the human's yes (ar-11521).
    pub(super) fn protected_gate(&mut self) -> Gate {
        let r = validate::protected(&self.c);
        if matches!(&r, Err(Stop::Fail(step, _)) if *step == "protected") {
            self.unarm();
        }
        r
    }

    fn unarm(&mut self) {
        if self.c.pr_ref.is_empty() || !self.may_queue() {
            return;
        }
        // Out of the queue first: pr-disarm leaves a queued PR alone.
        if !self.dequeue() {
            eprintln!(
                "agent-land: #{} may still be in the merge queue (ar-11521)",
                self.c.pr
            );
        }
        let r = self.queue_op("pr-disarm", &[]);
        print!("{}", r.out);
    }

    /// One `pr-merge` op: the enqueue (or the direct merge) and the queue's wait, handed off at HANDOFF seconds.
    fn merge_op(&mut self, since: &str, handoff: Option<&str>) -> crate::kept::Ran {
        let queue = self.queue_base();
        let (c, k) = (&self.c, &self.k);
        let (wait, poll, tries) = (
            k.wait_timeout.to_string(),
            k.queue_poll.to_string(),
            k.queue_tries.to_string(),
        );
        let busy = fleet_base::EX_TEMPFAIL.to_string();
        let mut flags = vec![
            "--base", &c.base, "--method", &c.method, "--wait", &wait, "--poll", &poll,
        ];
        flags.extend([
            "--item", &c.item, "--busy", &busy, "--tries", &tries, "--since", since,
        ]);
        flags.extend(
            [
                ("--queue", queue),
                ("--cross", c.cross),
                ("--admin", self.admin),
            ]
            .iter()
            .filter(|(_, on)| *on)
            .map(|(f, _)| *f),
        );
        if let Some(at) = handoff {
            flags.extend(["--handoff", at]);
        }
        c.op_live("pr-merge", &flags, &[&c.head])
    }

    /// A run that ends with its PR unmerged takes the auto-merge off, so GitHub never merges a later push no run gated.
    fn disarm(&mut self) {
        if !self.armed || self.c.landed || self.c.pr_ref.is_empty() || !self.may_queue() {
            return;
        }
        let r = self.queue_op("pr-disarm", &[]);
        print!("{}", r.out);
    }
}

/// `O/R#N` of a PR's URL on either forge.
fn pr_ref(url: &str) -> Option<String> {
    let (repo_url, n) = url.rsplit_once('/')?;
    let base = repo_url
        .strip_suffix("/pull")
        .or_else(|| repo_url.strip_suffix("/pulls"))?;
    let repo = url_repo(base);
    let numbered = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (numbered && !url_host(url).is_empty() && repo.split('/').count() == 2)
        .then(|| format!("{repo}#{n}"))
}

#[cfg(test)]
mod outage_tests;
#[cfg(test)]
mod queue_handoff;
#[cfg(test)]
mod queued;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adopted_prs_host_must_match_the_canonical_forge_before_any_pr_read() {
        let s = fleet_base::test_util::calls::Script::new();
        let mut l = super::super::tests::scripted(&s, "");
        l.c.dry = true;
        l.c.repo = "o/r".into();
        l.c.fj = "forgejo.example/o/r".into();
        s.ok("fj-detect", "")
            .ok("fj-detect", "origin other.example/o/r")
            .ok("fj-detect", "forgejo forgejo.example/o/r");
        assert!(super::super::tests::refused(l.find_forge()).contains("canonical"));
        assert!(super::super::tests::refused(l.find_forge()).contains("canonical"));
        assert_eq!(l.find_forge(), Ok(()));
        assert_eq!(l.c.fj, "forgejo.example/o/r");
        assert!(
            s.log().iter().all(|c| c.contains("fj-detect")),
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn a_pr_url_names_its_repo_on_either_forge() {
        assert_eq!(
            pr_ref("https://github.com/o/r/pull/12").as_deref(),
            Some("o/r#12")
        );
        assert_eq!(
            pr_ref("https://git.example.dev/o/.r/pulls/3").as_deref(),
            Some("o/.r#3")
        );
        for url in [
            "",
            "https://github.com/o/r",
            "https://github.com/o/r/issues/3",
            "https://github.com/o/r/pull/x",
        ] {
            assert_eq!(pr_ref(url), None, "{url}");
        }
    }

    #[test]
    fn git_config_is_set_after_what_the_caller_set() {
        let env = config_env(1, &[("a.b", "x"), ("c.d", "y")]);
        let of = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(of("GIT_CONFIG_KEY_0"), None);
        assert_eq!(of("GIT_CONFIG_KEY_1"), Some("a.b"));
        assert_eq!(of("GIT_CONFIG_VALUE_2"), Some("y"));
        assert_eq!(of("GIT_CONFIG_COUNT"), Some("3"));
    }

    /// ar-7581: a Forgejo landing keeps its ssh remote, and only a GitHub one sends
    /// git@github.com over https. Both stop fetches recursing into submodules.
    #[test]
    fn only_a_github_landing_rewrites_ssh_urls_to_https() {
        assert_eq!(
            forge_config("forgejo.example/o/r"),
            [("fetch.recurseSubmodules", "false")]
        );
        let gh = forge_config("");
        let over: Vec<&str> = gh
            .iter()
            .filter(|(k, _)| *k == "url.https://github.com/.insteadOf")
            .map(|(_, v)| *v)
            .collect();
        assert_eq!(over, GITHUB_SSH);
        assert_eq!(gh.last(), Some(&("fetch.recurseSubmodules", "false")));
    }

    /// A Forgejo dry run names the forge and reads no token: no rbw, no API call, only fj-detect.
    #[test]
    fn a_forgejo_dry_run_finds_its_forge_and_reads_no_token() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("fj-detect", "origin forgejo.example/o/r\n");
        let mut l = super::super::tests::scripted(&s, "");
        l.c.dry = true;
        assert_eq!(l.find_forge(), Ok(()));
        assert_eq!(
            (l.c.remote.as_str(), l.c.fj.as_str()),
            ("origin", "forgejo.example/o/r")
        );
        assert_eq!(l.c.token, "");
        assert_eq!(s.log().len(), 1, "{:?}", s.log());
    }

    /// A Forgejo-canonical checkout with no remote on a listed host (fj-detect's refusal, agent-core
    /// `a_marked_checkout_with_no_remote_on_a_listed_host_is_unlisted_never_github`) stops the landing at exit 2 with
    /// its reason, before any GitHub read.
    #[test]
    fn a_refused_forge_detect_stops_the_landing_with_its_reason() {
        let s = fleet_base::test_util::calls::Script::new();
        let why = "/hc is Forgejo-canonical, but none of its remotes is on a host SO_FORGEJO_HOSTS lists (elsewhere.example): add the Forgejo remote, or list its host in nightly-measure.conf";
        s.on("fj-detect", 1, &format!("{why}\n"), "");
        let mut l = super::super::tests::scripted(&s, "");
        assert_eq!(l.find_forge(), Err(Stop::Die(why.into())));
        assert_eq!(l.c.fj, "");
        assert_eq!(s.log().len(), 1, "{:?}", s.log());
    }

    #[test]
    fn a_signal_ends_the_run_with_its_number() {
        assert_eq!(by_signal(Box::new(signals::SIGTERM)), 143);
    }

    #[test]
    fn a_pr_already_merged_is_recorded_with_no_gate_check_or_second_merge() {
        let c = fleet_base::test_util::calls::Script::new();
        c.ok("outage-recall", "");
        let mut l = super::super::tests::scripted(&c, "");
        l.c.item = "ship".into();
        l.state = "MERGED".into();
        assert_eq!(l.merge_or_record(), Ok(()));
        let log = c.log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].contains("outage-recall"), "{log:?}");
    }
}
