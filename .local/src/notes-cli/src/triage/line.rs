//! The writes for one line: record it left or refused, move it out of the outbox, file it, drop
//! it, keep it as an improvement or an idea, answer a `#ask` line, and put a which-project ask to
//! the human. Every write is a `notes` verb (or `agent-queue`, `agent-ask`), so this never edits a
//! sheet; a refused line stays put, recorded so later sweeps pass it over until its words change.

use super::model::clean;
use super::vague::first_word;
use super::{field, run_cmd, Out, Pass, EX_NO_PROJECT};
use agent_core::day;
use fleet_base::ere::Ere;
use serde_json::Value;
use std::process::Command;

/// A session's own follow-up: a `#from/<by>` word.
pub(super) const SESSION_RE: &str = "(^|[[:space:]])#from/[^[:space:]]";
/// An outbox line answering a row by id: `<id>: <words>`.
pub(super) const ID_LINE_RE: &str = "^([a-z][a-z0-9]*-[0-9]+):[[:space:]]";
/// `notes ptask file`: the intake gate refused the row (QUEUE.md "Admission").
pub(super) const GATE_RC: i32 = fleet::board_keys::NOTES_ADD_GATED; // mechanism: the exit notes documents
/// `notes ptask file`: the board's door refused a row not ready (QUEUE.md "Board contract").
pub(super) const DOOR_RC: i32 = fleet::board_keys::NOTES_ADD_OUTBOX; // mechanism: the exit notes documents
/// The most "which project?" asks one sweep posts (`INBOX_ASK_PROJECT_MAX` sets another); provisional, revisit when a paste leaves lines over it.
const ASK_PROJECT_MAX: u32 = 5; // limit(order): the human answers a few asks a sweep; the rest wait their turn unrecorded
/// The open rows a line is shown as possible twins.
const SIMILAR_TOP: usize = 10; // mechanism: the twins a prompt shows, its size not an operator choice

pub(super) fn is_session(text: &str) -> bool {
    Ere::new(SESSION_RE).is_match(text)
}

/// An epic a session proposes: a session line whose words are `epic(<system>): <outcome>`.
pub(super) fn is_proposal(text: &str) -> bool {
    is_session(text) && super::link::untagged(text).starts_with("epic(")
}

/// The value `<flag> <value>` among `ptask file` args gives; a free-text value is skipped, so one
/// that reads as a flag is never taken for it.
pub(super) fn opt_arg(flag: &str, args: &[String]) -> String {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return args[i + 1].clone();
        }
        i += if matches!(args[i].as_str(), "--why" | "--as" | "--want") {
            2
        } else {
            1
        };
    }
    String::new()
}

/// The first row id a written row's marker carries in `ptask` output.
pub(super) fn row_id(out: &str) -> String {
    out.lines()
        .filter(|l| l.starts_with("  - [ ] "))
        .find_map(agent_core::sheet_rows::row_id)
        .unwrap_or_default()
}

/// A last line of `err` (else `dflt`), cleaned to 160 characters.
fn last_clean(err: &str, dflt: &str) -> String {
    clean(
        err.lines().last().filter(|l| !l.is_empty()).unwrap_or(dflt),
        160,
    )
}

impl Pass {
    /// A left, refused or asked line in the chain event log, which keeps it out of later sweeps
    /// until its words change. `near`: the projects the lines beside it went to.
    pub(super) fn note(&self, action: &str, from: &str, why: &str, text: &str, near: &str) {
        if self.dry {
            return;
        }
        let mut a = vec![
            "ingest", "record", "--action", action, "--from", from, "--why", why,
        ];
        if !near.is_empty() {
            a.extend(["--near", near]);
        }
        a.extend(["--", text]);
        if !self.notes(&a).ok() {
            self.say(&format!("{from}: not recorded as {action}: {text}"));
        }
    }

    /// A line the model passed over, counted and recorded.
    pub(super) fn left(&mut self, from: &str, text: &str, why: &str) {
        self.left_near(from, text, why, "");
    }

    pub(super) fn left_near(&mut self, from: &str, text: &str, why: &str, near: &str) {
        self.kept += 1;
        self.note("left", from, why, text, near);
    }

    /// A refusal: said, recorded against the line, counted.
    fn refused(&mut self, from: &str, said: &str, why: &str, text: &str) -> i32 {
        self.say(said);
        self.note("refused", from, why, text, "");
        self.failed += 1;
        1
    }

