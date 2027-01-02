//! One version's cut: the tag read, the commit to cut at, the dispatch and the wait on its run, the
//! owner-tagged project's ship and prepare rows, and the promotion of a cut that reached beta.

use super::forge::{budget_secs, fj, gh, RAW};
use super::{json, run, say, step_timeout, trim, Cut, Opt};
use super::{
    CUT_HEADROOM, CUT_QUEUED_PASSES, CUT_RESENDS, CUT_WAIT_FACTOR, OWNER_BRANCH, QUEUE_FLOOR,
};
use crate::ask::answer::key_value;
use crate::release_state::tags::sort_v;
use crate::sms::read::last_line;
use agent_core::md::RELEASE_PREPARE;
use fleet_base::text::prefix;
use std::cmp::Ordering;
use std::process::Command;

/// How many characters of a sha the log lines name a commit by.
const SHA_LEN: usize = 10; // mechanism: the log lines' sha width, which tests read back

/// The agent row that asks for a release PR from BR: its title and its brief's `goal:` and `check:`.
/// The agent board refuses a title that is not `type(area): title` and parks a row with no brief
/// (notes-cli docs/board.md, "The task row").
pub(super) fn prepare_row(nv: &str, br: &str, reason: &str, check: &str) -> [String; 3] {
    [
        format!("{RELEASE_PREPARE}{nv}: open and land its release PR from {br} to {OWNER_BRANCH}, up to the owner's ship command; {reason} #size/s"),
        format!("goal: {OWNER_BRANCH} holds {nv}, so release-cut can cut it"),
        format!("check: {check}"),
    ]
}

/// One cut's dispatch: the cut workflow, the tests workflow's title, the tag, the green sha, the
/// version's cuts mark, and why the window cuts.
struct Dispatch<'a> {
    wf: &'a str,
    tt: &'a str,
    tag: &'a str,
    sha: &'a str,
    mark: &'a str,
    why: &'a str,
}

/// The newest cut run's head sha, id and conclusion, each empty when there is none.
#[derive(Default)]
struct Last {
    head: String,
    id: String,
    end: String,
}

/// The forge a repo lands on, as a line names it.
fn forge_name(repo: &str) -> &'static str {
    if fj(repo) {
        "Forgejo"
    } else {
        "GitHub"
    }
}

/// `GH_REPO=REPO [timeout -k 30 SECS] gh-run-wait ARGS`: its exit, its output shown.
fn wait(repo: &str, secs: Option<i64>, args: &[&str]) -> i32 {
    let mut cmd = match secs {
        Some(s) => {
            let mut c = Command::new("timeout");
            c.args(["-k", "30", &s.to_string(), "gh-run-wait"]);
            c
        }
        None => Command::new("gh-run-wait"),
    };
    cmd.args(args).env("GH_REPO", repo);
    fleet_base::status(&mut cmd).map_or_else(|e| fleet_base::exec_rc(&e), fleet_base::rc_of)
}

/// The ids of NEED's `id=commit` rows whose commit is among UNPROMOTED's shas (one a line), each after
/// a space: the rows a cut before its time is made for that OWNER_BRANCH does not hold yet.
fn lacking(need: &str, unpromoted: &str) -> String {
    let have = format!("\n{unpromoted}");
    need.split_whitespace()
        .map(key_value)
        .filter(|(_, c)| have.contains(&format!("\n{c}")))
        .map(|(id, _)| format!(" {id}"))
        .collect()
}

impl Cut {
    /// Dispatch the cut workflow for the version, at most once per green sha, and wait on its run.
    pub(super) fn cut_release(&mut self, why: &str) {
        let nv = self.nv();
        self.note.clear();
        self.cutwait = None;
        // 0.0.0-test is the cut workflow's own proof version, never a release.
        if fleet_base::text::unprefix(&self.ver, 'v').starts_with("0.0.0") {
            return self.fail(&format!(
                "{nv}: 0.0.0 is the cut workflow's proof version, not cut"
            ));
        }
        let tests = self.cfg.at("tests").clone();
        let (wf, tt) = (
            self.cfg.at("cut_workflow").text(),
            tests.or("title", tests.at("workflow")).text(),
        );
        let tag = format!("{}{}", self.prefix, self.ver);
        if !self.tag_missing(&tag, why) || self.owner_waits(why, "", "") {
            return;
        }
        let Some(sha) = self.cut_at(why, &tt) else {
            return;
        };
        let mark = format!("cuts/{}@{}", self.name, self.ver);
        let d = Dispatch {
            wf: &wf,
            tt: &tt,
            tag: &tag,
            sha: &sha,
            mark: &mark,
            why,
        };
        let Some(last) = self.last_run(&d) else {
            return;
        };
        if self.owner_waits(why, &last.id, &last.end) {
            return;
        }
        let Some(resends) = self.resends(&d, &last) else {
            return;
        };
        if self.bound_wait(&wf, why) {
            self.send_cut(&d, resends);
        }
    }

