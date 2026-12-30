//! A plan's writes: the line filed as its planned row (`ptask file --as`), its split rows
//! (`ptask add`), a held row's plan session, a backfill's brief, and each refusal on the record.

use super::super::field;
use super::super::line::{DOOR_RC, GATE_RC};
use super::super::model::{clean, jstr};
use super::super::route::{blocker_of, shaped};
use super::super::rows::line_words;
use super::brief::{self, tail};
use super::Plan;
use fleet::ere::Ere;
use serde_json::Value;
use std::process::{Command, Stdio};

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
    /// (no #from/ is a person's, which stays), since nothing else would ever take it off the Inbox
    /// (ar-10738). A line too big for one row stays for its shaping session, and one the plan sized
    /// l is tagged #size/l first (ar-10947); one an open row waits on stays too: dropped, its gated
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
        if !requested
            && !self.dry
            && !shaped(&text)
            && blocker_of(&text, &self.board).is_none()
            && self.notes_rc(
                &[
                    "ptask", from, "--exact", "inbox", "drop", "--why", &drop, "--", raw,
                ],
                true,
            ) != 0
        {
            self.say(&format!("{from}: refused, but not dropped from the Inbox; the next pass tries again: {text}"));
            self.n.failed += 1;
            return 1;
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
        let size = jstr(ans.get("size")).to_ascii_lowercase();
        let size = if ["s", "m", "l"].contains(&size.as_str()) {
            size
        } else {
            String::new()
        };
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
        let mut args = vec!["--as".to_string(), title.clone()];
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
                .map(|a| agent_core::conf::shell_quote(a))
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
            _ => {
                self.refused(from, &clean(tail(err, "not filed"), 160), text, "");
                return 1;
            }
        }
        let why = format!("{} plan lines", dets.len());
        // A written row's marker, or the open row a twin joined: then the work is already on the board.
        let id_re = Ere::new("^  - \\[ \\] .*<!-- id:([a-z][a-z0-9]*-[0-9][0-9]*)");
        let Some(id) = o
            .out
            .lines()
            .map(|l| id_re.group(l, 1))
            .find(|id| !id.is_empty())
        else {
            let twin_re = Ere::new("^  twin of open row ([a-z][a-z0-9]*-[0-9][0-9]*)$");
            let twin = o
                .out
                .lines()
                .map(|l| twin_re.group(l, 1))
                .find(|id| !id.is_empty())
                .unwrap_or_default();
            let shown = if twin.is_empty() { "?" } else { &twin };
            self.say(&format!(
                "{from}: joined open row {shown}, not planned again: {text}"
            ));
            let why = format!("twin of open row {shown}");
            let mut args = vec!["ingest", "record", "--action", "planned", "--from", from];
            args.extend(if twin.is_empty() {
                vec![]
            } else {
                vec!["--id", &twin]
            });
            args.extend(["--why", &why, "--", text]);
            if self.notes_rc(&args, true) != 0 {
                self.say(&format!("{from}: not recorded as planned: {text}"));
            }
            return 0;
        };
        self.n.planned += 1;
        let split_why = self.add_splits(p, &id, field(row, "owner"), text, &f.rows);
        let why = format!("{why}{split_why}");
        if self.notes_rc(
            &[
                "ingest", "record", "--action", "planned", "--from", from, "--id", &id, "--why",
                &why, "--", text,
            ],
            true,
        ) != 0
        {
            self.say(&format!("{from} {id}: not recorded as planned"));
        }
        if !hold {
            return 0;
        }
        let projects = self.board["projects"].as_array().into_iter().flatten();
        let prof = projects
            .into_iter()
            .find(|r| field(r, "project") == p)
            .map(|r| jstr(r.get("profile")))
            .unwrap_or_default();
        self.hold_row(p, &id, &f.title, dets, &prof)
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
            self.say(&format!(
                "{}: row not ready for the board, waiting in the Inbox{said}: {}",
                field(row, "from"),
                field(row, "text")
            ));
            self.n.kept += 1;
            return 3;
        }
        self.line_refused(
            row,
            &format!("the board's door: {}", clean(tail(err, ""), 160)),
            size,
        )
    }

    /// A filing the board held (GATE_RC). The gate's own rule (a session's row with no evidence)
    /// holds these words for good, so the line is kept as an improvement of its project and leaves
    /// the Inbox, as triage keeps a gate refusal; one `notes improve` refuses too (exit 3) is
    /// refused. A paused board clears, so the line waits in the Inbox, recorded `paused: <board>:`
    /// so no pass pays a model call to be turned away again. 3, or 1 when a write failed.
    fn gate_kept(&mut self, row: &Value, err: &str, size: &str) -> i32 {
        let (from, p, text, raw) = (
            field(row, "from"),
            field(row, "project"),
            field(row, "text"),
            field(row, "raw"),
        );
        let why = clean(tail(err, "exit 6"), 120);
        if err.contains("takes a session's row only as") {
            let rc = self.notes_rc(
                &[
                    "improve",
                    p,
                    "--why",
                    "intake gate: no evidenced fault, plan phase or ask",
                    "--",
                    text,
                ],
                false,
            );
            let kept = format!("improvement: kept in {p} improvements.md");
            if rc == 0
                && self.notes_rc(
                    &[
                        "ptask", from, "--exact", "inbox", "drop", "--why", &kept, "--", raw,
                    ],
                    true,
                ) == 0
            {
                self.say(&format!("{from}: kept as an improvement of {p}, the intake gate refused its row: {text}"));
                self.n.improved += 1;
                return 3;
            } else if rc != 3 {
                self.say(&format!("{from}: not kept as an improvement of {p} (notes improve exit {rc}, or the drop failed); the next pass tries again: {text}"));
                self.n.failed += 1;
                return 1;
            }
            return self.line_refused(
                row,
                &format!("intake gate: {}", clean(tail(err, ""), 160)),
                size,
            );
        }
        self.say(&format!("{from}: not filed now, the board's intake holds it ({why}); it waits in the Inbox: {text}"));
        let paused = format!("paused: {p}: {why}");
        if err.contains("is paused for intake")
            && self.notes_rc(
                &[
                    "ingest", "record", "--action", "left", "--from", from, "--why", &paused, "--",
                    text,
                ],
                true,
            ) != 0
        {
            self.say(&format!(
                "{from}: not recorded as paused, so the next pass plans it again: {text}"
            ));
        }
        self.n.kept += 1;
        3
    }

    /// Add each split row (`row<US>goal<US>check`, its brief the goal and check the door asks for)
    /// under `id`, with the line's reason and gates (line_words; the gate refuses a critical row
    /// that names no reason, ar-8462); then the plan's `split:` line, counting only rows added, and
    /// a `held split:` line for each the board did not take (ar-6670). The record's words for it.
    fn add_splits(&mut self, p: &str, id: &str, lane: &str, line: &str, rows: &[String]) -> String {
        let lanes: &[&str] = if lane == "agent" {
            &["--owner", "agent"]
        } else {
            &[]
        };
        let (mut n, mut waiting, mut after) = (0, 0, Vec::<String>::new());
        for r in rows {
            let mut parts = r.splitn(3, '\x1f');
            let (r, goal, check) = (
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
            );
            let r = clean(r, 150);
            if r.is_empty() {
                continue;
            }
            let r = line_words(&r, line, self.reasons.as_deref());
            let brief = [
                format!("goal: {}", clean(goal, 200)),
                format!("check: {}", clean(check, 200)),
            ];
            let mut argv: Vec<&str> = [&["ptask", p][..], lanes, &["add"]].concat();
            if !goal.is_empty() && !check.is_empty() {
                argv.extend(["--detail", &brief[0], "--detail", &brief[1]]);
            }
            let child = format!("{r} #of/{id}");
            argv.extend(["--", &child]);
            match self.notes_rc(&argv, false) {
                0 => {
                    n += 1;
                    self.n.split += 1;
                }
                3 => self.say(&format!("{p} {id}: split row already open: {r}")),
                DOOR_RC => self.say(&format!(
                    "{p} {id}: split row not ready for the board, so it waits in the Inbox: {r}"
                )),
                GATE_RC => {
                    // The board's intake did not take it now: the plan's goal stays on the row, and the split row is no fault.
                    self.say(&format!(
                        "{p} {id}: split row not taken by the board's intake now: {r}"
                    ));
                    after.extend(["--detail".into(), format!("held split: {r}")]);
                    waiting += 1;
                }
                _ => {
                    self.say(&format!("{p} {id}: split row not added: {r}"));
                    self.n.failed += 1;
                    after.extend(["--detail".into(), format!("held split: {r}")]);
                }
            }
        }
        if n > 0 {
            after.splice(
                0..0,
                ["--detail".into(), format!("split: {n} rows under {id}")],
            );
        }
        // By id: a bare id is an exact pick in notes, never the child whose text names #of/<id>.
        let mut argv: Vec<&str> = [&["ptask", p][..], lanes, &["edit"]].concat();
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

    /// Queue the row as a plan item, for the person to review its plan; a dispatch pass starts its
    /// session when load, memory and account room allow. 3 when the row waits on a gate that clears.
    fn hold_row(&mut self, p: &str, id: &str, text: &str, details: &[String], prof: &str) -> i32 {
        if self.dry {
            println!("would hold [{p}] {id} in a plan session: {text}");
            self.n.held += 1;
            return 0;
        }
        let mut brief = format!("Plan this board row before anything is built. The person asked for it and reviews the plan: {text}\n");
        if !details.is_empty() {
            brief += &format!("Its detail lines:\n{}\n", details.join("\n"));
        }
        brief += "\nRead the code you need, then write a phased plan to ~/.claude/plans/ that meets ~/.local/src/docs/planning.md, with what only the person can decide asked in it, and call ExitPlanMode: it waits there for their approval. Once approved, build it as ~/.claude/skills/one-shot/SKILL.md does; a plan of more than one phase queues its later phases with agent-queue add --plan.\n";
        let base =
            std::env::var_os("SCRATCH").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let f = base.join(format!("inbox-plan-hold-{}-{id}", std::process::id()));
        if std::fs::write(&f, brief).is_err() {
            let msg = format!("{p} {id}: not held: no scratch dir for its brief");
            self.say(&msg);
            self.why(&msg);
            self.n.failed += 1;
            return 1;
        }
        let mut argv = vec!["start", "--queue-only"];
        argv.extend(if prof.is_empty() {
            vec![]
        } else {
            vec!["--profile", prof]
        });
        argv.extend(["--project", p, "--row", id, "--brief"]);
        // One stream, stderr into stdout in order, as the dispatcher's lines read.
        let mut c = Command::new("sh");
        c.args(["-c", "exec \"$@\" 2>&1", "sh", "fleet-dispatch"])
            .args(&argv)
            .arg(&f)
            .args(["--mode", "plan"]);
        let o = super::run_cmd(&mut c, None);
        let _ = std::fs::remove_file(&f);
        let out = o.out.trim_end_matches('\n');
        // fleet-dispatch refuses a row whose own item already finished ok: the row is settled and
        // nothing broke, so the refusal is recorded (no pass tries it again) and the pass is BLOCKED.
        if let Some(l) = out.lines().find(|l| l.contains("already finished ok")) {
            let why = format!("not held: {}", clean(l, 140));
            self.refused(p, &why, text, "");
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
            let msg = format!("{p} {id}: not held: {}", clean(tail(out, "no output"), 160));
            self.say(&msg);
            self.why(&msg);
            self.n.failed += 1;
            return 1;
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
            let q: Vec<String> = d.iter().map(|a| agent_core::conf::shell_quote(a)).collect();
            println!("would brief [{p}] {id}: {}", q.join(" "));
            self.n.planned += 1;
            return 0;
        }
        let lanes: &[&str] = if field(row, "owner") == "agent" {
            &["--owner", "agent"]
        } else {
            &[]
        };
        let argv = [
            &["ptask", p][..],
            lanes,
            &["--exact", "edit"],
            &d,
            &["--", raw],
        ]
        .concat();
        let o = Command::new(&self.notes)
            .args(&argv)
            .stdout(Stdio::inherit())
            .stderr(Stdio::piped())
            .output();
        // A failed edit is this pass's fault or the board's, not the row's: no refusal on the record.
        let failed = match o {
            Ok(o) if o.status.success() => None,
            Ok(o) => Some(String::from_utf8_lossy(&o.stderr).into_owned()),
            Err(e) => Some(e.to_string()),
        };
        if let Some(err) = failed {
            let msg = format!(
                "{p} {id}: not briefed: {}",
                clean(tail(&err, "not edited"), 160)
            );
            self.say(&msg);
            self.why(&msg);
            self.n.failed += 1;
            return 1;
        }
        self.n.planned += 1;
        let why = format!("backfill: {} brief lines", dets.len());
        if self.notes_rc(
            &[
                "ingest", "record", "--action", "planned", "--from", p, "--id", id, "--why", &why,
                "--", text,
            ],
            true,
        ) != 0
        {
            self.say(&format!("{p} {id}: not recorded as briefed"));
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::super::Counts;
    use super::*;
    use serde_json::json;

    /// A plan whose notes is a stub: `ptask ... file` says `err` and exits `rc`; every call is logged.
    fn stubbed(rc: i32, err: &str) -> (Plan, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("inbox-plan-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("notes");
        let calls = dir.join("calls");
        let body = format!("#!/bin/sh\necho \"$*\" >>'{}'\n[ \"$1\" = ptask ] && [ \"$4\" = file ] && {{ echo '{err}' >&2; exit {rc}; }}\nexit 0\n", calls.display());
        std::fs::write(&stub, body).unwrap();
        std::fs::set_permissions(&stub, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let p = Plan {
            notes: stub.display().to_string(),
            board: json!({"rows": []}),
            ..Plan::default()
        };
        (p, dir)
    }

    fn row(text: &str) -> Value {
        json!({"from": "scratch", "project": "scratch", "owner": "agent", "text": text, "raw": "- [ ] red", "details": [], "hold": false, "requested": false})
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
        let red = "#agent #from/fleet-bench fix(runner): playground-train is FAILED: 2026-12-12 why: conduct exit 1 #size/s #high #why/runtime-fault";
        let want = "fix(runner): playground-train is FAILED: 2026-12-12 why: conduct exit 1 #high #why/runtime-fault #agent #from/fleet-bench #size/m";
        assert_eq!(title(&mut p, red, m.clone()), want);
        let why = "the reason ".repeat(12);
        let long = format!("#urgent #from/fleet-bench fix(runner): playground-train is FAILED: 2026-12-12 why: {why}#size/s #why/runtime-fault");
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
}
