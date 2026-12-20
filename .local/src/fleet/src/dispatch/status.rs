//! status.sh's depth 1 reads over the runner state (plan P217): the standing dispatch hold, the
//! count of passes whose row-state record failed to write and the page it makes, the full-fleet jam
//! line, and the Stopped line of each held stage. What they read through stays bash glue: the stage
//! registry and agent-hold (stage-hold.sh) and the fleet state document (live_counts).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! held-state                             `<held_since> <held_why>` of the hold standing on fleet-dispatch's runner state, nothing with none (status.sh)
//! row-state-fail --file F --min M --why W  one more failed row-state write counted in F ({since, n, why}, a count older than M minutes starts over) (status.sh)
//! row-state-failing --file F --min M     the two page lines while F, under M minutes old, counts 2 or more failed passes (status.sh)
//! stalled-full --target T < counts       the jam line when live_counts' object is at the target with most dispatch sessions STALLED (status.sh)
//! stage-stopped < "<stage>\t<held line>" rows   one Stopped line per held stage (status.sh)

use super::op::{int, lines, Ops};
use crate::call::{emit, need, Call};
use crate::clock;
use crate::json::{self, Value};
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("held-state", &[], 0, |_| {
        let dir = crate::proof::Env::from_env()
            .state_dir
            .join("fleet-dispatch");
        if let Some(l) = held_state(&dir) {
            emit(l);
        }
        Ok(0)
    }),
    (
        "row-state-fail",
        &["--file", "--min", "--why"],
        0,
        row_state_fail_op,
    ),
    ("row-state-failing", &["--file", "--min"], 0, |c| {
        let kept = kept(Path::new(need(c, "--file")?), int(c, "--min")?);
        lines(kept.map(|t| row_state_failing(&t)).unwrap_or_default())
    }),
    ("stalled-full", &["--target"], 0, |c| {
        let target = int(c, "--target")?;
        lines(stalled_full(&c.stdin_text()?, target).into_iter().collect())
    }),
    ("stage-stopped", &[], 0, |c| {
        lines(c.stdin_text()?.lines().filter_map(stage_line).collect())
    }),
];

/// `$(cat f)`: the file's text less its trailing newlines; None when it cannot be read.
fn cat(f: &Path) -> Option<String> {
    let b = std::fs::read(f).ok()?;
    Some(
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// held_state: `<since> <why>` from the runner state agent-proof.sh keeps under `dir` (the first
/// BLOCKED pass of an unbroken run, and the latest one's reason); None while no hold stands, which
/// a `held_since` that is not all digits also reads as.
pub fn held_state(dir: &Path) -> Option<String> {
    let since = cat(&dir.join("held_since"))?;
    if since.is_empty() || !since.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let why = cat(&dir.join("held_why")).unwrap_or_default();
    Some(format!("{since} {why}"))
}

/// kept_read: the snapshot's text while it is under `min` minutes old (`find -mmin -<min>`) and not
/// empty; None when it is older, missing or empty, or `min` is 0.
pub fn kept(f: &Path, min: i64) -> Option<String> {
    let m = std::fs::metadata(f).ok()?;
    let age = m
        .modified()
        .ok()?
        .elapsed()
        .map_or(0.0, |d| d.as_secs_f64());
    if min <= 0 || m.len() == 0 || age >= (min * 60) as f64 {
        return None;
    }
    Some(String::from_utf8_lossy(&std::fs::read(f).ok()?).into_owned())
}

/// row_state_failed's next count: `{since: (was.since // now), n: ((was.n // 0) + 1), why}`, where
/// `was` is the kept record's first value (none, null or false is `{}`). A record jq could not add
/// to (no object, an `n` that is no number) is Err, and nothing is written.
pub fn row_state_next(was: Option<&str>, why: &str, now: i64) -> Result<Value, String> {
    let w = was.and_then(|t| json::values(t).into_iter().next());
    let w = match w {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Value::Obj(Vec::new()),
        Some(v @ Value::Obj(_)) => v,
        Some(v) => return Err(format!("{} is no record", v.to_json())),
    };
    let since = match w.at("since") {
        v if v.truthy() => v.clone(),
        _ => Value::Num(now as f64),
    };
    let n = match w.at("n") {
        v if !v.truthy() => 1.0,
        v => {
            v.as_f64()
                .ok_or(format!("n {} is no number", v.to_json()))?
                + 1.0
        }
    };
    Ok(Value::obj(vec![
        ("since", since),
        ("n", Value::Num(n)),
        ("why", Value::Str(why.to_string())),
    ]))
}

fn row_state_fail_op(c: &Call) -> Result<i32, String> {
    let path = need(c, "--file")?;
    let p = Path::new(path);
    let was = kept(p, int(c, "--min")?);
    let next = row_state_next(was.as_deref(), need(c, "--why")?, clock::now())?;
    let tmp = format!("{path}.{}", std::process::id());
    let wrote = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => std::fs::create_dir_all(d),
        _ => Ok(()),
    }
    .and_then(|()| std::fs::write(&tmp, next.to_json() + "\n"))
    .and_then(|()| std::fs::rename(&tmp, path));
    wrote.map(|()| 0).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {path}: {e}", c.op)
    })
}

