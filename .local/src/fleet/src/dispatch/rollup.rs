//! The rollup of `fleet-dispatch rollup`: the causes of runs that did not land, one TSV line each
//! (`kind cid cause title n pairs hs why`), and the open board row a cause already has. The twins
//! of ladder.sh's `rollup_causes`, `rollup_ends`, `rollup_events`, `rollup_cause` and `rollup_open`,
//! with the cause id (`cid`) a column of the line, so the caller spawns nothing per row.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! rollup-trainee --since S --stamps JSON --lane-runs FILE | rollup-ends --since S --stamps JSON (done items as JSON lines on stdin) | rollup-events --since S --stamps JSON --lane-events FILE
//!                                        the causes of runs that did not land as `kind cid cause title n pairs hs why` lines; an unreadable log is exit 1 for rollup-trainee, nothing for rollup-events (ladder.sh)
//! rollup-open CID... < board             `cid TAB text` for each cid an open fleet-dispatch row holds (ladder.sh)

use super::op::{json_of, lines, Ops};
use crate::call::{need, Call};
use crate::json::{self, Value};
use crate::lane_runs::lane_runs_each;
use crate::sha1;
use std::io::ErrorKind;

/// One run that did not land.
struct Run {
    pair: String,
    harness: String,
    ts: String,
    why: Value,
    cause: String,
}

fn s(x: &str) -> Value {
    Value::Str(x.to_string())
}

/// `(.key // "")[0:19]`: the stamp of a record, as the log writes it.
fn stamp(v: &Value, key: &str) -> Result<String, String> {
    match v.at(key) {
        Value::Str(t) => Ok(json::head(t, 19).to_string()),
        Value::Null | Value::Bool(false) => Ok(String::new()),
        other => Err(format!("{} is no timestamp: {}", key, other.to_json())),
    }
}

/// `(.key // alt)` as the text a jq string join shows.
fn or_text(v: &Value, key: &str, alt: &str) -> String {
    let x = v.at(key);
    if x.truthy() {
        x.text()
    } else {
        alt.to_string()
    }
}

/// The first four words of `w`: lowercase, every run of other characters a separator.
fn words(w: &str) -> String {
    w.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|x| !x.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A cause held to 40 characters: past that, the first 40 less the word the cut fell in.
fn fit(c: String) -> String {
    if c.chars().count() <= 40 {
        return c;
    }
    let cut = json::head(&c, 40);
    cut.rfind(' ').map_or(cut, |i| &cut[..i]).to_string()
}

/// The `e` of the first `(end e` in `w`, e being one or more of `[a-z-]`.
fn end_of(w: &str) -> Option<&str> {
    let mut rest = w;
    while let Some(i) = rest.find("(end ") {
        let tail = &rest[i + 5..];
        let n = tail
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || *b == b'-')
            .count();
        if n > 0 {
            return Some(&tail[..n]);
        }
        rest = tail;
    }
    None
}

/// The cause a trainee run's reject reason falls under.
fn trainee_cause(w: &str) -> String {
    let c = if let Some(e) = end_of(w) {
        format!("keep ending on end {e}")
    } else if w == "left no diff" || w.starts_with("stopped with no diff and") {
        "keep stopping with no diff or marker".to_string()
    } else if w.is_empty() {
        "end with no reason recorded".to_string()
    } else if w.strip_prefix("its diff touches ").is_some_and(|r| {
        r.lines()
            .next()
            .unwrap_or("")
            .contains(" which is no markdown file")
    }) {
        "touch a file the sandbox cannot build".to_string()
    } else {
        format!("are rejected for {}", words(w))
    };
    fit(c)
}

/// `$stamps[0][$c] // ""`, as the value `ts > it` compares against.
fn stamped(stamps: &Value, key: &str) -> Value {
    let v = stamps.at(key);
    if v.truthy() {
        v.clone()
    } else {
        s("")
    }
}