    /// True when TAG is not on origin yet, so the cut goes on. A tag found is reported (tag_found); a
    /// forge that cannot say fails or defers the cut.
    fn tag_missing(&mut self, tag: &str, why: &str) -> bool {
        match self.tag_on_origin(tag) {
            0 => self.tag_found(why),
            rc @ (2 | 75) => {
                let msg = format!(
                    "{}: cannot ask {} whether tag {tag} exists{}",
                    self.nv(),
                    forge_name(&self.repo),
                    self.forge_said()
                );
                self.fail_rc(rc, &msg);
            }
            _ => return true,
        }
        false
    }

    /// The newest WF run's head sha, id and conclusion (empty when there is none, or a dry run cannot
    /// list them, noted). None stops the cut: a run in flight, waited on once this lane sent the version
    /// (its mark), or runs that cannot be listed, which fails and pages.
    fn last_run(&mut self, d: &Dispatch) -> Option<Last> {
        let (nv, repo, wf, why) = (self.nv(), self.repo.clone(), d.wf, d.why);
        match self.cut_runs(wf) {
            Ok(w) if w[0].parse::<i64>().unwrap_or(0) > 0 => {
                // Another run in flight (another version, a re-send) is left alone; a later pass decides.
                say(&format!(
                    "{nv}: a {wf} run is in flight, waiting on it ({why})"
                ));
                if !self.dry && self.has(d.mark) && self.bound_wait(wf, why) {
                    self.await_cut(wf, &w[1], why);
                }
                None
            }
            Ok(w) => Some(Last {
                head: w[2].clone(),
                id: w[3].clone(),
                end: w[4].clone(),
            }),
            Err(rc) if self.dry && rc != 75 => {
                self.note = format!(
                    "; cannot list {wf} runs on {repo} (not on {} yet?)",
                    self.branch
                );
                Some(Last::default())
            }
            Err(rc) => {
                let br = self.branch.clone();
                let msg = format!("{nv}: cannot list {wf} runs on {repo} (is it on {br}?) ({why})");
                if self.fail_rc(rc, &msg) {
                    let msg = format!(
                        "{nv} is due to cut ({why}), but {wf} runs on {repo} cannot be listed."
                    );
                    self.notify(
                        &format!("nowf-{}@{}", self.name, self.ver),
                        &format!("release cut blocked: {nv}"),
                        &msg,
                    );
                }
                None
            }
        }
    }

    /// The re-send count the dispatch records: 0 for a sha not sent yet. A sha sent before with no tag
    /// is sent again (one more) only when its run failed and BRANCH has since changed what the cut
    /// reads, at most CUT_RESENDS times; else None: a newer green sha retries, and a failed run is news.
    fn resends(&mut self, d: &Dispatch, last: &Last) -> Option<i64> {
        let (nv, wf, why, br) = (self.nv(), d.wf, d.why, self.branch.clone());
        let at = prefix(d.sha, SHA_LEN);
        if self.cut_f(d.mark, 1) != d.sha {
            return Some(0);
        } else if last.end.is_empty() || last.end == "success" {
            let tt = d.tt;
            say(&format!("{nv}: {wf} already dispatched at {at} and no tag came; waits for a newer green {tt} ({why})"));
            return None;
        }
        // The cut checks out BRANCH, not the sha: a fix on BRANCH to what it reads retries at this sha.
        let Ok(mut changed) = self.cut_inputs_changed(wf, &last.head) else {
            self.fail_rc(75, &format!("{nv}: cannot compare {br} since the failed {wf} run, so its re-send is read next pass ({why})"));
            return None;
        };
        let resends = self.cut_f(d.mark, 3).trim().parse::<i64>().unwrap_or(0);
        if !changed.is_empty() && resends >= CUT_RESENDS {
            self.log(&format!("{br} changed {changed} since the failed {wf} run, but {nv} was already sent again {resends} time(s) at {at}"));
            changed.clear();
        }
        if changed.is_empty() {
            let end = &last.end;
            self.fail(&format!(
                "{nv}: the {wf} run dispatched at {at} ended {end} with no tag ({why})"
            ));
            let mut msg = format!("{wf} for {nv} at {at} ended {end} and made no tag; the next green {}, or a fix on {br} to what the cut reads, retries it.", d.tt);
            if !self.unpromoted.is_empty() {
                msg += &format!(" A run at a commit {OWNER_BRANCH} lacks does not: once the cause is fixed, gh run rerun {} -R {}.", last.id, self.repo);
            }
            let key = format!("cutfailed-{}@{}", self.name, self.ver);
            self.notify(&key, &format!("release cut failed: {nv}"), &msg);
            return None;
        }
        let end = &last.end;
        self.log(&format!("the {wf} run dispatched at {at} ended {end}; {br} changed {changed} since that run, so the cut is sent again at {at} ({why})"));
        Some(resends + 1)
    }

