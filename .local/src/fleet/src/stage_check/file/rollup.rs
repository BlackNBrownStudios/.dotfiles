//! The stage rollup: a stage's gaps on one agent row, `chore(stage): meet the <target> stage
//! standard`, its brief a from line, a `goal:` line and a `check:` line, then one `#<stage>:
//! <requirement>, check: <check>` line per gap. A run rewrites that list in place, retitles a rollup
//! of a lower stage when the target rises, folds into it each open row this check filed for one of
//! its gaps (`drop --dup`, undone by `reopen`), and closes it once no gap is left to list. A gap
//! closed by hand, or held by an open row this check cannot fold (in progress, with children, on the
//! human sheet, or with no from line), stays off the list. A rollup closed by hand is not filed again
//! for its stage.

use super::super::rows::{brief_of, gap_title, held, marker_id, title_of, twins};
use super::super::{at_least, notes_out, STAGE_WHY};
use super::{epic_id, epic_stage, Filer};
use fleet_base::json::Value;
use std::process::{Command, Stdio};

/// The open rollup kept (the target's own, else the highest below it) and the others to fold.
#[derive(Default)]
struct Open {
    id: String,
    stage: String,
    mark: String,
    prio: String,
    others: Vec<(String, String)>,
}

impl Filer<'_> {
    /// File `epic(stage): <stage> to standard` on the human sheet and give its id. The epic tree is
    /// the system's to keep (lifecycle.md, "What an epic is"), so a stage with gaps never waits on a
    /// human to open its epic. Err 4: it waits in the outbox for inbox-triage, so it has no id yet.
    fn stage_epic(&self, stage: &str) -> Result<String, i32> {
        let text = format!("epic(stage): {stage} to standard");
        let (rc, out) = notes_out(&[
            "ptask",
            self.board(),
            "add",
            &text,
            "--origin",
            "project-stage-check",
        ]);
        if rc == 4 {
            eprintln!("outbox  {stage:<10}  {stage} to standard, no id until triage files it");
            return Err(4);
        }
        let id = marker_id(&out);
        if rc != 0 || id.is_empty() {
            return Err(1);
        }
        eprintln!("epic    {stage:<10}  {stage} to standard ({id})");
        Ok(id)
    }

    /// Set `epic` to the open stage epic of the target, filing it first when there is none; false
    /// when that failed.
    fn target_epic(&mut self) -> bool {
        self.epic = self
            .epics
            .iter()
            .find(|e| e.str_at("system") == "stage" && epic_stage(e) == self.target)
            .map(epic_id)
            .unwrap_or_default();
        if !self.epic.is_empty() {
            return true;
        }
        match self.stage_epic(&self.target.clone()) {
            Ok(id) => {
                self.epic = id;
                self.opened += 1;
                true
            }
            Err(4) => {
                self.epic.clear();
                true
            }
            Err(_) => {
                self.failed += 1;
                self.say(&format!(
                    "error   {:<10}  meet the {} stage standard (could not file the stage epic)",
                    "rollup", self.target
                ));
                false
            }
        }
    }

    fn of_epic(&self) -> String {
        if self.epic.is_empty() {
            String::new()
        } else {
            format!(" #of/{}", self.epic)
        }
    }

    /// A gate that blocks makes the rollup #high over #low, #normal or none; one that does not leaves
    /// its priority to the triager's rubric, save a #high on a rollup it retitles to a stage that does
    /// not block yet: the lower stage's gate most likely set it, and since no tag says who did, the
    /// retitle clears it for the triager to judge again. Clearing #high only then, never on every
    /// pass, keeps a #high the triager judged from flapping. #urgent stays, and so does a tag on a row
    /// the open sprint holds (stages.md, Frozen rows): the cut carries it. False only when the tag
    /// failed otherwise.
    fn retag(&self, rid: &str, rprio: &str, prio: &str, retitled: bool) -> bool {
        let mut args: Vec<String> = Vec::new();
        if !prio.is_empty() {
            if !matches!(rprio, "low" | "normal" | "-") {
                return true;
            }
            args.extend(["--why".into(), STAGE_WHY.into()]);
            if rprio != "-" {
                args.extend(["--remove".into(), rprio.into()]);
            }
        } else {
            if !(retitled && rprio == "high") {
                return true;
            }
            // A reason with no priority is refused, so the row's #why/ goes with its #high.
            args.extend(["--remove".into(), "high".into()]);
            let (rc, list) = fleet_base::code_and_out(
                Command::new("notes")
                    .args(["ptask", self.board(), "--owner", "agent", "list"])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null()),
            );
            if rc != 0 {
                return false;
            }
            let pat = format!("id:{rid} ");
            if let Some(why) = list.lines().find(|l| l.contains(&pat)).and_then(why_tag) {
                args.extend(["--remove".into(), why]);
            }
        }
        let mut cmd = Command::new("notes");
        cmd.args(["ptask", self.board(), "--owner", "agent", "tag", rid])
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let got = fleet_base::output(&mut cmd);
        if got.as_ref().is_ok_and(|o| o.status.success()) {
            return true;
        }
        let err = got
            .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
            .unwrap_or_default();
        if err.contains("sprint: the cut carries open rows") {
            self.say(&format!("held    {rid:<10}  meet the {} stage standard, #{rprio} kept: the open sprint holds it", self.target));
            return true;
        }
        self.say(&format!(
            "error   {rid:<10}  meet the {} stage standard (ptask tag failed)",
            self.target
        ));
        false
    }

    pub(super) fn rollup(&mut self) {
        let prio = if self.check.at("blocks") == &Value::Bool(true) {
            "high"
        } else {
            ""
        };
        let pass_lines: Vec<String> = self
            .passes
            .iter()
            .filter(|p| !p.full.is_empty())
            .map(|p| format!("#{}: {}, check: {}", p.area, p.full, p.chk))
            .collect();
        let (lines, folds) = self.listing();
        let mut ro = self.open_rollups();
        let old = if lines.is_empty() {
            self.close_rollups(&ro)
        } else {
            let Some(old) = self.write_list(&mut ro, &lines, prio) else {
                return;
            };
            self.report_listed(&lines, &old, &ro.id);
            for (id, title) in &folds {
                self.dup_into(id, &ro.id, title);
            }
            for (id, mark) in &ro.others {
                if mark == "doing" {
                    self.say(&format!(
                        "open    {id:<10}  another stage rollup, in progress, left as it is"
                    ));
                } else {
                    self.dup_into(id, &ro.id, "another stage rollup");
                }
            }
            old
        };
        // The lines the list lost: met when that row passes now, else gone (closed or held by its
        // own row).
        for l in old.iter().filter(|l| !l.is_empty() && !lines.contains(l)) {
            if pass_lines.contains(l) {
                self.met += 1;
                self.say(&format!("met     {:<10}  {}", ro.id, gap_title(l)));
            } else {
                self.say(&format!("gone    {:<10}  {}", ro.id, gap_title(l)));
            }
        }
    }

    /// The list lines of the gaps no row of their own holds, and the open rows to fold into it.
    fn listing(&mut self) -> (Vec<String>, Vec<(String, String)>) {
        let mut lines: Vec<String> = Vec::new();
        let mut folds: Vec<(String, String)> = Vec::new();
        for g in self.gaps.clone() {
            self.n += 1;
            let title = title_of(&g.full);
            let tw = twins(&self.have, &self.rollups, &title, &g.key);
            let (state, ao, ac) = held(&tw);
            let area = &g.area;
            if state == "closed" {
                self.closed += 1;
                self.fopen += ao;
                self.fclosed += ac;
                self.say(&format!("closed  {area:<10}  {title}"));
                continue;
            }
            let holder = tw.iter().find(|r| {
                r.state == "open"
                    && !(r.lane == "agent"
                        && r.mark == "todo"
                        && !r.kids
                        && r.from != "-"
                        && r.id != "-")
            });
            if let Some(h) = holder {
                let id = if h.id == "-" {
                    "a row with no id"
                } else {
                    &h.id
                };
                self.had += 1;
                self.fopen += ao;
                self.say(&format!("open    {area:<10}  {title} (held by {id})"));
                continue;
            }
            lines.push(format!("#{area}: {}, check: {}", g.full, g.chk));
            folds.extend(
                tw.iter()
                    .filter(|r| r.state == "open")
                    .map(|r| (r.id.clone(), title.clone())),
            );
        }
        (lines, folds)
    }

    /// The open rollups at or below the target: the target's own is kept, else the highest below it.
    fn open_rollups(&self) -> Open {
        let t = &self.target;
        let ladder: Vec<&str> = self.ladder.split_whitespace().collect();
        let mut o = Open::default();
        for r in self.have.iter().filter(|r| {
            r.state == "open" && r.lane == "agent" && r.from.starts_with("the stages.md rows ")
        }) {
            let s = r
                .from
                .find('#')
                .map_or(r.from.as_str(), |i| &r.from[i + 1..]);
            let s = s.find(',').map_or(s, |i| &s[..i]).to_string();
            if !at_least(&ladder, t, &s) {
                continue;
            }
            if o.id.is_empty() || (o.stage != *t && at_least(&ladder, &s, &o.stage)) {
                if !o.id.is_empty() {
                    o.others.push((o.id.clone(), o.mark.clone()));
                }
                (o.id, o.stage, o.mark, o.prio) = (r.id.clone(), s, r.mark.clone(), r.prio.clone());
            } else {
                o.others.push((r.id.clone(), r.mark.clone()));
            }
        }
        o
    }

    /// Nothing left to list: each open rollup closes, with the check as its proof; one in progress
    /// is left to the session working it. Gives the old list of the kept rollup.
    fn close_rollups(&mut self, ro: &Open) -> Vec<String> {
        let (t, name) = (self.target.clone(), self.name().to_string());
        self.listed_says = "0 listed".into();
        if ro.id.is_empty() {
            return Vec::new();
        }
        let proof = if self.n == 0 {
            format!("check:project-stage-check {name} PASS {}", self.today)
        } else {
            format!("check:project-stage-check {name} --file, each gap left is held or closed by its own row, {}", self.today)
        };
        let mut old: Vec<String> = brief_of(&self.c.file_lab, &ro.id)
            .into_iter()
            .filter(|l| l.starts_with('#'))
            .collect();
        let all = std::iter::once((ro.id.clone(), ro.mark.clone())).chain(ro.others.clone());
        for (id, mark) in all {
            if id.is_empty() {
                continue;
            }
            if mark == "doing" {
                self.say(&format!("open    {id:<10}  meet the {t} stage standard, no gap left but in progress, left as it is"));
                if id == ro.id {
                    old.clear();
                }
                continue;
            }
            if self.ptask(&["done", &id, "--proof", &proof]) == 0 {
                self.say(&format!(
                    "row     {id:<10}  meet the {t} stage standard, closed: no gap left to list"
                ));
                self.listed_says = format!("0 listed, {id} closed");
            } else {
                self.failed += 1;
                self.say(&format!(
                    "error   {id:<10}  meet the {t} stage standard (ptask done failed)"
                ));
            }
        }
        old
    }

    /// Write the list on the kept rollup, filing one when there is none; the old list, or None when
    /// nothing was written (nothing folds into a list that was not written: its gaps would be on
    /// neither).
    fn write_list(&mut self, ro: &mut Open, lines: &[String], prio: &str) -> Option<Vec<String>> {
        let (t, name) = (self.target.clone(), self.name().to_string());
        let head = format!("the stages.md rows this project fails for #{t}, one a line; a met row leaves the list and the row closes when none is left");
        let brief = format!("from project-stage-check {name} --file: {head}\ngoal: meet the {t} stage standard\ncheck: every failing row of #{t} is listed, held or closed by its own row\n{}", lines.join("\n"));
        if ro.id.is_empty() {
            ro.id = self.file_rollup(&brief, prio)?;
            return Some(Vec::new());
        }
        // A rollup of a lower stage is retitled before its list says the target, so a failed
        // retitle leaves the row as it was for the next run to retry.
        let (mut ok, retitled) = self.retitle(ro);
        let rid = &ro.id;
        let was = brief_of(&self.c.file_lab, rid);
        if ok && was.join("\n") != brief && self.ptask(&["edit", rid, "--brief", &brief]) != 0 {
            self.failed += 1;
            ok = false;
            self.say(&format!(
                "error   {rid:<10}  meet the {t} stage standard (ptask edit --brief failed)"
            ));
        }
        if !self.retag(rid, &ro.prio, prio, retitled) {
            self.failed += 1;
        }
        if !ok {
            self.listed_says = format!("the list on {rid} not written");
            return None;
        }
        Some(was.into_iter().filter(|l| l.starts_with('#')).collect())
    }

    /// Retitle a rollup of a lower stage to the target: (ok, retitled).
    fn retitle(&mut self, ro: &Open) -> (bool, bool) {
        let (t, rid) = (self.target.clone(), &ro.id);
        if ro.stage == t {
            return (true, false);
        }
        if !self.target_epic() {
            return (false, false);
        }
        let text = format!(
            "chore(stage): meet the {t} stage standard{}",
            self.of_epic()
        );
        if self.ptask(&["edit", rid, "--text", &text]) == 0 {
            self.say(&format!(
                "row     {rid:<10}  meet the {t} stage standard, retitled from #{}",
                ro.stage
            ));
            return (true, true);
        }
        self.failed += 1;
        self.say(&format!(
            "error   {rid:<10}  meet the {t} stage standard (ptask edit --text failed)"
        ));
        (false, false)
    }

    /// The id of the rollup closed by hand for the target, which is not filed again.
    fn by_hand(&self) -> Option<String> {
        let want = format!("#{},", self.target);
        self.have
            .iter()
            .find(|r| {
                r.state == "closed"
                    && r.lane == "agent"
                    && r.from.starts_with("the stages.md rows ")
                    && r.from.contains(&want)
                    && r.close != "met"
                    && !r
                        .close
                        .strip_prefix("dup:")
                        .is_some_and(|d| self.rollups.iter().any(|x| x == d))
            })
            .map(|r| r.id.clone())
    }

    /// File a new rollup for the target with the brief; its id, or None when none was filed.
    fn file_rollup(&mut self, brief: &str, prio: &str) -> Option<String> {
        let (t, name) = (self.target.clone(), self.name().to_string());
        if let Some(b) = self.by_hand() {
            self.say(&format!("closed  {b:<10}  meet the {t} stage standard was closed by hand, so it is not filed again (notes ptask {name} reopen {b})"));
            self.listed_says = format!("0 listed, {b} closed by hand");
            return None;
        }
        self.listed_says = "0 listed".into();
        if !self.target_epic() {
            return None;
        }
        let tag = if prio.is_empty() {
            String::new()
        } else {
            format!(" #{prio}")
        };
        let row = format!(
            "chore(stage): meet the {t} stage standard{} #size/m{tag}",
            self.of_epic()
        );
        let mut args: Vec<&str> = vec!["ptask", self.board(), "--owner", "agent", "add", &row];
        if !prio.is_empty() {
            args.extend(["--why", STAGE_WHY]);
        }
        for l in brief.lines() {
            args.extend(["--detail", l]);
        }
        args.extend(["--origin", "project-stage-check"]);
        let (rc, out) = notes_out(&args);
        let rid = marker_id(&out);
        self.filed_as(rc, rid)
    }

    /// Read `ptask add`'s exit for a new rollup: 3 is add's twin check (a concurrent run filed the
    /// rollup first, and its list stands); 4 sent it to the outbox for inbox-triage.
    fn filed_as(&mut self, rc: i32, rid: String) -> Option<String> {
        let t = self.target.clone();
        let what = format!("{:<10}  meet the {t} stage standard", "rollup");
        match rc {
            3 => {
                self.say(&format!("open    {what}, filed by another run"));
                self.listed_says = "0 listed, the rollup held by another run".into();
            }
            4 => {
                self.say(&format!("outbox  {what}, in the outbox for inbox-triage"));
                self.listed_says = "0 listed, the rollup in the outbox".into();
            }
            0 if !rid.is_empty() => {
                self.say(&format!(
                    "row     {rid:<10}  meet the {t} stage standard, filed"
                ));
                return Some(rid);
            }
            _ => {
                self.failed += 1;
                let no_id = if rc == 0 { ", no id" } else { "" };
                self.say(&format!("error   {what} (ptask add exit {rc}{no_id})"));
            }
        }
        None
    }

    /// Report each listed line, open when the old list had it, else filed.
    fn report_listed(&mut self, lines: &[String], old: &[String], rid: &str) {
        let mut news = 0;
        for l in lines {
            let area = l.strip_prefix('#').unwrap_or(l);
            let area = area.find(": ").map_or(area, |i| &area[..i]);
            if old.contains(l) {
                self.say(&format!("open    {area:<10}  {}", gap_title(l)));
            } else {
                news += 1;
                self.filed += 1;
                self.say(&format!("filed   {area:<10}  {}", gap_title(l)));
            }
        }
        self.fopen += lines.len();
        self.listed_says = format!("{} listed on {rid} ({news} new)", lines.len());
    }

    /// Fold one open row into the rollup (`drop --dup`).
    fn dup_into(&mut self, id: &str, rid: &str, what: &str) {
        if id.is_empty() {
            return;
        }
        if self.ptask(&["drop", id, "--dup", rid]) == 0 {
            self.folded += 1;
            self.say(&format!("folded  {id:<10}  {what} (into {rid})"));
        } else {
            self.failed += 1;
            self.say(&format!(
                "error   {id:<10}  {what} (ptask drop --dup {rid} failed)"
            ));
        }
    }
}

/// The first `#why/<reason>` tag in a list line.
fn why_tag(line: &str) -> Option<String> {
    line.match_indices("#why/").next().map(|(i, _)| {
        let s = &line[i..];
        let n = 5 + s[5..]
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            .count();
        s[..n].to_string()
    })
}
