//! The two views of a pass's rows that the tick reads: the board's cells (`board_cells`, one line
//! a session, the columns `tick::transitions` compares) and the `--json` row (`json_rows`, one
//! compact object a row, before the close verdict (close.rs) adds). The rows are `collect`'s
//! tab-separated records (tail/mod.rs, 78 columns), read by position: a cell is `$n` here and
//! `.[n-1]` in the JSON, as the awk and jq programs they replace read them.

use super::gitfacts::dash;
use super::tick::cell;
use agent_core::{fmt, whole};
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The buckets whose rows are not sessions: they are rendered apart from the board's cells.
const NOT_SESSIONS: [&str; 3] = ["NIGHTLY", "CHECKOUT", "SHARED"];

/// The wait columns' names, in the order a tie between two equal waits is broken.
const WAIT_NAMES: [&str; 5] = ["gate", "test", "jobs", "you", "parked"];

/// awk's number from a string: the longest numeric prefix, 0 when there is none (`$42 + 0`).
fn awk_num(s: &str) -> f64 {
    let t = s.trim_start_matches([' ', '\t']);
    let b = t.as_bytes();
    let mut end = 0;
    let mut seen_digit = false;
    let mut dot = false;
    if matches!(b.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    while let Some(&c) = b.get(end) {
        match c {
            b'0'..=b'9' => seen_digit = true,
            b'.' if !dot => dot = true,
            _ => break,
        }
        end += 1;
    }
    if !seen_digit {
        return 0.0;
    }
    // an exponent only counts with digits after it
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut x = end + 1;
        if matches!(b.get(x), Some(b'+' | b'-')) {
            x += 1;
        }
        if b.get(x).is_some_and(u8::is_ascii_digit) {
            while b.get(x).is_some_and(u8::is_ascii_digit) {
                x += 1;
            }
            end = x;
        }
    }
    t[..end].parse().unwrap_or(0.0)
}

/// awk's `$i > 0` and `$i == 0` on a field: a field that reads as a number compares as one, any
/// other (`-`, empty, text) as a string against "0".
fn against_zero(s: &str) -> std::cmp::Ordering {
    let t = s.trim_matches([' ', '\t']);
    let numeric = !t.is_empty()
        && t.parse::<f64>().is_ok_and(f64::is_finite)
        && !t
            .bytes()
            .any(|c| c.is_ascii_alphabetic() && !matches!(c, b'e' | b'E'));
    if numeric {
        awk_num(t)
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    } else {
        s.cmp("0")
    }
}

/// Minutes as 45m, 3h12m, 2d4h (`agent_core::fmt`'s one reading); `-` when they are not a whole
/// number (the session start is unknown).
fn dur_cell(m: &str) -> String {
    fmt::dur_min(whole(m).map(|n| n as i64))
}

/// Minutes as 45m or 3h, rounded: a share of an age, not a clock. `-` for none or unknown.
fn hrs_cell(m: &str) -> String {
    whole(m).map_or_else(|| "-".into(), |n| fmt::hours_min(n as i64))
}

/// awk prints a whole number as an integer and any other as `%.6g`, which `hrs` reads as no number.
fn awk_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e16 {
        format!("{}", n as i64)
    } else {
        format!("{n:.6}")
    }
}

/// The largest wait that is not work, named; a tie goes to the first of gate, test, jobs, you, parked.
fn wait_cell(waits: [f64; 5]) -> String {
    let (mut top, mut name) = (0.0, None);
    for (i, &v) in waits.iter().enumerate() {
        if v > top {
            (top, name) = (v, Some(i));
        }
    }
    match name {
        Some(i) => format!("{} {}", WAIT_NAMES[i], hrs_cell(&awk_text(top))),
        None => "-".into(),
    }
}

/// The sync, conflicts and tree cells: all `-` for a row with no git checkout.
fn git_cells(c: &[&str]) -> [String; 3] {
    let f = |i| cell(c, i);
    if f(5) == "-" {
        return ["-".into(), "-".into(), "-".into()];
    }
    let sync = if f(20) == "-" {
        "-".to_string()
    } else if against_zero(f(20)).is_eq() {
        "current".to_string()
    } else {
        format!("{} behind", f(20))
    };
    let conf = if f(21) == "yes" { "CONFLICT" } else { f(21) };
    let tree = if against_zero(f(24)).is_gt() {
        format!("{} dirty", f(24))
    } else if against_zero(f(25)).is_gt() {
        format!("{} ahead", f(25))
    } else {
        "clean".to_string()
    };
    [sync, conf.to_string(), tree]
}

/// The pr, ci and plan cells.
fn pr_cells(c: &[&str]) -> [String; 3] {
    let f = |i| cell(c, i);
    let pr = if f(6) == "-" {
        "-".to_string()
    } else {
        format!("#{} {}", f(6), f(22).to_ascii_lowercase())
    };
    let ci = if f(23) == "-" {
        "-".to_string()
    } else {
        f(23).to_ascii_lowercase()
    };
    let plan = if f(16) == "-" {
        "-".to_string()
    } else {
        format!("{}/{}", f(16), f(17))
    };
    [pr, ci, plan]
}