    /// Dispatch the cut (a dry run says it would), record it in the version's cuts mark with RESENDS,
    /// and wait on the run the forge names.
    fn send_cut(&mut self, d: &Dispatch, resends: i64) {
        let (nv, repo, wf, why, sha) = (self.nv(), self.repo.clone(), d.wf, d.why, d.sha);
        if self.dry {
            let wait = self.cutwait.map_or("?".into(), |w| w.to_string());
            let v = fleet_base::text::unprefix(&self.ver, 'v');
            self.log(&format!("would dispatch {wf} on {repo} at {}: tag {}, version={v} sha={sha}, then wait {wait}s on it ({why}){}", self.branch, d.tag, self.note));
            self.actions.push(format!("would cut {nv}"));
            return;
        }
        let id = match self.dispatch_cut(wf, &self.ver.clone(), sha) {
            Ok(id) => id,
            Err((rc, said)) => {
                let what = if fj(&repo) {
                    format!("the Forgejo dispatch of {wf} failed: {said}")
                } else {
                    format!("gh workflow run {wf} failed")
                };
                self.fail_rc(rc, &format!("{nv}: {what} ({why})"));
                return;
            }
        };
        self.put(d.mark, &format!("{sha}\t{}\t{resends}\t{id}\n", self.now));
        self.dispatched += 1;
        self.actions.push(format!("cut {nv}"));
        let at = prefix(sha, SHA_LEN);
        self.log(&format!("dispatched {wf} for {nv} at {at} ({why})"));
        let said = format!("{wf} dispatched at {at}: {why}.");
        run(
            &["agent-notify", "-t", &format!("release cut: {nv}"), &said],
            &Opt::silent(),
        );
        // The forge names the run it created; with none to follow, the next pass waits on it in flight.
        if id.is_empty() {
            let none = if fj(&repo) {
                "Forgejo returned no run_number"
            } else {
                "gh printed no run URL"
            };
            return self.fail(&format!(
                "{nv}: {none} for the {wf} dispatch, so this pass cannot wait on it ({why})"
            ));
        }
        self.await_cut(wf, &id, why);
    }

    /// Set `cutwait`, the seconds to wait on one WF run: CUT_WAIT_FACTOR times the sum of its jobs' p90
    /// in the repo's ci-budgets.json on BRANCH. A live pass fails the cut and pages when the workflow
    /// has no budget row or the wait does not fit what is left of the step's STEP_TIMEOUT
    /// (agentctl-steps exports it), since a step killed mid-wait never reaches the roll after it; a dry
    /// run notes either in `note`. False when the cut stops here.
    fn bound_wait(&mut self, wf: &str, why: &str) -> bool {
        let (nv, repo, b) = (self.nv(), self.repo.clone(), super::BUDGETS);
        let stem = wf.rsplit_once('.').map_or(wf, |(s, _)| s);
        let Ok(text) = self.budgets() else {
            self.fail_rc(75, &format!("{nv}: cannot read {b} on {repo}, so the wait on its {wf} run has no bound yet ({why})"));
            return false;
        };
        self.cutwait = budget_secs(&text, stem);
        let Some(cw) = self.cutwait else {
            if self.dry {
                self.note += &format!("; no {wf} budget in {repo} {b}");
                return true;
            }
            self.fail(&format!("{nv}: {repo} has no {wf} budget in {b} on {}, so the wait on its run has no bound ({why})", self.branch));
            let msg = format!(
                "{nv} is due to cut ({why}), but {b} on {} has no {stem} row.",
                self.branch
            );
            self.notify(
                &format!("nobudget-{}@{}", self.name, self.ver),
                &format!("release cut blocked: {nv}"),
                &msg,
            );
            return false;
        };
        let Some((st, raw)) = step_timeout() else {
            return true;
        };
        let left = st - self.secs() - CUT_HEADROOM;
        if cw <= left {
            return true;
        } else if self.dry {
            self.note += &format!("; its {cw}s wait does not fit STEP_TIMEOUT={raw}s");
            return true;
        }
        self.fail(&format!("{nv}: waiting on a {wf} run takes up to {cw}s, more than the {left}s STEP_TIMEOUT={raw}s leaves after {CUT_HEADROOM}s headroom; raise STEP_TIMEOUT in the runner's conf ({why})"));
        let msg = format!("{nv} is due to cut ({why}), but the {cw}s wait on its {wf} run does not fit STEP_TIMEOUT={raw}s.");
        self.notify(
            &format!("nofit-{}@{}", self.name, self.ver),
            &format!("release cut blocked: {nv}"),
            &msg,
        );
        false
    }