fn newer(ts: &str, then: &Value) -> bool {
    json::cmp(&s(ts), then).is_gt()
}

/// One TSV line: each cell as `@tsv` writes it.
fn line(cells: &[Value]) -> Result<String, String> {
    let cells: Result<Vec<String>, String> = cells.iter().map(json::tsv_cell).collect();
    Ok(cells?.join("\t"))
}

/// `rollup:<kind>:<12 hex of the cause cell's sha1>`: one word `notes` takes whatever the cause's
/// words are, the same for every pair that names the cause.
fn cause_id(kind: &str, cause_cell: &str) -> String {
    format!("rollup:{kind}:{}", &sha1::hex(cause_cell.as_bytes())[..12])
}

/// A row of the rollup: `kind cid cause title n pairs hs why`.
fn row(
    kind: &str,
    cause: &str,
    title: String,
    n: usize,
    pairs: String,
    hs: String,
    why: &Value,
) -> Result<String, String> {
    let cause_cell = json::tsv_escape(cause);
    Ok(format!(
        "{kind}\t{}\t{cause_cell}\t{}",
        cause_id(kind, &cause_cell),
        line(&[s(&title), json::count(n), s(&pairs), s(&hs), why.clone()])?
    ))
}

/// The runs grouped by cause: each cause with a run newer than its stamp is a row.
fn group(kind: &str, who: &str, runs: Vec<Run>, stamps: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for all in json::group_by(runs, |r| s(&r.cause)) {
        let c = all[0].cause.clone();
        let then = stamped(stamps, &c);
        let new: Vec<&Run> = all.iter().filter(|r| newer(&r.ts, &then)).collect();
        let Some(last) = new.last() else { continue };
        let mut pairs: Vec<&str> = all.iter().map(|r| r.pair.as_str()).collect();
        pairs.sort_unstable();
        pairs.dedup();
        let title = format!(
            "fix({kind}): {} runs {c}",
            if pairs.len() == 1 { pairs[0] } else { who }
        );
        let by_pair = json::group_by(new.clone(), |r| s(&r.pair))
            .iter()
            .map(|g| format!("{} {}", g[0].pair, g.len()))
            .collect::<Vec<_>>()
            .join(", ");
        let mut hs: Vec<&str> = new.iter().map(|r| r.harness.as_str()).collect();
        hs.sort_unstable();
        hs.dedup();
        out.push(row(
            kind,
            &c,
            title,
            new.len(),
            by_pair,
            hs.join(", "),
            &last.why,
        )?);
    }
    Ok(out)
}

/// The trainee rejects in the lane-runs log `log` since `since`.
pub fn trainee(log: &str, since: &str, stamps: &Value) -> Result<Vec<String>, String> {
    let mut runs = Vec::new();
    for r in lane_runs_each(log) {
        let outcome = r.at("outcome").as_str().unwrap_or("");
        if r.at("lane").as_str() != Some("trainee")
            || !(outcome == "redo" || outcome == "failed")
            || stamp(&r, "ts")?.as_str() < since
        {
            continue;
        }
        let harness = or_text(&r, "harness", "claude");
        let pair = format!("{harness}:{}", or_text(&r, "ran", "-"));
        let why = r.at("why").text();
        let w = if r.at("why").truthy() {
            why.as_str()
        } else {
            ""
        };
        let w = w.strip_prefix(&format!("{pair}'s ")).unwrap_or(w);
        let w = w.strip_prefix(&format!("{pair} ")).unwrap_or(w);
        runs.push(Run {
            cause: trainee_cause(w),
            ts: stamp(&r, "ts")?,
            why: if r.at("why").truthy() {
                r.at("why").clone()
            } else {
                s(&format!("no reason recorded (outcome {outcome})"))
            },
            pair,
            harness,
        });
    }
    group("trainee", "trainee", runs, stamps)
}

