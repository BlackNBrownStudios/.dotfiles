//! What a landing is asked: its words, and the queue item it lands. Each refusal here is exit 2 with nothing touched.

use super::{Gate, Land};
use crate::land::gate::ctx::Ctx;
use crate::land::gate::{die, Stop};
use agent_core::digits;
use fleet_base::json;
use fleet_store::queue::planscan::realpath_m;

const USAGE: &str = include_str!("../usage.txt");

/// The words, read.
#[derive(Default)]
pub(super) struct Args {
    pub pr: String,
    pub sup: String,
    pub repo: String,
    pub plan: String,
    pub phase: String,
    pub item: String,
    /// `--head`: the commit the human approved, the only head this landing merges (ar-12395).
    pub head: String,
    pub partial: bool,
    pub merge_commit: bool,
    pub admin: bool,
    pub outage: bool,
    pub ran_checks: bool,
    /// Wait for the PR's checks and stop there.
    pub checks_only: bool,
    pub verdict: String,
    pub note: String,
    pub body_only: bool,
    pub dry: bool,
}

/// `<owner>/<repo>`: one slash, no `#`, no space.
fn slug(s: &str) -> bool {
    let bad = |p: &str| p.is_empty() || p.contains(|c: char| c == '/' || c.is_whitespace());
    s.split_once('/')
        .is_some_and(|(o, r)| !bad(o) && !bad(r) && !r.contains('#'))
}

impl Args {
    /// ARGV read, with a relative `--plan` made absolute in it too: it names a file from this cwd, which the landing
    /// leaves, and the handoff's re-run repeats these words from the PR's checkout.
    // gate: none
    pub fn read(argv: &mut [String]) -> Gate<Args> {
        let mut a = Args::default();
        let mut i = 0;
        while i < argv.len() {
            let word = argv[i].clone();
            let into = match word.as_str() {
                "--plan" => Some((&mut a.plan, "a value")),
                "--phase" => Some((&mut a.phase, "a value")),
                "--item" => Some((&mut a.item, "a value")),
                "--repo" => Some((&mut a.repo, "a value")),
                "--supersedes" => Some((&mut a.sup, "a value")),
                "--verdict" => Some((&mut a.verdict, "pass or fail")),
                "--note" => Some((&mut a.note, "a value")),
                "--head" => Some((&mut a.head, "a commit")),
                _ => None,
            };
            if let Some((slot, needs)) = into {
                i += 1;
                let Some(v) = argv.get_mut(i).filter(|v| !v.is_empty()) else {
                    // gate: none
                    return die(format!("{word} needs {needs}"));
                };
                if word == "--plan" {
                    *v = realpath_m(v);
                }
                slot.clone_from(v);
            } else {
                a.flag(&word)?;
            }
            i += 1;
        }
        a.check()?;
        Ok(a)
    }

    // gate: none
    fn flag(&mut self, word: &str) -> Gate {
        match word {
            "--project" | "--title" => return die(format!("{word} is gone: the queue item is the record; agent-queue add --running --project <p> \"<task>\", then --item <slug>")),
            "--partial" => self.partial = true,
            "--merge-commit" => self.merge_commit = true,
            "--admin" => self.admin = true,
            "--outage" => (self.outage, self.admin) = (true, true),
            "--ran-checks" => self.ran_checks = true,
            "--checks-only" => self.checks_only = true,
            "--body-only" => self.body_only = true,
            "--dry-run" => self.dry = true,
            "-h" | "--help" => {
                eprint!("{USAGE}");
                return Err(Stop::Exit(2));
            }
            // gate: none
            w if w.starts_with('-') => return die(format!("unknown flag: {w}")),
            // gate: none
            _ if !self.pr.is_empty() => return die("one PR only"),
            pr => self.pr = pr.to_string(),
        }
        Ok(())
    }

