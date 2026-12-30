//! One sweep: up to INBOX_TRIAGE_PASSES passes, until the inbox flag holds still and nothing is
//! over the batch, then the vague ask, the inbox page and the verdict. A pass splits the lists,
//! answers the outbox lines that need no model (a `#ask` or `#investigate` question, a `#p:` tag,
//! an ask id, a `<row id>: <words>` answer), gathers the rest with every switched-on project's
//! `## Inbox`, files the typed and the kept-answer lines, and routes one batch through the model.
//! `--answer` applies the human's answer to a which-project ask a sweep posted.

use super::line::{ask_project_of, is_session, ID_LINE_RE, SESSION_RE};
use super::model::jstr;
use super::seen::Seen;
use super::vague::{ask_field, first_word};
use super::{field, run_cmd, stop_word, Args, Line, Pass, CALLS_RC_CAPPED, EX_NO_PROJECT, NAME};
use anyhow::Result;
use fleet::board_keys::BOARD_KEY_ERE;
use fleet::ere::Ere;
use serde_json::Value;
use std::collections::HashSet;
use std::process::{Command, Stdio};

/// The most passes one sweep makes while saves keep coming or lines are over the batch.
const PASSES: u32 = 3;

/// A line's words as a board key: its leading `#tags` aside.
fn keyed(text: &str) -> bool {
    let bare = Ere::new("^(#[^[:space:]]+[[:space:]]+)+").replace(text, "", false);
    Ere::new(BOARD_KEY_ERE).is_match(&bare)
}