    /// Wait on the WF run ID through gh-run-wait (the one run waiter), so the wave-roll step after this
    /// one sees its tag: first until it leaves the queue (the bound in CUT_WAIT_FACTOR's comment;
    /// STATE/queued/NAME@VER counts the passes in a row that found run ID still queued), then up to
    /// `cutwait` seconds. Logged a success only when the run succeeded and the tag is on origin.
    fn await_cut(&mut self, wf: &str, id: &str, why: &str) {
        let (repo, start) = (self.repo.clone(), self.secs());
        let cw = self.cutwait.unwrap_or(0);
        let qmark = format!("queued/{}@{}", self.name, self.ver);
        let label = format!("{wf} {}", self.nv());
        let queued =
            step_timeout().map(|(st, _)| (st - self.secs() - CUT_HEADROOM - cw).max(QUEUE_FLOOR));
        match wait(&repo, queued, &["--started", id, &label]) {
            0 => {
                self.rm(&qmark);
                let rc = wait(&repo, Some(cw), &[id, &label]);
                self.cut_ended(wf, id, why, rc);
            }
            124 | 137 | 4 => self.still_queued(wf, id, why, start),
            rc => self.cut_ended(wf, id, why, rc),
        }
    }

    /// Run ID is still queued after this pass's wait, which began at START: counted in
    /// STATE/queued/NAME@VER, and failed once CUT_QUEUED_PASSES passes in a row found it so.
    fn still_queued(&mut self, wf: &str, id: &str, why: &str, start: i64) {
        let (nv, qmark) = (self.nv(), format!("queued/{}@{}", self.name, self.ver));
        let mut n = 1;
        if self.cut_f(&qmark, 1) == id {
            n = self.cut_f(&qmark, 2).trim().parse::<i64>().unwrap_or(0) + 1;
        }
        self.put(&qmark, &format!("{id}\t{n}\n"));
        if n >= CUT_QUEUED_PASSES {
            self.fail(&format!("{nv}: the {wf} run {id} is still queued, waiting for a runner, on {n} passes in a row; is its runner pool up? ({why})"));
        } else {
            self.actions.push(format!("{nv} queued"));
            let min = (self.secs() - start) / 60;
            self.log(&format!("{nv}: the {wf} run {id} still queued after {min} min, waiting for a runner; the next pass waits on it ({why})"));
        }
    }

    /// The cut run ID's end, as gh-run-wait's exit RC says it: tagged, the owner's ship row, or failed.
    fn cut_ended(&mut self, wf: &str, id: &str, why: &str, rc: i32) {
        let (nv, cw) = (self.nv(), self.cutwait.unwrap_or(0));
        let tag = format!("{}{}", self.prefix, self.ver);
        match rc {
            0 => match self.tag_on_origin(&tag) {
                0 => {
                    self.actions.push(format!("{nv} tagged"));
                    self.log(&format!("the {wf} run {id} for {nv} succeeded; the roll follows its tag ({why})"));
                }
                75 => {
                    let msg = format!("{nv}: the {wf} run {id} succeeded; its {tag} tag is read next pass ({why}){}", self.forge_said());
                    self.fail_rc(75, &msg);
                }
                1 if self.owner => self.ship_row(&format!("the {wf} run {id} passed"), why),
                1 => self.fail(&format!("{nv}: the {wf} run {id} succeeded, but no {tag} tag is on origin ({why})")),
                _ => {
                    let msg = format!("{nv}: the {wf} run {id} succeeded, but whether its {tag} tag is on origin cannot be read ({why}){}", self.forge_said());
                    self.fail(&msg);
                }
            },
            1 => {
                self.fail(&format!("{nv}: the {wf} run {id} ended without success and made no tag ({why})"));
                let msg = format!("the {wf} run {id} for {nv} ended without success and made no tag; the next green run retries it.");
                self.notify(&format!("cutfailed-{}@{}", self.name, self.ver), &format!("release cut failed: {nv}"), &msg);
            }
            75 => {
                self.fail_rc(75, &format!("{nv}: cannot read the {wf} run {id}; the next pass waits on it in flight ({why})"));
            }
            // timeout's 124, its KILL after the grace (137), or gh-run-wait's own guard (4), all once the run started.
            124 | 137 | 4 => self.fail(&format!("{nv}: the {wf} run {id} still runs {} min after this pass saw it start, {CUT_WAIT_FACTOR} times its budget; the next pass waits on it ({why})", cw / 60)),
            _ => self.fail(&format!("{nv}: cannot read the {wf} run {id} (gh-run-wait exit {rc}) ({why})")),
        }
    }

    /// A row on the project's sheet; else notes' exit and the line that says why. 0 filed, 4 waits in the
    /// outbox for inbox-triage, 3 an open twin holds it: each means the row exists.
    fn cut_row(&self, cause: &str, text: &str, flags: &[&str]) -> Result<(), String> {
        let mut args = vec![
            "notes",
            "--profile",
            &self.profile,
            "ptask",
            &self.name,
            "add",
            text,
        ];
        args.extend(flags);
        args.extend(["--origin", "release-cut", "--cause", cause]);
        let ran = run(
            &args,
            &Opt {
                capture_err: true,
                ..Opt::default()
            },
        );
        match ran.code {
            0 | 3 | 4 => Ok(()),
            rc => Err(format!("(exit {rc}: {})", last_line(&ran.err))),
        }
    }