    // gate: none
    fn check(&mut self) -> Gate {
        let phased = !self.plan.is_empty() || !self.phase.is_empty();
        let lands = phased
            || [&self.sup, &self.verdict].iter().any(|v| !v.is_empty())
            || [
                self.partial,
                self.merge_commit,
                self.admin,
                self.ran_checks,
                self.dry,
            ]
            .contains(&true);
        let rules = [
            (!self.checks_only || !lands, "--checks-only lands nothing: it takes only --repo and --item".to_string()),
            (digits(&self.pr), "a PR number is required (try --help)".to_string()),
            (
                self.sup.is_empty() || digits(&self.sup) && self.sup != self.pr,
                format!("--supersedes takes the number of the closed PR #{} replaced, in its repo, not {}", self.pr, self.sup),
            ),
            (self.repo.is_empty() || slug(&self.repo), format!("--repo takes <owner>/<repo>, not {}", self.repo)),
            (!self.partial || !phased, "--partial cannot finish a plan phase; pass --plan and --phase on the final landing".into()),
            (
                self.verdict.is_empty() || ["pass", "fail"].contains(&self.verdict.as_str()) && !self.note.is_empty(),
                "--verdict takes pass or fail, with --note \"<what you checked, or the findings>\"".into(),
            ),
            (self.note.is_empty() || !self.verdict.is_empty(), "--note goes with --verdict".into()),
            (
                self.head.is_empty() || self.head.len() >= 7 && self.head.bytes().all(|b| b.is_ascii_hexdigit()),
                format!("--head takes a commit's hex, 7 digits or more, not {}", self.head),
            ),
            (!self.body_only || self.failing(), "--body-only goes with --verdict fail".into()),
            (
                !self.outage || self.verdict.is_empty(),
                "--outage merges past the gate from the human's session; a validate item's --verdict waits for the checks".into(),
            ),
        ];
        if let Some((_, why)) = rules.into_iter().find(|(ok, _)| !ok) {
            // gate: none
            return die(why);
        }
        // A fail verdict lands nothing, so a phase has nothing to protect on it.
        if self.failing() && phased {
            eprintln!(
                "verdict: --plan and --phase are ignored on a fail verdict, which lands nothing"
            );
            (self.plan, self.phase) = Default::default();
        }
        Ok(())
    }

    pub fn failing(&self) -> bool {
        self.verdict == "fail"
    }
}

impl Land {
    /// The item this landing records: `--item`, else the session's own. Read before the merge, so a wrong slug cannot
    /// leave a merged PR unrecorded. True when it was returned to its board row behind an ask: unfinished work, which
    /// the landing reopens (ar-8222).
    // gate: none
    pub(super) fn find_item(&mut self, named: &str) -> Gate<bool> {
        self.c.item = named.to_string();
        if named.is_empty() {
            self.c.item = fleet_base::var("AGENT_QUEUE_ITEM");
            self.implied = "$AGENT_QUEUE_ITEM".into();
        }
        if self.c.item.is_empty() {
            let mine = self.c.aq(&["mine"]);
            match mine.rc {
                // gate: none
                fleet_base::EX_TEMPFAIL => return die("the queue is locked by another writer: re-run (agent-queue mine)"),
                // gate: none
                2 => return die("more than one queue item records this session: pass --item <slug> (agent-queue mine)"),
                _ => self.c.item = mine.out.trim().to_string(),
            }
            self.implied = "agent-queue mine".into();
        }
        self.c.implied = !self.implied.is_empty();
        let item = self.c.item.clone();
        if item.is_empty() {
            // gate: none
            return die("no queue item for this session: agent-queue add --running --project <p> \"<type(area): title>\" (or claim one), then re-run");
        }
        // gate: none
        self.c.it = self.read_item().or_else(die)?;
        // A landed item takes more PRs: its `pr:` holds one <owner>/<repo>#<N> for each repo and `merged:` their merge
        // commits in step, so a task split across repos lands each on its one item.
        let c = &self.c;
        match (
            c.of("state").as_str(),
            c.of("outcome").as_str(),
            c.of("end_reason").as_str(),
        ) {
            ("running" | "review" | "queued", ..) | ("done", "landed", _) => Ok(false),
            ("done", _, "returned") => Ok(true),
            // gate: none
            (state, ..) => die(format!(
                "queue item {item} is {state} {}, not open",
                c.of("status")
            )),
        }
    }