    /// One outbox line into `p`'s inbox, `why` on its `moved` event; `moved_raw` the line as the
    /// inbox now holds it (its `#p:` word gone). A name that is no project is refused, unless the
    /// line was `tagged` with it: then it is the caller's to route (Err EX_NO_PROJECT).
    pub(super) fn move_out(
        &mut self,
        p: &str,
        raw: &str,
        text: &str,
        why: &str,
        tagged: bool,
    ) -> Result<(), i32> {
        self.moved_raw = raw.to_string();
        if self.dry {
            println!("would move [outbox -> {p}] {raw}");
            self.routed += 1;
            return Ok(());
        }
        let o = self.notes(&["outbox", "move", "--project", p, "--why", why, "--", raw]);
        if o.ok() {
            print!("{}", o.out);
            let moved = o.out.lines().find_map(|l| l.strip_prefix("  line: "));
            self.moved_raw = moved.unwrap_or(raw).to_string();
            self.routed += 1;
            return Ok(());
        }
        if tagged && o.code == EX_NO_PROJECT {
            return Err(EX_NO_PROJECT);
        }
        let err = o.err.trim_end();
        let tail = if err.is_empty() {
            String::new()
        } else {
            format!(" ({err})")
        };
        Err(self.refused(
            "outbox",
            &format!("outbox: not moved to {p}, left in the outbox: {raw}{tail}"),
            &last_clean(err, "not moved"),
            text,
        ))
    }

    /// One `ptask file`, counted, `filed_id` the first row it wrote (or the open row a twin or
    /// `--dup` joined). 0, or GATE_RC (`gate_why` notes' words) and DOOR_RC (`door_why`) for the
    /// caller to leave or keep the line, recording nothing; else 1, the refusal recorded. The row
    /// is linked and regated on the board it was filed on, `--project`'s else `p`'s.
    pub(super) fn file_line(&mut self, p: &str, raw: &str, text: &str, args: &[String]) -> i32 {
        let on = Some(opt_arg("--project", args))
            .filter(|o| !o.is_empty())
            .unwrap_or_else(|| p.to_string());
        (self.filed_id, self.door_why, self.gate_why) = Default::default();
        if self.dry {
            let q: Vec<String> = args
                .iter()
                .map(|a| agent_core::conf::shell_quote(a))
                .collect();
            println!("would file [{p}] {raw}: {}", q.join(" "));
            self.filed += 1;
            return 0;
        }
        let mut a: Vec<&str> = vec!["ptask", p, "--exact", "file"];
        a.extend(args.iter().map(String::as_str));
        a.extend(["--", raw]);
        let o = self.notes(&a);
        if !o.out.is_empty() {
            println!("{}", o.out.trim_end_matches('\n'));
        }
        if o.ok() {
            let twin = o
                .out
                .lines()
                .find_map(|l| l.strip_prefix("  twin of open row "))
                .unwrap_or("");
            self.filed_id = [row_id(&o.out), twin.to_string(), opt_arg("--dup", args)]
                .into_iter()
                .find(|i| !i.is_empty())
                .unwrap_or_default();
            self.filed += 1;
            self.link_item(&on, &o.out);
            let id = self.filed_id.clone();
            self.regate_outbox(&on, raw, &id);
            return 0;
        }
        let err = o.err.trim_end();
        match o.code {
            GATE_RC => self.gate_why = err.to_string(),
            DOOR_RC => self.door_why = last_clean(err, ""),
            _ => {
                let tail = if err.is_empty() {
                    String::new()
                } else {
                    format!(" ({err})")
                };
                return self.refused(
                    p,
                    &format!("{p}: not filed, left in the inbox: {raw}{tail}"),
                    &last_clean(err, "refused"),
                    text,
                );
            }
        }
        o.code
    }

    /// The profile of a board's project, for `agent-queue link` and `outbox-filed`.
    fn profile_arg(&self, p: &str) -> Option<String> {
        let projects = self.board_v["projects"].as_array().into_iter().flatten();
        let prof = projects
            .filter(|r| field(r, "project") == p)
            .map(|r| field(r, "profile"))
            .next();
        prof.filter(|s| !s.is_empty())
            .map(|s| format!("profile={s}"))
    }