    /// An owner-tagged project (`tags_by: "owner"`: its cut workflow is a dry run and the owner pushes
    /// the tag) whose cut run passed (RAN) with no tag yet: file one human-sheet row naming its
    /// `ship_command`, once per version (cut_state reads `passed`), with no fail and no page, and wait
    /// on the owner's tag; the pass that finds the tag reports it tagged (cut_release). Why: a project
    /// whose tag ruleset only the owner passes had a passing cut with no tag fail every pass (pmp-497).
    fn ship_row(&mut self, ran: &str, why: &str) {
        let (nv, name, ver) = (self.nv(), self.name.clone(), self.ver.clone());
        if self.cut_state() == "passed" {
            return say(&format!(
                "{nv}: {ran}; its ship row is filed, waiting on the owner's {}{ver} tag ({why})",
                self.prefix
            ));
        } else if self.ship_cmd.is_empty() {
            return self.fail(&format!("{nv}: {ran}, but its config has tags_by owner and no ship_command, so no ship row is filed ({why})"));
        }
        let text = format!("ship {nv}: {}", self.ship_cmd);
        if self.dry {
            self.log(&format!("would file for {name}: {text} ({ran}; {why})"));
            return self.actions.push(format!("would file {nv} ship row"));
        }
        if let Err(e) = self.cut_row(&format!("release-cut:ship:{name}@{ver}"), &text, &[]) {
            return self.fail(&format!(
                "{nv}: {ran}, but notes ptask add of its ship row failed {e} ({why})"
            ));
        } else if !self.set_cut_state("passed") {
            return self.fail(&format!("{nv}: {ran} and its ship row is filed, but its cuts mark could not record it, so the next pass files it again ({why})"));
        }
        self.filed += 1;
        self.actions.push(format!("filed {nv} ship row"));
        self.log(&format!(
            "{nv}: {ran} and the owner pushes the tag; filed the ship row: {text} ({why})"
        ));
    }

    /// Field 5 of the version's cuts mark (sha, time, resends, run id, state), the lane's durable
    /// record of an owner-tagged cut that passed: `passed` once its ship row is filed, `tagged` once the
    /// owner's tag is seen, empty otherwise. Kept for good, since release-state provenance reads a tag of
    /// that x.y.z as flow by it (docs/operations/release-state.md, Provenance): the owner's lightweight
    /// tag names no tagger (ar-11970).
    fn cut_state(&self) -> String {
        self.cut_f(&format!("cuts/{}@{}", self.name, self.ver), 5)
    }

    /// Write S as field 5 of the version's cuts mark, which the passed run's dispatch wrote.
    fn set_cut_state(&self, s: &str) -> bool {
        let p = self.state.join(format!("cuts/{}@{}", self.name, self.ver));
        let Ok(text) = std::fs::read_to_string(&p) else {
            return false;
        };
        let lines = text.lines().map(|l| {
            let mut f: Vec<&str> = l.split('\t').collect();
            f.resize(f.len().max(5), "");
            f[4] = s;
            f.join("\t") + "\n"
        });
        agent_core::files::replace(&p, lines.collect::<String>()).is_ok()
    }

    /// True when an owner-tagged version's cut passed, so the ship row is the lane's whole job until
    /// the owner's tag: the row is filed already (cut_state reads `passed`), or ID, the newest cut run,
    /// is the run this lane dispatched for the version (field 4 of its cuts mark) and LAST says it
    /// succeeded, and ship_row files it. False otherwise, so the cut goes on as for any project: a
    /// passed version is never cut again at a newer green sha, a failed one is, and a new version cuts
    /// as usual.
    fn owner_waits(&mut self, why: &str, id: &str, last: &str) -> bool {
        if !self.owner {
            return false;
        } else if self.cut_state() == "passed" {
            self.ship_row("its cut run passed", why);
            return true;
        }
        let mark = format!("cuts/{}@{}", self.name, self.ver);
        if id.is_empty() || last != "success" || self.cut_f(&mark, 4) != id {
            return false;
        }
        self.ship_row(&format!("its cut run {id} passed"), why);
        true
    }