    /// With no `--repo`, the item's own `pr:<owner>/<repo>#<pr>` names it: the bare number would be read against this
    /// checkout's repo, whatever repo the item's PR is in.
    // gate: none
    pub(super) fn find_repo(&mut self, named: &str) -> Gate {
        self.c.repo = named.to_string();
        if !named.is_empty() {
            self.repo_from = "--repo".into();
        }
        let tail = format!("#{}", self.c.pr);
        let refs = self.c.of("pr");
        let mut hits: Vec<&str> = refs
            .split(' ')
            .filter_map(|r| r.strip_suffix(&tail))
            .filter(|r| slug(r) || r.split_once('/').is_some_and(|(_, bare)| slug(bare)))
            .filter(|r| {
                named.is_empty()
                    || r.split_once('/')
                        .is_some_and(|(_, bare)| bare.eq_ignore_ascii_case(named))
            })
            .collect();
        hits.sort_by_key(|r| r.to_lowercase());
        hits.dedup_by_key(|r| r.to_lowercase());
        match hits[..] {
            [] => {}
            [one] => {
                self.c.repo = one.to_string();
                if !slug(one) {
                    let (_, bare) = one
                        .split_once('/')
                        .expect("the filter above kept refs with a /");
                    self.c.fj = one.to_string();
                    self.c.pr_ref = format!("{one}{tail}");
                    self.c.repo = bare.to_string();
                }
                self.repo_from = "the item's pr:".into();
            }
            // gate: none
            _ => {
                return die(format!(
                    "queue item {} records {tail} in {}: pass --repo <owner>/<repo>",
                    self.c.item,
                    hits.join(" ")
                ))
            }
        }
        Ok(())
    }

    /// `--admin` and `--outage` are the human's. The caller is what the process tree derives, whatever its environment
    /// claims, and the item's own origin is a second fact: an item dispatch or an ask started, resumed or not (`resume`),
    /// never skips a review. A dispatched session refused for want of one found `--admin` in the help and merged a
    /// client's PR (ar-6083).
    pub(super) fn admin_human(&self) -> Gate {
        if !self.admin {
            return Ok(());
        }
        let origin = self.c.of("origin");
        let caller = fleet_store::store::caller::Caller::load();
        match not_human(self.c.outage, &self.c.item, &origin, &caller) {
            None => Ok(()),
            // gate: al-admin-human
            Some(why) => die(why),
        }
    }

    /// Put an item returned to its board row back to running, its row started again, and claim it for this session, so
    /// reap reads it live while the checks run. Past the caller and checkout refusals, which leave it as it was. A
    /// reopen that could not start the row leaves the item running: a line, not a stop, since the landing closes it.
    // gate: none
    pub(super) fn reopen_returned(&mut self) -> Gate {
        let (item, pr) = (self.c.item.clone(), self.c.pr.clone());
        if self.c.dry {
            println!("item: {item} was returned to its board row; a landing reopens it (agent-queue reopen {item})");
            // The preview reads on as past a reopened item.
            let kept = self.c.it.entries().iter().filter(|(k, _)| {
                !["status", "end_reason", "outcome", "state"].contains(&k.as_str())
            });
            let mut it: Vec<_> = kept.cloned().collect();
            it.push(("state".into(), json::Value::Str("running".into())));
            self.c.it = json::Value::Obj(it);
            return Ok(());
        }
        let why =
            format!("agent-land #{pr} lands it: the session that returned it ended on its ask");
        if let Err(e) = self.c.aq_do(&["reopen", &item, "--why", &why]) {
            if self
                .c
                .show(&item)
                .is_none_or(|it| it.str_at("state") != "running")
            {
                // gate: none
                return die(format!("queue item {item} was returned to its board row and could not be reopened, so nothing merged: {e}"));
            }
            eprintln!("item: {item} reopened, but: {e}");
        }
        println!("item: reopened {item}, returned to its board row, to land #{pr} under it");
        if !fleet_base::var("CLAUDE_CODE_SESSION_ID").is_empty()
            && self.c.aq(&["claim", &item]).rc != 0
        {
            eprintln!("item: could not record this session on {item} (agent-queue claim)");
        }
        let Some(it) = self.c.show(&item) else {
            // gate: none
            return die(format!(
                "queue item {item} was reopened but could not be read again: re-run"
            ));
        };
        self.c.it = it;
        Ok(())
    }
}

