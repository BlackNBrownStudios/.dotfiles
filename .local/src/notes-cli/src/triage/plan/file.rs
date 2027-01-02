//! A plan's writes: the line filed as its planned row (`ptask file --as`), its split rows
//! (`ptask add`), a held row's plan session, a backfill's brief, and each refusal on the record.

use super::super::field;
use super::super::line::{row_id, DOOR_RC, GATE_RC};
use super::super::model::{clean, jstr};
use super::super::route::{blocker_of, shaped};
use super::super::rows::line_words;
use super::super::Out;
use super::brief::{self, tail};
use super::Plan;
use crate::project_tasks::EXIT_NO_LINE;
use agent_core::conf::shell_quote;
use fleet_base::ere::Ere;
use serde_json::Value;
use std::process::{Command, Stdio};

/// The open row `ptask file` says the line joined (`  twin of open row <id>`), empty when none.
fn twin_of(out: &str) -> String {
    first_group(out, "^  twin of open row ([a-z][a-z0-9]*-[0-9][0-9]*)$").unwrap_or_default()
}

/// The planned row's `ptask file` arguments, its split rows and its size.
pub(super) struct Filing {
    args: Vec<String>,
    rows: Vec<String>,
    size: String,
    title: String,
}

impl Plan {
    /// Say and record a refusal of `text` on `p`; a backfill's names the row's details `sig`, so a
    /// row given more detail lines is briefed again.
    pub(super) fn refused(&mut self, p: &str, why: &str, text: &str, sig: &str) {
        let rec = if sig.is_empty() {
            why.to_string()
        } else {
            format!("backfill: {why} (details {sig})")
        };
        self.say(&format!("{p}: {text} ({why})"));
        self.why(&format!("{p}: {why}"));
        self.n.failed += 1;
        let args = [
            "ingest", "record", "--action", "refused", "--from", p, "--why", &rec, "--", text,
        ];
        if !self.dry && self.notes_rc(&args, true) != 0 {
            self.say(&format!("{p}: not recorded as refused: {text}"));
        }
    }

    /// Record a waiting line's refusal, which no pass asks about again, and drop a session's line
    /// (no #from/ is a person's, which stays), since nothing else would ever take it off the Inbox.
    /// A line too big for one row stays for its shaping session, and one the plan sized
    /// l is tagged #size/l first; one an open row waits on stays too: dropped, its gated
    /// row would start again with the blocker unowned. 3, or 1 when the drop failed.
    pub(super) fn line_refused(&mut self, row: &Value, why: &str, size: &str) -> i32 {
        let (from, raw) = (field(row, "from"), field(row, "raw"));
        let mut text = field(row, "text").to_string();
        let mut requested = row["requested"] == true;
        if !requested && size == "l" && !shaped(&text) {
            let bare = Ere::new("(^|[[:space:]])#size/[^[:space:]]+").replace(&text, "", true);
            let to = format!("{} #size/l", bare.trim_start());
            if !self.dry
                && self.notes_rc(
                    &[
                        "ptask", from, "--exact", "inbox", "edit", "--to", &to, "--", raw,
                    ],
                    true,
                ) != 0
            {
                self.say(&format!(
                    "{from}: not tagged #size/l, so it stays in the Inbox: {text}"
                ));
                requested = true;
            } else {
                text = to;
            }
        }
        let drop = format!("refused: {why}");
        if !requested && !self.dry && !shaped(&text) && blocker_of(&text, &self.board).is_none() {
            let rc = self.notes_rc(
                &[
                    "ptask", from, "--exact", "inbox", "drop", "--why", &drop, "--", raw,
                ],
                true,
            );
            // Gone while planned (filed, dropped, edited) is not a refusal to record.
            if rc == EXIT_NO_LINE {
                self.say(&format!(
                    "{from}: left the Inbox while it was planned, not refused: {text}"
                ));
                return 0;
            }
            if rc != 0 {
                self.say(&format!("{from}: refused, but not dropped from the Inbox; the next pass tries again: {text}"));
                self.n.failed += 1;
                return 1;
            }
        }
        self.refused(from, why, &text, "");
        self.n.declined += 1;
        3
    }

    /// The planned row's words and `ptask file` arguments: a keyed red's own words, else the
    /// model's row, sized, under its parent, a held line keeping the person's #plan; Err is the
    /// pass's exit when the plan names no row or leaves a row at size l.
    pub(super) fn filing(
        &mut self,
        row: &Value,
        ans: &Value,
        dets: &[String],
    ) -> Result<Filing, i32> {
        let (p, from, text) = (
            field(row, "project"),
            field(row, "from"),
            field(row, "text"),
        );
        let hold = row["hold"] == true;
        let title = brief::keyed_title(text).unwrap_or_else(|| clean(&jstr(ans.get("row")), 150));
        let title = brief::plan_words(&title);
        if title.is_empty() {
            self.refused(from, "the plan named no row", text, "");
            return Err(1);
        }
        let mut title = line_words(&title, text, self.reasons.as_deref());
        // A held row is split by the session that plans it with the person.
        let rows = if hold { vec![] } else { brief::split_rows(ans) };
        let size = size_of(ans);
        if let Some(fault) = brief::split_fault(&size, &rows).filter(|_| !hold) {
            if size == "l" && row["requested"] != true {
                return Err(self.line_refused(row, &fault, "l"));
            }
            self.refused(from, &fault, text, "");
            return Err(1);
        }
        let parent = brief::plan_parent(p, text, ans, &self.board, &self.epics);
        for (on, tag) in [
            (!size.is_empty(), format!("#size/{size}")),
            (hold, "#plan".into()),
            (!parent.is_empty(), format!("#of/{parent}")),
        ] {
            if on {
                title = format!("{title} {tag}");
            }
        }
        let args = file_args(row, &title, dets);
        Ok(Filing {
            args,
            rows,
            size,
            title,
        })
    }