/// The comma-separated labels split into the `quality:` ones and the rest, each joined by commas.
fn split_labels(labels: &str) -> (String, String) {
    let (mut q, mut l) = (String::new(), String::new());
    let labels = if labels == "-" { "" } else { labels };
    for lb in labels.split(',').filter(|_| !labels.is_empty()) {
        let (acc, text) = match lb.strip_prefix("quality:") {
            Some(rest) => (&mut q, rest),
            None => (&mut l, lb),
        };
        if !acc.is_empty() {
            acc.push(',');
        }
        acc.push_str(text);
    }
    (q, l)
}

/// What the session is doing: its tool call while WORKING, else its pane's last line.
fn now_cell<'a>(c: &[&'a str]) -> &'a str {
    let f = |i| cell(c, i);
    let now = f(40).strip_prefix("Bash: ").unwrap_or(f(40));
    if f(1) == "WORKING" && now != "-" && !now.is_empty() {
        now
    } else {
        f(11)
    }
}

/// One board line of a session row, without its bucket rank.
fn board_line(c: &[&str], eta: &HashMap<&str, &str>) -> (String, String) {
    let f = |i| cell(c, i);
    let target = f(2).split_once('/').map_or(f(2), |(_, t)| t);
    let [sync, conf, tree] = git_cells(c);
    let [pr, ci, plan] = pr_cells(c);
    let (q, l) = split_labels(f(26));
    let wait = wait_cell([
        awk_num(f(42)),
        awk_num(f(43)),
        awk_num(f(35)),
        awk_num(f(36)),
        awk_num(f(37)),
    ]);
    let line = [
        f(3).to_string(),
        target.to_string(),
        sync,
        conf,
        tree,
        pr,
        ci,
        plan,
        dash(&q).to_string(),
        f(1).to_string(),
        dash(&l).to_string(),
        format!("{}m", f(7)),
        dur_cell(f(28)),
        f(11).to_string(),
        eta.get(f(3)).map_or("-", |e| *e).to_string(),
        dash(f(33)).to_string(),
        hrs_cell(f(34)),
        wait,
        dash(f(39)).to_string(),
        now_cell(c).to_string(),
        dash(f(51)).to_string(),
    ]
    .join("\t");
    (target.to_string(), line)
}

/// `rows` (collect's records) as one board line a session, in bucket order then by target: sid,
/// target, sync, conflicts, tree, pr, ci, plan, quality, stage, labels, idle, age, reason, eta,
/// prs, work, wait, task, now, project. `order` is the bucket words, the most urgent first (a bucket
/// outside it sorts last); `eta` is fleet-bench's cells, `sid<TAB>when` a line, a later line for
/// a session winning. Columns 3 to 11 are the stages a transition is read from; idle, age and
/// eta move without a stage changing, and reason rides along to explain a stage change. Newer cells
/// come last so a watch.state written before them still lines up. The NIGHTLY, CHECKOUT and
/// SHARED rows are rendered apart. A tie in bucket and target falls to the whole line, bytewise,
/// as `sort` does without `-s`.
pub fn board_cells(rows: &str, order: &str, eta: &str) -> Vec<String> {
    let rank: Vec<&str> = order.split_whitespace().collect();
    let mut by_sid = HashMap::new();
    for l in eta.split('\n').filter(|l| !l.is_empty()) {
        let mut kv = l.split('\t');
        if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
            by_sid.insert(k, v);
        }
    }
    let mut out: Vec<(usize, String, String)> = rows
        .split('\n')
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if NOT_SESSIONS.contains(&c[0]) {
                return None;
            }
            let (target, line) = board_line(&c, &by_sid);
            let n = rank.iter().position(|b| *b == c[0]).map_or(9, |p| p + 1);
            Some((n, target, line))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, _, line)| line).collect()
}

// ---- json_rows ----

/// The sets json_rows joins a row to, each by session id (or id and fact): the closes sent, the
/// rows a source failed this pass, the failed takeovers the shepherd paged the human about.
#[derive(Default)]
pub struct Joins {
    pub closed: HashSet<String>,
    /// `*`: every row is blind (the local agent-panel failed, or the set could not be read).
    pub blind_all: bool,
    pub blind: HashSet<String>,
    /// `<sid>\t<fact>`.
    pub paged: HashSet<String>,
}

impl Joins {
    /// The files names in `dir`: a close claim is a file named for the session.
    pub fn read_closed(&mut self, dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) {
                self.closed
                    .insert(e.file_name().to_string_lossy().into_owned());
            }
        }
    }

    /// The blind set a pass wrote: session ids, `+` or `*` a line. A missing set is none; one
    /// that cannot be read leaves every row blind.
    pub fn read_blind(&mut self, path: &Path) {
        if !path.exists() {
            return;
        }
        match std::fs::read(path) {
            Ok(b) => {
                for l in String::from_utf8_lossy(&b)
                    .split('\n')
                    .filter(|l| !l.is_empty())
                {
                    self.blind.insert(l.to_string());
                }
                self.blind_all = self.blind.contains("*");
            }
            Err(_) => self.blind_all = true,
        }
    }

    /// The takeover ledger's `page` lines (`page<TAB>sid<TAB>fact`, an epoch after): the sessions
    /// the shepherd paged the human about, by fact. No ledger is no page; one that cannot be read
    /// is an `Err`, read as none, so the caller can name what it could not see.
    pub fn read_pages(&mut self, path: &Path) -> Result<(), String> {
        let b = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        for l in String::from_utf8_lossy(&b).split('\n') {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() >= 3 && f[0] == "page" {
                self.paged.insert(format!("{}\t{}", f[1], f[2]));
            }
        }
        Ok(())
    }
}