/// The landing's fixed facts: where its tools, its plans and the two dotfiles repos are.
pub(super) fn places(a: &Args, tries: u32) -> Result<Ctx, String> {
    let bin = fleet_base::checkout::local()?
        .join("bin")
        .display()
        .to_string();
    let home = fleet_base::var("HOME");
    let stowed = [
        format!("{home}/.dotfiles"),
        format!("{home}/.dotfiles-private"),
    ];
    Ok(Ctx {
        pr: a.pr.clone(),
        remote: "origin".into(),
        verdict: a.verdict.clone(),
        vnote: a.note.clone(),
        body_only: a.body_only,
        plan: a.plan.clone(),
        phase: a.phase.clone(),
        method: (if a.merge_commit {
            "--merge"
        } else {
            "--squash"
        })
        .into(),
        partial: a.partial,
        approved_head: a.head.to_lowercase(),
        dry: a.dry,
        outage: a.outage,
        checks_only: a.checks_only,
        hold_bin: format!("{bin}/agent-hold"),
        land_bin: bin,
        plan_store: fleet_store::planlinks::store(),
        pub_dir: fleet_base::var_or("DOTFILES", &stowed[0]),
        priv_dir: fleet_base::var_or("DOTFILES_PRIVATE", &stowed[1]),
        stowed,
        review: crate::pr_ci::Settings::from_env()
            .review
            .unwrap_or_default(),
        tries,
        ..Ctx::default()
    })
}