    /// The Inbox line off `## Inbox` as the planned row, its split rows under it; a held line's row
    /// goes to a plan-mode session for the person's review (hold_row). 3 when the board's door
    /// refused the row, its intake kept the line, or a held row waits on a gate.
    pub(super) fn file_planned(&mut self, row: &Value, ans: &Value, dets: &[String]) -> i32 {
        let f = match self.filing(row, ans, dets) {
            Ok(f) => f,
            Err(rc) => return rc,
        };
        let (p, from, text, raw) = (
            field(row, "project"),
            field(row, "from"),
            field(row, "text"),
            field(row, "raw"),
        );
        let hold = row["hold"] == true;
        if self.dry {
            let q: Vec<String> = f
                .args
                .iter()
                .chain(&f.rows)
                .map(|a| shell_quote(a))
                .collect();
            let then = if hold { " then hold it for review" } else { "" };
            println!("would plan [{from}] {raw} -> {}{then}", q.join(" "));
            return 0;
        }
        let mut argv = vec!["ptask", from, "--exact", "file"];
        argv.extend(f.args.iter().map(String::as_str));
        argv.extend(["--", raw]);
        let o = self.notes_out(&argv);
        let err = o.err.trim_end_matches('\n');
        match o.code {
            0 => {}
            DOOR_RC => return self.door_refused(row, err, &f.size),
            GATE_RC => return self.gate_kept(row, err, &f.size),
            // Gone while planned is not a broken plan: nothing to record or refuse.
            EXIT_NO_LINE => {
                self.say(&format!(
                    "{from}: left the Inbox while it was planned, not filed: {text}"
                ));
                return 0;
            }
            _ => {
                self.refused(from, &clean(tail(err, "not filed"), 160), text, "");
                return 1;
            }
        }
        // A written row's marker, or the open row a twin joined: then the work is already on the board.
        let id = row_id(&o.out);
        if id.is_empty() {
            return self.twin_joined(&twin_of(&o.out), from, text);
        }
        self.n.planned += 1;
        let split_why = self.add_splits(p, &id, field(row, "owner"), text, &f.rows);
        let why = format!("{} plan lines{split_why}", dets.len());
        if !self.record("planned", from, &id, &why, text) {
            self.say(&format!("{from} {id}: not recorded as planned"));
        }
        if !hold {
            return 0;
        }
        self.hold_row(p, &id, &f.title, dets)
    }

    /// The Inbox line joined to open row `twin`, the one the model named as this very task
    /// (`ptask file --dup`): its words go under that row and it leaves the Inbox, where a "needs
    /// info: already an open row" refusal kept a line with no #from/ for good (ar-12951). 0 joined
    /// or gone, 1 when `file` failed.
    pub(super) fn join_twin(&mut self, row: &Value, twin: &str) -> i32 {
        let (p, from, text, raw) = (
            field(row, "project"),
            field(row, "from"),
            field(row, "text"),
            field(row, "raw"),
        );
        if self.dry {
            println!("would join [{from}] {raw} to open row {twin}");
            return 0;
        }
        let why = format!("inbox-plan: twin of open row {twin}");
        let mut argv = vec![
            "ptask",
            from,
            "--exact",
            "file",
            "--dup",
            twin,
            "--why",
            why.as_str(),
        ];
        if field(row, "owner") == "agent" {
            argv.extend(["--owner", "agent"]);
        }
        if p != from {
            argv.extend(["--project", p]);
        }
        argv.extend(["--", raw]);
        let o = self.notes_out(&argv);
        match o.code {
            0 => self.twin_joined(twin, from, text),
            EXIT_NO_LINE => {
                self.say(&format!(
                    "{from}: left the Inbox while it was planned, not joined: {text}"
                ));
                0
            }
            _ => {
                let err = o.err.trim_end_matches('\n');
                self.refused(from, &clean(tail(err, "not joined"), 160), text, "");
                1
            }
        }
    }

    /// A filing notes joined to open row `twin` (empty when its output named none): recorded
    /// planned under that row, so no pass plans the line again. 0.
    fn twin_joined(&mut self, twin: &str, from: &str, text: &str) -> i32 {
        let shown = if twin.is_empty() { "?" } else { twin };
        self.say(&format!(
            "{from}: joined open row {shown}, not planned again: {text}"
        ));
        if !self.record(
            "planned",
            from,
            twin,
            &format!("twin of open row {shown}"),
            text,
        ) {
            self.say(&format!("{from}: not recorded as planned: {text}"));
        }
        0
    }

    /// `notes ingest record --action <action> --from <from> [--id <id>] --why <why> -- <text>`;
    /// false when it failed.
    fn record(&self, action: &str, from: &str, id: &str, why: &str, text: &str) -> bool {
        let mut args = vec!["ingest", "record", "--action", action, "--from", from];
        if !id.is_empty() {
            args.extend(["--id", id]);
        }
        args.extend(["--why", why, "--", text]);
        self.notes_rc(&args, true) == 0
    }

    /// A filing that left the line in the Inbox (DOOR_RC). The door's own "not ready for the agent
    /// board" reads only the planned row's words, so a pass that asks the model again is refused
    /// again (2026-12-08: three #size/l lines planned on each of 299 passes, none filed): a refusal
    /// on the record. Any other exit 4 keeps the line for a later pass. 3.
    fn door_refused(&mut self, row: &Value, err: &str, size: &str) -> i32 {
        if !err.contains("not ready for the agent board") {
            let said = if err.is_empty() {
                String::new()
            } else {
                format!(" ({err})")
            };
            let (from, text) = (field(row, "from"), field(row, "text"));
            self.say(&format!(
                "{from}: row not ready for the board, waiting in the Inbox{said}: {text}"
            ));
            self.n.kept += 1;
            return 3;
        }
        let why = format!("the board's door: {}", clean(tail(err, ""), 160));
        self.line_refused(row, &why, size)
    }

