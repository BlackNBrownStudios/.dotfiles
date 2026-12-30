//! The panel's rows: the open asks (`kblab ask list`) and the sessions with a dialog open in their
//! own terminal (`agent-panel list --json`, and a worker's from the fleet state document), each
//! row NUL-ended "<id>\t<tag> <who> <age>  <question>" with the session's title or the answer
//! under it; and the counts the header reads off them.
//!
//! A row's tag: LIVE is a running session waiting (agent-ask live, or an open dialog), dead an ask
//! whose session has ended, none an ask no session filed (intake, headless), which sorts with LIVE
//! since its answer still acts; park is parked until a revisit date (agent-web's Park button), last
//! with that date in the age column; unknown an ask whose session cannot be told live from ended,
//! as the running sessions cannot be read, which sorts with LIVE so no session is called dead;
//! sending is an answer agent-ask deliver has not sent yet and
//! failed one it could not, its why under the question. Only the tag carries a palette colour, so
//! the selected row still reads on fzf's selection bar.

use super::{kblab, slug, who_of};
use fleet_base::json::Value;
use crate::panel::Palette;
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Stdio};

/// The tags, indexed by a row's mode.
const TAGS: [&str; 7] = [
    "dead", "none", "LIVE", "park", "sending", "failed", "unknown",
];
const NAME_MAX: usize = 12; // limit(size): the list column beside the card is a third of the panel
const TAG_MIN: usize = 4; // mechanism: the tag column is never narrower than "LIVE"

/// One dialog waiting: "<target>\t<project>\t<idle min>\t<doing>\t<topic>" as fields.
pub struct Prompt {
    pub target: String,
    pub project: String,
    pub idle_min: f64,
    pub doing: String,
    pub topic: String,
}

fn flat(v: &Value, key: &str) -> String {
    v.str_at(key).replace(['\t', '\n'], " ")
}

/// The sessions with a dialog open now: live from agent-panel, so a plan shows as soon as it
/// waits; a worker's from the state document, a pass behind. `answered` is the one just
/// answered, whose status file can trail its pane by a moment.
pub fn prompts(answered: &str) -> Vec<Prompt> {
    let now = fleet_base::clock::now() as f64;
    let mut out = Vec::new();
    let mut cmd = Command::new("agent-panel");
    cmd.args(["list", "--json"]).stderr(Stdio::null());
    let (_, text) = fleet_base::code_and_out(&mut cmd);
    let mut rows: Vec<(Value, bool)> = Vec::new();
    for v in fleet_base::json::values(&text) {
        match v {
            Value::Arr(items) => rows.extend(items.into_iter().map(|i| (i, true))),
            v => rows.push((v, true)),
        }
    }
    if let Ok(doc) = std::fs::read_to_string(super::state_file()) {
        if let Some(d) = fleet_base::json::parse(&doc) {
            rows.extend(d.at("sessions").items().iter().cloned().map(|s| (s, false)));
        }
    }
    for (v, live) in rows {
        let target = v.str_at("target").to_string();
        if target.is_empty() || target == answered {
            continue;
        }
        let idle_min = if live {
            if v.str_at("status") != "waiting" {
                continue;
            }
            let since = v.at("idle_since").as_f64().unwrap_or(now);
            ((now - since) / 60.0).floor().max(0.0)
        } else {
            if !target.contains('@') || v.str_at("activity") != "waiting" {
                continue;
            }
            v.at("idle_min").as_f64().unwrap_or(0.0)
        };
        let cwd = v.str_at("cwd");
        out.push(Prompt {
            project: if cwd.is_empty() {
                String::new()
            } else {
                project_map::project_for_path(cwd)
            },
            target,
            idle_min,
            doing: flat(&v, "doing"),
            topic: flat(&v, if live { "summary" } else { "topic" }),
        });
    }
    out
}

/// `<d>` seconds as the age column reads it: minutes, hours, then days.
pub fn span(d: i64) -> String {
    let d = d.max(0);
    if d < 3600 {
        format!("{}m", d / 60)
    } else if d < 86_400 {
        format!("{}h", d / 3600)
    } else {
        format!("{}d", d / 86_400)
    }
}

/// What the row builder reads besides the lists: the clock, this tmux session, the live sessions
/// (none when `kblab ask live` cannot read them) and the session titles.
pub struct Ctx {
    pub now: i64,
    pub here: String,
    pub live: Option<BTreeSet<String>>,
    pub titles: BTreeMap<String, String>,
}