/// The non-landings among the done items `items` (agent-queue's JSON lines): a failed or no-pr one,
/// finished since `since`, by the end it ended on.
pub fn ends(items: &str, since: &str, stamps: &Value) -> Result<Vec<String>, String> {
    let mut runs = Vec::new();
    for it in json::values(items) {
        let outcome = it.at("outcome").as_str().unwrap_or("");
        if !(outcome == "failed" || outcome == "no-pr") || stamp(&it, "finished")?.as_str() < since
        {
            continue;
        }
        let end = or_text(&it, "end_reason", "");
        let close = or_text(&it, "close_why", "");
        let harness = or_text(&it, "agent", "claude");
        let mut why = format!(
            "{} {outcome} on {}",
            json::join_cell(it.at("slug")),
            or_text(&it, "account", "no account")
        );
        if !end.is_empty() {
            why.push_str(&format!(" (end {end})"));
        }
        if !close.is_empty() {
            why.push_str(&format!(": {close}"));
        }
        let cause = if !end.is_empty() {
            format!("end on {end}")
        } else if outcome == "failed" {
            "fail with no reason recorded".to_string()
        } else {
            "close with no PR".to_string()
        };
        runs.push(Run {
            pair: format!("{harness}:{}", or_text(&it, "model", "-")),
            harness,
            ts: stamp(&it, "finished")?,
            why: s(&why),
            cause: fit(cause),
        });
    }
    group("runs", "fleet", runs, stamps)
}

/// The model-lane demotes and retirements of the demotions log `log` since `since`: the newest event
/// of each (lane, class, candidate) that is still a demote or a retire, each its own cause.
pub fn events(log: &str, since: &str, stamps: &Value) -> Result<Vec<String>, String> {
    let evs: Vec<Value> = json::values(log)
        .into_iter()
        .filter(|v| {
            matches!(v, Value::Obj(_))
                && v.at("event").truthy()
                && v.at("event").as_str() != Some("")
        })
        .collect();
    let empty = s("");
    let key = |v: &Value| {
        Value::Arr(vec![
            v.at("lane").clone(),
            v.or("class", &empty).clone(),
            v.or("candidate", &empty).clone(),
        ])
    };
    let mut out = Vec::new();
    for g in json::group_by(evs, key) {
        if let Some(r) = lane_row(&g[g.len() - 1], since, stamps)? {
            out.push(r);
        }
    }
    Ok(out)
}

/// The `model-lane promote` command that puts a demoted lane or a retired trainee back.
fn undo_cmd(e: &Value, retired: bool, lane: &str, class: &str, cand: &str) -> String {
    let tail = if retired {
        format!(
            "trainee --class - --candidate {}",
            json::join_cell(e.at("candidate"))
        )
    } else {
        let c = if class.is_empty() {
            String::new()
        } else {
            format!(" --class '{class}'")
        };
        let d = if cand.is_empty() {
            String::new()
        } else {
            format!(" --candidate {cand}")
        };
        format!("{lane}{c}{d}")
    };
    format!("model-lane promote {tail}")
}