    /// A row written with the detail `item: <slug>` is agent-queue's story row for an item that
    /// ran with none, so `agent-queue link` marks it. A row for an item that already works another
    /// row is a second copy of its story, so it is dropped: that other row then
    /// stands for it in `filed_id` (empty on another board).
    fn link_item(&mut self, p: &str, out: &str) {
        let item = Ere::new("^ {4,}item: ([a-z0-9][a-z0-9.-]*)$");
        let slug = out
            .lines()
            .filter(|l| item.is_match(l))
            .map(|l| item.group(l, 1))
            .next_back()
            .unwrap_or_default();
        let id = row_id(out);
        if slug.is_empty() || id.is_empty() {
            return;
        }
        let show = run_cmd(
            Command::new("agent-queue").args(["show", &slug, "--json"]),
            None,
        );
        let had = serde_json::from_str::<Value>(&show.out)
            .ok()
            .map(|v| field(&v, "row").to_string())
            .unwrap_or_default();
        let here = format!("{p}:{id}");
        if !had.is_empty() && had != here {
            let why = format!("a second story row of item {slug}, which works {had}");
            let o = self.notes(&[
                "ptask", p, "--owner", "agent", "drop", "--why", &why, "--", &id,
            ]);
            if o.ok() {
                self.say(&format!("{p}: {id} dropped, {why}"));
                self.filed_id = had.strip_prefix(&format!("{p}:")).unwrap_or("").to_string();
            } else {
                self.say(&format!("{p}: {id} is {why}, and was not dropped ({}): notes ptask {p} --owner agent drop --why \"a second story row of item {slug}\" -- {id}", (o.err.clone() + &o.out).lines().last().unwrap_or("")));
            }
            return;
        }
        let prof = self.profile_arg(p);
        let mut a = vec!["link".to_string(), slug.clone(), here.clone()];
        a.extend(prof.clone());
        let o = run_cmd(Command::new("agent-queue").args(&a), None);
        if o.ok() {
            self.say(&format!("{p}: {id} is the row of item {slug}"));
        } else {
            self.say(&format!(
                "{p}: {id} not linked to item {slug} ({}): agent-queue {}",
                o.last(),
                a.join(" ")
            ));
        }
    }

    /// A line filed with `#from/<slug>` is the prerequisite the rows gated `#outbox/<slug>` wait
    /// on, so they now wait `#after/<id>` (`agent-queue outbox-filed`); a `#why/blocks-work` line
    /// is passed as the blocker. A failed move says so and never fails the filing.
    fn regate_outbox(&mut self, p: &str, raw: &str, id: &str) {
        let slug = super::route::follow_up_of(raw);
        if slug.is_empty() || id.is_empty() {
            return;
        }
        let mut a = vec![
            "outbox-filed".to_string(),
            slug.clone(),
            format!("{p}:{id}"),
        ];
        a.extend(self.profile_arg(p));
        if super::route::blocker_line(raw) {
            a.push("blocker=yes".into());
        }
        let o = run_cmd(Command::new("agent-queue").args(&a), None);
        if !o.ok() {
            self.say(&format!(
                "{p}: rows gated #outbox/{slug} not moved to #after/{id} ({}): agent-queue {}",
                o.last(),
                a.join(" ")
            ));
        } else if !o.out.trim().is_empty() {
            self.say(&format!(
                "{p}: {id} filed from {slug}: {}",
                o.out.replace('\n', " ")
            ));
        }
    }

    /// A session line leaves its outbox or inbox, recorded `dropped` with the reason. `quiet`
    /// records no refusal, so a line whose write already happened is tried again.
    fn remove_line(&mut self, from: &str, raw: &str, text: &str, why: &str, quiet: bool) -> bool {
        let o: Out = if from == "outbox" {
            self.notes(&["outbox", "drop", "--exact", "--why", why, "--", raw])
        } else {
            self.notes(&[
                "ptask", from, "--exact", "inbox", "drop", "--why", why, "--", raw,
            ])
        };
        if o.ok() {
            return true;
        }
        self.say(&format!("{from}: not dropped, left: {raw}"));
        if !quiet {
            self.note("refused", from, "the skip could not be applied", text, "");
        }
        self.failed += 1;
        false
    }

    /// A session line the model skipped leaves its outbox or inbox, so a follow-up nobody reads never waits there.
    pub(super) fn drop_session(&mut self, from: &str, raw: &str, text: &str, why: &str) -> bool {
        if self.dry {
            println!("would drop [{from}] {raw} ({why})");
        } else if !self.remove_line(from, raw, text, why, false) {
            return false;
        }
        self.dropped += 1;
        true
    }

