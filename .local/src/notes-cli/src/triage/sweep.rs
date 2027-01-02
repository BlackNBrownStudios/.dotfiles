//! One sweep: up to INBOX_TRIAGE_PASSES passes, until the inbox flag holds still and nothing is
//! over the batch, then the vague ask, the inbox page and the verdict. A pass splits the lists,
//! answers the outbox lines that need no model (a `#ask` or `#investigate` question, a `#p:` tag,
//! an ask id, a `<row id>: <words>` answer), gathers the rest with every switched-on project's
//! `## Inbox`, files the typed and the kept-answer lines, and routes one batch through the model.
//! `--answer` applies the human's answer to a which-project ask a sweep posted.

use super::line::{ask_project_of, is_session, ID_LINE_RE, SESSION_RE};
use super::model::jstr;
use super::seen::Seen;
use super::vague::first_word;
use super::{
    capped, field, outcome, run_cmd, stop_word, Args, Line, Pass, EX_NO_PROJECT, NAME, NOTES,
};
use anyhow::Result;
use fleet::board_keys::BOARD_KEY_ERE;
use fleet_base::ere::Ere;
use serde_json::Value;
use std::collections::HashSet;
use std::process::Stdio;

/// The most passes one sweep makes while saves keep coming or lines are over the batch, unless
/// `INBOX_TRIAGE_PASSES` sets another.
const PASSES: u32 = 3; // mechanism: a pass re-reads only what its own writes moved; a fourth finds nothing new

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

/// Marks each line a session's or a `#plan` line. A key fleet-bench files a red row by is filed
/// as written, never retitled by the model, so fleet-triage's retire (src/triage/retire.rs) closes the row by that title once its
/// red clears. So is a runner's own row (`gate/runner_row.rs`), which the gate knows by its title.
fn mark_lines(all: &mut [Line]) {
    let session = Ere::new(SESSION_RE);
    let plan = Ere::icase("(^|[[:space:]])#plan([[:space:]]|$)");
    for l in all {
        l.session = session.is_match(&l.text)
            && !keyed(&l.text)
            && !crate::gate::runner_row::admits_line(&l.text, &l.text);
        l.plan = plan.is_match(&l.text);
    }
}