/// The rollup row of one lane event, none when it is no demote or retire, is older than `since`
/// or already carries a newer stamp.
fn lane_row(e: &Value, since: &str, stamps: &Value) -> Result<Option<String>, String> {
    let ev = e.at("event").as_str().unwrap_or("");
    let retired = ev == "retired";
    if !(ev == "demoted" || retired)
        || stamp(e, "ts")?.as_str() < since
        || !(e.at("lane").as_str() != Some("trainee") || retired)
    {
        return Ok(None);
    }
    let lane = json::join_cell(e.at("lane"));
    let class = or_text(e, "class", "");
    let cand = or_text(e, "candidate", "");
    let who = if e.at("candidate").truthy() {
        cand.clone()
    } else {
        format!("lane {lane}")
    };
    let what = if retired {
        "left the trainee roster".to_string()
    } else if class.is_empty() {
        "went back to opus".to_string()
    } else if class == "*" {
        format!("left lane {lane}")
    } else {
        format!("left lane {lane} for {class}")
    };
    let undo = undo_cmd(e, retired, &lane, &class, &cand);
    let cause = format!("{who} {what}");
    if !newer(&stamp(e, "ts")?, &stamped(stamps, &cause)) {
        return Ok(None);
    }
    let title = json::head(&format!("fix(model-lane): {cause}"), 72).to_string();
    let hs = if e.at("candidate").truthy() {
        cand.clone()
    } else {
        lane.clone()
    };
    let hs = hs.split(':').next().unwrap_or("").to_string();
    let why = s(&format!("{}. Undo: {undo}", json::join_cell(e.at("why"))));
    row("lane", &cause, title, 1, format!("{who} 1"), hs, &why).map(Some)
}

/// For each of `cids`, the text field of the first board line whose marker (`<!-- ... -->` in field
/// 4) carries `cause:<cid>` and `origin:fleet-dispatch`: `cid TAB field` lines, a cid with no such
/// row left out.
pub fn open(board: &str, cids: &[String]) -> Vec<String> {
    let mut found: Vec<Option<&str>> = vec![None; cids.len()];
    for l in board.lines() {
        let Some(f) = l.split('\t').nth(3) else {
            continue;
        };
        let Some(i) = f.find("<!--") else { continue };
        let Some(j) = f[i + 4..].rfind("-->") else {
            continue;
        };
        let m = format!(" {} ", &f[i + 4..i + 4 + j]);
        if !m.contains(" origin:fleet-dispatch ") {
            continue;
        }
        for (k, c) in cids.iter().enumerate() {
            if found[k].is_none() && m.contains(&format!(" cause:{c} ")) {
                found[k] = Some(f);
            }
        }
    }
    cids.iter()
        .zip(found)
        .filter_map(|(c, f)| f.map(|f| format!("{c}\t{f}")))
        .collect()
}

pub(crate) const OPS: &Ops = &[
    (
        "rollup-trainee",
        &["--since", "--stamps", "--lane-runs"],
        0,
        rollup_trainee,
    ),
    ("rollup-ends", &["--since", "--stamps"], 0, rollup_ends),
    (
        "rollup-events",
        &["--since", "--stamps", "--lane-events"],
        0,
        rollup_events,
    ),
    ("rollup-open", &[], usize::MAX, |c| {
        lines(open(&c.stdin_text()?, &c.words))
    }),
];

fn rollup_trainee(c: &Call) -> Result<i32, String> {
    let log = c.read_file("lane runs", need(c, "--lane-runs")?)?;
    lines(trainee(
        &log,
        need(c, "--since")?,
        &json_of(c, "--stamps")?,
    )?)
}

fn rollup_ends(c: &Call) -> Result<i32, String> {
    let items = c.stdin_text()?;
    lines(ends(&items, need(c, "--since")?, &json_of(c, "--stamps")?)?)
}