/// row_state_failing over the kept count: its two page lines when it counts 2 or more failed passes
/// (`(.n // 0) >= 2` in jq's order); nothing else, and nothing for a `since` that is no number
/// (strflocaltime's error).
pub fn row_state_failing(kept: &str) -> Vec<String> {
    let Some(v @ Value::Obj(_)) = json::values(kept).into_iter().next() else {
        return Vec::new();
    };
    let n = match v.at("n") {
        x if x.truthy() => x.clone(),
        _ => Value::Num(0.0),
    };
    if json::cmp(&n, &Value::Num(2.0)).is_lt() {
        return Vec::new();
    }
    let Some(since) = v.at("since").as_f64() else {
        return Vec::new();
    };
    let at = clock::local_minute(since.floor() as i64).replacen('T', " ", 1);
    vec![
        format!(
            "row-state: the record failed to write on {} passes in a row since {at}, the latest: {}",
            v.at("n").text(),
            v.at("why").text()
        ),
        "the pass row-state record fails to write on every pass, so starved cannot name stuck or unowned board rows (fleet-dispatch row-state --dry-run says why)".to_string(),
    ]
}

/// stalled_full's line over live_counts' object (LIVE_JQ: {live, needs, working, dispatch,
/// stalled}): the fleet holds `target` or more live sessions and more than half of its live dispatch
/// sessions read STALLED; None else, and for no object (a document that was missing or stale).
pub fn stalled_full(counts: &str, target: i64) -> Option<String> {
    let v = json::values(counts).into_iter().next()?;
    let live = v.at("live");
    let (stalled, dispatch) = (v.at("stalled").as_f64()?, v.at("dispatch").as_f64()?);
    let at_target = json::cmp(live, &Value::Num(target as f64)).is_ge();
    (at_target && stalled * 2.0 > dispatch).then(|| {
        format!(
            "dispatch is at its pace target ({} live sessions, the target is {target}) with {} of its {} live dispatch sessions STALLED, holding the slots so nothing starts (fleet-sessions close gives the verdict on each)",
            live.text(),
            v.at("stalled").text(),
            v.at("dispatch").text()
        )
    })
}