/// One line a sweep reads from `notes outbox list --json` or `notes ptask <p> inbox --json`.
fn line_of(from: &str, v: &Value) -> Line {
    let details = v["details"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    Line {
        from: from.into(),
        raw: field(v, "raw").into(),
        text: field(v, "text").into(),
        details,
        typed: v["typed"] == Value::Bool(true),
        ..Default::default()
    }
}

/// An outbox line with no `#p:` tag, or one whose tag named no project.
fn untagged_or_missed(o: &Value, missed: &[String]) -> bool {
    o["project"].is_null() || missed.iter().any(|m| m == field(o, "raw"))
}

impl Pass {
    /// The sweep's settings: the conf tunables, notes' state files and the reason list.
    pub(super) fn sweep_setup(&mut self, a: &Args) -> Result<()> {
        if a.priority || a.link {
            return Ok(());
        }
        self.vague_days = super::conf_number("INBOX_VAGUE_ASK_DAYS", 30)?;
        let prof = crate::config::resolve(None)?;
        let dir = &prof.state_dir;
        (self.flag, self.board_flag, self.record) = (
            dir.join("inbox.changed"),
            dir.join("board.changed"),
            dir.join("ingest.jsonl"),
        );
        self.outbox = prof.outbox;
        self.reason_list = crate::reasons::load().ok();
        Ok(())
    }

    /// The inbox flag's words: notes rewrites it on each inbox save, so a pass that saw it change re-reads.
    fn flag_state(&self) -> String {
        std::fs::read_to_string(&self.flag).unwrap_or_default()
    }

    /// The projects whose inbox is switched off; None (said) when the switches did not read.
    pub(super) fn inbox_off(&mut self) -> Option<HashSet<String>> {
        self.read_switches().then(|| self.off.clone())
    }

    /// Lists become one line per ask before anything reads them. Every sheet is split, not only
    /// those the board counts: a block indented whole counts 0 until it is moved left. A write,
    /// so a dry run skips it.
    fn split_waiting(&mut self) -> bool {
        if self.dry {
            return true;
        }
        let mut ok = true;
        if self.only.is_empty() {
            let o = self.notes(&["outbox", "split"]);
            eprint!("{}", o.out);
            if !o.ok() {
                self.fail("notes outbox split failed");
                ok = false;
            }
        }
        let Some(b) = self.board(&[]) else {
            return false;
        };
        let mut sheets: Vec<String> = b["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| field(p, "project").to_string())
            .filter(|p| !p.is_empty())
            .collect();
        sheets.sort();
        sheets.dedup();
        for p in sheets
            .iter()
            .filter(|p| self.only.is_empty() || **p == self.only)
        {
            let o = self.notes(&["ptask", p, "split"]);
            eprint!("{}", o.out);
            if !o.ok() {
                self.fail(&format!("{p}: cannot split the inbox"));
                ok = false;
            }
        }
        ok
    }

    /// Project `p`'s `## Inbox` lines; None (said) when notes cannot read it.
    pub(super) fn project_inbox(&mut self, p: &str) -> Option<Vec<Line>> {
        match self.notes_json::<Vec<Value>>(&["ptask", p, "inbox", "--json"]) {
            Ok(v) => Some(v.iter().map(|l| line_of(p, l)).collect()),
            Err(_) => {
                self.fail(&format!("{p}: cannot read the inbox"));
                None
            }
        }
    }

    /// The outbox lines that need no model, `ob` narrowed to the rest and `missed` given each `#p:`
    /// word that named no project. Ok(false) when a line failed (the pass goes on).
    fn outbox_direct(
        &mut self,
        ob: &mut Vec<Value>,
        seen: &Seen,
        missed: &mut Vec<String>,
    ) -> bool {
        let mut ok = true;
        let fresh = |o: &Value| !seen.has("outbox", field(o, "text"));
        // A `#ask` or `#investigate` line is a question, not work: it is answered and leaves the outbox.
        if self.only.is_empty() {
            for o in ob
                .iter()
                .filter(|o| !jstr(o.get("look")).is_empty() && fresh(o))
            {
                let details: Vec<String> = line_of("outbox", o)
                    .details
                    .iter()
                    .map(|d| format!("  {d}"))
                    .collect();
                let rc = self.ask_line(
                    field(o, "look"),
                    field(o, "raw"),
                    &jstr(o.get("question")),
                    field(o, "text"),
                    &details.join("\n"),
                );
                ok &= rc == 0 || rc == fleet::EX_TEMPFAIL;
                if self.budget_stop {
                    break;
                }
            }
        }
        ob.retain(|o| jstr(o.get("look")).is_empty());
        // A `check(validate): ...` line whose validate item is already live or done is dropped
        // before a `#p:` tag moves it onto a sheet.
        let only = self.only.clone();
        let cands: Vec<Line> = ob
            .iter()
            .filter(|o| (only.is_empty() || field(o, "project") == only) && fresh(o))
            .map(|o| line_of("outbox", o))
            .collect();
        let kept: HashSet<String> = self
            .drop_validate_lines(cands.clone())
            .into_iter()
            .map(|l| l.raw)
            .collect();
        let gone: HashSet<String> = cands
            .into_iter()
            .map(|l| l.raw)
            .filter(|r| !kept.contains(r))
            .collect();
        ob.retain(|o| !gone.contains(field(o, "raw")));
        // A `#p:` line that names a project exactly moves with no model and is triaged from that
        // inbox. One that names none goes to the model with the word as a hint.
        let tagged: Vec<(String, String, String)> = ob
            .iter()
            .filter(|o| {
                !field(o, "project").is_empty()
                    && (only.is_empty() || field(o, "project") == only)
                    && fresh(o)
            })
            .map(|o| {
                (
                    field(o, "project").to_string(),
                    field(o, "raw").to_string(),
                    field(o, "text").to_string(),
                )
            })
            .collect();
        for (p, raw, text) in tagged {
            match self.move_out(&p, &raw, &text, "#p: tag", true) {
                Ok(()) => {}
                Err(EX_NO_PROJECT) => {
                    self.say(&format!(
                        "outbox: #p:{p} names no project, left for the model: {raw}"
                    ));
                    missed.push(raw);
                }
                Err(_) => ok = false,
            }
        }
        ok
    }

    /// An outbox line that names asks of one project by id moves to that project's inbox.
    fn asks_out(
        &mut self,
        ob: &mut Vec<Value>,
        seen: &Seen,
        missed: &[String],
        asked: &HashSet<String>,
    ) -> bool {
        let (id_line, mut ok) = (Ere::new(ID_LINE_RE), true);
        let mut moved = HashSet::new();
        let cands: Vec<(String, String)> = ob
            .iter()
            .filter(|o| untagged_or_missed(o, missed))
            .map(|o| (field(o, "raw").to_string(), field(o, "text").to_string()))
            .filter(|(_, t)| {
                !id_line.is_match(t)
                    && !is_session(t)
                    && !asked.contains(t)
                    && !seen.has("outbox", t)
            })
            .collect();
        for (raw, text) in cands {
            let Some(ap) = ask_project_of(&text) else {
                continue;
            };
            if !self.only.is_empty() && ap != self.only {
                continue;
            }
            match self.move_out(&ap, &raw, &text, &format!("names an ask on {ap}"), true) {
                Ok(()) => {
                    moved.insert(raw);
                }
                Err(EX_NO_PROJECT) => {}
                Err(_) => ok = false,
            }
        }
        ob.retain(|o| !moved.contains(field(o, "raw")));
        ok
    }

    /// The outbox lines whose newest record is `asked` (waiting on the human's answer), and those
    /// over this sweep's ask cap. A `#p:` tag the human adds meanwhile still moves one.
    fn asked_texts(&self) -> HashSet<String> {
        let mut last: std::collections::HashMap<String, bool> = Default::default();
        for e in self
            .events()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.from == "outbox")
        {
            last.insert(e.text, e.action == "asked");
        }
        let asked = last.into_iter().filter(|(_, a)| *a).map(|(t, _)| t);
        asked.chain(self.deferred.iter().cloned()).collect()
    }

    /// The newest change of this binary or route.md: a line left before it is asked again.
    fn router_since(&self) -> i64 {
        let mtime = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let t = [mtime(&self.exe), mtime(&self.prompts.join("route.md"))]
            .into_iter()
            .flatten()
            .max();
        t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64)
    }

    /// One pass: lists split, the outbox, then every inbox. False when a step failed or stopped it.
    fn pass(&mut self) -> bool {
        let mut ok = self.split_waiting();
        let mut ob: Vec<Value> = match self.notes_json(&["outbox", "list", "--json"]) {
            Ok(v) => v,
            Err(_) => {
                self.fail("notes outbox list failed");
                return false;
            }
        };
        if !self.read_switches() {
            return false;
        }
        let seen = self.record_seen(self.router_since());
        let asked = self.asked_texts();
        let mut missed = Vec::new();
        ok &= self.outbox_direct(&mut ob, &seen, &mut missed);
        ok &= self.asks_out(&mut ob, &seen, &missed, &asked);
        let Some(b) = self.board(&[]) else {
            return false;
        };
        self.board_v = b;
        let id_line = Ere::new(ID_LINE_RE);
        let ours = |o: &&Value| untagged_or_missed(o, &missed);
        let mut all = Vec::new();
        if self.only.is_empty() {
            // A `<id>: <words>` line answers its open row, with no model.
            let answers: Vec<Value> = ob
                .iter()
                .filter(ours)
                .filter(|o| {
                    id_line.is_match(field(o, "text")) && !seen.has("outbox", field(o, "text"))
                })
                .cloned()
                .collect();
            let board = self.board_v.clone();
            for o in answers {
                let id = id_line.group(field(&o, "text"), 1);
                ok &= self.answer(&id, field(&o, "raw"), field(&o, "text"), &board);
            }
            for o in ob.iter().filter(ours).filter(|o| {
                !id_line.is_match(field(o, "text")) && !asked.contains(field(o, "text"))
            }) {
                let mut l = line_of("outbox", o);
                l.typed = false;
                l.hint = field(o, "project").to_string();
                l.near = seen.near.get(&l.text).cloned().unwrap_or_default();
                l.near.sort();
                l.near.dedup();
                all.push(l);
            }
        }
        let mut inboxes: Vec<String> = self.board_v["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| {
                p["inbox"].as_i64().unwrap_or(0) > 0 && !self.off.contains(field(p, "project"))
            })
            .map(|p| field(p, "project").to_string())
            .filter(|p| self.only.is_empty() || *p == self.only)
            .collect();
        inboxes.sort();
        inboxes.dedup();
        for p in inboxes {
            self.report_item(&p);
            match self.project_inbox(&p) {
                Some(lines) => all.extend(lines),
                None => ok = false,
            }
        }
        let (session, plan) = (
            Ere::new(SESSION_RE),
            Ere::icase("(^|[[:space:]])#plan([[:space:]]|$)"),
        );
        all.retain(|l| !seen.has(&l.from, &l.text));
        for l in &mut all {
            // A key fleet-bench files a red row by is filed as written, never retitled by the
            // model, so triage_retire closes the row by that title once its red clears (ar-8344).
            l.session = session.is_match(&l.text) && !keyed(&l.text);
            l.plan = plan.is_match(&l.text);
        }
        // A line naming a row on a board or a validate item, then the lines a dry run kept an answer for.
        let all = self.leave_row_refs(all);
        let all = self.drop_validate_lines(all);
        let (k, all) = self.intake_replayed(all);
        ok &= k;
        // Typed already: filed as written. A session's follow-up and a `#plan` line go to the model.
        let (typed, ask): (Vec<Line>, Vec<Line>) = all
            .into_iter()
            .partition(|l| l.typed && !l.session && !l.plan);
        typed.iter().for_each(|l| self.file_typed(l));
        let size = fleet::budget::batch(&self.env, NAME, self.max).max(1) as usize;
        let take = &ask[..size.min(ask.len())];
        if ask.len() > take.len() {
            self.kept += (ask.len() - take.len()) as u32;
            self.over = true;
        }
        if take.is_empty() {
            return ok;
        }
        let r = self.route(take, None);
        // Capped: the next pass asks the same lines at the halved size. One line that caps alone
        // is refused, so it waits for the person. `capped` holds until a call fits, so a sweep
        // whose passes all capped ends FAILED.
        self.capped = false;
        if r == CALLS_RC_CAPPED && size > 1 {
            self.capped = true;
            self.kept += take.len() as u32;
            self.over = true;
        } else if r == CALLS_RC_CAPPED {
            self.failed += 1;
            self.note(
                "refused",
                &take[0].from,
                "too big for one call at the per-call cap",
                &take[0].text,
                "",
            );
        } else if r == fleet::EX_TEMPFAIL {
            self.kept += take.len() as u32;
        } else if r != 0 {
            ok = false;
        }
        ok
    }

    /// The runners hold that stops this sweep, if one is set: `runners` or `runners.<host>`, by
    /// `agent-hold check`. Only its exit 1 is a hold; a check that could not run is said.
    fn runners_held(&self) -> Option<String> {
        let host = format!("runners.{}", crate::config::system_hostname());
        for r in ["runners".to_string(), host] {
            let o = run_cmd(
                Command::new("agent-hold").args(["check", &r, "--no-caller"]),
                None,
            );
            match o.code {
                0 => {}
                1 => return Some(r),
                c => self.say(&format!(
                    "agent-hold check {r} failed (exit {c}); the sweep runs"
                )),
            }
        }
        None
    }

    /// The epoch a runners hold's `until:` ends it, which no save announces.
    fn hold_until(&self, res: &str) -> Option<i64> {
        let dir = agent_core::paths::env_path("AGENT_HOLD_DIR")
            .or_else(|| agent_core::store::dir("holds").ok())?;
        let text = std::fs::read_to_string(dir.join(res)).ok()?;
        let until = text.lines().find_map(|l| l.strip_prefix("until: "))?.trim();
        let t = chrono::DateTime::parse_from_rfc3339(until)
            .or_else(|_| chrono::DateTime::parse_from_str(until, "%Y-%m-%dT%H:%M:%S%z"));
        t.ok().map(|t| t.timestamp())
    }

    /// One sweep; its exit is 0, 1 (a step failed) or 75 (stopped at its budget).
    pub(super) fn sweep(&mut self, watch: bool) -> i32 {
        let (env, cmd, exe, max, prompts) = (
            self.env.clone(),
            self.cmd.clone(),
            self.exe.clone(),
            self.max,
            self.prompts.clone(),
        );
        let (flag, board_flag, record, outbox, vague_days, reason_list) = (
            self.flag.clone(),
            self.board_flag.clone(),
            self.record.clone(),
            self.outbox.clone(),
            self.vague_days,
            self.reason_list.take(),
        );
        let (dry, only, apply, only_hashes) = (
            self.dry,
            self.only.clone(),
            self.apply,
            self.only_hashes.clone(),
        );
        *self = Pass {
            env,
            cmd,
            exe,
            max,
            prompts,
            flag,
            board_flag,
            record,
            outbox,
            vague_days,
            reason_list,
            dry,
            only,
            apply,
            only_hashes,
            ..Default::default()
        };
        if watch {
            if let Some(res) = self.runners_held() {
                self.hold_wake = self.hold_until(&res);
                let or_until = if self.hold_wake.is_some() {
                    " or its until"
                } else {
                    ""
                };
                self.say(&format!(
                    "the {res} hold is set; the sweep waits for its release{or_until}"
                ));
                return 0;
            }
        }
        // An ask nobody answered in time drops its lines before this sweep reads them again.
        let mut ok = self.apply || self.vague_expire();
        for _ in 0..PASSES {
            let before = self.flag_state();
            self.over = false;
            ok &= if self.apply {
                self.intake_apply_pass()
            } else {
                self.pass()
            };
            if self.dry
                || self.apply
                || self.budget_stop
                || (!self.over && self.flag_state() == before)
            {
                break;
            }
        }
        ok &= self.vague_post();
        self.ask_wake = self.vague_wake();
        ok &= !self.capped;
        let rc = match (ok, self.budget_stop) {
            (false, _) => 1,
            (true, stop) => i32::from(stop) * fleet::EX_TEMPFAIL,
        };
        let batch = fleet::budget::batch(&self.env, NAME, self.max);
        self.summary = format!(
            "moved {} from the outbox, filed {}, left {}, refused {}, answered {}, asked you {}, dropped {}, improvements {}, batch {batch}",
            self.routed, self.filed, self.kept, self.failed, self.answered, self.asked, self.dropped, self.improved
        );
        self.say(&self.summary);
        if self.dry {
            return rc;
        }
        if !self.notes(&["ingest", "page"]).ok() {
            self.say("notes ingest page failed");
        }
        // A row waits for its plan: the planner runs as its own unit, so intake never waits on it.
        let _ = Command::new("agentctl-inbox-plan")
            .arg("--kick")
            .stdout(Stdio::null())
            .status();
        let handled =
            self.filed + self.routed + self.answered + self.asked + self.dropped + self.improved;
        let mut verdict = if handled > 0 { "WORKED" } else { "NOOP" };
        if rc == fleet::EX_TEMPFAIL {
            verdict = "BLOCKED";
            self.summary = format!("{}: {}", stop_word(), self.summary);
        }
        if rc == 1 {
            verdict = "FAILED";
        }
        // A sweep that handled a line says so in the record, so its moves and filings read as one run.
        if handled + self.kept + self.failed > 0 {
            fleet::queue::itemevent::chain_event(
                "intake",
                "sweep",
                "outbox",
                "inbox sweep",
                &[("--why", &self.summary)],
            );
        }
        if rc != 0 {
            // A stopped sweep leaves its lines waiting: the pipeline line's inbox node reads it from the record.
            let why = Some(fleet::proof::reasons(&self.whys))
                .filter(|w| !w.is_empty())
                .unwrap_or_else(|| self.summary.clone());
            fleet::queue::itemevent::chain_event(
                "intake",
                "sweep-stopped",
                "outbox",
                "inbox sweep",
                &[("--why", &why)],
            );
        }
        // An apply is the human's, run by hand: the runner's proof stays its own last sweep's.
        if !self.apply {
            fleet::proof::report(&self.env, NAME, verdict, &self.summary, &self.whys);
            self.agentctl_report(&[&format!("detail={}", self.summary), "next="]);
        }
        rc
    }

    /// `agentctl report --name inbox-triage <fields>`, a best effort.
    pub(super) fn agentctl_report(&self, fields: &[&str]) {
        let _ = Command::new("agentctl")
            .args(["report", "--name", NAME])
            .args(fields)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// `--answer <id>`: the human's answer to a which-project ask (ask-resume runs this, no model).
    /// A project moves the line to its inbox, where the next sweep files it; `drop` takes it out
    /// of the outbox. Any other answer leaves it, with why. A vague ask answers per line.
    pub(super) fn answer_ask(&mut self, id: &str) -> i32 {
        if !self.vague_records(Some(id)).is_empty() {
            return self.vague_answer(id);
        }
        let show = run_cmd(Command::new("agent-ask").args(["show", id]), None);
        let ans = first_word(&ask_field(&show.out, "answer"));
        if ans.is_empty() {
            self.say(&format!("ask {id}: no answer yet"));
            return 1;
        }
        let events = self.events().unwrap_or_default();
        let text = events
            .into_iter()
            .filter(|e| e.action == "asked" && e.why.as_deref() == Some(id))
            .map(|e| e.text)
            .last()
            .unwrap_or_default();
        if text.is_empty() {
            self.say(&format!("ask {id}: no outbox line was asked about with it"));
            return 1;
        }
        let ob: Vec<Value> = self
            .notes_json(&["outbox", "list", "--json"])
            .unwrap_or_default();
        let Some(raw) = ob
            .iter()
            .find(|o| field(o, "text") == text)
            .map(|o| field(o, "raw").to_string())
        else {
            self.say(&format!(
                "ask {id}: the line is no longer in the outbox: {text}"
            ));
            return 0;
        };
        if ans == "drop" {
            if self.dry {
                println!("would drop [outbox] {raw}");
                return 0;
            }
            let why = format!("not-work, ask {id}");
            if !self
                .notes(&["outbox", "drop", "--exact", "--why", &why, "--", &raw])
                .ok()
            {
                self.left(
                    "outbox",
                    &text,
                    "the answer drop could not be applied (notes outbox drop failed)",
                );
                return 1;
            }
            self.say(&format!("ask {id}: dropped {text}"));
            return 0;
        }
        let known = self.board(&[]).is_some_and(|b| {
            b["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| field(p, "project") == ans)
        });
        if !known {
            self.left(
                "outbox",
                &text,
                &format!("the answer '{ans}' names no project; tag it #p:<project>"),
            );
            return 0;
        }
        i32::from(
            self.move_out(&ans, &raw, &text, &format!("ask answer: {id}"), false)
                .is_err(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_key_is_read_past_the_lines_leading_tags() {
        assert!(!keyed("#from/x just words"));
        assert_eq!(
            keyed("#from/x check(alert): disk full"),
            Ere::new(BOARD_KEY_ERE).is_match("check(alert): disk full")
        );
    }

    #[test]
    fn a_line_reads_its_details_and_typed_flag() {
        let l = line_of(
            "p",
            &json!({"raw": "- a", "text": "a", "details": ["d"], "typed": true}),
        );
        assert_eq!(
            (l.from.as_str(), l.details, l.typed),
            ("p", vec!["d".to_string()], true)
        );
        assert!(untagged_or_missed(&json!({"raw": "x"}), &[]));
        assert!(untagged_or_missed(
            &json!({"raw": "x", "project": "q"}),
            &["x".into()]
        ));
        assert!(!untagged_or_missed(
            &json!({"raw": "x", "project": "q"}),
            &[]
        ));
    }
}
