//! trainee.sh's depth 0 and 1: an item's points, whether its kind takes a trainee, the kind of
//! no-diff a trainee run declared, the order the floor walks the trainee harnesses in and a trainee
//! run's brief. The rest of trainee.sh's depth 1 (fetch, review, patch, reject) is process glue.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! item-points                            an item's points, from its row or its task's #pts/N, or nothing (trainee.sh)
//! trainee-kind-ok --kinds F KIND         exit 0 when the kind registry F lets a trainee take KIND, else 1 (trainee.sh)
//! no-diff-kind FILE                      the kind of no-diff FILE's first line declares, the file then removed; nothing with no file (trainee.sh)
//! trainee-harnesses --conf JSON           the trainee lane's harnesses, least recently started first, from the run log on stdin (trainee.sh, P215)
//! trainee-brief [--trees "a, b"]          a trainee run's brief for the item on stdin (trainee.sh, P215)
//! trainee-offer --conf J --harnesses F --verdict J --runs F --n N   the candidates on stdin with the trainee pairs ahead (launch.sh, ar-10652)

use super::op::{int, item, json_of, line, lines, text_out, Ops};
use crate::call::{emit, Call};
use crate::ere::word_char;
use crate::json::Value;

/// The item's points: its board row's now (`points`, which runnable joins from the board), else the
/// #pts/N its task was queued with (any case, the digits ending at a non-word character), or none.
/// The row is the one size store: a row sized after it was queued kept its item off every trainee.
pub fn points(it: &Value) -> Option<String> {
    let p = it.at("points").text();
    if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
        return Some(p);
    }
    let task = match it.at("task") {
        Value::Str(t) => t.as_str(),
        v if !v.truthy() => "",
        _ => return None,
    };
    let low = task.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find("#pts/") {
        let start = from + i + 5;
        let n = task[start..].bytes().take_while(u8::is_ascii_digit).count();
        let next = task[start + n..].chars().next();
        if n > 0 && !next.is_some_and(word_char) {
            return Some(task[start..start + n].to_string());
        }
        from = start;
    }
    None
}

/// Whether kinds.json (`kinds`, its text; None when there is none to read) lets a trainee take a
/// row of `kind`: its `trainee` flag, or with none, the kind is not `human_only`. No kind, a kind
/// the registry lacks, or no registry passes, as load_kinds lets such a row dispatch; a registry
/// that does not parse, or a kind entry that is no object, refuses.
pub fn kind_ok(kinds: Option<&str>, kind: &str) -> bool {
    let Some(text) = kinds.filter(|_| !kind.is_empty()) else {
        return true;
    };
    let Some(reg) = crate::json::parse(text.trim()) else {
        return false;
    };
    let entry = match &reg {
        Value::Obj(_) | Value::Null => reg.at(kind),
        _ => return false,
    };
    match entry {
        Value::Obj(_) => match entry.at("trainee") {
            Value::Null => entry.at("human_only") != &Value::Bool(true),
            t => t == &Value::Bool(true),
        },
        v => !v.truthy(),
    }
}

/// The kind of no-diff a trainee declared on the first line of its worktree's .no-diff (`first`,
/// that line's bytes; trainee_brief): already-fixed, blocked, or other for a line whose first word
/// is neither. Its first word reads in lower case with `_` as `-`, and "already fixed" as
/// already-fixed. The kind is a word the run chose from the brief, never read out of its message.
pub fn no_diff_kind(first: &[u8]) -> &'static str {
    let line: Vec<u8> = first
        .iter()
        .map(|b| {
            if *b == b'_' {
                b'-'
            } else {
                b.to_ascii_lowercase()
            }
        })
        .skip_while(|b| b.is_ascii_whitespace() || *b == 0x0b)
        .collect();
    let mut line = line.as_slice();
    let fixed;
    if let Some(rest) = line.strip_prefix(b"already") {
        let gap = rest
            .iter()
            .take_while(|b| b.is_ascii_whitespace() || **b == 0x0b)
            .count();
        if gap > 0 && rest[gap..].starts_with(b"fixed") {
            fixed = [b"already-fixed".as_slice(), &rest[gap + 5..]].concat();
            line = &fixed;
        }
    }
    let word = &line[..line
        .iter()
        .take_while(|b| b.is_ascii_lowercase() || **b == b'-')
        .count()];
    match word {
        b"already-fixed" => "already-fixed",
        b"blocked" => "blocked",
        _ => "other",
    }
}

