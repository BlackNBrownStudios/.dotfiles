//! `--file`: keep the check's gaps as rows. It reads this tool's own `--json`, the open epics from
//! `notes projects --stats --json` (the roadmap lists only epics with work in a version, so never a
//! fresh one) and the rows already on the sheets, and writes only through `notes ptask`, whose twin
//! check holds a concurrent run off an open row. A stage's gaps go on one rollup row (`rollup`), a
//! system's each on its own row (`systems`). With `--json` every report line goes to stderr and the
//! one JSON object to stdout at the end.

mod rollup;

use super::rows::{held, sheet_rows, title_of, twins, Row};
use super::{die, front_page, head_tag, ladder_text, notes_quiet, notes_stages, Ctx, R};
use fleet_base::json::Value;
use std::process::{Command, Stdio};

/// The first word of an epic's title, `,` then `:` trimmed off its end: the stage it is for.
fn epic_stage(e: &Value) -> String {
    let w = e.str_at("title").split(' ').next().unwrap_or("");
    let w = w.strip_suffix(',').unwrap_or(w);
    w.strip_suffix(':').unwrap_or(w).to_string()
}

/// An epic's id as `jq -r` prints it, empty for none.
fn epic_id(e: &Value) -> String {
    match e.at("id") {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    }
}

/// One FAIL or PASS row: `target area text check key`, the key what its from line reads after
/// `--file, `, and an N/A or PASS result for a systems pass.
#[derive(Clone)]
struct Gap {
    target: String,
    area: String,
    full: String,
    chk: String,
    key: String,
    res: String,
}

/// The state of one `--file` run.
struct Filer<'a> {
    c: &'a Ctx,
    epics: Vec<Value>,
    have: Vec<Row>,
    rollups: Vec<String>,
    check: Value,
    target: String,
    gaps: Vec<Gap>,
    passes: Vec<Gap>,
    today: String,
    to_err: bool,
    ladder: String,
    n: usize,
    filed: usize,
    had: usize,
    closed: usize,
    failed: usize,
    met: usize,
    opened: usize,
    fopen: usize,
    fclosed: usize,
    folded: usize,
    listed_says: String,
    epic: String,
}

impl Filer<'_> {
    /// A report line: stdout, or stderr under `--json`.
    fn say(&self, s: &str) {
        if self.to_err {
            eprintln!("{s}");
        } else {
            println!("{s}");
        }
    }

    fn name(&self) -> &str {
        &self.c.a.name
    }

    fn board(&self) -> &str {
        &self.c.board
    }

    fn ptask(&self, args: &[&str]) -> i32 {
        let mut all = vec!["ptask", self.board(), "--owner", "agent"];
        all.extend_from_slice(args);
        notes_quiet(&all)
    }
}