    /// The cut waits on a release PR to OWNER_BRANCH, for REASON, until CHECK is true. No dispatch and no fail: said and
    /// named in the outcome every pass, and filed once per REASON as an agent row, since nothing else
    /// asks for that PR. A cut sent before the hold is forgotten: its failure is no news, and its sha
    /// can be cut again.
    fn hold(&mut self, reason: &str, check: &str, why: &str) {
        let (nv, name, ver, br) = (
            self.nv(),
            self.name.clone(),
            self.ver.clone(),
            self.branch.clone(),
        );
        let mark = format!("unpromoted/{name}@{ver}");
        self.actions.push(format!("{nv} waits on its release PR"));
        say(&format!(
            "{nv}: {reason}, waiting on the release PR from {br} ({why})"
        ));
        let held = std::fs::read_to_string(self.state.join(&mark)).ok();
        if self.dry || held.is_some_and(|h| trim(&h) == reason) {
            return;
        }
        let [text, goal, check] = prepare_row(&nv, &br, reason, check);
        if let Err(e) = self.cut_row(
            &format!("release-cut:prepare:{name}@{ver}"),
            &text,
            &[
                "--owner",
                "agent",
                "--why",
                "release-needs",
                "--detail",
                &goal,
                "--detail",
                &check,
            ],
        ) {
            return self.fail(&format!(
                "{nv}: {reason}, and notes ptask add of its prepare row failed {e} ({why})"
            ));
        }
        self.rm(&format!("cuts/{name}@{ver}"));
        self.put(&mark, reason);
        self.filed += 1;
        self.log(&format!(
            "{nv}: ready to cut, but {reason}: filed the row for its release PR from {br} ({why})"
        ));
    }

    /// An owner-tagged project released from another branch ships what its release PR put on
    /// OWNER_BRANCH, so its cut waits (hold) until the config's `version_file` there reads the version
    /// and it has every commit of `need`. True sets `unpromoted`, the BRANCH commits OWNER_BRANCH lacks:
    /// green_sha passes over them, since BRANCH moves on after the PR. False: a hold, a read failed, or
    /// OWNER_BRANCH is past the version, which no wait mends. Why: the lane cut v1.21.1 with main at
    /// 1.21.0, a dry run that could only fail, every pass (2026-12-22, ar-11373).
    fn on_main(&mut self, why: &str) -> bool {
        self.unpromoted.clear();
        if !self.owner || self.branch == OWNER_BRANCH {
            return true;
        }
        let (nv, repo, br) = (self.nv(), self.repo.clone(), self.branch.clone());
        let file = json::text_at(&self.cfg, "version_file");
        if file.is_empty() {
            self.fail(&format!("{nv}: its config has tags_by owner and releases from {br}, but no version_file, so whether {OWNER_BRANCH} holds it is unknown ({why})"));
            return false;
        }
        let have = match self.owner_version(&file) {
            Ok(h) => h,
            Err(rc) => {
                let msg = format!(
                    "{nv}: cannot read the version in {file} on {repo} {OWNER_BRANCH} ({why})"
                );
                self.fail_rc(rc, &msg);
                return false;
            }
        };
        let (h, v) = (
            fleet_base::text::unprefix(&have, 'v'),
            fleet_base::text::unprefix(&self.ver, 'v'),
        );
        if h != v {
            if sort_v(h, v).then_with(|| h.cmp(v)) == Ordering::Greater {
                self.fail(&format!("{nv}: {OWNER_BRANCH} is already at {h}, past the open version, so it can never be cut ({why})"));
            } else {
                let check = format!("{file} on {OWNER_BRANCH} reads {v}");
                self.hold(&format!("{OWNER_BRANCH} is at {h}"), &check, why);
            }
            return false;
        }
        match self.unpromoted_shas() {
            Ok(s) => self.unpromoted = s,
            Err(rc) => {
                let msg = format!(
                    "{nv}: cannot list the {br} commits {OWNER_BRANCH} lacks on {repo} ({why})"
                );
                self.fail_rc(rc, &msg);
                return false;
            }
        }
        let lacks = lacking(&self.need, &self.unpromoted);
        if !lacks.is_empty() {
            let check = format!("{OWNER_BRANCH} has the commits of{lacks}");
            self.hold(&format!("{OWNER_BRANCH} lacks{lacks}"), &check, why);
            return false;
        } else if !self.dry {
            self.rm(&format!("unpromoted/{}@{}", self.name, self.ver));
        }
        true
    }

    /// The `version` the JSON FILE on OWNER_BRANCH holds; Err is the forge's exit, 1 when it answered
    /// with no version.
    fn owner_version(&mut self, file: &str) -> Result<String, i32> {
        let repo = self.repo.clone();
        let (rc, body) = if fj(&repo) {
            self.fget(&format!("raw/{file}?ref={OWNER_BRANCH}"), &[], false)
        } else {
            let path = format!("repos/{repo}/contents/{file}?ref={OWNER_BRANCH}");
            let r = gh(&["api", &path, "-H", RAW], &Opt::default());
            (r.code, r.out)
        };
        let have = json::parse(&body).and_then(|v| {
            json::index(&v, "version")
                .ok()
                .and_then(|v| v.as_str().map(String::from))
        });
        match (rc, have) {
            (0, Some(h)) => Ok(h),
            (rc, _) => Err(if rc == 0 { 1 } else { rc }),
        }
    }