/// The epoch the hold written in `file` ends at; None when it names none.
fn until_in(file: &std::path::Path) -> Option<i64> {
    let text = std::fs::read_to_string(file).ok()?;
    let until = text.lines().find_map(|l| l.strip_prefix("until: "))?.trim();
    crate::moment::instant(until).map(|t| t.as_second())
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
        let only = self.only.clone();
        for p in sheets.iter().filter(|p| only.is_empty() || **p == only) {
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
        // A `#ask` or `#investigate` line is a question, not work: it is answered and leaves the outbox.
        let ok = !self.only.is_empty() || self.answer_looks(ob, seen);
        ob.retain(|o| jstr(o.get("look")).is_empty());
        let ok = self.drop_item_copies(ob, seen) && ok;
        self.move_tagged(ob, seen, missed) && ok
    }

    /// Answers each fresh look line; false when one failed for another reason than a tempfail.
    fn answer_looks(&mut self, ob: &[Value], seen: &Seen) -> bool {
        let mut ok = true;
        let looks = ob
            .iter()
            .filter(|o| !jstr(o.get("look")).is_empty() && !seen.has("outbox", field(o, "text")));
        for o in looks {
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
            ok &= rc == 0 || rc == fleet_base::EX_TEMPFAIL;
            if self.budget_stop {
                break;
            }
        }
        ok
    }

    /// A line copying a queue item's story (an epic's verify, a `check(validate): ...` line whose
    /// validate item is already live or done) is dropped before a `#p:` tag moves it onto a sheet.
    /// False when one could not be checked or dropped.
    fn drop_item_copies(&mut self, ob: &mut Vec<Value>, seen: &Seen) -> bool {
        let only = self.only.clone();
        let cands: Vec<Line> = ob
            .iter()
            .filter(|o| only.is_empty() || field(o, "project") == only)
            .filter(|o| !seen.has("outbox", field(o, "text")))
            .map(|o| line_of("outbox", o))
            .collect();
        let (ok, kept) = self.drop_item_lines(cands.clone());
        let kept: HashSet<String> = kept.into_iter().map(|l| l.raw).collect();
        let gone: HashSet<String> = cands
            .into_iter()
            .map(|l| l.raw)
            .filter(|r| !kept.contains(r))
            .collect();
        ob.retain(|o| !gone.contains(field(o, "raw")));
        ok
    }

    /// A `#p:` line that names a project exactly moves with no model and is triaged from that
    /// inbox. One that names none goes to the model with the word as a hint (`missed`).
    fn move_tagged(&mut self, ob: &[Value], seen: &Seen, missed: &mut Vec<String>) -> bool {
        let only = self.only.clone();
        let tagged: Vec<(String, String, String)> = ob
            .iter()
            .filter(|o| {
                !field(o, "project").is_empty()
                    && (only.is_empty() || field(o, "project") == only)
                    && !seen.has("outbox", field(o, "text"))
            })
            .map(|o| {
                let f = |k| field(o, k).to_string();
                (f("project"), f("raw"), f("text"))
            })
            .collect();
        let mut ok = true;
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
            let Some(ap) = ask_project_of(&self.env.ask_root, &text) else {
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
        for e in self.events().into_iter().filter(|e| e.from == "outbox") {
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
        let mut all = Vec::new();
        if self.only.is_empty() {
            ok &= self.outbox_lines(&ob, &seen, &missed, &asked, &mut all);
        }
        ok &= self.inbox_lines(&mut all);
        all.retain(|l| !seen.has(&l.from, &l.text));
        mark_lines(&mut all);
        // A line naming a row on a board, an epic's verify or a validate item, then the lines a dry run kept an answer for.
        let all = self.leave_row_refs(all);
        let (k, all) = self.drop_item_lines(all);
        ok &= k;
        let (k, all) = self.intake_replayed(all);
        ok &= k;
        // Typed already: filed as written. A session's follow-up and a `#plan` line go to the model.
        let (typed, ask): (Vec<Line>, Vec<Line>) = all
            .into_iter()
            .partition(|l| l.typed && !l.session && !l.plan);
        typed.iter().for_each(|l| self.file_typed(l));
        self.route_some(&ask) && ok
    }

    /// The outbox lines for the model, pushed on `all`, after a `<id>: <words>` line answers its
    /// open row with no model; false when an answer failed.
    fn outbox_lines(
        &mut self,
        ob: &[Value],
        seen: &Seen,
        missed: &[String],
        asked: &HashSet<String>,
        all: &mut Vec<Line>,
    ) -> bool {
        let id_line = Ere::new(ID_LINE_RE);
        let ours = |o: &&Value| untagged_or_missed(o, missed);
        let answers: Vec<Value> = ob
            .iter()
            .filter(ours)
            .filter(|o| id_line.is_match(field(o, "text")) && !seen.has("outbox", field(o, "text")))
            .cloned()
            .collect();
        let board = self.board_v.clone();
        let mut ok = true;
        for o in answers {
            let id = id_line.group(field(&o, "text"), 1);
            ok &= self.answer(&id, field(&o, "raw"), field(&o, "text"), &board);
        }
        let rest = ob
            .iter()
            .filter(ours)
            .filter(|o| !id_line.is_match(field(o, "text")) && !asked.contains(field(o, "text")));
        for o in rest {
            let mut l = line_of("outbox", o);
            l.typed = false;
            l.hint = field(o, "project").to_string();
            l.near = seen.near.get(&l.text).cloned().unwrap_or_default();
            l.near.sort();
            l.near.dedup();
            all.push(l);
        }
        ok
    }

    /// Each project inbox's lines with a switch on, pushed on `all`; false when one could not be read.
    fn inbox_lines(&mut self, all: &mut Vec<Line>) -> bool {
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
        let mut ok = true;
        for p in inboxes {
            self.report_item(&p);
            match self.project_inbox(&p) {
                Some(lines) => all.extend(lines),
                None => ok = false,
            }
        }
        ok
    }

    /// Routes the first batch of `ask` at the budget's size; the rest wait for the next pass.
    fn route_some(&mut self, ask: &[Line]) -> bool {
        let size = fleet::budget::batch(&self.env, NAME, self.max).max(1) as usize;
        let take = &ask[..size.min(ask.len())];
        if ask.len() > take.len() {
            self.kept += (ask.len() - take.len()) as u32;
            self.over = true;
        }
        if take.is_empty() {
            return true;
        }
        let rc = self.route(take, None);
        self.routed_some(rc, size, take)
    }

    /// What the call over batch `take` leaves the sweep, by its exit `r` at batch size `size`;
    /// false when it failed.
    fn routed_some(&mut self, r: i32, size: usize, take: &[Line]) -> bool {
        // Capped: the next pass asks the same lines at the halved size. One line that caps alone
        // is refused, so it waits for the person. `capped` holds until a call fits, so a sweep
        // whose passes all capped ends FAILED.
        self.capped = false;
        if r == capped() && size > 1 {
            self.capped = true;
            self.kept += take.len() as u32;
            self.over = true;
        } else if r == capped() {
            self.failed += 1;
            let why = "too big for one call at the per-call cap";
            self.note("refused", &take[0].from, why, &take[0].text, "");
        } else if r == fleet_base::EX_TEMPFAIL {
            self.kept += take.len() as u32;
        } else if r != 0 {
            return false;
        }
        true
    }

    /// The runners hold that stops this sweep, if one is set: `runners` or `runners.<host>`, by
    /// `agent-hold check`. Only its exit 1 is a hold; a check that could not run is said.
    fn runners_held(&self) -> Option<String> {
        let host = format!("runners.{}", agent_core::host::short_name());
        for r in ["runners".to_string(), host] {
            let o = run_cmd(
                self.tool("agent-hold").args(["check", &r, "--no-caller"]),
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
        until_in(&dir.join(res))
    }

    /// One sweep; its exit is 0, 1 (a step failed) or 75 (stopped at its budget).
    pub(super) fn sweep(&mut self, watch: bool) -> i32 {
        self.reset();
        if watch && self.held() {
            return 0;
        }
        // An ask nobody answered in time drops its lines before this sweep reads them again.
        let mut ok = self.apply || self.vague_expire();
        ok &= self.passes();
        ok &= self.vague_post();
        self.ask_wake = self.vague_wake();
        ok &= !self.capped;
        let rc = self.verdict(!ok);
        let batch = fleet::budget::batch(&self.env, NAME, self.max);
        self.summary = format!(
            "moved {} from the outbox, filed {}, left {}, refused {}, answered {}, asked you {}, dropped {}, improvements {}, batch {batch}",
            self.routed, self.filed, self.kept, self.failed, self.answered, self.asked, self.dropped, self.improved
        );
        self.say(&self.summary);
        if !self.dry {
            self.record_sweep(rc);
        }
        rc
    }

    /// A new sweep's state: the run's settings kept, every count and the last sweep's state cleared.
    fn reset(&mut self) {
        let old = std::mem::take(self);
        *self = Pass {
            bin: old.bin,
            env: old.env,
            cmd: old.cmd,
            exe: old.exe,
            max: old.max,
            prompts: old.prompts,
            flag: old.flag,
            board_flag: old.board_flag,
            record: old.record,
            outbox: old.outbox,
            vague_days: old.vague_days,
            reason_list: old.reason_list,
            dry: old.dry,
            only: old.only,
            apply: old.apply,
            only_hashes: old.only_hashes,
            ..Default::default()
        };
    }

    /// A watch's sweep waits while a runners hold is set, waking at its until when it has one.
    fn held(&mut self) -> bool {
        let Some(res) = self.runners_held() else {
            return false;
        };
        self.hold_wake = self.hold_until(&res);
        let or_until = if self.hold_wake.is_some() {
            " or its until"
        } else {
            ""
        };
        self.say(&format!(
            "the {res} hold is set; the sweep waits for its release{or_until}"
        ));
        true
    }

    /// Up to PASSES passes, until one changes no switch and leaves nothing over its batch.
    fn passes(&mut self) -> bool {
        let mut ok = true;
        for _ in 0..super::env_or("INBOX_TRIAGE_PASSES", PASSES) {
            let before = self.flag_state();
            self.over = false;
            ok &= if self.apply {
                self.intake_apply_pass()
            } else {
                self.pass()
            };
            let settled = !self.over && self.flag_state() == before;
            if self.dry || self.apply || self.budget_stop || settled {
                break;
            }
        }
        ok
    }

    /// A real sweep's record: the ingest page, the planner kicked, its chain events, and (unless
    /// an apply) the runner's proof and report.
    fn record_sweep(&mut self, rc: i32) {
        if !self.notes(&["ingest", "page"]).ok() {
            self.say("notes ingest page failed");
        }
        // A row waits for its plan: the planner runs as its own unit, so intake never waits on it.
        let _ = fleet_base::status(
            self.tool(NOTES)
                .args(["inbox-plan", "--kick"])
                .stdout(Stdio::null()),
        );
        let handled =
            self.filed + self.routed + self.answered + self.asked + self.dropped + self.improved;
        if rc == fleet_base::EX_TEMPFAIL {
            self.summary = format!("{}: {}", stop_word(), self.summary);
        }
        let chain = |what: &str, why: &str| {
            fleet::queue::itemevent::chain_event(
                "intake",
                what,
                "outbox",
                "inbox sweep",
                &[("--why", why)],
            );
        };
        // A sweep that handled a line says so in the record, so its moves and filings read as one run.
        if handled + self.kept + self.failed > 0 {
            chain("sweep", &self.summary);
        }
        if rc != 0 {
            // A stopped sweep leaves its lines waiting: the pipeline line's inbox node reads it from the record.
            let why = Some(fleet::proof::reasons(&self.whys))
                .filter(|w| !w.is_empty())
                .unwrap_or_else(|| self.summary.clone());
            chain("sweep-stopped", &why);
        }
        // An apply is the human's, run by hand: the runner's proof stays its own last sweep's.
        if !self.apply {
            fleet::proof::report(
                &self.env,
                NAME,
                outcome(rc, handled > 0),
                &self.summary,
                &self.whys,
            );
            self.agentctl_report(&[&format!("detail={}", self.summary), "next="]);
        }
    }

    /// `agentctl report --name inbox-triage <fields>`, a best effort.
    pub(super) fn agentctl_report(&self, fields: &[&str]) {
        let _ = fleet_base::status(
            self.tool("agentctl")
                .args(["report", "--name", NAME])
                .args(fields)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }

    /// `--answer <id>`: the human's answer to a which-project ask (ask-resume runs this, no model).
    /// A project moves the line to its inbox, where the next sweep files it; `drop` takes it out
    /// of the outbox. Any other answer leaves it, with why. A vague ask answers per line.
    pub(super) fn answer_ask(&mut self, id: &str) -> i32 {
        if !self.vague_records(Some(id)).is_empty() {
            return self.vague_answer(id);
        }
        let show = run_cmd(self.tool("agent-ask").args(["show", id]), None);
        let ans = first_word(agent_core::line_value(&show.out, "answer"));
        if ans.is_empty() {
            self.say(&format!("ask {id}: no answer yet"));
            return 1;
        }
        let Some((raw, text)) = self.asked_line(id) else {
            return 1;
        };
        if raw.is_empty() {
            return 0;
        }
        if ans == "drop" {
            return self.drop_answered(id, &raw, &text);
        }
        let known = self.board(&[]).is_some_and(|b| {
            b["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| field(p, "project") == ans)
        });
        if !known {
            let why = format!("the answer '{ans}' names no project; tag it #p:<project>");
            self.left("outbox", &text, &why);
            return 0;
        }
        let how = format!("ask answer: {id}");
        i32::from(self.move_out(&ans, &raw, &text, &how, false).is_err())
    }

    /// The outbox line ask `id` was put about, `(raw, text)`; raw is empty when the line has left
    /// the outbox (said), and None (said) when no line was asked about with it or the outbox does
    /// not read, so the answer is tried again.
    fn asked_line(&mut self, id: &str) -> Option<(String, String)> {
        let events = self.events();
        let text = events
            .into_iter()
            .filter(|e| e.action == "asked" && e.why.as_deref() == Some(id))
            .map(|e| e.text)
            .next_back()
            .unwrap_or_default();
        if text.is_empty() {
            self.say(&format!("ask {id}: no outbox line was asked about with it"));
            return None;
        }
        let ob: Vec<Value> = match self.notes_json(&["outbox", "list", "--json"]) {
            Ok(ob) => ob,
            Err(e) => {
                self.say(&format!("ask {id}: the outbox does not read: {e}"));
                return None;
            }
        };
        let raw = ob.iter().find(|o| field(o, "text") == text);
        let raw = raw.map(|o| field(o, "raw").to_string()).unwrap_or_default();
        if raw.is_empty() {
            self.say(&format!(
                "ask {id}: the line is no longer in the outbox: {text}"
            ));
        }
        Some((raw, text))
    }

    /// The `drop` answer takes the line out of the outbox.
    fn drop_answered(&mut self, id: &str, raw: &str, text: &str) -> i32 {
        if self.dry {
            println!("would drop [outbox] {raw}");
            return 0;
        }
        let why = format!("not-work, ask {id}");
        if !self
            .notes(&["outbox", "drop", "--exact", "--why", &why, "--", raw])
            .ok()
        {
            let why = "the answer drop could not be applied (notes outbox drop failed)";
            self.left("outbox", text, why);
            return 1;
        }
        self.say(&format!("ask {id}: dropped {text}"));
        0
    }
}

#[cfg(test)]
mod steps;
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_key_is_read_past_the_lines_leading_tags() {
        assert!(!keyed("#from/x just words"));
        assert!(!keyed("#from/x check(alert): disk full"));
        assert!(keyed("#from/x #high check(alert): disk-full prod firing"));
    }

    #[test]
    fn a_runners_own_row_is_filed_as_written_and_a_sessions_goes_to_the_model() {
        let prepare = "run(release): prepare game v1.2.0: open and land its release PR #size/s";
        let mut lines: Vec<Line> = ["release-cut", "abcdef01", "shepherd"]
            .iter()
            .map(|from| Line {
                text: format!("#agent #from/{from} {prepare}"),
                ..Default::default()
            })
            .collect();
        mark_lines(&mut lines);
        let session: Vec<bool> = lines.iter().map(|l| l.session).collect();
        assert_eq!(session, [false, true, true]);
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

    fn dry() -> Pass {
        Pass {
            dry: true,
            ..Default::default()
        }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-sweep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An outbox line as `notes outbox list --json` prints it; no project when `p` is empty.
    fn out(p: &str, text: &str) -> Value {
        let p = (!p.is_empty()).then_some(p);
        json!({"raw": format!("- [ ] {text}"), "text": text, "project": p, "typed": true})
    }

    fn seen(texts: &[&str]) -> Seen {
        Seen {
            seen: texts.iter().map(|t| format!("outbox\t{t}")).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_sessions_line_and_a_plan_line_are_marked_and_a_board_key_is_neither() {
        let mark = |text: &str| {
            let mut l = [Line {
                text: text.into(),
                ..Default::default()
            }];
            mark_lines(&mut l);
            (l[0].session, l[0].plan)
        };
        assert_eq!(mark("a nicer menu"), (false, false));
        assert_eq!(mark("#from/s1 a nicer menu"), (true, false));
        assert_eq!(
            mark("#from/s1 check(alert): disk-full prod firing"),
            (false, false)
        );
        assert_eq!(mark("a nicer menu #Plan"), (false, true));
        assert_eq!(mark("a nicer menu #planned"), (false, false));
    }

    #[test]
    fn a_line_waits_on_its_ask_while_that_is_its_newest_record() {
        let dir = temp("asked");
        let ev = |action: &str, from: &str, text: &str| {
            let e =
                json!({"ts": "2026-12-01T00:00:00Z", "action": action, "from": from, "text": text});
            format!("{e}\n")
        };
        let events = [
            ev("asked", "outbox", "waiting"),
            ev("asked", "outbox", "answered"),
            ev("left", "outbox", "answered"),
            ev("left", "outbox", "asked again"),
            ev("asked", "outbox", "asked again"),
            ev("asked", "p", "an inbox line"),
        ];
        std::fs::write(dir.join("ingest.jsonl"), events.concat()).unwrap();
        let mut p = dry();
        p.record = dir.join("ingest.jsonl");
        p.deferred.insert("over the cap".into());
        let want = ["waiting", "asked again", "over the cap"].map(String::from);
        assert_eq!(p.asked_texts(), HashSet::from(want));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_model_gets_the_outbox_lines_nothing_else_settles() {
        let mut p = dry();
        p.board_v = json!({"rows": [{"id": "ar-1", "project": "p", "owner": "agent"}]});
        let ob = [
            out("", "new"),
            out("gone", "its tag missed"),
            out("p", "tagged"),
            out("", "asked"),
            out("", "ar-1: yes"),
            out("", "ar-1: seen"),
        ];
        let mut s = seen(&["ar-1: seen"]);
        let near = ["q", "p", "q"].map(String::from).to_vec();
        s.near.insert("new".into(), near);
        let (missed, asked) = (
            ["- [ ] its tag missed".to_string()],
            HashSet::from(["asked".to_string()]),
        );
        let mut all = Vec::new();
        assert!(p.outbox_lines(&ob, &s, &missed, &asked, &mut all));
        let got: Vec<_> = all
            .iter()
            .map(|l| (l.text.as_str(), l.hint.as_str(), l.near.join(","), l.typed))
            .collect();
        let want = [
            ("new", "", "p,q".to_string(), false),
            ("its tag missed", "gone", String::new(), false),
        ];
        assert_eq!(got, want);
        // the answer to a row's id joined that row, with no model
        assert_eq!((p.routed, p.filed), (1, 1));
    }

    #[test]
    fn a_tagged_line_moves_unless_it_waits_or_is_another_projects() {
        let ob = [out("p", "a"), out("q", "b"), out("p", "seen"), out("", "c")];
        let moved = |only: &str| {
            let mut p = dry();
            p.only = only.into();
            assert!(p.move_tagged(&ob, &seen(&["seen"]), &mut Vec::new()));
            p.routed
        };
        assert_eq!((moved(""), moved("p"), moved("z")), (2, 1, 0));
    }

    #[test]
    fn a_copy_of_a_queue_items_story_leaves_the_outbox() {
        let verify = |id: &str| {
            format!("#agent #from/fleet-dispatch check(epics): verify {id} the menu opens #of/{id} #owner/agent")
        };
        let ob = [
            out("p", &verify("sc-1")),
            out("q", &verify("sc-2")),
            out("p", &verify("sc-3")),
            out("p", "a nicer menu"),
        ];
        let left = |only: &str| {
            let (mut p, mut ob) = (dry(), ob.to_vec());
            p.only = only.into();
            assert!(p.drop_item_copies(&mut ob, &seen(&[&verify("sc-3")])));
            (p.dropped, ob)
        };
        assert_eq!(left(""), (2, ob[2..].to_vec()));
        assert_eq!(left("p"), (1, ob[1..].to_vec()));
    }

    #[test]
    fn a_new_sweep_keeps_the_runs_settings_and_clears_the_last_ones_state() {
        let mut p = Pass {
            dry: true,
            apply: true,
            max: 7,
            vague_days: 9,
            only: "p".into(),
            only_hashes: vec!["h".into()],
            record: "r".into(),
            failed: 1,
            kept: 2,
            over: true,
            budget_stop: true,
            whys: vec!["w".into()],
            ..Default::default()
        };
        p.reset();
        assert!(p.dry && p.apply && !p.over && !p.budget_stop && p.whys.is_empty());
        assert_eq!((p.max, p.vague_days, p.failed, p.kept), (7, 9, 0, 0));
        assert_eq!((p.only.as_str(), p.only_hashes.len()), ("p", 1));
        assert_eq!(p.record, std::path::Path::new("r"));
    }

    #[test]
    fn a_left_line_is_asked_again_after_the_newest_of_the_binary_and_its_prompt() {
        let dir = temp("since");
        let (exe, prompt) = (dir.join("exe"), dir.join("route.md"));
        for (f, s) in [(&exe, 100), (&prompt, 200)] {
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
            std::fs::File::create(f).unwrap().set_modified(at).unwrap();
        }
        let mut p = dry();
        (p.exe, p.prompts) = (exe, dir.clone());
        assert_eq!(p.router_since(), 200);
        std::fs::remove_file(&prompt).unwrap();
        assert_eq!(p.router_since(), 100);
        p.flag = dir.join("flag");
        assert_eq!(p.flag_state(), "");
        std::fs::write(&p.flag, "3").unwrap();
        assert_eq!(p.flag_state(), "3");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(p.router_since(), 0);
    }

    #[test]
    fn a_calls_exit_says_whether_its_lines_wait_are_refused_or_failed() {
        let lines = [
            line_of("outbox", &out("", "a")),
            line_of("p", &out("", "b")),
        ];
        // (ok, capped, over, kept, failed)
        let after = |rc: i32, size: usize| {
            let mut p = dry();
            p.capped = true;
            let ok = p.routed_some(rc, size, &lines[..size.min(2)]);
            (ok, p.capped, p.over, p.kept, p.failed)
        };
        assert_eq!(after(0, 2), (true, false, false, 0, 0));
        assert_eq!(after(1, 2), (false, false, false, 0, 0));
        assert_eq!(
            after(fleet_base::EX_TEMPFAIL, 2),
            (true, false, false, 2, 0)
        );
        // the next pass asks them again at the halved size
        assert_eq!(after(capped(), 2), (true, true, true, 2, 0));
        // one line that caps alone is refused
        assert_eq!(after(capped(), 1), (true, false, false, 0, 1));
    }

    #[test]
    fn an_empty_batch_makes_no_call() {
        let mut p = dry();
        p.max = 5;
        assert!(p.route_some(&[]));
        assert_eq!((p.kept, p.over, p.failed), (0, false, 0));
    }
}
