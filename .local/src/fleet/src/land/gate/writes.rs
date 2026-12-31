//! The writes and checks a landing makes on the forge, each a function of the PR (`pr::Pr`) run in this process with
//! the landing's token on stdin, as `gate::facts` reads: what the call printed comes back in a `Ran`, the stream
//! kept, shown or live as the caller needs (`kept::local`). Under a test a call answers from the script
//! (`test_util::calls`) on the line the `agent-land-store` op it replaced was logged as.

use super::ctx::{told, Ctx};
use super::facts::Of;
use crate::ask::consent::Change;
use crate::kept::{self, Local, Ran, Seen};
use crate::land::cli::answer;
use crate::land::protected::{self, Ask};
use crate::land::queue::{self, Merge};
use crate::land::{checks, outage, pr, pr::Pr};
use fleet_base::call::emit;

/// The line a call is logged as under a test: NAME, the `--pr --repo --fj --pr-ref` of OF when it names a PR, FLAGS,
/// `--`, WORDS.
pub(super) fn line(of: Option<Of>, name: &str, flags: &[&str], words: &[&str]) -> Vec<String> {
    let mut args = vec![name];
    for (flag, value) in of.iter().flat_map(|of| pr::PR_FLAGS.iter().zip(of)) {
        args.extend([*flag, *value]);
    }
    args.extend(flags);
    args.push("--");
    args.extend(words);
    fleet_base::call::strs(&args)
}