    /// The BRANCH commits OWNER_BRANCH lacks, a sha a line; Err is the forge's exit, 2 for an answer
    /// that does not parse.
    fn unpromoted_shas(&mut self) -> Result<String, i32> {
        let (repo, br) = (self.repo.clone(), self.branch.clone());
        if fj(&repo) {
            let (rc, body) = self.fget(&format!("compare/{OWNER_BRANCH}...{br}"), &[], false);
            let v = json::parse(&body).filter(|_| rc == 0);
            let commits = v.as_ref().map(|v| {
                json::index(v, "commits").map(|c| {
                    json::each(c)
                        .iter()
                        .map(|c| c.at("sha").text())
                        .collect::<Vec<_>>()
                })
            });
            return match commits {
                Some(Ok(s)) => Ok(s.join("\n")),
                _ => Err(if rc == 0 { 2 } else { rc }),
            };
        }
        let path = format!("repos/{repo}/compare/{OWNER_BRANCH}...{br}?per_page=100");
        let r = gh(
            &["api", "--paginate", &path, "--jq", ".commits[].sha"],
            &Opt::default(),
        );
        if r.ok() {
            Ok(trim(&r.out))
        } else {
            Err(r.code)
        }
    }

    /// The commit to cut the version at; None when there is none this pass: main does not hold the
    /// version yet (on_main), or no green TESTS run to cut at, which fails and pages.
    fn cut_at(&mut self, why: &str, tests: &str) -> Option<String> {
        if !self.on_main(why) {
            return None;
        }
        let rc = match self.green_sha(&self.unpromoted.clone()) {
            Ok(sha) if !sha.is_empty() => return Some(sha),
            Ok(_) => 1,
            Err(rc) => rc,
        };
        let (nv, br) = (self.nv(), self.branch.clone());
        let none = format!("no green {tests} run on {br}");
        let among = if self.unpromoted.is_empty() {
            String::new()
        } else {
            format!(" among the commits {OWNER_BRANCH} has")
        };
        if self.fail_rc(rc, &format!("{nv}: {none} to cut at{among} ({why})")) {
            let more = if among.is_empty() {
                String::new()
            } else {
                format!("{among}; a new release PR brings it one")
            };
            let msg = format!("{nv} is due to cut ({why}), but there is {none}{more}.");
            self.notify(
                &format!("nogreen-{}@{}", self.name, self.ver),
                &format!("release cut blocked: {nv}"),
                &msg,
            );
        }
        None
    }

    /// The version's tag is on origin. The owner's tag for a ship row this lane filed is reported once
    /// as tagged (its cut_state moves from `passed` to `tagged`, the record kept), else the tag is a
    /// plain no-op.
    fn tag_found(&mut self, why: &str) {
        let nv = self.nv();
        if self.cut_state() != "passed" || self.dry {
            return say(&format!(
                "{nv}: tag already on origin, nothing to cut ({why})"
            ));
        }
        self.set_cut_state("tagged");
        self.actions.push(format!("{nv} tagged"));
        self.log(&format!(
            "{nv}: the owner pushed its {}{} tag; the roll follows it ({why})",
            self.prefix, self.ver
        ));
    }

    /// True when the newest green full run on BRANCH contains every FIXES `id=commit` (closed #urgent
    /// interrupt rows and their merge commits), so a patch cut ships them all; false while one is not
    /// in a green run yet, or the forge cannot say.
    pub(super) fn patch_ready(&mut self, fixes: &str) -> bool {
        let nv = self.nv();
        let sha = match self.green_sha("") {
            Ok(s) if !s.is_empty() => s,
            _ => return false,
        };
        for (id, commit) in fixes.split_whitespace().map(key_value) {
            match self.compare(&sha, commit).as_deref() {
                // ahead or identical: the green commit has the fix; behind or diverged: not yet.
                Ok("ahead" | "identical") => {}
                Ok(_) => {
                    say(&format!("{nv}: #urgent fix {id} landed, waiting for a green full run that contains {commit}"));
                    return false;
                }
                Err(rc) => {
                    self.fail_rc(
                        *rc,
                        &format!(
                            "{nv}: cannot compare #urgent fix {id} ({commit}) with green {}",
                            prefix(&sha, SHA_LEN)
                        ),
                    );
                    return false;
                }
            }
        }
        true
    }

    /// For the newest version this lane cut that has tags on origin, file the public promotion item
    /// once for each of its tags (a target: the version's own, one per game) whose newest beta
    /// deployment (environment <target><deployment_suffix>) succeeded. A target with no beta proof gets
    /// none; each failed beta deployment is logged once as not shipped on this version (release.md,
    /// Tags and versions), and a rerun that goes green promotes it. An older version is not promoted:
    /// the newer cut replaces it on beta, and newest-wins keeps it there. Forgejo has no deployments
    /// API, so a Forgejo project gets no promotion.
    pub(super) fn promote(&mut self) {
        let name = self.name.clone();
        let suffix = json::text_at(self.cfg.at("promote"), "deployment_suffix");
        if suffix.is_empty() {
            return;
        } else if fj(&self.repo) {
            return say(&format!("{name}: Forgejo has no deployments API, so promote.deployment_suffix is skipped and no promotion is filed"));
        }
        let Some((ver, tags)) = self.newest_cut_tags() else {
            return;
        };
        for tag in tags {
            if !self.has(&format!("promoted/{name}@{tag}")) {
                self.promote_tag(&tag, &ver, &suffix);
            }
        }
    }