    /// The `improvement` verdict's project: only a session's follow-up on a project of the board
    /// is kept (an inbox line's own project when the verdict names none); None when it is left.
    pub(super) fn improvement_dest(
        &mut self,
        from: &str,
        text: &str,
        dest: &str,
    ) -> Option<String> {
        if !is_session(text) {
            let why = "improvement verdict on a line that is not a session's";
            self.left(from, text, why);
            return None;
        }
        let dest = if from != "outbox" && dest.is_empty() {
            from
        } else {
            dest
        };
        if !self.on_board(dest) {
            let why = format!(
                "improvement of no project on the board: {}",
                or(dest, "none")
            );
            self.left(from, text, &why);
            return None;
        }
        Some(dest.to_string())
    }

    /// The `idea` verdict: the person's own outbox line about a project on the board moves word
    /// for word to its ideas.md; `notes outbox idea` refuses an agent's line, a look or a plan (2)
    /// or an unknown project (3), and such a line is left.
    pub(super) fn keep_idea(&mut self, from: &str, raw: &str, text: &str, dest: &str) -> bool {
        if from != "outbox" {
            self.left(
                from,
                text,
                "idea verdict on a line that is not in the outbox",
            );
            return false;
        }
        if !self.on_board(dest) {
            let none = if dest.is_empty() { "none" } else { dest };
            self.left(
                from,
                text,
                &format!("idea of no project on the board: {none}"),
            );
            return false;
        }
        if self.dry {
            println!("would keep idea [{dest}] {raw}");
            return true;
        }
        match self
            .notes(&["outbox", "idea", "--project", dest, "--", raw])
            .code
        {
            0 => true,
            rc @ (2 | 3) => {
                self.left(
                    from,
                    text,
                    &format!("idea refused by notes outbox idea (exit {rc})"),
                );
                false
            }
            _ => {
                self.say(&format!("outbox: idea not moved, left: {raw}"));
                self.failed += 1;
                false
            }
        }
    }