    /// A filing the board held (GATE_RC). A session's row with no evidence is kept as an
    /// improvement (improve_kept). A paused board clears, so the line waits in the Inbox, recorded
    /// `paused: <board>:` so no pass pays a model call to be turned away again. 3, or 1 when a write failed.
    fn gate_kept(&mut self, row: &Value, err: &str, size: &str) -> i32 {
        if err.contains("takes a session's row only as") {
            return self.improve_kept(row, err, size);
        }
        let (from, p, text) = (
            field(row, "from"),
            field(row, "project"),
            field(row, "text"),
        );
        let why = clean(tail(err, "exit 6"), 120);
        self.say(&format!("{from}: not filed now, the board's intake holds it ({why}); it waits in the Inbox: {text}"));
        let paused = format!("paused: {p}: {why}");
        if err.contains("is paused for intake") && !self.record("left", from, "", &paused, text) {
            self.say(&format!(
                "{from}: not recorded as paused, so the next pass plans it again: {text}"
            ));
        }
        self.n.kept += 1;
        3
    }

    /// The gate's own rule (a session's row with no evidence) holds these words for good, so the
    /// line is kept as an improvement of its project and leaves the Inbox, as triage keeps a gate
    /// refusal; one `notes improve` refuses too (exit 3) is refused. 3, or 1 when a write failed.
    fn improve_kept(&mut self, row: &Value, err: &str, size: &str) -> i32 {
        let (from, p, text, raw) = (
            field(row, "from"),
            field(row, "project"),
            field(row, "text"),
            field(row, "raw"),
        );
        let gate = "intake gate: no evidenced fault, plan phase or ask";
        let rc = self.notes_rc(&["improve", p, "--why", gate, "--", text], false);
        let kept = format!("improvement: kept in {p} improvements.md");
        let drop = [
            "ptask", from, "--exact", "inbox", "drop", "--why", &kept, "--", raw,
        ];
        if rc == 0 && self.notes_rc(&drop, true) == 0 {
            self.say(&format!(
                "{from}: kept as an improvement of {p}, the intake gate refused its row: {text}"
            ));
            self.n.improved += 1;
            return 3;
        } else if rc != 3 {
            self.say(&format!("{from}: not kept as an improvement of {p} (notes improve exit {rc}, or the drop failed); the next pass tries again: {text}"));
            self.n.failed += 1;
            return 1;
        }
        self.line_refused(
            row,
            &format!("intake gate: {}", clean(tail(err, ""), 160)),
            size,
        )
    }

    /// Add each split row (add_split) under `id`; then the plan's `split:` line, counting only rows
    /// added, and a `held split:` line for each the board did not take. The record's words for it.
    fn add_splits(&mut self, p: &str, id: &str, lane: &str, line: &str, rows: &[String]) -> String {
        let (mut n, mut waiting, mut after) = (0, 0, Vec::<String>::new());
        for r in rows {
            let (added, held) = self.add_split([p, id, lane, line], r, &mut after);
            n += usize::from(added);
            waiting += usize::from(held);
        }
        if n > 0 {
            after.splice(
                0..0,
                ["--detail".into(), format!("split: {n} rows under {id}")],
            );
        }
        // By id: a bare id is an exact pick in notes, never the child whose text names #of/<id>.
        let mut argv: Vec<&str> = [&["ptask", p][..], lanes(lane), &["edit"][..]].concat();
        argv.extend(after.iter().map(String::as_str));
        argv.extend(["--", id]);
        if !after.is_empty() && self.notes_rc(&argv, false) != 0 {
            self.say(&format!(
                "{p} {id}: planned, but its split lines were not written"
            ));
            self.n.failed += 1;
        }
        let mut why = if n > 0 {
            format!(", split into {n} rows")
        } else {
            String::new()
        };
        if waiting > 0 {
            why = format!("{why}, {waiting} held by the board's intake");
            self.why(&format!(
                "{p} {id}: {waiting} split rows held by the board's intake"
            ));
        }
        why
    }