fn rollup_events(c: &Call) -> Result<i32, String> {
    let log = match std::fs::read(need(c, "--lane-events")?) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
            return Ok(0)
        }
        Err(e) => return Err(format!("{}: lane events: {e}", c.op)),
    };
    lines(events(&log, need(c, "--since")?, &json_of(c, "--stamps")?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamps(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    fn run(id: &str, ts: &str, ran: &str, why: &str) -> String {
        format!(
            r#"{{"id":"{id}","ts":"{ts}","lane":"trainee","ran":"{ran}","harness":"claude","outcome":"redo","why":"{why}"}}"#
        )
    }

    #[test]
    fn a_cause_is_the_reviewers_first_four_words_fitted_to_forty_characters() {
        assert_eq!(
            trainee_cause("claude:x's  Tests fail, the diff: broken more"),
            "are rejected for claude x s tests"
        );
        assert_eq!(trainee_cause(""), "end with no reason recorded");
        assert_eq!(
            trainee_cause("left no diff"),
            "keep stopping with no diff or marker"
        );
        assert_eq!(
            trainee_cause("stopped with no diff and none"),
            "keep stopping with no diff or marker"
        );
        assert_eq!(
            trainee_cause("it ran (end max-turns) twice"),
            "keep ending on end max-turns"
        );
        assert_eq!(
            trainee_cause("its diff touches a.rs which is no markdown file"),
            "touch a file the sandbox cannot build"
        );
        // NEGATIVE CONTROL: a diff touch with no file named is no sandbox cause
        assert_eq!(
            trainee_cause("its diff touches which is no markdown file"),
            "are rejected for its diff touches which"
        );
        assert_eq!(fit("a".repeat(30) + " " + &"b".repeat(20)), "a".repeat(30));
        assert_eq!(fit("x".repeat(45)), "x".repeat(40));
    }

    #[test]
    fn the_end_a_why_names_is_one_or_more_lowercase_letters_or_dashes() {
        assert_eq!(end_of("(end ) then (end stopped)"), Some("stopped"));
        assert_eq!(end_of("(end X)"), None);
    }

    #[test]
    fn trainee_rejects_group_by_cause_and_count_only_what_the_stamp_has_not() {
        let log = [
            run(
                "1",
                "2026-12-01T00:00:00+00:00",
                "m1",
                "claude:m1 left no diff",
            ),
            run("2", "2026-12-02T00:00:00+00:00", "m2", "left no diff"),
            run("3", "2026-11-01T00:00:00+00:00", "m1", "left no diff"),
        ]
        .join("\n");
        let got = trainee(&log, "2026-12-01T00:00:00", &stamps("{}")).unwrap();
        assert_eq!(got.len(), 1);
        let cells: Vec<&str> = got[0].split('\t').collect();
        assert_eq!(&cells[0], &"trainee");
        assert_eq!(
            cells[1],
            cause_id("trainee", "keep stopping with no diff or marker")
        );
        assert_eq!(
            &cells[2..6],
            &[
                "keep stopping with no diff or marker",
                "fix(trainee): trainee runs keep stopping with no diff or marker",
                "2",
                "claude:m1 1, claude:m2 1"
            ]
        );
        assert_eq!(&cells[6..], &["claude", "left no diff"]);
        // a stamp at the last run's time leaves nothing new; NEGATIVE CONTROL: one before it leaves both
        let at = r#"{"keep stopping with no diff or marker":"2026-12-02T00:00:00"}"#;
        assert!(trainee(&log, "2026-12-01T00:00:00", &stamps(at))
            .unwrap()
            .is_empty());
        let before = r#"{"keep stopping with no diff or marker":"2026-12-01T12:00:00"}"#;
        assert!(
            trainee(&log, "2026-12-01T00:00:00", &stamps(before)).unwrap()[0].contains("\t1\t")
        );
    }

    #[test]
    fn one_pair_names_the_title_and_a_second_makes_it_the_trainee() {
        let log = [run(
            "1",
            "2026-12-01T00:00:00+00:00",
            "m1",
            "claude:m1 left no diff",
        )]
        .join("\n");
        let got = trainee(&log, "2026-12-01T00:00:00", &stamps("{}")).unwrap();
        assert!(got[0].contains("fix(trainee): claude:m1 runs keep"));
    }

    #[test]
    fn non_landed_items_roll_up_by_the_end_they_ended_on() {
        let items = concat!(
            r#"{"slug":"a","outcome":"failed","finished":"2026-12-02T01:00:00","agent":"codex","model":"g","end_reason":"stopped","close_why":"x"}"#,
            "\n",
            r#"{"slug":"b","outcome":"no-pr","finished":"2026-12-02T02:00:00"}"#,
            "\n",
            r#"{"slug":"c","outcome":"ok","finished":"2026-12-02T02:00:00"}"#,
            "\n",
            r#"{"slug":"d","outcome":"failed","finished":"2026-11-02T02:00:00"}"#,
            "\n",
        );
        let got = ends(items, "2026-12-01T00:00:00", &stamps("{}")).unwrap();
        assert_eq!(got.len(), 2);
        let a: Vec<&str> = got
            .iter()
            .find(|l| l.contains("end on stopped"))
            .unwrap()
            .split('\t')
            .collect();
        assert_eq!(
            &a[3..],
            &[
                "fix(runs): codex:g runs end on stopped",
                "1",
                "codex:g 1",
                "codex",
                "a failed on no account (end stopped): x"
            ]
        );
        assert!(got.iter().any(|l| l.contains("close with no PR")
            && l.contains("claude:- 1")
            && l.contains("b no-pr on no account")));
    }

    #[test]
    fn lane_events_keep_the_newest_per_lane_and_class_and_skip_a_trainee_demote() {
        let log = concat!(
            r#"{"lane":"review","event":"demoted","class":"fix","candidate":"claude:m","ts":"2026-12-02T00:00:00+00:00","why":"run abc"}"#,
            "\n",
            r#"{"lane":"review","event":"promoted","class":"fix","candidate":"claude:m","ts":"2026-12-03T00:00:00+00:00","why":"ok"}"#,
            "\n",
            r#"{"lane":"trainee","event":"demoted","class":"a","candidate":"c:d","ts":"2026-12-02T00:00:00+00:00","why":"w"}"#,
            "\n",
            r#"{"lane":"trainee","event":"retired","candidate":"c:e","ts":"2026-12-02T00:00:00+00:00","why":"w2"}"#,
            "\n",
            r#"{"lane":"x","event":"demoted","ts":"2026-12-02T00:00:00+00:00","why":"w3"}"#,
            "\n",
            "not json\n",
        );
        let got = events(log, "2026-12-01T00:00:00", &stamps("{}")).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        let c: Vec<&str> = got[0].split('\t').collect();
        assert_eq!(
            &c[2..],
            &[
                "c:e left the trainee roster",
                "fix(model-lane): c:e left the trainee roster",
                "1",
                "c:e 1",
                "c",
                "w2. Undo: model-lane promote trainee --class - --candidate c:e"
            ]
        );
        let x: Vec<&str> = got[1].split('\t').collect();
        assert_eq!(
            &x[2..],
            &[
                "lane x went back to opus",
                "fix(model-lane): lane x went back to opus",
                "1",
                "lane x 1",
                "x",
                "w3. Undo: model-lane promote x"
            ]
        );
        let st = r#"{"lane x went back to opus":"2026-12-02T00:00:00"}"#;
        assert_eq!(
            events(log, "2026-12-01T00:00:00", &stamps(st))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_cause_id_hashes_the_escaped_cell_and_open_finds_the_marker_row() {
        let id = cause_id("runs", "a\\tb");
        assert_eq!(id, format!("rollup:runs:{}", &sha1::hex(b"a\\tb")[..12]));
        let board = "1\ta\tb\tfix it <!-- id:ar-1 cause:rollup:x:1 origin:fleet-dispatch -->\n\
                     2\ta\tb\tother <!-- id:ar-2 cause:rollup:x:2 origin:human -->\n\
                     3\ta\tb\tdup <!-- id:ar-3 cause:rollup:x:1 origin:fleet-dispatch -->\n\
                     4\ta\tb\tno marker cause:rollup:x:4 origin:fleet-dispatch";
        let ids: Vec<String> = ["rollup:x:1", "rollup:x:2", "rollup:x:4", "rollup:x"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            open(board, &ids),
            vec!["rollup:x:1\tfix it <!-- id:ar-1 cause:rollup:x:1 origin:fleet-dispatch -->"]
        );
    }
}