/// The trainee harnesses of the lane config (`candidates[].harness`), one each, the one whose last
/// trainee start in the run log (JSON lines; ts in one UTC format, so text order is time order) is
/// oldest first, one never started before any, ties by name. A log line that is not a trainee start
/// with a harness is skipped.
pub fn harnesses(conf: &Value, runs: &str) -> Vec<String> {
    let mut last: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    let parsed: Vec<Value> = runs.lines().filter_map(crate::json::parse).collect();
    for r in &parsed {
        let (Some("trainee"), Some(h)) = (r.at("lane").as_str(), r.at("harness").as_str()) else {
            continue;
        };
        if h.is_empty() {
            continue;
        }
        let ts = r.at("ts").as_str().unwrap_or("").to_string();
        let e = last.entry(h).or_default();
        if ts > *e {
            *e = ts;
        }
    }
    let mut hs: Vec<String> = conf
        .at("candidates")
        .items()
        .iter()
        .filter_map(|c| c.at("harness").as_str().map(str::to_string))
        .collect();
    hs.sort();
    hs.dedup();
    let when = |h: &String| last.get(h.as_str()).cloned().unwrap_or_default();
    hs.sort_by(|a, b| when(a).cmp(&when(b)).then_with(|| a.cmp(b)));
    hs
}

/// A trainee's run: the task, done in its worktree and left there. The sandbox lets it neither commit
/// nor reach the queue, gh or the human, so its diff goes to review. `trees` names the directories
/// holding a Cargo.toml or package.json (trainee_manifests), comma-joined.
pub fn brief(it: &Value, trees: &str) -> String {
    let trees = if trees.is_empty() {
        String::new()
    } else {
        format!(" ({trees})")
    };
    // The review refuses a diff that touches any other file (trainee_diff_why): the third line says so
    // before the run, not after it (ar-5117: six rejects on 11-23 to 11-25 had edited Rust, CSS, jq,
    // an svg or a scratch json).
    format!(
        "{}\n\n\
You run in a sandbox that sees this worktree alone: no skills, agent-queue, gh, push or human. Ignore any step above that needs one.\n\
Make the smallest change in this worktree that fully does the task, run the repo's own tests for what you changed where they run here, and stop.\n\
Edit only markdown files (anywhere) and shell or bats scripts (.sh, .bash, .zsh, .bats, or no extension with a shell shebang) in no directory holding a Cargo.toml or package.json{trees}, and leave no scratch file: the sandbox builds nothing else, and a diff touching any other file is rejected, however right it is. If the task needs another file, change nothing and write blocked in .no-diff.\n\
Do not commit, push or open a pull request: leave your edits in the working tree. They are checked and landed, or the task is sent back, after you stop.\n\
Before you stop, the worktree holds one of two things: your edits, or a file named .no-diff whose first line is already-fixed (the code already does what the task asks) or blocked (the task cannot be done without a decision from the human or access you lack). Your final message is thrown away: a run that stops with neither is rejected as a failure, even when its message says the task is done or cannot be done. Run each command in the foreground and wait for it: the run ends when you stop replying, so a test left running, or a check you plan to make later, is lost.\n",
        it.at("task").text()
    )
}