    /// One split row `row<US>goal<US>check` under `id` of project `p` (`at` is p, id, lane and the
    /// line), its brief the goal and check the door asks for, with the line's reason and gates
    /// (line_words; the gate refuses a critical row that names no reason). One the board
    /// did not take is a `held split:` line in `after`. (added, held by the board's intake).
    fn add_split(&mut self, at: [&str; 4], r: &str, after: &mut Vec<String>) -> (bool, bool) {
        let [p, id, lane, line] = at;
        let mut parts = r.splitn(3, '\x1f');
        let (r, goal, check) = (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        let r = clean(r, 150);
        if r.is_empty() {
            return (false, false);
        }
        let r = line_words(&r, line, self.reasons.as_deref());
        let brief = [
            format!("goal: {}", clean(goal, 200)),
            format!("check: {}", clean(check, 200)),
        ];
        let mut argv: Vec<&str> = [&["ptask", p][..], lanes(lane), &["add"][..]].concat();
        if !goal.is_empty() && !check.is_empty() {
            argv.extend(["--detail", &brief[0], "--detail", &brief[1]]);
        }
        let child = format!("{r} #of/{id}");
        argv.extend(["--", &child]);
        let rc = self.notes_rc(&argv, false);
        match rc {
            0 => self.n.split += 1,
            3 => self.say(&format!("{p} {id}: split row already open: {r}")),
            DOOR_RC => self.say(&format!(
                "{p} {id}: split row not ready for the board, so it waits in the Inbox: {r}"
            )),
            // The board's intake did not take it now: the plan's goal stays on the row, and the split row is no fault.
            GATE_RC => self.say(&format!(
                "{p} {id}: split row not taken by the board's intake now: {r}"
            )),
            _ => {
                self.say(&format!("{p} {id}: split row not added: {r}"));
                self.n.failed += 1;
            }
        }
        if ![0, 3, DOOR_RC].contains(&rc) {
            after.extend(["--detail".into(), format!("held split: {r}")]);
        }
        (rc == 0, rc == GATE_RC)
    }

    /// Queue the row as a plan item, for the person to review its plan; a dispatch pass starts its
    /// session when load, memory and account room allow. 3 when the row waits on a gate that clears.
    fn hold_row(&mut self, p: &str, id: &str, text: &str, details: &[String]) -> i32 {
        if self.dry {
            println!("would hold [{p}] {id} in a plan session: {text}");
            self.n.held += 1;
            return 0;
        }
        let base =
            std::env::var_os("SCRATCH").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let f = base.join(format!("inbox-plan-hold-{}-{id}", std::process::id()));
        if std::fs::write(&f, hold_brief(text, details)).is_err() {
            return self.failed(&format!("{p} {id}: not held: no scratch dir for its brief"));
        }
        let projects = self.board["projects"].as_array().into_iter().flatten();
        let mut projects = projects.filter(|r| field(r, "project") == p);
        let prof = projects
            .next()
            .map(|r| jstr(r.get("profile")))
            .unwrap_or_default();
        let mut argv = vec!["start", "--queue-only"];
        if !prof.is_empty() {
            argv.extend(["--profile", &prof]);
        }
        argv.extend(["--project", p, "--row", id, "--brief"]);
        // One stream, stderr into stdout in order, as the dispatcher's lines read.
        let mut c = Command::new("sh");
        c.args(["-c", "exec \"$@\" 2>&1", "sh", "fleet-dispatch"])
            .args(&argv)
            .arg(&f)
            .args(["--mode", "plan"]);
        let o = super::run_cmd(&mut c, None);
        let _ = std::fs::remove_file(&f);
        self.held(p, id, text, &o)
    }

    /// What fleet-dispatch said of a held row: queued (0), settled (0, a refusal on the record),
    /// waiting on a gate that clears (3) or failed (1).
    fn held(&mut self, p: &str, id: &str, text: &str, o: &Out) -> i32 {
        let out = o.out.trim_end_matches('\n');
        // fleet-dispatch refuses a row whose own item already finished ok: the row is settled and
        // nothing broke, so the refusal is recorded (no pass tries it again) and the pass is BLOCKED.
        if let Some(l) = out.lines().find(|l| l.contains("already finished ok")) {
            self.refused(p, &format!("not held: {}", clean(l, 140)), text, "");
            self.n.declined += 1;
            return 0;
        }
        // A row gated on what clears (a pending ask, an #after/ PR) is not ready yet: no refusal, the
        // gate stays on the row. A gate that never clears is a failure. The words are fleet-dispatch's.
        let waits = format!(" {} waits on ", id.to_lowercase());
        if !o.ok() && out.to_lowercase().contains(&waits) && !out.contains("never clears") {
            let l = out
                .lines()
                .find(|l| l.to_lowercase().contains(&waits))
                .unwrap_or("");
            self.say(&format!("{p} {id}: not held yet: {}", clean(l, 160)));
            self.n.gated += 1;
            return 3;
        }
        if !o.ok() {
            return self.failed(&format!(
                "{p} {id}: not held: {}",
                clean(tail(out, "no output"), 160)
            ));
        }
        self.say(&format!("{p} {id}: held for review, its plan item queued"));
        self.n.held += 1;
        0
    }

    /// A backfill's one write: the brief lines under the row, its words untouched.
    pub(super) fn brief_row(&mut self, row: &Value, dets: &[String]) -> i32 {
        let (p, id, raw, text) = (
            field(row, "project"),
            field(row, "id"),
            field(row, "raw"),
            field(row, "text"),
        );
        let d: Vec<&str> = dets.iter().flat_map(|d| ["--detail", d.as_str()]).collect();
        if self.dry {
            let q: Vec<String> = d.iter().map(|a| shell_quote(a)).collect();
            println!("would brief [{p}] {id}: {}", q.join(" "));
            self.n.planned += 1;
            return 0;
        }
        let argv = [
            &["ptask", p][..],
            lanes(field(row, "owner")),
            &["--exact", "edit"][..],
            &d[..],
            &["--", raw][..],
        ]
        .concat();
        let o = fleet_base::output(
            Command::new(&self.notes)
                .args(&argv)
                .stdout(Stdio::inherit())
                .stderr(Stdio::piped()),
        );
        // A failed edit is this pass's fault or the board's, not the row's: no refusal on the record.
        let failed = match o {
            Ok(o) if o.status.success() => None,
            Ok(o) => Some(String::from_utf8_lossy(&o.stderr).into_owned()),
            Err(e) => Some(e.to_string()),
        };
        if let Some(err) = failed {
            return self.failed(&format!(
                "{p} {id}: not briefed: {}",
                clean(tail(&err, "not edited"), 160)
            ));
        }
        self.n.planned += 1;
        if !self.record(
            "planned",
            p,
            id,
            &format!("backfill: {} brief lines", dets.len()),
            text,
        ) {
            self.say(&format!("{p} {id}: not recorded as briefed"));
        }
        0
    }
}

/// The plan's size when it is s, m or l, else empty.
fn size_of(ans: &Value) -> String {
    let size = jstr(ans.get("size")).to_ascii_lowercase();
    if ["s", "m", "l"].contains(&size.as_str()) {
        size
    } else {
        String::new()
    }
}

/// The planned row's `ptask file` arguments past `--as <title>`: its plan lines, the why, and the
/// lane, project and want flags.
fn file_args(row: &Value, title: &str, dets: &[String]) -> Vec<String> {
    let (p, from) = (field(row, "project"), field(row, "from"));
    let mut args = vec!["--as".to_string(), title.to_string()];
    args.extend(
        dets.iter()
            .flat_map(|d| ["--detail".to_string(), d.clone()]),
    );
    args.extend([
        "--why".into(),
        format!("inbox-plan: {} plan lines", dets.len()),
    ]);
    let flags = [
        (field(row, "owner") == "agent", "--owner", "agent"),
        (p != from, "--project", p),
        (row["requested"] == true, "--want", "human"),
    ];
    args.extend(
        flags
            .iter()
            .filter(|f| f.0)
            .flat_map(|f| [f.1.to_string(), f.2.to_string()]),
    );
    args
}

/// The lane flags of a row owned by `owner`: `--owner agent` for an agent row.
fn lanes(owner: &str) -> &'static [&'static str] {
    if owner == "agent" {
        &["--owner", "agent"]
    } else {
        &[]
    }
}