/// A row's cells by jq's `.[n]` (0-based): a cell past the record's end is null.
struct Cells<'a>(Vec<&'a str>);

fn not_a_number(s: Option<&str>) -> String {
    match s {
        Some(s) => format!("string ({}) cannot be parsed as a number", json::quote(s)),
        None => "null (null) cannot be parsed as a number".into(),
    }
}

impl<'a> Cells<'a> {
    fn at(&self, i: usize) -> Option<&'a str> {
        self.0.get(i).copied()
    }
    /// `.[i]`
    fn raw(&self, i: usize) -> Value {
        self.at(i).map_or(Value::Null, |s| Value::Str(s.into()))
    }
    /// `(.[i] // d)`
    fn or(&self, i: usize, d: &'a str) -> &'a str {
        self.at(i).unwrap_or(d)
    }
    /// `(.[i] // d) == v`
    fn is(&self, i: usize, d: &str, v: &str) -> bool {
        self.or(i, d) == v
    }
    /// `.[i] | tonumber`
    fn num(&self, i: usize) -> Result<Value, String> {
        json::tonumber(self.at(i).ok_or_else(|| not_a_number(None))?)
            .ok_or_else(|| not_a_number(self.at(i)))
    }
    /// `(.[i] // d) | tonumber`
    fn num_or(&self, i: usize, d: &str) -> Result<Value, String> {
        json::tonumber(self.or(i, d)).ok_or_else(|| not_a_number(Some(self.or(i, d))))
    }
    /// `if (.[i] // "-") == "-" then null else .[i] end`
    fn text(&self, i: usize) -> Value {
        if self.is(i, "-", "-") {
            Value::Null
        } else {
            self.raw(i)
        }
    }
    /// `if (.[i] // "-") == "-" then null else .[i] | tonumber end`
    fn number(&self, i: usize) -> Result<Value, String> {
        if self.is(i, "-", "-") {
            Ok(Value::Null)
        } else {
            self.num(i)
        }
    }
    /// `if .[i] == "-" then null else .[i] end` (a missing cell is not the dash)
    fn text_strict(&self, i: usize) -> Value {
        if self.at(i) == Some("-") {
            Value::Null
        } else {
            self.raw(i)
        }
    }
    /// `if .[i] == "-" then null else .[i] | tonumber end`
    fn number_strict(&self, i: usize) -> Result<Value, String> {
        if self.at(i) == Some("-") {
            Ok(Value::Null)
        } else {
            self.num(i)
        }
    }
    /// `.[i] | split(sep)`: an empty text splits to none.
    fn split(&self, i: usize, sep: &str) -> Result<Vec<Value>, String> {
        let s = self
            .at(i)
            .ok_or("null (null) cannot be split, as it is not a string")?;
        Ok(split(s, sep))
    }
    /// `if .[i] == "-" then [] else .[i] | split(sep) end`
    fn list_strict(&self, i: usize, sep: &str) -> Result<Value, String> {
        if self.at(i) == Some("-") {
            Ok(Value::Arr(vec![]))
        } else {
            Ok(Value::Arr(self.split(i, sep)?))
        }
    }
    /// `if (.[i] // "-") == "-" then null else .[i] | split(sep) end`
    fn list(&self, i: usize, sep: &str) -> Result<Value, String> {
        if self.is(i, "-", "-") {
            Ok(Value::Null)
        } else {
            Ok(Value::Arr(self.split(i, sep)?))
        }
    }
    /// `(.[i] // "0") == "1"`
    fn flag(&self, i: usize) -> Value {
        Value::Bool(self.is(i, "0", "1"))
    }
}

fn split(s: &str, sep: &str) -> Vec<Value> {
    if s.is_empty() {
        vec![]
    } else {
        s.split(sep).map(|p| Value::Str(p.into())).collect()
    }
}

/// jq's `fromjson` of a cell that defaults to `[]`.
fn from_json(c: &Cells, i: usize) -> Result<Value, String> {
    let t = c.or(i, "[]");
    json::parse(t).ok_or_else(|| format!("{} (while parsing '{t}')", "JSON value expected"))
}

fn kv(k: &str, v: Value) -> (&str, Value) {
    (k, v)
}