struct Row {
    group: u8,
    key: i64,
    id: String,
    who: String,
    mode: usize,
    age: String,
    question: String,
    under: String,
}

/// The rows of an ask list (TSV, `kblab ask list` fields) and the dialogs, sorted and formatted.
pub fn format(list: &str, prompts: &[Prompt], cx: &Ctx, c: &Palette) -> String {
    let mut rows: Vec<Row> = prompts.iter().map(|p| prompt_row(p, cx)).collect();
    rows.extend(
        list.lines()
            .filter(|l| !l.is_empty())
            .map(|l| ask_row(l, cx)),
    );
    render(&rows, c)
}

/// A dialog's row: the session waiting in its terminal, by the tool it waits in.
fn prompt_row(p: &Prompt, cx: &Ctx) -> Row {
    let s = local_session(&p.target);
    let mut who = slug(&p.project, &p.target);
    if let Some(n) = agent_number(s) {
        who = format!("{who}:{n}");
    } else if let Some(w) = window_suffix(&p.target) {
        who = format!("{who}:{w}");
    }
    let e = cx.now - (p.idle_min * 60.0) as i64;
    let tool = p.doing.split(':').next().unwrap_or("");
    let question = match tool {
        "ExitPlanMode" => "plan waiting for approval".to_string(),
        "AskUserQuestion" => "question waiting for an answer".to_string(),
        _ if p.doing.is_empty() => "prompt waiting in its terminal".to_string(),
        _ => format!("prompt waiting in its terminal: {}", p.doing),
    };
    Row {
        group: 2,
        key: e,
        id: format!("@{}", p.target),
        who,
        mode: 2,
        age: span(cx.now - e),
        question,
        under: p.topic.clone(),
    }
}

/// An ask's row: here, live or dead by its session, parked until its back date, or answered and
/// on its way or failed.
fn ask_row(line: &str, cx: &Ctx) -> Row {
    let f = |i: usize| fleet_base::field(line, i - 1);
    let (session, sid) = (f(13), f(16));
    let created = fleet_base::clock::epoch_of(f(12));
    let mut mode = if sid.is_empty() {
        1
    } else {
        match &cx.live {
            None => 6,
            Some(live) if live.contains(sid) => 2,
            Some(_) => 0,
        }
    };
    let group = if !cx.here.is_empty() && session == cx.here {
        0
    } else if mode != 0 {
        1
    } else {
        3
    };
    let mut row = Row {
        group,
        key: created.unwrap_or(0),
        id: f(1).to_string(),
        who: who_of(f(2), session),
        mode,
        age: created.map_or(String::new(), |e| span(cx.now - e)),
        question: f(6).to_string(),
        under: String::new(),
    };
    if let Some(back) = fleet_base::clock::epoch_of(f(27)).filter(|_| !f(27).is_empty()) {
        mode = 3;
        row.group = 5;
        row.key = back;
        row.age = span(back - cx.now);
    }
    // What the judge would do rather than defer ($17 judge, $25 the armed deadline), then the
    // session title: a deferral and an unjudged ask carry no mark, the card says which.
    row.under = judged_title(judge_mark(f(17), f(25)), sid, cx);
    // An answered ask is here only while its answer is on its way ($28) or failed ($29 why);
    // $31 is a human answer given beside the judge's ($30), the one being sent.
    if f(4) == "answered" {
        mode = if f(28) == "failed" { 5 } else { 4 };
        row.group = 4;
        row.key = created.unwrap_or(0);
        row.under = if mode == 5 {
            format!("not delivered: {}", f(29))
        } else {
            format!("answer: {}", if f(31).is_empty() { f(30) } else { f(31) })
        };
    }
    row.mode = mode;
    row
}

/// The judge's mark then the session's title, two spaces between when both are there.
fn judged_title(j: String, sid: &str, cx: &Ctx) -> String {
    let t = if sid.is_empty() {
        ""
    } else {
        cx.titles.get(sid).map_or("", String::as_str)
    };
    let sep = if !j.is_empty() && !t.is_empty() {
        "  "
    } else {
        ""
    };
    format!("{j}{sep}{t}")
}