    pub(super) fn on_board(&self, p: &str) -> bool {
        self.board_v["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| field(r, "project") == p)
    }

    /// A session's nice-to-have goes to `dest`'s improvements.md (`notes improve`) and leaves its
    /// outbox or inbox, the write first. Health work `notes improve` refuses (exit 3) is left.
    pub(super) fn improve_line(
        &mut self,
        from: &str,
        raw: &str,
        text: &str,
        dest: &str,
        why: &str,
    ) -> bool {
        let rc = if self.dry {
            self.notes(&["improve", dest, "--check", "--", text]).code
        } else {
            self.notes(&["improve", dest, "--why", why, "--", text])
                .code
        };
        if rc == 3 {
            self.left(from, text, "board work, not an improvement");
            return false;
        }
        if self.dry {
            println!("would improve [{from} -> {dest}] {raw} ({why})");
        } else if rc != 0 {
            self.say(&format!(
                "{from}: not kept as an improvement of {dest}, left: {raw}"
            ));
            self.why("notes improve failed");
            self.failed += 1;
            return false;
        } else if !self.remove_line(
            from,
            raw,
            text,
            &format!("improvement: kept in {dest} improvements.md"),
            true,
        ) {
            return false;
        }
        self.improved += 1;
        true
    }

    /// An outbox line marked for a look (`ask`, a quick answer; `investigate`, a longer one): one
    /// read-only call answers it and `notes outbox answer` writes question and answer to today's
    /// notes inbox. A failed call leaves the line for the next sweep; no block, the cap or no
    /// question records it refused, so it waits for the person.
    pub(super) fn ask_line(
        &mut self,
        look: &str,
        raw: &str,
        question: &str,
        text: &str,
        details: &str,
    ) -> i32 {
        let investigate = look == "investigate";
        let (cmd, lines) = look_cmd(investigate);
        let q = clean(question, usize::MAX)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if q.is_empty() {
            return self.refuse_look(&format!("the #{look} line holds no question"), text);
        }
        if self.dry {
            let verb = if investigate { "investigate" } else { "answer" };
            println!("would {verb} [outbox] {raw}");
            self.answered += 1;
            return 0;
        }
        let ev = (lines - 4).to_string();
        let vars = [
            ("investigate", if investigate { "1" } else { "" }),
            ("details", details),
            ("evidence_lines", ev.as_str()),
            ("q", q.as_str()),
        ];
        let out = match self.call_model("ask.md", &vars, 1, look, Some(cmd.as_slice())) {
            Ok(o) => o,
            Err(rc) if rc == super::capped() => {
                self.refuse_look("the answer call stopped at the per-call cap", text);
                return rc;
            }
            Err(rc) => return rc,
        };
        let reply = answer_block(&out, lines);
        if reply.trim().is_empty() {
            self.say(&format!(
                "outbox: the answer came back with no block, left: {raw}"
            ));
            return self.refuse_look("the model returned no answer block", text);
        }
        let input = format!("{reply}\n");
        if self
            .notes_in(&["outbox", "answer", "--", raw], Some(&input))
            .ok()
        {
            self.answered += 1;
            0
        } else {
            self.say(&format!("outbox: not answered, left in the outbox: {raw}"));
            self.failed += 1;
            1
        }
    }

    /// A look line recorded refused, so it waits for the person; 1 for the caller to return.
    fn refuse_look(&mut self, why: &str, text: &str) -> i32 {
        self.note("refused", "outbox", why, text, "");
        self.failed += 1;
        1
    }

    /// The human asked which project an outbox line is for, or to drop it, as an approval the
    /// judge may answer with the likeliest project. Recorded `asked` with the ask's id, which keeps the
    /// line out of later routing and is how `--answer` finds it. An answer given at post is applied here,
    /// once the record it is found by exists: a resume that ran before it found no line. Over the sweep's cap the line is only held for the
    /// rest of the sweep (`deferred`), so the next sweep asks it.
    pub(super) fn ask_project(
        &mut self,
        text: &str,
        why: &str,
        context: &str,
        projects: &[String],
    ) {
        let Some(first) = projects.first() else {
            self.left("outbox", text, or(why, "unclear which project"));
            return;
        };
        if self.asked >= super::env_or("INBOX_ASK_PROJECT_MAX", ASK_PROJECT_MAX) {
            self.kept += 1;
            self.deferred.insert(text.to_string());
            return;
        }
        let q = project_question(text);
        if self.dry {
            println!("would ask [{}] {q}", projects.join(" "));
            self.asked += 1;
            return;
        }
        let why = or(why, "the likeliest of the projects it could be");
        let o = post_project_ask(first, why, context, projects, &q);
        let id = o.out.lines().last().unwrap_or("").to_string();
        if o.ok() && !id.is_empty() {
            self.note("asked", "outbox", &id, text, "");
            self.asked += 1;
            if !ask_answer(&id).is_empty() {
                // Marked first, so ask-resume does not run the same move beside this one.
                run_cmd(Command::new("agent-ask").args(["mark-resumed", &id]), None);
                self.answer_ask(&id);
            }
            return;
        }
        self.say(&format!(
            "outbox: the which-project ask did not post: {}",
            o.err.lines().last().unwrap_or("")
        ));
        self.left(
            "outbox",
            text,
            &format!("unclear which project (likeliest {first}); the ask did not post"),
        );
    }

    /// An outbox line `<id>: <words>`, with no model: its words join the open row as a dup does,
    /// and a decide row is closed by it. No open row is left.
    pub(super) fn answer(&mut self, id: &str, raw: &str, text: &str, board: &Value) -> bool {
        let rows = board["rows"].as_array().into_iter().flatten();
        let Some(r) = rows
            .into_iter()
            .find(|r| field(r, "id") == id && !r["owner"].is_null())
        else {
            self.left("outbox", text, &format!("no open row {id}"));
            return true;
        };
        let (p, lane, ty) = (
            field(r, "project").to_string(),
            field(r, "owner").to_string(),
            field(r, "type").to_string(),
        );
        let how = format!("id answer: {id}");
        if self.move_out(&p, raw, text, &how, false).is_err() {
            return false;
        }
        let raw = self.moved_raw.clone();
        let args: Vec<String> = ["--dup", id, "--owner", &lane, "--why", &how]
            .map(String::from)
            .to_vec();
        if self.file_line(&p, &raw, text, &args) != 0 {
            return false;
        }
        if ty != "decide" {
            return true;
        }
        let proof = format!("ingest:{}", day::text(day::today()));
        self.pt(&p, &lane, &["done", id, "--proof", &proof])
    }

    /// The open rows closest to a project's inbox line, `n<TAB>id<TAB>percent<TAB>lane<TAB>text`,
    /// best first; the lane is `agent` for a row with `#owner/agent`. None (said) when the read
    /// failed: a line shown no candidates would be filed with no dedupe.
    pub(super) fn similar_rows(&self, n: usize, p: &str, text: &str) -> Option<Vec<String>> {
        let top = SIMILAR_TOP.to_string();
        let o = self.notes(&["ptask", p, "similar", "--top", &top, "--", text]);
        if !o.ok() {
            self.say(&format!("{p}: notes ptask similar failed: {}", o.last()));
            return None;
        }
        let mut rows: Vec<(i64, String)> = o
            .out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(3, '\t').collect();
                let [id, pct, t] = f[..] else { return None };
                let lane = if format!(" {t} ").contains(" #owner/agent ") {
                    "agent"
                } else {
                    "human"
                };
                (id != "-").then(|| {
                    (
                        pct.trim().parse::<i64>().unwrap_or(0),
                        format!("{n}\t{id}\t{pct}\t{lane}\t{t}"),
                    )
                })
            })
            .collect();
        rows.sort_by_key(|(pct, _)| std::cmp::Reverse(*pct));
        Some(rows.into_iter().take(SIMILAR_TOP).map(|(_, l)| l).collect())
    }

    /// The types a row may take (`notes row types`); None (said) when it fails, since an empty
    /// list would let the model file any type.
    pub(super) fn row_types(&mut self) -> Option<String> {
        let o = self.notes(&["row", "types"]);
        if o.ok() && !o.out.trim().is_empty() {
            return Some(o.out.trim_end().to_string());
        }
        self.fail("notes row types failed");
        None
    }
}