/// stage_stopped's line for one `<stage>\t<stage_held output>` row (`held: <res> since <since>
/// <why>`, read as bash's `read -r _ res _ since why`): "Promote held since <since> <why>. Clears
/// with agent-hold release <res>.", the human.in_loop setting's own words, or None for a row with
/// no tab.
pub fn stage_line(row: &str) -> Option<String> {
    let (s, out) = row.split_once('\t')?;
    let mut first = s.chars();
    let stage: String = first
        .next()
        .map(|c| c.to_uppercase().chain(first).collect())
        .unwrap_or_default();
    let mut rest = out.trim_matches([' ', '\t']);
    let mut word = || {
        let (w, r) = rest
            .split_once([' ', '\t'])
            .map_or((rest, ""), |(w, r)| (w, r.trim_start_matches([' ', '\t'])));
        rest = r;
        w
    };
    let (_, res, _, since) = (word(), word(), word(), word());
    let why = rest;
    if why == "by human.in_loop: human in loop" {
        return Some(format!(
            "{stage} held: human in loop. Clears when the human sets human.in_loop off."
        ));
    }
    let clears = if since == "-" {
        "Clears once its switch can be read.".to_string()
    } else {
        format!("Clears with agent-hold release {res}.")
    };
    let why = if why.is_empty() {
        "by nobody named"
    } else {
        why
    };
    Some(format!("{stage} held since {since} {why}. {clears}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn held_state_reads_a_digit_since_and_its_why() {
        let s = Scratch::new("dispatch-held-state");
        write(&s.0.join("held_since"), "1766000000\n");
        write(&s.0.join("held_why"), "no account has room\n\n");
        assert_eq!(
            held_state(&s.0).as_deref(),
            Some("1766000000 no account has room")
        );
        std::fs::remove_file(s.0.join("held_why")).unwrap();
        assert_eq!(held_state(&s.0).as_deref(), Some("1766000000 "));
        // NEGATIVE CONTROL: a since that is not all digits, and none, is no hold
        write(&s.0.join("held_since"), "17660 00000\n");
        assert_eq!(held_state(&s.0), None);
        std::fs::remove_file(s.0.join("held_since")).unwrap();
        assert_eq!(held_state(&s.0), None);
    }

    #[test]
    fn kept_reads_a_fresh_nonempty_snapshot_only() {
        let s = Scratch::new("dispatch-kept");
        let f = s.0.join("rec.json");
        write(&f, "{\"n\":1}\n");
        assert_eq!(kept(&f, 5).as_deref(), Some("{\"n\":1}\n"));
        // NEGATIVE CONTROL: a window of 0, an empty file, no file
        assert_eq!(kept(&f, 0), None);
        write(&f, "");
        assert_eq!(kept(&f, 5), None);
        assert_eq!(kept(&s.0.join("none"), 5), None);
    }

    #[test]
    fn a_failed_write_counts_on_from_the_kept_record() {
        let now = 1_766_000_000;
        assert_eq!(
            row_state_next(None, "could not write", now)
                .unwrap()
                .to_json(),
            r#"{"since":1766000000,"n":1,"why":"could not write"}"#
        );
        assert_eq!(
            row_state_next(Some(r#"{"since":5,"n":2,"why":"old"}"#), "new", now)
                .unwrap()
                .to_json(),
            r#"{"since":5,"n":3,"why":"new"}"#
        );
        assert_eq!(
            row_state_next(Some("torn{"), "w", now).unwrap().to_json(),
            r#"{"since":1766000000,"n":1,"why":"w"}"#
        );
        // NEGATIVE CONTROL: a record that is no object, or an n that is no number, writes nothing
        assert!(row_state_next(Some("[1]"), "w", now).is_err());
        assert!(row_state_next(Some(r#"{"n":"2"}"#), "w", now).is_err());
    }

    #[test]
    fn row_state_fail_op_writes_and_counts() {
        let s = Scratch::new("dispatch-rsf");
        let f = s.0.join("sub/row-state.fail.json");
        let fp = f.to_str().unwrap();
        let call = |why: &str| {
            let args: Vec<String> = ["row-state-fail", "--file", fp, "--min", "30", "--why", why]
                .iter()
                .map(|s| s.to_string())
                .collect();
            super::super::cli::run(&args)
        };
        assert_eq!(call("one"), 0);
        assert_eq!(call("two"), 0);
        let rec = json::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(rec.at("n").to_json(), "2");
        assert_eq!(rec.at("why").text(), "two");
        let lines = row_state_failing(&std::fs::read_to_string(&f).unwrap());
        assert_eq!(lines.len(), 2);
        assert!(lines[0]
            .starts_with("row-state: the record failed to write on 2 passes in a row since "));
        assert!(lines[0].ends_with(", the latest: two"));
    }

    #[test]
    fn row_state_failing_needs_two_passes_and_a_numeric_since() {
        assert_eq!(
            row_state_failing(r#"{"since":1766000000,"n":3,"why":"x"}"#).len(),
            2
        );
        // NEGATIVE CONTROL: one pass, no n, a since that is no number, no object
        assert!(row_state_failing(r#"{"since":1766000000,"n":1,"why":"x"}"#).is_empty());
        assert!(row_state_failing(r#"{"since":1766000000,"why":"x"}"#).is_empty());
        assert!(row_state_failing(r#"{"since":"x","n":3,"why":"x"}"#).is_empty());
        assert!(row_state_failing("[]").is_empty());
    }

    #[test]
    fn stalled_full_trips_at_the_target_with_most_dispatch_sessions_stalled() {
        let c = r#"{"live":10,"needs":0,"working":4,"dispatch":8,"stalled":5}"#;
        assert_eq!(
            stalled_full(c, 10).as_deref(),
            Some("dispatch is at its pace target (10 live sessions, the target is 10) with 5 of its 8 live dispatch sessions STALLED, holding the slots so nothing starts (fleet-sessions close gives the verdict on each)")
        );
        // NEGATIVE CONTROL: under the target, half stalled, no document
        assert_eq!(stalled_full(c, 11), None);
        assert_eq!(
            stalled_full(r#"{"live":10,"dispatch":8,"stalled":4}"#, 10),
            None
        );
        assert_eq!(stalled_full("", 10), None);
    }

    #[test]
    fn a_held_stage_says_since_when_and_what_clears_it() {
        assert_eq!(
            stage_line("promote\theld: promote since 2026-12-20T10:00 by agent-9: a red").as_deref(),
            Some("Promote held since 2026-12-20T10:00 by agent-9: a red. Clears with agent-hold release promote.")
        );
        assert_eq!(
            stage_line("dispatch\theld: dispatch since - by human.in_loop: human in loop")
                .as_deref(),
            Some("Dispatch held: human in loop. Clears when the human sets human.in_loop off.")
        );
        assert_eq!(
            stage_line("registry\theld: registry since - by stage-registry: names no hold").as_deref(),
            Some("Registry held since - by stage-registry: names no hold. Clears once its switch can be read.")
        );
        assert_eq!(
            stage_line("land\theld: land since 2026-12-20T10:00").as_deref(),
            Some("Land held since 2026-12-20T10:00 by nobody named. Clears with agent-hold release land.")
        );
        // NEGATIVE CONTROL: a row with no tab is no stage
        assert_eq!(stage_line("promote held: promote since - x"), None);
    }
}