/// The judge's mark under an ask: what it would do rather than defer, and when when it is armed.
fn judge_mark(judge: &str, at: &str) -> String {
    if judge == "take-recommend" || judge.starts_with("answer:") {
        match at {
            "" => "judge leans answer".to_string(),
            at => format!(
                "judge answers at {}",
                at.chars().skip(11).take(5).collect::<String>()
            ),
        }
    } else if !judge.is_empty() && judge != "human" {
        format!("judge {judge}")
    } else {
        String::new()
    }
}

/// The rows sorted and laid out: tag, name and age columns as wide as their widest (the name
/// capped), the line under a row indented to the question.
fn render(rows: &[Row], c: &Palette) -> String {
    let w = rows
        .iter()
        .map(|r| r.who.chars().count())
        .max()
        .unwrap_or(0)
        .min(NAME_MAX);
    let tw = rows
        .iter()
        .map(|r| TAGS[r.mode].len())
        .max()
        .unwrap_or(0)
        .max(TAG_MIN);
    let mut lines: Vec<(u8, i64, String)> = rows
        .iter()
        .map(|r| (r.group, r.key, render_row(r, w, tw, c)))
        .collect();
    lines.sort();
    lines.into_iter().map(|(_, _, s)| s + "\0").collect()
}

fn render_row(r: &Row, w: usize, tw: usize, c: &Palette) -> String {
    let tag = TAGS[r.mode];
    let tc = match tag {
        "LIVE" => format!("{}{}", c.bold, c.inp),
        "sending" => c.sel.to_string(),
        "failed" => format!("{}{}", c.bold, c.err),
        _ => c.faint.to_string(),
    };
    let name: String = r.who.chars().take(w).collect();
    let mut s = format!(
        "{}\t{tc}{tag:<tw$}{off} {bold}{name:<w$}{off} {faint}{age:>3}{off}  {q}",
        r.id,
        off = c.off,
        bold = c.bold,
        faint = c.faint,
        age = r.age,
        q = r.question,
    );
    if !r.under.is_empty() {
        s.push('\n');
        s.push_str(&" ".repeat(w + tw + 7));
        s.push_str(&format!("{}{}{}", c.faint, r.under, c.off));
    }
    s
}

/// The session part of a target: its "<world>/" prefix and ":<window>" suffix taken off.
fn local_session(t: &str) -> &str {
    let s = t.split_once('/').map_or(t, |(_, r)| r);
    match s.rsplit_once(':') {
        Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => s,
    }
}

/// The N of a name ending "agent-N".
pub fn agent_number(s: &str) -> Option<&str> {
    let i = s.rfind("agent-")?;
    let n = &s[i + 6..];
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

/// The window of a target ending ":N".
fn window_suffix(t: &str) -> Option<&str> {
    let (_, n) = t.rsplit_once(':')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

/// Every row's context read once: this tmux session, the live sessions, the titles.
pub fn ctx(list: &str) -> Ctx {
    let here = if crate::env_set("TMUX").is_some() {
        let mut cmd = Command::new("tmux");
        cmd.args(["display-message", "-p", "#{session_name}"])
            .stderr(Stdio::null());
        fleet_base::code_and_out(&mut cmd)
            .1
            .trim_end_matches('\n')
            .to_string()
    } else {
        String::new()
    };
    let live = kblab_lines(&["ask", "live"], "").map(|l| l.into_iter().collect());
    let sids: BTreeSet<&str> = list.lines().map(|l| fleet_base::field(l, 15)).collect();
    let input: String = sids.iter().map(|s| format!("{s}\n")).collect();
    let titles = kblab_lines(&["ask", "titles"], &input)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|l| {
            l.split_once('\t')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect();
    Ctx {
        now: fleet_base::clock::now(),
        here,
        live,
        titles,
    }
}

/// A kblab call's stdout lines, `input` on its stdin; none when it fails to start or exits non-zero.
fn kblab_lines(args: &[&str], input: &str) -> Option<Vec<String>> {
    let mut cmd = kblab();
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
        return None;
    };
    let stdin = child.stdin.take();
    let out = std::thread::scope(|s| {
        s.spawn(move || {
            if let Some(mut w) = stdin {
                let _ = std::io::Write::write_all(&mut w, input.as_bytes());
            }
        });
        child.wait_with_output()
    });
    let o = out.ok().filter(|o| o.status.success())?;
    Some(
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::to_string)
            .collect(),
    )
}

/// The rows, built from their sources now.
pub fn build(answered: &str, c: &Palette) -> String {
    let mut cmd = kblab();
    cmd.args(["ask", "list", "--all", "--open", "--undelivered"]);
    let (_, list) = fleet_base::code_and_out(&mut cmd);
    let prompts = prompts(answered);
    if list.trim().is_empty() && prompts.is_empty() {
        return String::new();
    }
    format(&list, &prompts, &ctx(&list), c)
}

/// The kind of one row record (its lines joined by newlines, the id first).
#[derive(PartialEq, Debug)]
pub enum Kind {
    Ask,
    Plan,
    Question,
    Prompt,
    Parked,
    Sending,
    Failed,
}

pub fn kind(rec: &str) -> Kind {
    let first = rec.split('\n').next().unwrap_or("");
    let dialog = rec.starts_with('@');
    let tag = strip_tag(first);
    if !dialog {
        match tag {
            Some("park") => return Kind::Parked,
            Some("sending") => return Kind::Sending,
            Some("failed") => return Kind::Failed,
            _ => return Kind::Ask,
        }
    }
    if first.contains("plan waiting for approval") {
        Kind::Plan
    } else if first.contains("question waiting for an answer") {
        Kind::Question
    } else {
        Kind::Prompt
    }
}

/// The tag word of a row's first line, colour stripped: the word after the id's tab, ended by a space.
fn strip_tag(first: &str) -> Option<&'static str> {
    let plain = crate::panel::strip_ansi(first);
    let (_, rest) = plain.split_once('\t')?;
    ["park", "sending", "failed"]
        .into_iter()
        .find(|t| rest.starts_with(&format!("{t} ")))
}