/// The projects whose code lives in another project's repo, `name (in repo)`, from the registry.
pub(super) fn shared_repos() -> String {
    let Some(reg) = project_map::cached() else {
        return String::new();
    };
    let named: Vec<String> = reg
        .trackers()
        .filter_map(|(k, v)| {
            v.get("repo")
                .and_then(Value::as_str)
                .filter(|r| *r != k)
                .map(|r| format!("{k} (in {r})"))
        })
        .collect();
    named.join(", ")
}

/// The project of the asks a line names by id (six letters and digits, found in the store),
/// when all of them are on that one project; None when it names none, or asks on two projects.
pub(super) fn ask_project_of(text: &str) -> Option<String> {
    let words: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_-".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let root = agent_core::asks::root();
    let mut p: Option<String> = None;
    for w in words
        .split_whitespace()
        .filter(|w| w.len() == 6 && w.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        let Some(f) = agent_core::asks::find(&root, w) else {
            continue;
        };
        let dir = f
            .parent()
            .and_then(|d| d.file_name())
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        match &p {
            Some(q) if *q != dir => return None,
            _ => p = Some(dir),
        }
    }
    p
}

/// The command a look runs and the lines its answer keeps: an investigation gets more of both.
fn look_cmd(investigate: bool) -> (Vec<String>, usize) {
    let (var, turns, lines) = if investigate {
        ("INBOX_INVESTIGATE_CMD", 25, 30)
    } else {
        ("INBOX_ASK_CMD", 8, 12)
    };
    let dflt = format!(
        "agentctl-run --agent {} --role observe --context full --max-turns {turns}",
        super::NAME
    );
    (super::words(var, &dflt), lines)
}

/// `s`, or `dflt` when it is empty.
pub(super) fn or<'a>(s: &'a str, dflt: &'a str) -> &'a str {
    if s.is_empty() {
        dflt
    } else {
        s
    }
}

/// The which-project question, the line cut to 100 characters.
fn project_question(text: &str) -> String {
    let t = if text.chars().count() <= 100 {
        text.to_string()
    } else {
        format!("{}...", text.chars().take(97).collect::<String>())
    };
    format!("Which project is this outbox line for: \"{t}\"?")
}

/// Posts the which-project ask, recommending the first project; resumed by `--answer`.
fn post_project_ask(first: &str, why: &str, context: &str, projects: &[String], q: &str) -> Out {
    let mut opts: String = projects
        .iter()
        .map(|p| format!("{p}=file it on {p}|"))
        .collect();
    opts += "drop=take the line out of the outbox, it needs no row";
    // Names every option's project, so a name like zmk_config is not refused as an undefined term.
    let sep = if context.is_empty() { "" } else { ". " };
    let context = format!(
        "{context}{sep}The projects it could go to: {}",
        projects.join(" ")
    );
    post_ask(first, &opts, first, why, &context, q)
}

/// Who the ask is from. Never the runner's own name: a runner with a pending ask under its name reads
/// as blocked on it (fleet `proof.rs`).
const ASKER: &str = "inbox-triage-ask";