/// The candidates `cands` with a trainee row's trainee pairs ahead of them at fit -1, one per harness
/// in a lane sandbox (`map`), none the verdict runs direct or holds. Of a harness's pairs short of the
/// promotion bar's sample (`conf.sample`) in the verdict's class, the one with the most rated units in
/// the run log takes it, so one pair reaches the bar rather than each sharing a few landings a day
/// (ar-10652); ties, and a harness whose every pair is past the bar, go by `n` (the slug's cksum). A
/// unit is an item's task (a run with no item is its own), as model-lane's unit_stats counts: rated
/// when it has an outcome, landed when an ok one.
pub fn offer(
    conf: &Value,
    map: &Value,
    verdict: &Value,
    runs: &str,
    n: i64,
    cands: &Value,
) -> Value {
    let class = verdict.at("class").as_str().unwrap_or("");
    let mut units: std::collections::HashMap<String, [std::collections::BTreeSet<String>; 2]> =
        std::collections::HashMap::new();
    for r in runs.lines().filter_map(crate::json::parse) {
        let s = |k: &str| r.at(k).as_str().unwrap_or("").to_string();
        let (h, m, o) = (s("harness"), s("ran"), s("outcome"));
        if s("lane") != "trainee"
            || class.is_empty()
            || s("class") != class
            || h.is_empty()
            || m.is_empty()
            || o.is_empty()
        {
            continue;
        }
        let u = if r.at("item").truthy() {
            format!("{}\x1f{}", r.at("item").text(), r.at("task").text())
        } else {
            format!("\x1e{}", r.at("id").text())
        };
        let e = units.entry(format!("{h}:{m}")).or_default();
        if o == "ok" {
            e[1].insert(u.clone());
        }
        e[0].insert(u);
    }
    let key = |c: &Value| format!("{}:{}", c.at("harness").text(), c.at("model").text());
    let count = |c: &Value| {
        units
            .get(&key(c))
            .map_or([0, 0], |e| [e[0].len(), e[1].len()])
    };
    let below = |f: &str, x: usize| {
        conf.at("sample")
            .at(f)
            .as_f64()
            .is_some_and(|b| (x as f64) < b)
    };
    let out: Vec<&Value> = verdict
        .at("direct")
        .items()
        .iter()
        .chain(verdict.at("held").items())
        .collect();
    let pool: Vec<&Value> = (conf.at("candidates").items().iter())
        .filter(|c| {
            let sb = map
                .at("harnesses")
                .at(&c.at("harness").text())
                .at("sandbox");
            sb.truthy()
                && sb.as_str() != Some("")
                && !out.iter().any(|p| p.as_str() == Some(&key(c)))
        })
        .collect();
    let mut offered: Vec<Value> = Vec::new();
    for g in crate::json::group_by(pool, |c| c.at("harness").clone()) {
        let short: Vec<&Value> = g
            .iter()
            .copied()
            .filter(|c| below("min_rated", count(c)[0]) || below("min_landed", count(c)[1]))
            .collect();
        let pick: Vec<&Value> = match short.iter().map(|c| count(c)[0]).max() {
            Some(most) => short.into_iter().filter(|c| count(c)[0] == most).collect(),
            None => g,
        };
        let mut c = pick[n.rem_euclid(pick.len() as i64) as usize].clone();
        c.put("fit", Value::Num(-1.0));
        offered.push(c);
    }
    offered.extend(cands.items().iter().cloned());
    Value::Arr(offered)
}

pub(crate) const OPS: &Ops = &[
    ("item-points", &[], 0, |c| Ok(line(points(&item(c)?)))),
    ("trainee-kind-ok", &["--kinds"], 1, trainee_kind_ok),
    ("no-diff-kind", &[], 1, no_diff_kind_op),
    ("trainee-harnesses", &["--conf"], 0, |c| {
        lines(harnesses(&json_of(c, "--conf")?, &c.stdin_text()?))
    }),
    ("trainee-brief", &["--trees"], 0, |c| {
        Ok(text_out(&brief(&item(c)?, c.flag("--trees").unwrap_or(""))))
    }),
    (
        "trainee-offer",
        &["--conf", "--harnesses", "--verdict", "--runs", "--n"],
        0,
        trainee_offer,
    ),
];

fn trainee_offer(c: &Call) -> Result<i32, String> {
    // A harness map or run log that cannot be read offers no sandbox and counts no sample.
    let read = |f: &str| std::fs::read_to_string(c.flag(f).unwrap_or("")).unwrap_or_default();
    let map = crate::json::parse(read("--harnesses").trim()).unwrap_or(Value::Null);
    let cands = crate::json::parse(c.stdin_text()?.trim())
        .ok_or("trainee-offer: the candidates are not JSON")?;
    let v = offer(
        &json_of(c, "--conf")?,
        &map,
        &json_of(c, "--verdict")?,
        &read("--runs"),
        int(c, "--n")?,
        &cands,
    );
    emit(v.to_json());
    Ok(0)
}