type Fields = Vec<(&'static str, Value)>;

/// One row as the `--json` contract has it, the keys in the order the contract lists them
/// (docs fleet-states.md), without `pct` and `close`, which the close verdict adds. `by` is who
/// started the session, the one field every live reader takes: its item's `by` (the queue
/// items engine, derive_by), `hand` for a session with no item or an item that names no origin
/// (a --running record), null for the shepherd's own. `takeover_paged`: the shepherd paged the
/// human about this session's current fact after a failed takeover, so it waits on the human
/// until its fact moves on (ar-8000). `blind`: a source this row reads failed this pass, so its
/// bucket rests on missing facts: fleet-bench never counts it as a stall (ar-5878).
pub fn json_row(line: &str, j: &Joins) -> Result<Value, String> {
    let c = Cells(line.split('\t').collect());
    let mut f = head_fields(&c, j)?;
    f.extend(repo_fields(&c)?);
    f.extend(time_fields(&c)?);
    f.extend(who_fields(&c)?);
    f.extend(tail_fields(&c)?);
    Ok(Value::obj(f))
}

/// The session's identity and what the shepherd has done about it.
fn head_fields(c: &Cells, j: &Joins) -> Result<Fields, String> {
    let sid = c.at(2);
    let paged_key = format!(
        "{}\t{}",
        sid.unwrap_or(""),
        match c.or(29, "") {
            "" => "-",
            f => f,
        }
    );
    Ok(vec![
        kv("bucket", c.raw(0)),
        kv("target", c.raw(1)),
        kv("session_id", c.raw(2)),
        kv(
            "close_sent",
            Value::Bool(sid.is_some_and(|s| j.closed.contains(s))),
        ),
        kv(
            "blind",
            Value::Bool(j.blind_all || sid.is_some_and(|s| j.blind.contains(s))),
        ),
        kv("takeover_paged", Value::Bool(j.paged.contains(&paged_key))),
        kv("cwd", c.raw(3)),
        kv("branch", c.raw(4)),
        kv("pr", c.raw(5)),
        kv("idle_min", c.num(6)?),
        kv("context_tokens", c.num(7)?),
        kv("plan_file", c.raw(8)),
        kv("nudged", Value::Bool(c.at(9) == Some("1"))),
        kv("reason", c.raw(10)),
        kv("pane", c.raw(11)),
        kv("escalated", Value::Bool(c.at(12) == Some("1"))),
        kv("owners", c.list_strict(13, ",")?),
        kv("dispatch", c.text_strict(14)),
        kv("phases_done", c.number_strict(15)?),
        kv("phases_total", c.number_strict(16)?),
        kv("next_phase", c.text_strict(17)),
        kv("finished", Value::Bool(c.at(18) == Some("1"))),
    ])
}

/// The git and PR facts, the labels and the asks.
fn repo_fields(c: &Cells) -> Result<Fields, String> {
    let age_min = if c.is(27, "-", "-") {
        Value::Null
    } else {
        c.num(27)?
    };
    let conflicts = if c.at(20) == Some("-") {
        Value::Null
    } else {
        Value::Bool(c.at(20) == Some("yes"))
    };
    let blockers = if c.is(30, "-", "-") {
        Value::Arr(vec![])
    } else {
        Value::Arr(c.split(30, "; ")?)
    };
    Ok(vec![
        kv("behind", c.number_strict(19)?),
        kv("conflicts", conflicts),
        kv("pr_state", c.text_strict(21)),
        kv("ci", c.text_strict(22)),
        kv("dirty", c.number_strict(23)?),
        kv("ahead", c.number_strict(24)?),
        kv("labels", c.list_strict(25, ",")?),
        kv("activity", c.text_strict(26)),
        kv("age_min", age_min),
        kv("asks", c.num_or(28, "0")?),
        kv("parked_asks", c.num_or(71, "0").unwrap_or(Value::Num(0.0))),
        kv("fact", c.raw(29)),
        kv("blockers", blockers),
        kv("prs", from_json(c, 31)?),
    ])
}

/// The one count of the work time of a session (the overdue rule, the fleet-bench samples): the closed
/// minutes of its transcript but those waiting on the human or parked, plus the open gap while a job runs.
fn active_min(c: &Cells) -> Result<f64, String> {
    let mut sum = 0.0;
    for i in [33, 41, 42, 34] {
        sum += c.num_or(i, "0")?.f();
    }
    let running = ["gate", "test", "build", "checkout", "agent", "jobs"].contains(&c.or(56, "-"));
    Ok(sum + if running { c.num(6)?.f() } else { 0.0 })
}

/// Where the session's minutes went, and what it is saying and doing.
fn time_fields(c: &Cells) -> Result<Fields, String> {
    let main_red = match c.or(43, "-") {
        "RED" => Value::Bool(true),
        "OK" => Value::Bool(false),
        _ => Value::Null,
    };
    Ok(vec![
        kv(
            "time",
            Value::obj(vec![
                kv("work_min", c.num_or(33, "0")?),
                kv("gate_min", c.num_or(41, "0")?),
                kv("test_min", c.num_or(42, "0")?),
                kv("jobs_min", c.num_or(34, "0")?),
                kv("human_min", c.num_or(35, "0")?),
                kv("parked_min", c.num_or(36, "0")?),
            ]),
        ),
        kv("active_min", Value::Num(active_min(c)?)),
        kv("compactions", c.num_or(37, "0")?),
        kv("topic", c.text(38)),
        kv("doing", c.text(39)),
        kv("said", c.text(40)),
        kv("main_red", main_red),
        kv("phases", from_json(c, 44)?),
        kv("account", c.text(45)),
    ])
}

/// The queue item the session works, as `{slug, is, row, also?, canary?, at?}`, or null.
fn item_value(c: &Cells) -> Result<Value, String> {
    if c.is(46, "-", "-") {
        return Ok(Value::Null);
    }
    let s = c.split(46, ",")?;
    let mut o = Value::obj(vec![
        kv("slug", s.first().cloned().unwrap_or(Value::Null)),
        kv("is", c.raw(47)),
        kv("row", c.text_strict(48)),
    ]);
    if s.len() > 1 {
        o.put("also", Value::Arr(s[1..].to_vec()));
    }
    if !c.is(72, "-", "-") {
        o.put("canary", c.raw(72));
    }
    if !c.is(77, "-", "-") {
        o.put("at", c.raw(77));
    }
    Ok(o)
}

/// Who started the session: null for the shepherd's own, `hand` when its item names no origin.
fn by_value(c: &Cells) -> Value {
    if c.or(25, "-").split(',').any(|l| l == "shepherd") {
        Value::Null
    } else if c.at(49) != Some("-") {
        c.raw(49)
    } else {
        Value::Str("hand".into())
    }
}

/// The item, who started the session, and the facts of its host and its wait.
fn who_fields(c: &Cells) -> Result<Fields, String> {
    let context_window = {
        let n = c.num_or(55, "0")?;
        if n.f() > 0.0 {
            n
        } else {
            Value::Null
        }
    };
    let project = if c.or(50, "").is_empty() {
        Value::Null
    } else {
        c.raw(50)
    };
    Ok(vec![
        kv("item", item_value(c)?),
        kv("by", by_value(c)),
        kv("project", project),
        kv("host", c.text(51)),
        kv("activity_line", c.text(52)),
        kv("own_asks", c.num_or(53, "0")?),
        kv("in_plan_mode", c.flag(54)),
        kv("context_window", context_window),
        kv("open_job", c.text(56)),
        kv("wait_min", c.number(57)?),
        kv("landing_queue", c.number(58)?),
        kv("landing_slot", c.list(76, ",")?),
        kv("phase_runner", c.text(59)),
        kv("phase_queued", Value::Bool(c.is(60, "-", "1"))),
        kv("wake", c.text(61)),
    ])
}

/// The critical-path place of the session, `{rows, place, item?, item_priority?}`, or null.
fn critical_value(c: &Cells) -> Result<Value, String> {
    if c.is(62, "-", "-") {
        return Ok(Value::Null);
    }
    let mut o = Value::obj(vec![
        kv("rows", Value::Arr(c.split(62, ",")?)),
        kv("place", c.raw(63)),
    ]);
    if !c.is(73, "-", "-") {
        o.put("item", c.raw(73));
    }
    if !c.is(75, "-", "-") {
        o.put("item_priority", c.raw(75));
    }
    Ok(o)
}

/// The last fields: the critical path, what the human sees, what the lander and the model are.
fn tail_fields(c: &Cells) -> Result<Fields, String> {
    // A NIGHTLY row the shepherd leaves until then (epoch), in its column 43.
    let wait_until = if c.at(0) != Some("NIGHTLY") || c.is(43, "-", "-") {
        Value::Null
    } else {
        c.num(43)?
    };
    Ok(vec![
        kv("critical", critical_value(c)?),
        // The human is looking at it (attached in agent-panel: the active window of an attached tmux
        // session). Not a close step: close_sample never closes a window on screen.
        kv("attached", c.flag(64)),
        // The manual (default) permission mode is investigate-only and set by the human: the close verdict keeps it.
        kv("in_manual_mode", c.flag(65)),
        // fleet-dispatch restore reopened it: the quiet it had when its server was last seen.
        kv("quiet_before_min", c.number(66)?),
        // The repo and PR the queue gate of the session lands, where its lander runs in another worktree.
        kv("wait_repo", c.text(67)),
        kv("wait_pr", c.text(68)),
        kv("wait_project", c.text(74)),
        // The model id running (agent-panel, from the last turn of the transcript), null before the first turn.
        kv("model", c.text(69)),
        // The harness agent-panel found running (claude, codex, opencode, agy).
        kv("harness", c.text(70)),
        kv("wait_until", wait_until),
    ])
}

/// `rows` as one compact JSON object a line, and what each row that failed said, by its line
/// number: a row that does not parse is left out and the next one is read, as jq does for each
/// input (its exit is 5 at the end).
pub fn json_rows(rows: &str, j: &Joins) -> (Vec<String>, Vec<String>) {
    let (mut out, mut failed) = (Vec::new(), Vec::new());
    for (n, l) in rows.split('\n').enumerate().filter(|(_, l)| !l.is_empty()) {
        match json_row(l, j) {
            Ok(v) => out.push(v.to_json()),
            Err(e) => failed.push(format!("row {}: {e}", n + 1)),
        }
    }
    (out, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    /// A 78-cell row of quiet defaults; `set` puts cells by their 1-based `$n`.
    fn row(set: &[(usize, &str)]) -> String {
        let mut c: Vec<String> = [
            "WORKING", "srv/p:1", "s1", "/cwd", "main", "-", "5", "1000", "plan.md", "0", "busy",
            "pane", "0", "-", "-", "-", "-", "-", "0", "-", "-", "-", "-", "-", "-", "-", "-", "-",
            "0", "fact", "-", "[]", "x", "3", "4", "5", "6", "1", "-", "-", "-", "2", "1", "-",
            "[]", "-", "-", "-", "-", "-", "proj", "-", "-", "0", "0", "0", "-", "-", "-", "-",
            "-", "-", "-", "-", "0", "0", "-", "-", "-", "-", "-", "0", "-", "-", "-", "-", "-",
            "-",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(c.len(), 78);
        for (n, v) in set {
            c[n - 1] = v.to_string();
        }
        c.join("\t")
    }

    const ORDER: &str = "NEEDS STALLED DONE LANDED CHAT WORKING PARKED";

    fn cells(rows: &[String], eta: &str) -> Vec<Vec<String>> {
        board_cells(&rows.join("\n"), ORDER, eta)
            .iter()
            .map(|l| l.split('\t').map(str::to_string).collect())
            .collect()
    }

    #[test]
    fn a_session_row_reads_as_the_cells_the_board_compares() {
        let r = row(&[
            (1, "NEEDS"),
            (2, "srv/proj:3"),
            (3, "sid1"),
            (6, "123"),
            (20, "3"),
            (21, "yes"),
            (22, "OPEN"),
            (23, "PASS"),
            (24, "2"),
            (16, "2"),
            (17, "5"),
            (26, "quality:a,foo,quality:b"),
            (28, "135"),
            (42, "60"),
            (51, "hostA"),
        ]);
        let got = &cells(&[r], "sid1\t12:30 s3\t170000\n")[0];
        assert_eq!(
            got.join("|"),
            "sid1|proj:3|3 behind|CONFLICT|2 dirty|#123 open|pass|2/5|a,b|NEEDS|foo|5m|2h15m|busy|12:30 s3|x|3m|gate 1h|-|busy|hostA"
        );
    }

    #[test]
    fn a_checkout_without_git_has_no_sync_conflicts_or_tree() {
        let r = row(&[(5, "-"), (20, "4"), (21, "yes"), (24, "9")]);
        let got = &cells(&[r], "")[0];
        assert_eq!(got[2..5], ["-", "-", "-"]);
        // negative control: with a branch the same cells read
        let r = row(&[(20, "4"), (21, "yes"), (24, "9")]);
        let got = &cells(&[r], "")[0];
        assert_eq!(got[2..5], ["4 behind", "CONFLICT", "9 dirty"]);
    }

    #[test]
    fn sync_current_when_not_behind_and_the_tree_falls_to_ahead_then_clean() {
        let g = |b: &str, d: &str, a: &str| {
            cells(&[row(&[(20, b), (24, d), (25, a)])], "")[0][2..5].join("|")
        };
        assert_eq!(g("0", "0", "0"), "current|-|clean");
        assert_eq!(g("-", "0", "2"), "-|-|2 ahead");
        assert_eq!(g("0", "-", "-"), "current|-|clean");
        assert_eq!(g("2", "1", "2"), "2 behind|-|1 dirty");
    }

    #[test]
    fn rows_come_in_bucket_order_then_by_target_and_the_rest_are_not_sessions() {
        let rows = [
            row(&[(1, "WORKING"), (2, "s/b:1"), (3, "w1")]),
            row(&[(1, "ODD"), (2, "s/a:1"), (3, "o1")]),
            row(&[(1, "NEEDS"), (2, "s/z:1"), (3, "n2")]),
            row(&[(1, "NEEDS"), (2, "s/a:1"), (3, "n1")]),
            row(&[(1, "NIGHTLY"), (2, "s/a:1"), (3, "x1")]),
            row(&[(1, "CHECKOUT"), (2, "s/a:1"), (3, "x2")]),
            row(&[(1, "SHARED"), (2, "s/a:1"), (3, "x3")]),
            row(&[(1, "WORKING"), (2, "s/b:1"), (3, "w0")]),
        ];
        let ids: Vec<String> = cells(&rows, "").iter().map(|c| c[0].clone()).collect();
        // an unknown bucket sorts last; a tie in bucket and target falls to the line, so w0 before w1
        assert_eq!(ids, ["n1", "n2", "w0", "w1", "o1"]);
    }

    #[test]
    fn a_blank_line_is_no_row() {
        let out = board_cells(&format!("\n{}\n\n", row(&[])), ORDER, "");
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn the_largest_wait_is_named_and_a_tie_goes_to_the_first() {
        let w = |g, t, j, h, p| {
            cells(&[row(&[(42, g), (43, t), (35, j), (36, h), (37, p)])], "")[0][17].clone()
        };
        assert_eq!(w("0", "0", "0", "0", "0"), "-");
        assert_eq!(w("0", "0", "0", "0", "130"), "parked 2h");
        assert_eq!(w("30", "30", "30", "30", "30"), "gate 30m");
        assert_eq!(w("0", "45", "0", "45", "0"), "test 45m");
        // not minutes at all reads as none
        assert_eq!(w("-", "x", "", "0", "0"), "-");
    }

    #[test]
    fn a_session_start_is_shown_as_minutes_hours_or_days_and_unknown_as_a_dash() {
        let d = |m: &str| cells(&[row(&[(28, m)])], "")[0][12].clone();
        assert_eq!(d("0"), "0m");
        assert_eq!(d("59"), "59m");
        // the one duration writer (agent_core::fmt) pads the minutes after an hour
        assert_eq!(d("60"), "1h00m");
        assert_eq!(d("1439"), "23h59m");
        assert_eq!(d("1440"), "1d0h");
        assert_eq!(d("3000"), "2d2h");
        assert_eq!(d("-"), "-");
        assert_eq!(d("1.5"), "-");
        assert_eq!(d(""), "-");
    }

    #[test]
    fn the_work_cell_rounds_hours_and_hides_zero() {
        let h = |m: &str| cells(&[row(&[(34, m)])], "")[0][16].clone();
        assert_eq!(h("0"), "-");
        assert_eq!(h("59"), "59m");
        assert_eq!(h("60"), "1h");
        assert_eq!(h("89"), "1h");
        assert_eq!(h("90"), "2h");
        assert_eq!(h("-"), "-");
    }

    #[test]
    fn what_now_shows_is_the_last_action_on_a_working_row_and_the_reason_otherwise() {
        let n = |b: &str, now: &str| {
            cells(&[row(&[(1, b), (40, now), (11, "reason")])], "")[0][19].clone()
        };
        assert_eq!(n("WORKING", "Bash: cargo test"), "cargo test");
        assert_eq!(n("WORKING", "-"), "reason");
        assert_eq!(n("WORKING", ""), "reason");
        assert_eq!(n("NEEDS", "Bash: cargo test"), "reason");
    }

    #[test]
    fn a_session_with_no_eta_line_reads_a_dash_and_the_last_line_wins() {
        assert_eq!(cells(&[row(&[])], "")[0][14], "-");
        assert_eq!(cells(&[row(&[])], "s1\told\ns1\t21:00\n")[0][14], "21:00");
        assert_eq!(cells(&[row(&[])], "s2\t21:00\n")[0][14], "-");
    }

    fn joins() -> Joins {
        Joins::default()
    }

    fn one(r: &str, j: &Joins) -> Value {
        json_row(r, j).unwrap()
    }

    #[test]
    fn a_quiet_row_has_the_contract_s_keys_in_its_order() {
        let v = one(&row(&[]), &joins());
        let keys: Vec<&str> = match &v {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
            _ => panic!("not an object"),
        };
        assert_eq!(keys.len(), 70);
        assert_eq!(
            keys[..6],
            [
                "bucket",
                "target",
                "session_id",
                "close_sent",
                "blind",
                "takeover_paged"
            ]
        );
        assert_eq!(keys[69], "wait_until");
        assert_eq!(v.at("idle_min"), &Value::Num(5.0));
        assert_eq!(v.at("by"), &Value::Str("hand".into()));
        assert_eq!(v.at("labels"), &Value::Arr(vec![]));
        assert_eq!(v.at("conflicts"), &Value::Null);
    }

    /// agent-panel's fields on the row: an unknown context window, model, harness or open job is
    /// null, never 0 or the dash, so no reader draws an empty meter or guesses a model; attached and
    /// the manual permission mode are flags; a restored pane's quiet is a number or null (ar-4046,
    /// ar-4141, pipeline-eval-p2).
    #[test]
    fn agent_panels_fields_read_null_when_unknown_and_flags_as_booleans() {
        let v = one(
            &row(&[
                (56, "200000"),
                (57, "queue"),
                (65, "1"),
                (66, "1"),
                (67, "90"),
                (70, "claude-sonnet-5-5"),
                (71, "claude"),
            ]),
            &joins(),
        );
        let got = |k: &str| v.at(k).to_json();
        assert_eq!(got("context_window"), "200000");
        assert_eq!(got("open_job"), r#""queue""#);
        assert_eq!(got("attached"), "true");
        assert_eq!(got("in_manual_mode"), "true");
        assert_eq!(got("quiet_before_min"), "90");
        assert_eq!(got("model"), r#""claude-sonnet-5-5""#);
        assert_eq!(got("harness"), r#""claude""#);
        // NEGATIVE CONTROL: the quiet defaults (window 0, the rest dashes or 0)
        let v = one(&row(&[]), &joins());
        for k in [
            "context_window",
            "open_job",
            "quiet_before_min",
            "model",
            "harness",
        ] {
            assert_eq!(v.at(k), &Value::Null, "{k}");
        }
        assert_eq!(v.at("attached"), &Value::Bool(false));
        assert_eq!(v.at("in_manual_mode"), &Value::Bool(false));
    }

    #[test]
    fn the_joins_set_close_sent_blind_and_takeover_paged_by_session() {
        let mut j = joins();
        j.closed.insert("s1".into());
        j.blind.insert("s2".into());
        j.paged.insert("s3\tfact x".into());
        let t = |v: &Value, k: &str| v.at(k) == &Value::Bool(true);
        let a = one(&row(&[(3, "s1")]), &j);
        assert!(t(&a, "close_sent") && !t(&a, "blind") && !t(&a, "takeover_paged"));
        let b = one(&row(&[(3, "s2")]), &j);
        assert!(t(&b, "blind") && !t(&b, "close_sent"));
        let c = one(&row(&[(3, "s3"), (30, "fact x")]), &j);
        assert!(t(&c, "takeover_paged"));
        // the fact must be the one paged; an empty fact is read as a dash
        assert!(!t(
            &one(&row(&[(3, "s3"), (30, "other")]), &j),
            "takeover_paged"
        ));
        j.paged.insert("s4\t-".into());
        assert!(t(&one(&row(&[(3, "s4"), (30, "")]), &j), "takeover_paged"));
        j.blind_all = true;
        assert!(t(&one(&row(&[(3, "zz")]), &j), "blind"));
    }

    #[test]
    fn who_started_it_is_null_for_the_shepherd_its_item_s_origin_or_hand() {
        let by = |labels: &str, origin: &str| {
            one(&row(&[(26, labels), (50, origin)]), &joins())
                .at("by")
                .clone()
        };
        assert_eq!(by("a,shepherd", "agent"), Value::Null);
        assert_eq!(by("a", "agent"), Value::Str("agent".into()));
        assert_eq!(by("-", "-"), Value::Str("hand".into()));
        // negative control: a label that only contains the word is not the shepherd
        assert_eq!(by("shepherds", "-"), Value::Str("hand".into()));
    }

    #[test]
    fn the_item_collects_its_extra_slugs_canary_and_start() {
        let v = one(
            &row(&[
                (47, "a,b,c"),
                (48, "queued"),
                (49, "-"),
                (73, "can"),
                (78, "at1"),
            ]),
            &joins(),
        );
        assert_eq!(
            v.at("item").to_json(),
            r#"{"slug":"a","is":"queued","row":null,"also":["b","c"],"canary":"can","at":"at1"}"#
        );
        assert_eq!(one(&row(&[]), &joins()).at("item"), &Value::Null);
    }

    #[test]
    fn active_minutes_add_the_open_gap_only_while_a_job_runs() {
        let a = |job: &str| {
            one(
                &row(&[
                    (34, "10"),
                    (42, "20"),
                    (43, "30"),
                    (35, "40"),
                    (7, "7"),
                    (57, job),
                ]),
                &joins(),
            )
            .at("active_min")
            .f()
        };
        assert_eq!(a("-"), 100.0);
        assert_eq!(a("gate"), 107.0);
        assert_eq!(a("other"), 100.0);
    }

    #[test]
    fn a_wait_until_is_only_a_nightly_rows_epoch() {
        let w = |b: &str, v: &str| {
            one(&row(&[(1, b), (44, v)]), &joins())
                .at("wait_until")
                .clone()
        };
        assert_eq!(w("NIGHTLY", "1700000000"), Value::Num(1700000000.0));
        assert_eq!(w("NIGHTLY", "-"), Value::Null);
        assert_eq!(w("WORKING", "1700000000"), Value::Null);
    }

    #[test]
    fn main_red_reads_red_and_ok_from_the_same_cell() {
        let m = |v: &str| one(&row(&[(44, v)]), &joins()).at("main_red").clone();
        assert_eq!(m("RED"), Value::Bool(true));
        assert_eq!(m("OK"), Value::Bool(false));
        assert_eq!(m("-"), Value::Null);
    }

    #[test]
    fn a_row_that_is_not_numbers_where_it_must_be_is_left_out_and_the_rest_read() {
        let rows = [
            row(&[(3, "a")]),
            row(&[(3, "b"), (7, "soon")]),
            row(&[(3, "c")]),
        ]
        .join("\n");
        let (out, failed) = json_rows(&rows, &joins());
        assert_eq!(out.len(), 2);
        assert!(out[0].contains(r#""session_id":"a""#) && out[1].contains(r#""session_id":"c""#));
        assert_eq!(failed.len(), 1);
        assert!(
            failed[0].starts_with("row 2: ") && failed[0].contains("\"soon\""),
            "{failed:?}"
        );
        // negative control: every row valid, none failed
        assert!(json_rows(&row(&[]), &joins()).1.is_empty());
        // a cell cut off by a short record is null, not a number
        assert!(json_rows("NEEDS\tt", &joins()).0.is_empty());
    }

    #[test]
    fn the_close_claims_are_the_files_not_the_directories() {
        let s = Scratch::new("board-closed");
        std::fs::write(s.0.join("s1"), "").unwrap();
        std::fs::create_dir(s.0.join("sub")).unwrap();
        let mut j = joins();
        j.read_closed(&s.0);
        assert_eq!(j.closed, HashSet::from(["s1".to_string()]));
        let mut none = joins();
        none.read_closed(&s.0.join("absent"));
        assert!(none.closed.is_empty());
    }

    #[test]
    fn the_blind_set_is_ids_a_star_for_all_and_unreadable_leaves_every_row_blind() {
        let s = Scratch::new("board-blind");
        let f = s.0.join("blind");
        std::fs::write(&f, "s1\n\ns2\n").unwrap();
        let mut j = joins();
        j.read_blind(&f);
        assert_eq!(j.blind.len(), 2);
        assert!(!j.blind_all);
        std::fs::write(&f, "s1\n*\n").unwrap();
        let mut j = joins();
        j.read_blind(&f);
        assert!(j.blind_all);
        // no file is none; a directory cannot be read as a set
        let mut j = joins();
        j.read_blind(&s.0.join("absent"));
        assert!(!j.blind_all && j.blind.is_empty());
        j.read_blind(&s.0);
        assert!(j.blind_all);
    }

    #[test]
    fn the_takeover_ledger_pages_are_page_lines_with_a_fact_and_a_missing_one_is_none() {
        let s = Scratch::new("board-pages");
        let f = s.0.join("take");
        std::fs::write(
            &f,
            "page\ts1\tfact\t17\npage\ts2\t-\npage\tbad\nnote\ts3\tx\n",
        )
        .unwrap();
        let mut j = joins();
        j.read_pages(&f).unwrap();
        assert_eq!(
            j.paged,
            HashSet::from(["s1\tfact".to_string(), "s2\t-".to_string()])
        );
        let mut none = joins();
        assert!(none.read_pages(&s.0.join("absent")).is_ok() && none.paged.is_empty());
        assert!(none.read_pages(&s.0).is_err());
    }
}