    /// The newest version this lane cut (a file under cuts/) that has tags on origin, and its tags;
    /// with none tagged, the oldest version and no tags. None when a version's tags cannot be listed.
    fn newest_cut_tags(&mut self) -> Option<(String, Vec<String>)> {
        let pre = format!("{}@", self.name);
        let dir = std::fs::read_dir(self.state.join("cuts"))
            .into_iter()
            .flatten()
            .flatten();
        let mut vers: Vec<String> = dir
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|f| f.starts_with(&pre))
            .filter_map(|f| f.rsplit_once('@').map(|(_, v)| v.to_string()))
            .collect();
        vers.sort_by(|a, b| sort_v(b, a));
        let (mut ver, mut tags) = (String::new(), vec![]);
        for v in vers {
            ver = v;
            match self.cut_tags(&format!("{}{ver}", self.prefix)) {
                Ok(t) => tags = t,
                Err(rc) => {
                    let msg = format!(
                        "{} {ver}: cannot list its tags on {}, so no promotion is checked{}",
                        self.name,
                        self.repo,
                        self.forge_said()
                    );
                    self.fail_rc(rc, &msg);
                    return None;
                }
            }
            if !tags.is_empty() {
                break;
            }
        }
        Some((ver, tags))
    }

    /// File TAG's promotion item once its newest beta deployment (environment <target>SUFFIX)
    /// succeeded; a failed one is logged once as the target not shipped on VER.
    fn promote_tag(&mut self, tag: &str, ver: &str, suffix: &str) {
        let name = self.name.clone();
        let Some(d) = beta_deploy(&self.repo, tag, suffix) else {
            return;
        };
        let (id, env, state) = (&d[0], &d[1], &d[3]);
        let target = env.strip_suffix(suffix).unwrap_or(env);
        if state == "failure" || state == "error" {
            let mark = format!("unshipped/{name}@{tag}@{id}");
            if self.has(&mark) {
                return;
            } else if !self.dry {
                self.put(&mark, "");
            }
            return self.log(&format!("{name} {tag}: the {env} deployment {id} ended {state}: {target} is not shipped on {ver}, and no default promotion is filed"));
        } else if state != "success" {
            return;
        }
        let build = if d[2].is_empty() { "?" } else { d[2].as_str() };
        let item = self.cfg.at("promote").at("item").text();
        let item = item
            .replace("{tag}", tag)
            .replace("{build}", build)
            .replace("{target}", target);
        if self.dry {
            self.log(&format!("would file for {name}: {item}"));
            return self
                .actions
                .push(format!("would file {name} {tag} promotion"));
        }
        // An automated filer: exit 0 queued, 5 filed as a board row (QUEUE.md "Admission"), 4 the
        // slug already finished; each means the item exists, so the marker stops a second one.
        let slug = format!("steam-default-{name}-{tag}");
        let head = [
            "agent-queue",
            "add",
            "--project",
            &name,
            "--from",
            "auto:release-cut",
        ];
        let tail = ["--slug", &slug, "--priority", "high", &item];
        match run(&[&head[..], &tail[..]].concat(), &Opt::silent()).code {
            0 | 4 | 5 => {}
            rc => {
                return self.fail(&format!(
                    "{name} {tag}: agent-queue add of the promotion failed (exit {rc})"
                ))
            }
        }
        self.put(&format!("promoted/{name}@{tag}"), "");
        self.filed += 1;
        self.actions.push(format!("filed {name} {tag} promotion"));
        self.log(&format!("filed {name} {tag} promotion: {item}"));
    }
}

/// TAG's newest deployment to an environment ending in SUFFIX on REPO, as its id, environment, build
/// (the payload's) and latest status; None when there is none.
fn beta_deploy(repo: &str, tag: &str, suffix: &str) -> Option<[String; 4]> {
    let q = format!(
        r#"first(.[] | select(.environment | endswith("{suffix}"))) | "\(.id) \(.environment) \(.payload.build? // "")""#
    );
    let path = format!("repos/{repo}/deployments?ref={tag}&per_page=100");
    let r = gh(&["api", &path, "--jq", &q], &Opt::quiet());
    let w = super::read_words(r.out.lines().next().unwrap_or(""), 3);
    if w[0].is_empty() {
        return None;
    }
    let path = format!("repos/{repo}/deployments/{}/statuses", w[0]);
    let r = gh(
        &["api", &path, "--jq", ".[0].state // empty"],
        &Opt::quiet(),
    );
    let [id, env, build]: [String; 3] = w.try_into().ok()?;
    Some([id, env, build, trim(&r.out)])
}