impl Ctx {
    /// BODY as the call NAME, on the PR OF when it names one, with the landing's token on stdin.
    fn write<'a>(
        &self,
        of: Option<Of>,
        (name, flags, words): (&'static str, &[&str], &[&str]),
        body: impl FnOnce() -> i32 + 'a,
    ) -> Local<'a> {
        kept::local("agent-land-store", line(of, name, flags, words), body)
            .stdin(&format!("{}\n", self.token))
    }

    /// The checkout's forge, `<remote> <host>/<owner>/<repo>` on Forgejo, empty on GitHub.
    pub fn fj_detect(&self) -> Result<String, String> {
        told(caught(
            self.write(None, ("fj-detect", &[], &[]), pr::detect).run(),
        ))
    }

    /// BODY becomes the PR's body.
    pub fn edit_body(&self, body: &str) -> Ran {
        let (pr, token) = (self.as_pr(), self.token.clone());
        caught(
            self.write(Some(self.own()), ("pr-edit-body", &[], &[]), move || {
                pr::edit_body(&pr, &token, body)
            })
            .run(),
        )
    }

    /// The commit status CONTEXT on SHA, STATE with DESC.
    pub fn post_status(
        &self,
        sha: &str,
        state: &str,
        context: &str,
        desc: &str,
    ) -> Result<String, String> {
        let pr = self.as_pr();
        let words = [sha, state, context, desc];
        let body = move || {
            pr::post_status(
                &pr,
                sha,
                [
                    ("state", state),
                    ("context", context),
                    ("description", desc),
                ],
            )
        };
        told(caught(
            self.write(Some(self.own()), ("pr-post-status", &[], &words), body)
                .run(),
        ))
    }

    /// REPO's branch policy on BASE, one fact a line on stdout, its stderr shown.
    pub fn branch_policy(&self, repo: &str, base: &str) -> Ran {
        let pr = self.as_pr();
        let body = move || {
            for l in pr::branch_policy(&pr, repo, base).lines() {
                emit(l);
            }
            0
        };
        caught(
            self.write(
                Some(self.own()),
                ("branch-policy", &[], &[repo, base]),
                body,
            )
            .run_seen(Seen::Err),
        )
    }

    /// The Forgejo mirror of REPO pulled until it holds SHA on BASE, TRIES reads a POLL apart; its progress live.
    pub fn mirror_sync(&self, repo: &str, sha: &str, base: &str, (tries, poll): (u32, u64)) -> Ran {
        let (t, p) = (tries.to_string(), poll.to_string());
        let body = move || {
            pr::mirror_sync(repo, sha, base, (tries, poll));
            0
        };
        let flags = ["--tries", t.as_str(), "--poll", p.as_str()];
        caught(
            self.write(None, ("mirror-sync", &flags, &[repo, sha, base]), body)
                .run_seen(Seen::Out),
        )
    }

    /// One watch of the PR's checks, up to SECS a POLL apart, its stderr shown: exit 0 green, TIMED_OUT at SECS.
    pub fn checks_watch(&self, secs: u64, poll: u64) -> Ran {
        let pr = self.as_pr();
        let words = [secs.to_string(), poll.to_string()];
        let words = [words[0].as_str(), words[1].as_str()];
        let body = move || checks::watch_live(&pr, secs, poll);
        caught(
            self.write(Some(self.own()), ("pr-checks-watch", &[], &words), body)
                .run_seen(Seen::Err),
        )
    }

    /// The PR closed and reopened, which starts its head's run.
    pub fn reopen(&self) -> Ran {
        let pr = self.as_pr();
        caught(
            self.write(Some(self.own()), ("pr-reopen", &[], &[]), move || {
                checks::reopen(&pr)
            })
            .run(),
        )
    }

    /// The PR's node id when it waits in BASE's merge queue, empty when not.
    pub fn queued_id(&self, base: &str) -> Result<String, String> {
        let pr = self.as_pr();
        let body = move || {
            answer(
                queue::entry(&pr)
                    .map(|e| if e.queued { e.id } else { String::new() })
                    .map_err(|out| out.trim_end_matches('\n').to_string()),
            )
        };
        told(caught(
            self.write(
                Some(self.own()),
                ("pr-queued-id", &["--base", base], &[]),
                body,
            )
            .run(),
        ))
    }

    /// The PR out of BASE's merge queue, its stderr shown.
    pub fn dequeue(&self, base: &str) -> Ran {
        let pr = self.as_pr();
        let body = move || queue::dequeue(&pr, base);
        caught(
            self.write(
                Some(self.own()),
                ("pr-dequeue", &["--base", base], &[]),
                body,
            )
            .run_seen(Seen::Err),
        )
    }

    /// The PR whose review BY failed out of BASE's merge queue and off auto-merge, read again a POLL on; the note
    /// for the item on stdout, its stderr shown.
    pub fn drop_failed(&self, base: &str, by: &str, poll: u64) -> Ran {
        let pr = self.as_pr();
        let p = poll.to_string();
        let flags = ["--base", base, "--failed-by", by, "--poll", p.as_str()];
        let body = move || {
            if let Some(note) = queue::drop_failed(&pr, base, by, poll) {
                emit(note);
            }
            0
        };
        caught(
            self.write(Some(self.own()), ("pr-dequeue", &flags, &[]), body)
                .run_seen(Seen::Err),
        )
    }

    /// The PR's auto-merge into BASE taken off, its stderr shown.
    pub fn disarm(&self, base: &str) -> Ran {
        let pr = self.as_pr();
        let body = move || queue::disarm(&pr, base);
        caught(
            self.write(
                Some(self.own()),
                ("pr-disarm", &["--base", base], &[]),
                body,
            )
            .run_seen(Seen::Err),
        )
    }

    /// The merge of the PR at HEAD as M asks, and the queue's wait: its progress live, its verdict line on stderr.
    pub fn merge(&self, m: &Merge, head: &str) -> Ran {
        let pr = self.as_pr();
        let num = |n: i64| n.to_string();
        let (wait, poll, busy, tries) = (
            m.wait.to_string(),
            m.poll.to_string(),
            m.busy.to_string(),
            m.tries.to_string(),
        );
        let since = m.since.map(num).unwrap_or_default();
        let handoff = m.handoff.map(num);
        let mut flags = vec![
            "--base", m.base, "--method", m.method, "--wait", &wait, "--poll", &poll,
        ];
        flags.extend([
            "--item", m.item, "--busy", &busy, "--tries", &tries, "--since", &since,
        ]);
        flags.extend(
            [
                ("--queue", m.queue),
                ("--cross", m.cross),
                ("--admin", m.admin),
            ]
            .iter()
            .filter(|(_, on)| *on)
            .map(|(f, _)| *f),
        );
        if let Some(at) = &handoff {
            flags.extend(["--handoff", at.as_str()]);
        }
        let body = move || {
            let (rc, why) = queue::merge(&pr, head, m);
            if !why.is_empty() {
                eprintln!("{why}");
            }
            rc
        };
        caught(
            self.write(Some(self.own()), ("pr-merge", &flags, &[head]), body)
                .run_seen(Seen::Out),
        )
    }

    /// GitHub's open incidents on Actions and Webhooks, empty for none; Err when the status page could not be read.
    pub fn outage_incident(&self) -> Result<String, String> {
        told(caught(
            self.write(None, ("outage-incident", &[], &[]), outage::answer_incident)
                .run(),
        ))
    }

    /// An outage call on BASE, its stderr shown: a worker run's progress and the end of a failing test are there.
    fn outage(&self, name: &'static str, flags: &[&str], body: impl FnOnce(&Pr) -> i32) -> Ran {
        let pr = self.as_pr();
        let mut all = vec!["--base", self.base.as_str()];
        all.extend(flags);
        caught(
            self.write(Some(self.own()), (name, &all, &[]), move || body(&pr))
                .run_seen(Seen::Err),
        )
    }

    /// `--outage`'s gate on the head HEAD_REF of REMOTE with OPEN_RUNS runs open: the picked files, then the incidents.
    pub fn outage_gate(&self, remote: &str, head_ref: &str, open_runs: &str) -> Ran {
        let flags = [
            "--remote",
            remote,
            "--head-ref",
            head_ref,
            "--open-runs",
            open_runs,
        ];
        let base = self.base.as_str();
        self.outage("outage-gate", &flags, |pr| {
            outage::answer_gate(pr, base, remote, head_ref, open_runs)
        })
    }

    /// The worker run of HEAD merged into BASE_SHA on FILES: the test count, then the worker.
    pub fn outage_run(&self, head: &str, base_sha: &str, files: &str) -> Ran {
        let flags = ["--head", head, "--base-sha", base_sha, "--files", files];
        self.outage("outage-run", &flags, |pr| {
            outage::answer_run(pr, head, base_sha, files)
        })
    }

    /// The body's Outage-land line naming INCIDENT, WORKER and TESTS, written.
    pub fn outage_note(&self, incident: &str, worker: &str, tests: &str) -> Ran {
        let flags = ["--incident", incident, "--worker", worker, "--tests", tests];
        self.outage("outage-note", &flags, |pr| {
            outage::answer_note(pr, incident, worker, tests)
        })
    }

    /// The Outage-land line a merged PR's body holds, empty for none.
    pub fn outage_recall(&self) -> Ran {
        self.outage("outage-recall", &[], outage::answer_recall)
    }

    /// The step that runs the workflow the merge MERGED went past LINE: its fields, one a line.
    pub fn outage_record(&self, merged: &str, line: &str) -> Ran {
        let base = self.base.as_str();
        self.outage(
            "outage-record",
            &["--merged", merged, "--line", line],
            |pr| outage::answer_record(pr, base, merged, line),
        )
    }

    /// The protected-file gate on the PR OF, as A names it, with each of ENV set while it runs: its line on stdout,
    /// exit 0, 3 (the human's turn) or 1.
    pub fn protected_gate(&self, of: Of, a: &Ask, env: &[(&'static str, &str)]) -> Ran {
        let flags = [
            "--base",
            a.base,
            "--remote",
            a.remote,
            "--item",
            a.item,
            "--project",
            a.project,
            "--list",
            a.list,
        ];
        let call = self.write(Some(of), ("protected-gate", &flags, &[]), || {
            protected::answer(a)
        });
        caught(env.iter().fold(call, |c, (k, v)| c.env(k, v)).run())
    }

    /// The human's yes to CH, a public PR that lands before the private half it needs (overlay `ready::agreed`), on the
    /// landing's own PR: exit 0 with the line naming their yes, else `protected::HUMANS_TURN` or the gate's fault.
    pub fn pair_gate(&self, ch: &Change) -> Ran {
        caught(
            self.write(Some(self.own()), ("pair-gate", &[], &[]), || {
                protected::consented(ch)
            })
            .run(),
        )
    }
}

/// R, once a signal the landing caught has ended it.
fn caught(r: Ran) -> Ran {
    fleet_base::signals::stop_if_caught();
    r
}