/// The first word of ask `id`'s answer, empty while it waits.
pub(super) fn ask_answer(id: &str) -> String {
    let show = run_cmd(Command::new("agent-ask").args(["show", id]), None);
    first_word(agent_core::line_value(&show.out, "answer"))
}

/// `agent-ask post` of an approval the sweep resumes with `--answer`. One that recommends dropping
/// lines waits for the human's own yes: only they know what their words meant.
pub(super) fn post_ask(p: &str, opts: &str, rec: &str, why: &str, context: &str, q: &str) -> Out {
    run_cmd(&mut ask_cmd(p, opts, rec, why, context, q), None)
}

/// Not this runner's session or pane: the ask is the lines', and the runner must not read as blocked
/// on it.
fn ask_cmd(p: &str, opts: &str, rec: &str, why: &str, context: &str, q: &str) -> Command {
    let mut c = Command::new("agent-ask");
    c.env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("AGENTCTL_NAME");
    c.args([
        "post",
        "--kind",
        "approval",
        "--project",
        p,
        "--options",
        opts,
    ]);
    c.args(["--recommend", rec, "--why", why, "--context", context]);
    if rec == "drop" {
        c.arg("--human-yes");
    }
    c.args(["--agent", ASKER]);
    c.args(["--resume", "run:notes inbox-triage --answer", "--", q]);
    c
}