/// The first line of `out` that `pattern` matches, its group 1.
fn first_group(out: &str, pattern: &str) -> Option<String> {
    let re = Ere::new(pattern);
    out.lines().map(|l| re.group(l, 1)).find(|g| !g.is_empty())
}

/// A held row's session brief: plan it with the person, then build it as one-shot does.
fn hold_brief(text: &str, details: &[String]) -> String {
    let mut brief = format!("Plan this board row before anything is built. The person asked for it and reviews the plan: {text}\n");
    if !details.is_empty() {
        brief += &format!("Its detail lines:\n{}\n", details.join("\n"));
    }
    brief + "\nRead the code you need, then write a phased plan to ~/.claude/plans/ that meets ~/.local/src/docs/planning.md, with what only the person can decide asked in it, and call ExitPlanMode: it waits there for their approval. Once approved, build it as ~/.claude/skills/one-shot/SKILL.md does; a plan of more than one phase queues its later phases with agent-queue add --plan.\n"
}

#[cfg(test)]
mod tests {
    use super::super::tests::{calls, row, scripted};
    use super::super::Counts;
    use super::*;
    use serde_json::json;

    /// A plan whose notes is a stub: `ptask ... file` says `err` and exits `rc`.
    fn stubbed(rc: i32, err: &str) -> (Plan, std::path::PathBuf) {
        scripted(&format!(
            "ptask*' --exact file '*) echo '{err}' >&2; exit {rc};;"
        ))
    }

    fn ans(extra: Value) -> Value {
        let mut a = json!({"row": "feat(brand): a brand kit", "goal": "g", "approach": ["a"], "checks": ["c"], "size": "l", "split": ["docs(brand): guide #size/m", "feat(brand): logos #size/s"]});
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        a
    }

    fn title(p: &mut Plan, text: &str, a: Value) -> String {
        let f = p.filing(&row(text), &ans(a), &[]).ok().unwrap();
        assert_eq!(
            (f.args[0].as_str(), f.args[1].as_str()),
            ("--as", f.title.as_str())
        );
        f.title
    }