fn trainee_kind_ok(c: &Call) -> Result<i32, String> {
    let kind = c.words.first().map_or("", String::as_str);
    // a registry that cannot be opened passes, as `[ -r ]` let it; one that opens but does not read refuses
    let text = match std::fs::File::open(c.flag("--kinds").unwrap_or("")) {
        Ok(mut f) => {
            let mut t = String::new();
            Some(std::io::Read::read_to_string(&mut f, &mut t).map_or(String::new(), |_| t))
        }
        Err(_) => None,
    };
    Ok(if kind_ok(text.as_deref(), kind) { 0 } else { 1 })
}

fn no_diff_kind_op(c: &Call) -> Result<i32, String> {
    let f = std::path::Path::new(c.word(0, "a file")?);
    if !f.is_file() {
        return Ok(0);
    }
    let text = std::fs::read(f).unwrap_or_default();
    let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
    // removed before the diff is saved, so it never counts as the run's diff
    let _ = std::fs::remove_file(f);
    emit(no_diff_kind(first));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn points_read_the_row_then_the_task_tag() {
        assert_eq!(
            points(&v(r##"{"points":3,"task":"x #pts/8"}"##)).as_deref(),
            Some("3")
        );
        assert_eq!(points(&v(r##"{"points":"5"}"##)).as_deref(), Some("5"));
        assert_eq!(
            points(&v(r##"{"points":null,"task":"fix #PTS/13 now"}"##)).as_deref(),
            Some("13")
        );
        assert_eq!(
            points(&v(r##"{"task":"#pts/2_ then #pts/7-"}"##)).as_deref(),
            Some("7")
        );
        assert_eq!(
            points(&v(r##"{"task":"end #pts/21"}"##)).as_deref(),
            Some("21")
        );
        // NEGATIVE CONTROL: a tag glued to a word, a bare tag and a fraction carry no points
        assert_eq!(points(&v(r##"{"task":"#pts/3x #pts/ #pts/"}"##)), None);
        assert_eq!(points(&v(r##"{"points":2.5}"##)), None);
        assert_eq!(points(&Value::Null), None);
    }

    #[test]
    fn a_kind_takes_a_trainee_by_its_flag_else_by_not_being_human_only() {
        let reg = r##"{"fix":{"trainee":true},"docs":{},"ops":{"human_only":true},
            "plan":{"trainee":false,"human_only":false},"odd":"x","off":false}"##;
        for k in ["fix", "docs", "unknown", "off", ""] {
            assert!(kind_ok(Some(reg), k), "{k}");
        }
        assert!(kind_ok(None, "ops"));
        // NEGATIVE CONTROL: a refusing flag, human_only, a broken entry or registry refuse
        for k in ["ops", "plan", "odd"] {
            assert!(!kind_ok(Some(reg), k), "{k}");
        }
        assert!(!kind_ok(Some("{bad"), "fix"));
        assert!(!kind_ok(Some("[1]"), "fix"));
    }

    #[test]
    fn no_diff_kind_reads_the_first_word() {
        assert_eq!(
            no_diff_kind(b"  Already Fixed: #6123 did it"),
            "already-fixed"
        );
        assert_eq!(no_diff_kind(b"already_fixed"), "already-fixed");
        assert_eq!(no_diff_kind(b"BLOCKED on the gate"), "blocked");
        // NEGATIVE CONTROL: any other word, a longer one or none is other
        assert_eq!(no_diff_kind(b"blocked-ish"), "other");
        assert_eq!(no_diff_kind(b"already fixedly"), "other");
        assert_eq!(no_diff_kind(b"done"), "other");
        assert_eq!(no_diff_kind(b""), "other");
    }

    #[test]
    fn harnesses_put_the_least_recently_started_first() {
        let conf = v(
            r#"{"candidates":[{"harness":"opencode-go"},{"harness":"nim"},{"harness":"amp"},{"harness":"nim"},{"model":"x"}]}"#,
        );
        let runs = r#"{"lane":"trainee","harness":"nim","ts":"2026-12-01T00:00:00Z"}
{"lane":"trainee","harness":"opencode-go","ts":"2026-12-02T00:00:00Z"}
{"lane":"trainee","harness":"nim","ts":"2026-12-03T00:00:00Z"}
not json
{"lane":"sonnet","harness":"opencode-go","ts":"2026-12-09T00:00:00Z"}"#;
        assert_eq!(harnesses(&conf, runs), ["amp", "opencode-go", "nim"]);
        // NEGATIVE CONTROL: an empty log leaves name order; no candidates is none
        assert_eq!(harnesses(&conf, ""), ["amp", "nim", "opencode-go"]);
        assert!(harnesses(&v("{}"), runs).is_empty());
    }

    #[test]
    fn offer_takes_the_pair_nearest_the_sample_bar_in_the_class() {
        let conf = v(
            r#"{"candidates":[{"harness":"g","model":"a"},{"harness":"g","model":"b"},{"harness":"h","model":"x"}],"sample":{"min_rated":3,"min_landed":2}}"#,
        );
        let map = v(r#"{"harnesses":{"g":{"sandbox":"lane"},"h":{"sandbox":""}}}"#);
        let run = |m: &str, i: usize, o: &str| {
            format!(
                r#"{{"lane":"trainee","class":"fix/s","harness":"g","ran":"{m}","item":"i{i}","task":"t","outcome":"{o}"}}"#
            )
        };
        let log = |a: &[&str], b: &[&str]| {
            let mut l: Vec<String> = a.iter().enumerate().map(|(i, o)| run("a", i, o)).collect();
            l.extend(b.iter().enumerate().map(|(i, o)| run("b", i, o)));
            l.join("\n")
        };
        let pick = |cls: &str, runs: &str, n: i64| {
            let vd = v(&format!(r#"{{"class":"{cls}","direct":[],"held":[]}}"#));
            let o = offer(
                &conf,
                &map,
                &vd,
                runs,
                n,
                &v(r#"[{"harness":"claude","model":"s","fit":0}]"#),
            );
            o.items()
                .iter()
                .map(|c| format!("{}:{}", c.at("model").text(), c.at("fit").text()))
                .collect::<Vec<_>>()
                .join(" ")
        };
        // a, two rated and one landed, is nearer the bar than b at one: it takes the class's row whatever the slug
        let near = log(&["ok", "bad"], &["bad"]);
        assert_eq!(
            (pick("fix/s", &near, 0), pick("fix/s", &near, 1)),
            ("a:-1 s:0".into(), "a:-1 s:0".into())
        );
        // a past both counts rotates out of the lead: b, still short, takes it; another class goes by the slug
        let past = log(&["ok", "ok", "bad"], &["bad"]);
        assert_eq!(
            (pick("fix/s", &past, 0), pick("feat/s", &near, 1)),
            ("b:-1 s:0".into(), "b:-1 s:0".into())
        );
        // NEGATIVE CONTROL: rated past the bar but landed short stays in the lead; both past goes by the slug
        assert_eq!(
            pick("fix/s", &log(&["ok", "bad", "bad"], &["bad"]), 1),
            "a:-1 s:0"
        );
        let both = log(&["ok", "ok", "bad"], &["ok", "ok", "ok"]);
        assert_eq!(
            (pick("fix/s", &both, 0), pick("fix/s", &both, 1)),
            ("a:-1 s:0".into(), "b:-1 s:0".into())
        );
        // a pair the verdict runs direct is no trainee: the harness's other pair is offered
        let vd = v(r#"{"class":"fix/s","direct":["g:a"],"held":[]}"#);
        assert_eq!(
            offer(&conf, &map, &vd, &near, 0, &v("[]")).items()[0]
                .at("model")
                .text(),
            "b"
        );
    }

    #[test]
    fn brief_leads_with_the_task_and_names_the_trees() {
        let b = brief(&v(r#"{"task":"fix x\nsecond line"}"#), "a, b");
        assert!(b.starts_with("fix x\nsecond line\n\nYou run in a sandbox"));
        assert!(b.contains("holding a Cargo.toml or package.json (a, b), and leave"));
        assert_eq!(b.lines().count(), 8);
        // NEGATIVE CONTROL: no trees adds no parenthesis; no task prints null as jq -r did
        let b = brief(&v("{}"), "");
        assert!(b.starts_with("null\n\n"));
        assert!(b.contains("package.json, and leave"));
    }
}