/// The answer between INBOX-ANSWER-START and -END, cleaned to printable lines of 300 characters,
/// its first `lines` lines.
fn answer_block(out: &str, lines: usize) -> String {
    let body = out
        .lines()
        .skip_while(|l| *l != "INBOX-ANSWER-START")
        .skip(1)
        .take_while(|l| *l != "INBOX-ANSWER-END");
    body.map(|l| clean(l, 300))
        .take(lines)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn an_ask_names_its_poster_and_never_the_runner() {
        let c = ask_cmd("demo", "a=b", "a", "why", "context", "q?");
        let args: Vec<_> = c.get_args().collect();
        assert!(args.windows(2).any(|w| w == ["--agent", ASKER]));
        assert_ne!(ASKER, super::super::NAME);
    }

    #[test]
    fn opt_arg_skips_free_text_values() {
        assert_eq!(
            opt_arg("--dup", &s(&["--why", "--dup x", "--dup", "ar-1"])),
            "ar-1"
        );
        assert_eq!(opt_arg("--project", &s(&["--owner", "agent"])), "");
    }

    #[test]
    fn row_id_reads_the_first_written_marker() {
        let out = "filed x\n  - [ ] fix(a): b <!-- id:ar-12 -->\n  - [ ] c <!-- id:ar-13 -->\n";
        assert_eq!(row_id(out), "ar-12");
        assert_eq!(row_id("  twin of open row ar-4\n"), "");
    }

    #[test]
    fn a_proposal_is_a_session_epic() {
        assert!(is_proposal("#agent epic(notes): one outcome #from/s1"));
        assert!(!is_proposal("epic(notes): one outcome"));
        assert!(!is_proposal("fix(notes): x #from/s1"));
    }

    #[test]
    fn the_answer_block_is_cut_to_its_lines() {
        let out = "x\nINBOX-ANSWER-START\na \u{2014} b\nc\nd\nINBOX-ANSWER-END\ny";
        assert_eq!(answer_block(out, 2), "a  -  b\nc");
        assert_eq!(answer_block("none", 2), "");
    }

    /// A dry pass on a board of project `p` (profile home) and `q` (no profile).
    fn dry() -> Pass {
        Pass {
            dry: true,
            board_v: serde_json::json!({"projects": [{"project": "p", "profile": "home"}, {"project": "q"}]}),
            ..Default::default()
        }
    }

    #[test]
    fn an_improvement_is_a_sessions_and_goes_to_a_project_of_the_board() {
        let mut p = dry();
        let mut dest = |from: &str, text: &str, d: &str| p.improvement_dest(from, text, d);
        let mine = "nicer colors #from/s1";
        assert_eq!(dest("outbox", mine, "p").as_deref(), Some("p"));
        // an inbox line with no project named is its own project's
        assert_eq!(dest("q", mine, "").as_deref(), Some("q"));
        assert_eq!(dest("q", mine, "p").as_deref(), Some("p"));
        assert_eq!(dest("outbox", mine, ""), None);
        assert_eq!(dest("outbox", mine, "gone"), None);
        assert_eq!(dest("p", "nicer colors", "p"), None); // a person's own words
        assert_eq!(p.kept, 3);
    }

    #[test]
    fn an_idea_is_kept_from_the_outbox_for_a_project_of_the_board() {
        let mut p = dry();
        assert!(p.keep_idea("outbox", "- x", "x", "p"));
        assert_eq!(p.kept, 0);
        assert!(!p.keep_idea("p", "- x", "x", "p"));
        assert!(!p.keep_idea("outbox", "- x", "x", "gone"));
        assert!(!p.keep_idea("outbox", "- x", "x", ""));
        assert_eq!(p.kept, 3);
    }

    #[test]
    fn a_projects_profile_is_named_only_when_it_has_one() {
        let p = dry();
        assert_eq!(p.profile_arg("p").as_deref(), Some("profile=home"));
        assert_eq!(p.profile_arg("q"), None);
        assert_eq!(p.profile_arg("gone"), None);
    }

    #[test]
    fn a_line_that_answers_a_row_joins_it_only_while_the_row_is_open() {
        let board = serde_json::json!({"rows": [
            {"id": "ar-1", "project": "p", "owner": "agent", "type": "fix"},
            {"id": "ar-2", "project": "p", "owner": null, "type": "fix"},
            {"id": "ar-3", "project": "q", "owner": "human", "type": "decide"}
        ]});
        let mut p = dry();
        for (id, moved, left) in [
            ("ar-1", 1, 0),
            ("ar-2", 1, 1),
            ("ar-9", 1, 2),
            ("ar-3", 2, 2),
        ] {
            assert!(p.answer(id, "- x", "x", &board), "{id}");
            assert_eq!((p.routed, p.filed, p.kept), (moved, moved, left), "{id}");
        }
    }

    #[test]
    fn a_long_line_is_cut_in_its_which_project_question() {
        let quoted = |n: usize| {
            let q = project_question(&"x".repeat(n));
            q.split('"').nth(1).unwrap().to_string()
        };
        assert_eq!(quoted(100), "x".repeat(100));
        assert_eq!(quoted(101), format!("{}...", "x".repeat(97)));
    }

    #[test]
    fn an_investigation_gets_more_turns_and_lines_than_a_quick_look() {
        let turns = |investigate| {
            let (cmd, lines) = look_cmd(investigate);
            (cmd.last().unwrap().clone(), lines)
        };
        assert_eq!(turns(true), ("25".to_string(), 30));
        assert_eq!(turns(false), ("8".to_string(), 12));
    }

    #[test]
    fn a_refusals_reason_is_its_last_line_else_the_default() {
        assert_eq!(last_clean("one\ntwo", "d"), "two");
        assert_eq!(last_clean("one\n\n", "d"), "d");
        assert_eq!(last_clean("", "d"), "d");
        assert_eq!((or("", "d"), or("s", "d")), ("d", "s"));
    }

    #[test]
    fn a_look_with_no_question_is_refused_and_one_with_words_is_answered() {
        let mut p = dry();
        assert_eq!(p.ask_line("ask", "- x", " \t ", "x", ""), 1);
        assert_eq!((p.failed, p.answered), (1, 0));
        for look in ["ask", "investigate"] {
            assert_eq!(p.ask_line(look, "- x", "why is it red", "x", ""), 0);
        }
        assert_eq!((p.failed, p.answered), (1, 2));
    }

    #[test]
    fn a_sweep_asks_which_project_up_to_its_cap_and_holds_the_rest_for_the_next() {
        let mut p = dry();
        p.ask_project("nobody knows", "", "", &[]);
        assert_eq!((p.asked, p.kept, p.deferred.len()), (0, 1, 0));
        for n in 0..=ASK_PROJECT_MAX {
            p.ask_project(&format!("line {n}"), "", "", &s(&["p", "q"]));
        }
        assert_eq!((p.asked, p.kept), (ASK_PROJECT_MAX, 2));
        assert!(p.deferred.contains(&format!("line {ASK_PROJECT_MAX}")) && p.deferred.len() == 1);
    }

    #[test]
    fn every_free_text_value_is_skipped_when_an_option_is_read() {
        for free in ["--as", "--want", "--why"] {
            let args = s(&[free, "--dup", "--dup", "ar-1"]);
            assert_eq!(opt_arg("--dup", &args), "ar-1", "{free}");
        }
        assert_eq!(opt_arg("--dup", &s(&["--dup"])), "");
    }
}