    #[test]
    fn the_planned_row_drops_the_writers_words_and_a_keyed_red_keeps_its_own() {
        let mut p = Plan {
            dry: true,
            board: json!({"rows": []}),
            ..Plan::default()
        };
        let m = json!({"size": "m", "split": []});
        let model = json!({"row": "feat(brand): a brand kit #plan #go #size/l #of/sc-9", "size": "m", "split": []});
        assert_eq!(
            title(&mut p, "a brand kit for the studio", model),
            "feat(brand): a brand kit #size/m"
        );
        let red = "#agent #from/fleet-bench fix(runner): nightly-sync is FAILED: 2026-12-12 why: conduct exit 1 #size/s #high #why/runtime-fault";
        let want = "fix(runner): nightly-sync is FAILED: 2026-12-12 why: conduct exit 1 #high #why/runtime-fault #agent #from/fleet-bench #size/m";
        assert_eq!(title(&mut p, red, m.clone()), want);
        let why = "the reason ".repeat(12);
        let long = format!("#urgent #from/fleet-bench fix(runner): nightly-sync is FAILED: 2026-12-12 why: {why}#size/s #why/runtime-fault");
        assert!(title(&mut p, &long, json!({"size": "s", "split": []}))
            .ends_with("the reason #why/runtime-fault #urgent #from/fleet-bench #size/s"));
        let mine = json!({"row": "fix(train): cache the shape gate", "size": "m", "split": []});
        assert_eq!(
            title(&mut p, "#agent fix(runner): the train is slow", mine),
            "fix(train): cache the shape gate #size/m"
        );
        assert_eq!(
            p.filing(&row("x"), &ans(json!({"row": ""})), &[]).err(),
            Some(1)
        );
        let big = json!({"split": ["docs(brand): the guide #size/m", "feat(brand): the logos #Size/L, #high"]});
        assert_eq!(
            p.filing(&row("x"), &ans(big), &[]).err(),
            Some(3),
            "a session's l line goes to its shaping session"
        );
        assert_eq!(
            p.n,
            Counts {
                failed: 2,
                declined: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn the_doors_refusal_is_on_the_record_and_the_line_is_tagged_l() {
        let (mut p, dir) = stubbed(
            4,
            "not ready for the agent board: feat #size/l (#size/l: split it)",
        );
        assert_eq!(
            p.file_planned(&row("a brand kit for the studio"), &ans(json!({})), &[]),
            3
        );
        assert_eq!(
            p.n,
            Counts {
                failed: 1,
                declined: 1,
                ..Counts::default()
            }
        );
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        let rec = "ingest record --action refused --from scratch --why the board's door: not ready for the agent board: feat #size/l (#size/l: split it) -- a brand kit for the studio #size/l";
        assert!(calls.lines().any(|l| l == rec), "{calls}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_exit_4_the_door_did_not_explain_or_a_paused_board_keeps_the_line() {
        let (mut p, dir) = stubbed(4, "inboxed earlier: a brand kit for the studio");
        assert_eq!(
            p.file_planned(&row("a brand kit for the studio"), &ans(json!({})), &[]),
            3
        );
        assert_eq!(
            p.n,
            Counts {
                kept: 1,
                ..Counts::default()
            }
        );
        std::fs::remove_dir_all(dir).unwrap();
        let (mut p, dir) = stubbed(6, "scratch is paused for intake");
        assert_eq!(
            p.file_planned(&row("a brand kit for the studio"), &ans(json!({})), &[]),
            3
        );
        assert_eq!(
            p.n,
            Counts {
                kept: 1,
                ..Counts::default()
            }
        );
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        let rec = "ingest record --action left --from scratch --why paused: scratch: scratch is paused for intake -- a brand kit for the studio";
        assert!(calls.lines().any(|l| l == rec), "{calls}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn twin_board(p: &mut Plan) {
        let r = |id: &str, state: &str, text: &str| json!({"id": id, "project": "scratch", "owner": "agent", "state": state, "text": text});
        p.board = json!({"rows": [
            r("sc-7", "open", "fix(deploy): a compiling host waits for CI #owner/agent"),
            r("sc-8", "open", "the rollout page shows the wrong version"),
            r("sc-2", "done", "fix the deploy flake #owner/agent"),
        ]});
    }

    #[test]
    fn a_twin_the_board_confirms_is_joined_and_planned_never_refused() {
        let (mut p, dir) = stubbed(0, "");
        twin_board(&mut p);
        let line = row("fix(deploy): a compiling host waits for CI build #owner/agent #agent");
        let planned = json!({"twin": "sc-7", "goal": "g"});
        assert_eq!(p.twin_answer(&line, &planned), Some(0));
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        let file = "ptask scratch --exact file --dup sc-7 --why inbox-plan: twin of open row sc-7 --owner agent -- - [ ] red";
        let rec = "ingest record --action planned --from scratch --id sc-7 --why twin of open row sc-7 -- fix(deploy): a compiling host waits for CI build #owner/agent #agent";
        assert!(calls.lines().any(|l| l == file), "{calls}");
        assert!(calls.lines().any(|l| l == rec), "{calls}");
        assert!(!calls.contains("--action refused"), "{calls}");
        assert_eq!(twin_of("filed\n  twin of open row sc-7\n"), "sc-7");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The model's whole answer when it names a twin: every other key empty (ar-12303).
    fn bare(twin: &str) -> Value {
        json!({"row": "", "goal": "", "checks": [], "size": "", "split": [], "twin": twin, "refuse": ""})
    }

    #[test]
    fn a_sessions_line_joins_the_open_row_a_bare_answer_names_whatever_its_words() {
        let (mut p, dir) = stubbed(0, "");
        twin_board(&mut p);
        let line = row("#agent #from/sc-1 fix(web): the version label is stale #owner/agent");
        assert_eq!(p.twin_answer(&line, &bare("sc-8")), Some(0));
        assert_eq!(p.n, Counts::default(), "no refusal, no failure");
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert!(calls.contains("file --dup sc-8"), "{calls}");
        assert!(!calls.contains("--action refused"), "{calls}");
        let planned = json!({"twin": "sc-8", "goal": "g"});
        assert_eq!(p.twin_answer(&line, &planned), None, "its plan is filed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pass_whose_model_only_names_a_twin_joins_it_and_does_not_fail() {
        let (mut p, dir) = stubbed(0, "");
        twin_board(&mut p);
        p.prompt = dir.join("prompt.md");
        std::fs::write(&p.prompt, "plan {{text}}\n").unwrap();
        let model = dir.join("model");
        let said = format!("INBOX-PLAN-START\n{}\nINBOX-PLAN-END", bare("sc-8"));
        let body = format!("#!/bin/sh\ncat >/dev/null\ncat <<'EOF'\n{said}\nEOF\n");
        agent_core::exec_stub::write_exec(&model, &body);
        p.cmd = vec![model.display().to_string()];
        let line = row("#agent #from/sc-1 fix(web): the version label is stale #owner/agent");
        assert_eq!(p.plan_row(&line), 0);
        assert_eq!(p.n, Counts::default(), "no refusal, no failure");
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert!(calls.contains("file --dup sc-8"), "{calls}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_persons_or_a_held_line_stays_in_the_inbox_declined_not_failed() {
        let (mut p, dir) = stubbed(0, "");
        twin_board(&mut p);
        let mut mine = row("the version label is stale");
        mine["requested"] = json!(true);
        assert_eq!(p.twin_answer(&mine, &bare("sc-8")), Some(3), "other words");
        let mut held = row("fix(deploy): a compiling host waits for CI build #owner/agent");
        held["requested"] = json!(true);
        held["hold"] = json!(true);
        assert_eq!(p.twin_answer(&held, &bare("sc-7")), Some(3), "a held line");
        assert_eq!(p.n.declined, 2);
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert!(
            calls.contains("needs info: open row sc-8 may already be this task"),
            "{calls}"
        );
        assert!(
            !calls.contains("file --dup") && !calls.contains("inbox drop"),
            "{calls}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_twin_that_is_no_open_row_fails_the_plan_and_keeps_the_line() {
        let (mut p, dir) = stubbed(0, "");
        twin_board(&mut p);
        let line = row("#agent #from/sc-1 fix the deploy flake #owner/agent");
        for id in ["sc-2", "sc-404"] {
            assert_eq!(p.twin_answer(&line, &bare(id)), Some(1), "{id}");
        }
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert!(
            calls.contains("the plan named twin sc-2, which is no open row here"),
            "{calls}"
        );
        assert!(
            !calls.contains("file --dup") && !calls.contains("inbox drop"),
            "{calls}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_join_the_board_refuses_is_on_the_record() {
        let (mut p, dir) = stubbed(1, "sc-7 is not an open row");
        assert_eq!(p.join_twin(&row("fix the deploy flake"), "sc-7"), 1);
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert!(
            calls.lines().any(
                |l| l.starts_with("ingest record --action refused --from scratch")
                    && l.contains("sc-7 is not an open row")
            ),
            "{calls}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What `act` returns on a plan over the stub `cases`, its counts, and the calls it made.
    fn ran<T>(cases: &str, act: impl FnOnce(&mut Plan) -> T) -> (T, Counts, Vec<String>) {
        let (mut p, dir) = scripted(cases);
        let got = act(&mut p);
        let made = calls(&dir);
        std::fs::remove_dir_all(dir).unwrap();
        (got, p.n, made)
    }

    fn has(calls: &[String], words: &str) -> bool {
        calls.iter().any(|c| c.contains(words))
    }

    #[test]
    fn each_split_row_is_added_and_one_the_board_holds_is_named_on_its_parent() {
        let says = "*' add '*gated*) exit 6;; *' add '*twice*) exit 3;; *' add '*unready*) exit 4;; *' add '*broken*) exit 1;;";
        let rows = [
            "one\x1fg\x1fc",
            "two\x1fg\x1f",
            "gated",
            "twice",
            "unready",
            "broken",
            "",
        ]
        .map(String::from);
        let (why, n, made) = ran(says, |p| {
            let why = p.add_splits("scratch", "sc-1", "agent", "a kit", &rows);
            assert_eq!(
                p.whys,
                ["scratch sc-1: 1 split rows held by the board's intake"]
            );
            why
        });
        assert_eq!(why, ", split into 2 rows, 1 held by the board's intake");
        let want = Counts {
            split: 2,
            failed: 1,
            ..Counts::default()
        };
        assert_eq!(n, want);
        assert_eq!(
            made[0],
            "ptask scratch --owner agent add --detail goal: g --detail check: c -- one #of/sc-1"
        );
        assert_eq!(made[1], "ptask scratch --owner agent add -- two #of/sc-1");
        assert_eq!(made.len(), 7, "{made:?}");
        assert_eq!(made[6], "ptask scratch --owner agent edit --detail split: 2 rows under sc-1 --detail held split: gated --detail held split: broken -- sc-1");
    }

    #[test]
    fn a_parent_gets_split_lines_only_when_there_is_one_to_write() {
        let split = |says: &str, rows: &[&str]| {
            let rows: Vec<String> = rows.iter().map(|r| r.to_string()).collect();
            ran(says, |p| {
                p.add_splits("scratch", "sc-1", "human", "a kit", &rows)
            })
        };
        let (why, n, made) = split("", &[]);
        assert_eq!((why.as_str(), n, made.len()), ("", Counts::default(), 0));
        let (why, _, made) = split("*' add '*) exit 4;;", &["one"]);
        assert_eq!(why, "");
        assert_eq!(made, ["ptask scratch add -- one #of/sc-1"]);
        let (why, n, _) = split("*' edit '*) exit 1;;", &["one"]);
        assert_eq!(
            (why.as_str(), n.split, n.failed),
            (", split into 1 rows", 1, 1)
        );
    }

    #[test]
    fn a_line_the_gate_refuses_is_kept_as_an_improvement() {
        let keep = |improve: i32, drop: i32| {
            let says = format!("improve*) exit {improve};; *' inbox drop '*) exit {drop};;");
            let err = "scratch takes a session's row only as a fault";
            ran(&says, |p| p.gate_kept(&row("a kit"), err, ""))
        };
        let (rc, n, made) = keep(0, 0);
        let improved = Counts {
            improved: 1,
            ..Counts::default()
        };
        assert_eq!((rc, n), (3, improved));
        assert_eq!(
            made[0],
            "improve scratch --why intake gate: no evidenced fault, plan phase or ask -- a kit"
        );
        assert!(made[1].contains("inbox drop --why improvement: kept in scratch improvements.md"));
        // not kept, or kept and still in the Inbox: the next pass tries again
        for (improve, drop) in [(1, 0), (0, 1)] {
            let (rc, n, made) = keep(improve, drop);
            assert_eq!((rc, n.failed, n.improved), (1, 1, 0));
            assert!(!has(&made, "--action refused"));
        }
        let (rc, n, made) = keep(3, 0);
        assert_eq!((rc, n.declined, n.improved), (3, 1, 0));
        assert!(has(
            &made,
            "--action refused --from scratch --why intake gate: scratch takes"
        ));
    }

    #[test]
    fn a_refused_line_leaves_the_inbox_only_when_it_is_a_sessions() {
        let refuse = |says: &str, size: &str, requested: bool| {
            let mut r = row("a kit #size/m");
            r["requested"] = json!(requested);
            ran(says, |p| p.line_refused(&r, "no goal", size))
        };
        let (rc, n, made) = refuse("", "", false);
        assert_eq!((rc, n.declined), (3, 1));
        assert_eq!(
            made[0],
            "ptask scratch --exact inbox drop --why refused: no goal -- - [ ] red"
        );
        assert!(has(&made, "--action refused"));
        let (rc, n, made) = refuse("", "l", true);
        assert_eq!((rc, n.declined, made.len()), (3, 1, 1), "a person's stays");
        assert!(has(&made, "--action refused"));
        let (_, _, made) = refuse("", "l", false);
        assert_eq!(
            made[0],
            "ptask scratch --exact inbox edit --to a kit #size/l -- - [ ] red"
        );
        assert!(
            !has(&made, " drop "),
            "a big line waits for its shaping session"
        );
        let (_, _, made) = refuse("*' edit '*) exit 1;;", "l", false);
        assert!(!has(&made, " drop "), "nor is one that was not tagged");
        assert!(has(&made, "-- a kit #size/m"));
    }

    #[test]
    fn a_line_gone_while_planned_is_not_refused_and_one_not_dropped_is_tried_again() {
        let refuse = |rc: i32| {
            let says = format!("*' drop '*) exit {rc};;");
            ran(&says, |p| p.line_refused(&row("a kit"), "no goal", ""))
        };
        let (rc, n, made) = refuse(EXIT_NO_LINE);
        assert_eq!((rc, n, made.len()), (0, Counts::default(), 1));
        let (rc, n, made) = refuse(1);
        assert_eq!((rc, n.failed, n.declined, made.len()), (1, 1, 0, 1));
    }

    #[test]
    fn a_dry_pass_writes_nothing() {
        let (rcs, n, made) = ran("", |p| {
            p.dry = true;
            let mut held = row("a kit");
            held["hold"] = json!(true);
            [
                p.line_refused(&row("a kit"), "no goal", "l"),
                p.file_planned(&held, &ans(json!({})), &[]),
                p.join_twin(&held, "sc-1"),
                p.hold_row("scratch", "sc-1", "a kit", &[]),
                p.brief_row(&held, &["goal: g".into()]),
            ]
        });
        assert_eq!((rcs, made.len()), ([3, 0, 0, 0, 0], 0));
        let want = Counts {
            failed: 1,
            declined: 1,
            held: 1,
            planned: 1,
            ..Counts::default()
        };
        assert_eq!(n, want);
    }

    #[test]
    fn a_filed_line_is_recorded_under_its_row_with_its_split() {
        let says = "*' --exact file '*) echo '  - [ ] x <!-- id:sc-9 -->';;";
        let dets = ["goal: g".to_string()];
        let (rc, n, made) = ran(says, |p| {
            p.file_planned(&row("a kit"), &ans(json!({})), &dets)
        });
        let want = Counts {
            planned: 1,
            split: 2,
            ..Counts::default()
        };
        assert_eq!((rc, n), (0, want));
        let rec = "ingest record --action planned --from scratch --id sc-9 --why 1 plan lines, split into 2 rows -- a kit";
        assert_eq!(made.last().unwrap(), rec);
        let (rc, n, made) = ran(&format!("*' --exact file '*) exit {EXIT_NO_LINE};;"), |p| {
            p.file_planned(&row("a kit"), &ans(json!({})), &dets)
        });
        assert_eq!(
            (rc, n, made.len()),
            (0, Counts::default(), 1),
            "it left the Inbox"
        );
        let (rc, n, made) = ran("*' --exact file '*) echo no >&2; exit 1;;", |p| {
            p.file_planned(&row("a kit"), &ans(json!({})), &dets)
        });
        assert_eq!((rc, n.failed, n.declined), (1, 1, 0));
        assert!(has(
            &made,
            "--action refused --from scratch --why no -- a kit"
        ));
    }

    #[test]
    fn what_dispatch_says_of_a_held_row_is_queued_settled_gated_or_failed() {
        let held = |code: i32, said: &str| {
            ran("", |p| {
                let o = Out {
                    code,
                    out: said.into(),
                    err: String::new(),
                };
                p.held("scratch", "SC-1", "a kit", &o)
            })
        };
        let (rc, n, _) = held(0, "queued; sc-1 waits on sc-2");
        assert_eq!((rc, n.held, n.gated), (0, 1, 0));
        let (rc, n, made) = held(1, "x\nsc-1's item already finished ok");
        assert_eq!((rc, n.declined, n.held), (0, 1, 0));
        assert!(has(
            &made,
            "--why not held: sc-1's item already finished ok"
        ));
        let (rc, n, _) = held(1, "dispatch: sc-1 waits on sc-2");
        assert_eq!((rc, n.gated, n.failed), (3, 1, 0));
        for said in ["dispatch: sc-1 waits on sc-2, which never clears", "no", ""] {
            let (rc, n, _) = held(1, said);
            assert_eq!((rc, n.gated, n.failed), (1, 0, 1), "{said}");
        }
    }

    #[test]
    fn a_brief_is_written_under_its_row_or_fails_the_pass_with_no_refusal() {
        let mut r = row("a kit");
        r["id"] = json!("sc-1");
        let dets = ["goal: g".to_string()];
        let (rc, n, made) = ran("", |p| p.brief_row(&r, &dets));
        assert_eq!((rc, n.planned, n.failed), (0, 1, 0));
        let want = [
            "ptask scratch --owner agent --exact edit --detail goal: g -- - [ ] red",
            "ingest record --action planned --from scratch --id sc-1 --why backfill: 1 brief lines -- a kit",
        ];
        assert_eq!(made, want);
        let (rc, n, made) = ran("*' edit '*) echo no >&2; exit 1;;", |p| {
            let rc = p.brief_row(&r, &dets);
            assert_eq!(p.whys, ["scratch sc-1: not briefed: no"]);
            rc
        });
        assert_eq!((rc, n.planned, n.failed, made.len()), (1, 0, 1, 1));
    }

    #[test]
    fn a_rows_lane_board_and_want_follow_its_line() {
        let d = ["goal: g".to_string()];
        let why = ["--why", "inbox-plan: 1 plan lines"];
        let got = file_args(&row("x"), "t", &d);
        let head = ["--as", "t", "--detail", "goal: g"];
        assert_eq!(got, [&head[..], &why, &["--owner", "agent"]].concat());
        let wanted =
            json!({"from": "scratch", "project": "other", "owner": "human", "requested": true});
        let flags = ["--project", "other", "--want", "human"];
        assert_eq!(
            file_args(&wanted, "t", &d),
            [&head[..], &why, &flags].concat()
        );
    }

    #[test]
    fn a_held_rows_brief_carries_its_words_and_its_details() {
        let bare = hold_brief("a kit", &[]);
        assert!(bare.contains("reviews the plan: a kit\n"));
        assert!(!bare.contains("Its detail lines"));
        let full = hold_brief("a kit", &["goal: g".into(), "check: c".into()]);
        assert!(full.contains("Its detail lines:\ngoal: g\ncheck: c\n"));
    }
}