/// The open epics of the board, as `notes projects --stats --json` lists them.
fn epics(board: &str) -> R<Vec<Value>> {
    let failed = || die("notes projects --stats --json failed");
    let (rc, out) = fleet_base::code_and_out(
        Command::new("notes")
            .args(["projects", "--stats", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return Err(failed());
    }
    let all = fleet_base::json::parse(&out).ok_or_else(failed)?;
    let want = board.to_lowercase();
    let items: Vec<&Value> = match &all {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => return Err(failed()),
    };
    Ok(items
        .into_iter()
        .filter(|p| {
            p.at("name")
                .as_str()
                .is_some_and(|n| n.to_lowercase() == want)
        })
        .flat_map(|p| p.at("epics").items().to_vec())
        .collect())
}

/// This tool's own `--json` for the project, run again; Err with its exit code past 1.
fn own_check(args: &[String]) -> R<Value> {
    let exe = fleet_base::checkout::own_exe().unwrap_or_else(|_| "project-stage-check".into());
    let (rc, out) = fleet_base::code_and_out(
        Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    );
    if rc > 1 {
        return Err(rc);
    }
    fleet_base::json::parse(&out).ok_or_else(|| die("the check's --json did not parse"))
}

pub(super) fn file_gaps(c: &Ctx) -> R<i32> {
    if c.file_lab.is_empty() {
        return Err(die(&format!(
            "\"{}\" has no lab sheet and no project-map board to file rows on",
            c.a.name
        )));
    }
    let mut f = Filer::new(c)?;
    if c.a.systems {
        f.gather_systems()?;
    } else {
        f.gather_stage()?;
    }
    // On another project's board a row names its repo, in its text and key, or two repos' rows
    // would read as one.
    let name = &c.a.name;
    if c.board != *name {
        for g in f.gaps.iter_mut().chain(f.passes.iter_mut()) {
            g.full = format!("{name}: {}", g.full);
            g.key = format!("{name}: {}", g.key);
        }
    }
    // A text that also fails (two rows or systems sharing a text) is a gap, never met.
    let failing: Vec<String> = f.gaps.iter().map(|g| g.full.clone()).collect();
    f.passes
        .retain(|p| !p.full.is_empty() && !failing.contains(&p.full));
    f.close_met();
    if c.a.systems {
        f.systems();
    } else {
        f.rollup();
    }
    let json = c.a.json.then(|| {
        let mut out = f.check.clone();
        out.put("filed_open", fleet_base::json::count(f.fopen));
        out.put("filed_closed", fleet_base::json::count(f.fclosed));
        out.to_json()
    });
    f.say(&f.summary());
    if let Some(j) = json {
        println!("{j}");
    }
    Ok(if f.failed == 0 { 0 } else { 1 })
}

impl<'a> Filer<'a> {
    fn new(c: &'a Ctx) -> R<Self> {
        let have = sheet_rows(&c.file_lab)?;
        let rollups: Vec<String> = have
            .iter()
            .filter(|r| r.from.starts_with("the stages.md rows "))
            .map(|r| r.id.clone())
            .collect();
        Ok(Filer {
            c,
            epics: epics(&c.board)?,
            have,
            rollups,
            check: Value::Null,
            target: c.a.target.clone(),
            gaps: Vec::new(),
            passes: Vec::new(),
            today: fleet_base::clock::local_day(fleet_base::clock::now_f64() as i64),
            to_err: c.a.json,
            ladder: String::new(),
            n: 0,
            filed: 0,
            had: 0,
            closed: 0,
            failed: 0,
            met: 0,
            opened: 0,
            fopen: 0,
            fclosed: 0,
            folded: 0,
            listed_says: String::new(),
            epic: String::new(),
        })
    }
}

impl Filer<'_> {
    fn gap(&self, target: &str, area: &str, x: &Value, key: String, res: &str) -> Gap {
        let field = if self.c.a.systems {
            "criterion"
        } else {
            "requirement"
        };
        Gap {
            target: target.into(),
            area: area.into(),
            full: x.at(field).text_or_empty(),
            chk: x.at("check").text_or_empty(),
            key,
            res: res.into(),
        }
    }

    /// The systems check's FAIL rows as gaps, its PASS and N/A rows as passes.
    fn gather_systems(&mut self) -> R<()> {
        let mut args = vec![self.c.a.name.clone(), "--systems".into()];
        if !self.c.a.only.is_empty() {
            args.extend(["--system".into(), self.c.a.only.clone()]);
        }
        args.push("--json".into());
        self.check = own_check(&args)?;
        for s in self.check.at("systems").items() {
            let id = s.at("id").text_or_empty();
            for x in s.at("criteria").items() {
                let r = x.str_at("result");
                let key = format!("systems.md {id}, check: {}", x.at("check").text_or_empty());
                match r {
                    "FAIL" => self.gaps.push(self.gap(&id, &id, x, key, "")),
                    "PASS" | "N/A" => self.passes.push(self.gap(&id, &id, x, key, r)),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// The stage check's FAIL rows as gaps, its PASS rows as passes, for the target or its default.
    fn gather_stage(&mut self) -> R<()> {
        let ladder = notes_stages();
        self.ladder = ladder_text();
        if self.target.is_empty() {
            self.target = self.default_target(&ladder)?;
        }
        let mut args = vec![self.c.a.name.clone()];
        if !self.target.is_empty() {
            args.extend(["--stage".into(), self.target.clone()]);
        }
        args.push("--json".into());
        self.check = own_check(&args)?;
        self.target = self.check.at("stage").text_or_empty();
        let t = self.target.clone();
        for x in self.check.at("requirements").items() {
            let st = x.at("stage").text_or_empty();
            let key = format!("stages.md #{st}, check: {}", x.at("check").text_or_empty());
            match x.str_at("result") {
                "FAIL" => self.gaps.push(self.gap(&t, &st, x, key, "")),
                "PASS" => self.passes.push(self.gap(&t, &st, x, key, "")),
                _ => {}
            }
        }
        Ok(())
    }

    /// With no --stage, the target is the highest of the stage after the declared one and the stages
    /// the open `epic(stage):` rows name: an epic opened by hand for a later stage keeps its work
    /// coming, and a leftover epic for a stage already passed never pins the target below the next.
    /// The check of a stage holds every row below it, so a regression at today's stage is filed too.
    /// prod has no next: it checks itself.
    fn default_target(&self, ladder: &str) -> R<String> {
        let l: Vec<&str> = ladder.split(' ').collect();
        let page = front_page(&self.c.lab)?;
        let Some(declared) = head_tag(&page, &l) else {
            return Err(die(&format!(
                "\"{}\" declares no stage; pass --stage",
                self.c.a.name
            )));
        };
        let i = l.iter().position(|s| *s == declared).unwrap_or(0);
        let top = self
            .epics
            .iter()
            .filter(|e| e.str_at("system") == "stage")
            .filter_map(|e| l.iter().position(|s| *s == epic_stage(e)))
            .chain([(i + 1).min(l.len().saturating_sub(1))])
            .max()
            .unwrap_or(0);
        Ok(l.get(top).copied().unwrap_or("").to_string())
    }

    /// The run's one summary line.
    fn summary(&self) -> String {
        let name = self.name();
        let mut sum = if self.c.a.systems {
            let only = if self.c.a.only.is_empty() {
                String::new()
            } else {
                format!(" {}", self.c.a.only)
            };
            format!(
                "file: {name} systems{only}: {} failing, {} filed, {} already open, {} closed or dropped, {} met and closed",
                self.n, self.filed, self.had, self.closed, self.met
            )
        } else {
            let mut s = format!(
                "file: {name} #{}: {} failing, {}, {} held by their own row, {} closed or dropped, {} met and closed",
                self.target, self.n, self.listed_says, self.had, self.closed, self.met
            );
            if self.folded != 0 {
                s.push_str(&format!(", {} folded", self.folded));
            }
            s
        };
        if self.opened != 0 {
            sum.push_str(&format!(", {} epic opened", self.opened));
        }
        if self.failed != 0 {
            sum.push_str(&format!(", {} failed", self.failed));
        }
        sum
    }
}

trait TextOrEmpty {
    fn text_or_empty(&self) -> String;
}

impl TextOrEmpty for Value {
    /// `. // "" | tostring`.
    fn text_or_empty(&self) -> String {
        match self {
            Value::Null | Value::Bool(false) => String::new(),
            v => v.text(),
        }
    }
}

impl Filer<'_> {
    /// A row of its own closes once its check passes: an open agent-sheet twin of a PASS row, closed
    /// by its id with the check as proof.
    fn close_met(&mut self) {
        let sys = if self.c.a.systems { " --systems" } else { "" };
        for p in self.passes.clone() {
            let title = title_of(&p.full);
            let ids: Vec<Row> = twins(&self.have, &self.rollups, &title, &p.key)
                .into_iter()
                .cloned()
                .collect();
            for r in ids {
                if r.lane != "agent" {
                    continue;
                }
                if r.state == "closed" {
                    self.fclosed += 1;
                    continue;
                }
                if r.id == "-" {
                    continue;
                }
                let res = if p.res.is_empty() { "PASS" } else { &p.res };
                let proof = format!(
                    "check:project-stage-check {}{sys} {res} {}",
                    self.name(),
                    self.today
                );
                if self.ptask(&["done", &r.id, "--proof", &proof]) == 0 {
                    self.met += 1;
                    self.fclosed += 1;
                    self.say(&format!("met     {:<10}  {title}", r.id));
                } else {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {:<10}  {title} (ptask done failed)",
                        r.id
                    ));
                }
            }
        }
    }

    /// Each failing systems.md row on its own agent row, under its system's epic, or bare for `notes
    /// ptask add` to link the standing epic (standing.rs).
    fn systems(&mut self) {
        for g in self.gaps.clone() {
            self.n += 1;
            let title = title_of(&g.full);
            let t = twins(&self.have, &self.rollups, &title, &g.key);
            let (state, ao, ac) = held(&t);
            self.fopen += ao;
            self.fclosed += ac;
            let area = &g.area;
            match state {
                "closed" => {
                    self.closed += 1;
                    self.say(&format!("closed  {area:<10}  {title}"));
                    continue;
                }
                "open" => {
                    self.had += 1;
                    self.say(&format!("open    {area:<10}  {title}"));
                    continue;
                }
                _ => {}
            }
            self.file_one(&g, &title);
        }
    }

    /// File one systems gap on its own agent row.
    fn file_one(&mut self, g: &Gap, title: &str) {
        let area = &g.area;
        let epic = self
            .epics
            .iter()
            .find(|e| e.str_at("system") == g.target)
            .map(epic_id)
            .unwrap_or_default();
        // No priority tag: `agentctl-inbox-triage --backlog --priority` judges the row by its cost.
        let of = if epic.is_empty() {
            String::new()
        } else {
            format!(" #of/{epic}")
        };
        let row = format!("chore({area}): {title}{of} #size/s");
        let text = format!("from project-stage-check {} --file, {}", self.name(), g.key);
        let mut args = vec!["add", row.as_str()];
        // A cut title keeps the whole requirement on a detail line.
        if title != g.full {
            args.extend(["--detail", g.full.as_str()]);
        }
        args.extend(["--detail", text.as_str(), "--origin", "project-stage-check"]);
        match self.ptask(&args) {
            0 => {
                self.filed += 1;
                self.fopen += 1;
                self.say(&format!("filed   {area:<10}  {title}"));
            }
            3 => {
                self.had += 1;
                self.say(&format!("open    {area:<10}  {title}"));
            }
            4 => {
                self.filed += 1;
                self.say(&format!("outbox  {area:<10}  {title}"));
            }
            rc => {
                self.failed += 1;
                self.say(&format!(
                    "error   {area:<10}  {title} (ptask add exit {rc})"
                ));
            }
        }
    }
}