/// The records of NUL-ended rows.
pub fn records(rows: &str) -> impl Iterator<Item = &str> {
    rows.split('\0').filter(|r| !r.is_empty())
}

/// [asks, plans, questions, prompts, parked, sending, failed] in the rows.
pub fn count(rows: &str) -> [u64; 7] {
    let mut n = [0; 7];
    for r in records(rows) {
        let i = match kind(r) {
            Kind::Parked => 4,
            Kind::Sending => 5,
            Kind::Failed => 6,
            Kind::Ask => 0,
            Kind::Plan => 1,
            Kind::Question => 2,
            Kind::Prompt => 3,
        };
        n[i] += 1;
    }
    n
}

/// The rows less the parked asks.
pub fn unparked(rows: &str) -> String {
    records(rows)
        .filter(|r| kind(r) != Kind::Parked)
        .map(|r| format!("{r}\0"))
        .collect()
}

/// The header: "3 asks . 11 plans . 2 questions waiting . 1 sending . 1 not delivered . 5 parked",
/// a kind with none left out; `hint` follows the parked count.
pub fn waiting(n: &[u64; 7], hint: &str) -> String {
    let kinds = ["ask", "plan", "question", "prompt"];
    let parts: Vec<String> = (0..4)
        .filter(|&i| n[i] > 0)
        .map(|i| agent_core::fmt::counted(n[i] as usize, kinds[i]))
        .collect();
    let mut out = if parts.is_empty() {
        "no questions".to_string()
    } else {
        parts.join(" . ")
    };
    out.push_str(" waiting");
    if n[5] > 0 {
        out.push_str(&format!(" . {} sending", n[5]));
    }
    if n[6] > 0 {
        out.push_str(&format!(" . {} not delivered", n[6]));
    }
    if n[4] > 0 {
        out.push_str(&format!(" . {} parked{hint}", n[4]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Palette {
        Palette {
            sel: "",
            inp: "",
            err: "",
            dim: "",
            bold: "",
            faint: "",
            off: "",
        }
    }

    fn tsv_row(fields: &[(usize, &str)]) -> String {
        let mut f = vec![String::new(); 31];
        for (i, v) in fields {
            f[i - 1] = v.to_string();
        }
        f.join("\t")
    }

    #[test]
    fn span_reads_minutes_hours_days() {
        assert_eq!(span(-5), "0m");
        assert_eq!(span(59 * 60), "59m");
        assert_eq!(span(2 * 3600), "2h");
        assert_eq!(span(3 * 86_400), "3d");
    }

    #[test]
    fn waiting_names_each_kind_and_the_tail() {
        assert_eq!(waiting(&[0; 7], ""), "no questions waiting");
        assert_eq!(
            waiting(&[3, 1, 0, 2, 5, 1, 1], " (P shows)"),
            "3 asks . 1 plan . 2 prompts waiting . 1 sending . 1 not delivered . 5 parked (P shows)"
        );
    }

    /// Five asks as list lines: dead, live with a judge, here, sending, parked.
    fn sample_asks() -> String {
        [
            tsv_row(&[
                (1, "dead1"),
                (2, "demo"),
                (4, "pending"),
                (6, "dead?"),
                (12, "@999000"),
                (13, "s"),
                (16, "sid-gone"),
            ]),
            tsv_row(&[
                (1, "live1"),
                (2, "demo"),
                (4, "pending"),
                (6, "live?"),
                (12, "@999400"),
                (13, "s"),
                (16, "sid-live"),
                (17, "take-recommend"),
            ]),
            tsv_row(&[
                (1, "mine"),
                (2, "demo"),
                (4, "pending"),
                (6, "mine?"),
                (12, "@999900"),
                (13, "me-agent-3"),
            ]),
            tsv_row(&[
                (1, "sent"),
                (2, "demo"),
                (4, "answered"),
                (6, "sent?"),
                (12, "@999000"),
                (28, "queued"),
                (30, "a"),
            ]),
            tsv_row(&[
                (1, "park1"),
                (2, "demo"),
                (4, "pending"),
                (6, "park?"),
                (12, "@999000"),
                (27, "@1003600"),
            ]),
        ]
        .join("\n")
    }

    /// Five asks (dead, live with a judge, here, sending, parked) and one dialog, as rows.
    fn sample_rows() -> String {
        rows_with_live(Some(["sid-live".to_string()].into()))
    }

    fn rows_with_live(live: Option<BTreeSet<String>>) -> String {
        let now = 1_000_000;
        let cx = Ctx {
            now,
            here: "me-agent-3".into(),
            live,
            titles: [("sid-live".to_string(), "live-work".to_string())].into(),
        };
        let list = sample_asks();
        let prompts = [Prompt {
            target: "main/demo-agent-7:1".into(),
            project: "demo".into(),
            idle_min: 2.0,
            doing: "ExitPlanMode: x".into(),
            topic: "t".into(),
        }];
        format(&list, &prompts, &cx, &plain())
    }

    #[test]
    fn rows_sort_here_live_dialogs_dead_sending_parked() {
        let rows = sample_rows();
        let ids: Vec<&str> = records(&rows)
            .map(|r| r.split('\t').next().unwrap())
            .collect();
        assert_eq!(
            ids,
            [
                "mine",
                "live1",
                "@main/demo-agent-7:1",
                "dead1",
                "sent",
                "park1"
            ]
        );
    }

    #[test]
    fn rows_lay_out_tag_name_age_and_count() {
        let rows = sample_rows();
        let first: Vec<&str> = records(&rows)
            .map(|r| r.split('\n').next().unwrap())
            .collect();
        assert_eq!(first[0], "mine\tnone    demo:3  1m  mine?");
        assert_eq!(first[1], "live1\tLIVE    demo   10m  live?");
        assert_eq!(
            first[2],
            "@main/demo-agent-7:1\tLIVE    demo:7  2m  plan waiting for approval"
        );
        assert_eq!(first[4], "sent\tsending demo   16m  sent?");
        assert_eq!(first[5], "park1\tpark    demo    1h  park?");
        assert!(rows.contains("live?\n                    judge leans answer  live-work\0"));
        assert_eq!(count(&rows), [3, 1, 0, 0, 1, 1, 0]);
        assert_eq!(records(&unparked(&rows)).count(), 5);
    }

    #[test]
    fn unreadable_live_sessions_tag_unknown_not_dead() {
        let rows = rows_with_live(None);
        let first: Vec<&str> = records(&rows)
            .map(|r| r.split('\n').next().unwrap())
            .collect();
        assert!(first.iter().any(|l| l.starts_with("live1\tunknown ")));
        assert!(first.iter().any(|l| l.starts_with("dead1\tunknown ")));
        assert!(!first.iter().any(|l| l.contains("\tdead ")));
        assert_eq!(count(&rows)[0], 3);
    }
}