/// Why `--admin` (or `--outage`, OUTAGE) is refused to CALLER on ITEM of ORIGIN; None for the human's own session.
pub(in crate::land) fn not_human(
    outage: bool,
    item: &str,
    origin: &str,
    caller: &fleet_store::store::caller::Caller,
) -> Option<String> {
    if caller.human() && ["", "hand"].contains(&origin) {
        return None;
    }
    Some(format!(
        "{} is the human's: queue item {item}{}, caller kind {}; only a session the human opened may skip a review, so nothing merged. A PR waiting on a required review waits for the human: agent-ask post, then stop",
        if outage { "--outage" } else { "--admin" },
        crate::land::gate::ctx::opt(" is origin ", origin),
        caller.kind
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adopted_pr_names_its_forge_even_with_an_explicit_repo() {
        for named in ["", "o/r"] {
            let mut l = super::super::tests::landing();
            l.c.it = json::parse(r#"{"pr":"forgejo.example/o/r#42"}"#).unwrap();
            assert_eq!(l.find_repo(named), Ok(()));
            assert_eq!(l.c.repo, "o/r");
            assert_eq!(l.c.fj, "forgejo.example/o/r");
            assert_eq!(l.c.pr_ref, "forgejo.example/o/r#42");
            assert_eq!(l.c.nwo(), Some("o/r"));
        }
    }

    fn read(words: &[&str]) -> Gate<Args> {
        Args::read(&mut fleet_base::call::strs(words))
    }

    fn stop_of(words: &[&str]) -> String {
        match read(words) {
            Err(Stop::Die(why)) => why,
            Err(s) => format!("{s:?}"),
            Ok(_) => "read".into(),
        }
    }

    #[test]
    fn the_words_are_read_and_a_plan_made_absolute() {
        let mut argv =
            fleet_base::call::strs(&["42", "--plan", "/a/../b.md", "--phase", "P1", "--admin"]);
        let a = Args::read(&mut argv).ok().unwrap();
        assert_eq!(
            (a.pr.as_str(), a.plan.as_str(), a.phase.as_str(), a.admin),
            ("42", "/b.md", "P1", true)
        );
        assert_eq!(argv[2], "/b.md");
        assert!(read(&["42", "--outage"]).is_ok_and(|a| a.admin && a.outage));
        assert!(read(&["42", "--head", "0123ABC"]).is_ok_and(|a| a.head == "0123ABC"));
    }

    #[test]
    fn a_fail_verdict_drops_the_phase() {
        let a = read(&[
            "42",
            "--verdict",
            "fail",
            "--note",
            "x",
            "--plan",
            "/p.md",
            "--phase",
            "P1",
        ])
        .ok()
        .unwrap();
        assert!(a.failing() && a.plan.is_empty() && a.phase.is_empty());
    }

    #[test]
    fn a_wrong_word_stops_the_parse() {
        for (words, why) in [
            (&["x"][..], "a PR number is required (try --help)"),
            (&["1", "2"], "one PR only"),
            (&["1", "--nope"], "unknown flag: --nope"),
            (&["1", "--item"], "--item needs a value"),
            (&["1", "--verdict"], "--verdict needs pass or fail"),
            (&["1", "--note", "x"], "--note goes with --verdict"),
            (
                &["1", "--repo", "a/b/c"],
                "--repo takes <owner>/<repo>, not a/b/c",
            ),
            (
                &["1", "--body-only"],
                "--body-only goes with --verdict fail",
            ),
            (
                &["1", "--head", "xyz1234"],
                "--head takes a commit's hex, 7 digits or more, not xyz1234",
            ),
            (
                &["1", "--head", "abc"],
                "--head takes a commit's hex, 7 digits or more, not abc",
            ),
        ] {
            assert_eq!(stop_of(words), why);
        }
        assert!(stop_of(&["1", "--supersedes", "1"]).starts_with("--supersedes takes the number"));
        assert_eq!(stop_of(&["--help"]), "Exit(2)");
    }

    #[test]
    fn a_checks_only_wait_takes_no_word_of_a_landing() {
        assert!(
            read(&["42", "--checks-only", "--item", "x", "--repo", "o/r"])
                .is_ok_and(|a| a.checks_only)
        );
        for words in [
            &["--partial"][..],
            &["--admin"],
            &["--outage"],
            &["--ran-checks"],
            &["--merge-commit"],
            &["--dry-run"],
            &["--supersedes", "7"],
            &["--verdict", "pass", "--note", "n"],
            &["--plan", "/p.md", "--phase", "P1"],
        ] {
            let all = [&["42", "--checks-only"], words].concat();
            assert!(
                stop_of(&all).starts_with("--checks-only lands nothing"),
                "{words:?}"
            );
        }
    }

    /// --outage merges past the gate, so a validate item's verdict, which waits for the checks, never takes it.
    #[test]
    fn an_outage_land_takes_no_verdict() {
        let words = ["42", "--outage", "--verdict", "pass", "--note", "n"];
        assert!(stop_of(&words).starts_with("--outage merges past the gate"));
    }

    /// Only a session the human opened by hand may skip the gate: a dispatched item, resumed or not, or any caller that
    /// is not the human, is refused, naming what it was. admin_human checks it at setup, before the checkout or a PR read.
    #[test]
    fn admin_and_outage_are_the_humans_alone() {
        let human = fleet_store::store::caller::Caller::parse(r#"{"kind":"human"}"#);
        let agent = fleet_store::store::caller::Caller::parse(r#"{"kind":"agent"}"#);
        for origin in ["", "hand"] {
            assert_eq!(not_human(true, "it", origin, &human), None, "{origin}");
        }
        assert!(not_human(true, "it", "resume", &human).is_some());
        assert_eq!(
            not_human(true, "it", "dispatch", &human).as_deref(),
            Some("--outage is the human's: queue item it is origin dispatch, caller kind human; only a session the human opened may skip a review, so nothing merged. A PR waiting on a required review waits for the human: agent-ask post, then stop")
        );
        let why = not_human(false, "it", "", &agent).unwrap();
        assert!(
            why.starts_with("--admin is the human's: queue item it, caller kind agent;"),
            "{why}"
        );
    }

    /// The refusal reads only who the caller is: no status page, no worker, no PR, no merge (setup runs it before the
    /// checkout). The caller reads human, so the item's origin alone refuses it.
    #[test]
    fn a_dispatched_outage_land_is_refused_before_any_call() {
        let s = fleet_base::test_util::calls::Script::new();
        let mut l = super::super::tests::scripted(&s, "");
        s.ok("agent-panel caller --json", r#"{"kind":"human"}"#);
        let before = s.log().len() + 1;
        (l.admin, l.c.outage) = (true, true);
        l.c.item = "it".into();
        l.c.it = fleet_base::json::parse(r#"{"origin":"dispatch"}"#).unwrap();
        let why = match l.admin_human() {
            Err(crate::land::gate::Stop::Die(why)) => why,
            other => panic!("{other:?}"),
        };
        assert!(
            why.starts_with("--outage is the human's: queue item it is origin dispatch"),
            "{why}"
        );
        assert_eq!(s.log().len(), before, "{:?}", s.log());
    }
}
