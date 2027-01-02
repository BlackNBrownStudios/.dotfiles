//! The chain's local bodies over reads their caller made (plan P146): which review items a live validator holds (items_owned), prio-defaults' text, the
//! watermarked count lines over the full count's (chain_verbs.rs snapshot), and the local figures from the
//! doctor's last run, the dups command and the last stock scan (chain_local, P194).

use super::reds::key as idx;
use super::vals::each;
use crate::queue::redclose::{red_held, Progs};
use crate::text::records;
use fleet_base::json::{self, Value};
use std::path::Path;
use std::process::{Command, Stdio};

/// mark_red_held: `watch_held: true` on each review item whose close its own watch, still tripping under the Sentinel
/// state dir `st`, holds.
pub(crate) fn mark_red_held(items: &mut [Value], p: &dyn Progs, st: &Path) {
    for it in items {
        if it.at("state").as_str() == Some("review") && red_held(p, st, it) {
            it.put("watch_held", Value::Bool(true));
        }
    }
}

/// items_owned: each item, a review item marked `validate_live: true` when its validator is a live
/// item or a live `validate`-tagged item runs after it.
pub fn items_owned(items: &[Value]) -> Result<Vec<Value>, String> {
    let mut live = Vec::new();
    let mut vafter = Vec::new();
    for it in items {
        let slug = idx(it, "slug")?;
        if slug.truthy() {
            live.push(slug.clone());
        }
        let tags = match idx(it, "tags")? {
            v if !v.truthy() => "",
            Value::Str(t) => t.as_str(),
            v => return Err(format!("{} cannot be split", v.to_json())),
        };
        let after = idx(it, "after")?;
        if tags.split(' ').any(|w| w == "validate") && after.truthy() {
            vafter.push(after.clone());
        }
    }
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let v = match idx(it, "validate")? {
            v if !v.truthy() => Value::Str(String::new()),
            v => v.clone(),
        };
        let slug = idx(it, "slug")?;
        let held = (v != Value::Str(String::new()) && live.contains(&v))
            || (slug.truthy() && *slug != Value::Str(String::new()) && vafter.contains(slug));
        let mut it = it.clone();
        if *idx(&it, "state")? == Value::Str("review".into()) && held {
            it.put("validate_live", Value::Bool(true));
        }
        out.push(it);
    }
    Ok(out)
}

/// prio-defaults' text: the total, then each origin's count and row ids.
pub fn prio_text(pd: &Value) -> Result<String, String> {
    let mut out = format!("prio_default {}\n", idx(pd, "total")?.text());
    for o in each(idx(pd, "origins")?)? {
        let ids = match idx(o, "ids")? {
            Value::Arr(a) => a.iter().map(json::join_cell).collect::<Vec<_>>().join(" "),
            v => return Err(format!("cannot join {}", v.to_json())),
        };
        let (origin, n) = (idx(o, "origin")?.text(), idx(o, "n")?.text());
        out.push_str(&format!("  {origin} {n}  {ids}\n"));
    }
    Ok(out)
}

/// A `key=value` line's key, as awk -F= reads `$1`.
fn key_of(line: &str) -> &str {
    line.split('=').next().unwrap_or_default()
}

/// The snapshot's join: each line of `over` whose key is one of `keys`, then each line of
/// `base` whose key none of those printed.
pub fn kv_overlay(keys: &str, over: &str, base: &str) -> String {
    let fix: Vec<&str> = keys.split_whitespace().collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = String::new();
    for l in records(over).filter(|l| fix.contains(&key_of(l))) {
        seen.insert(key_of(l));
        out.push_str(l);
        out.push('\n');
    }
    for l in records(base).filter(|l| !seen.contains(key_of(l))) {
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// What chain_local reads: the last notes doctor run's text (none when it cannot be read) with its
/// age bound, the dups command's answer (none when it failed), and the last stock scan's text with its
/// age bound.
pub struct Local<'a> {
    pub t: i64,
    pub doctor: Option<&'a str>,
    pub doctor_max_s: i64,
    pub dups: Option<&'a str>,
    pub stock: Option<&'a str>,
    pub stock_max_s: i64,
}

/// The dups line's value: `.pairs` of each value that holds a number, `?` when the command failed,
/// gave none, or gave a value that is not an object.
fn dup_pairs(text: Option<&str>) -> String {
    let Some(text) = text else { return "?".into() };
    let mut out = Vec::new();
    for r in json::stream(text) {
        let Ok((v, _)) = r else { return "?".into() };
        match idx(&v, "pairs") {
            Ok(p) if p.as_f64().is_some() => out.push(p.to_json()),
            Ok(_) => {}
            Err(_) => return "?".into(),
        }
    }
    if out.is_empty() {
        "?".into()
    } else {
        out.join("\n")
    }
}

/// A nightly result's text while it is current: its first line, `# scanned <epoch> ...`, is no older
/// than `max_s`. None for one not read, with no such line, or past the bound. The line dates it, never
/// the file's mtime: the store syncs by git, which sets the mtime when the file lands (ar-13035).
fn current(t: i64, text: Option<&str>, max_s: i64) -> Option<&str> {
    let text = text?;
    let rest = records(text).next()?.strip_prefix("# scanned ")?;
    let (n, _) = rest.split_once(' ')?;
    let at = n
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| n.parse::<i64>().ok())??;
    (t - at <= max_s).then_some(text)
}

/// The stock lines: the over-copy count and the summed over-cap functions of a scan no older than
/// its bound, both `?` for a scan with no stamp or a stale one; `fn_over_cap` `?` too for a night
/// from before shape-grow printed it.
fn stock_lines(t: i64, text: Option<&str>, max_s: i64) -> String {
    let Some(text) = current(t, text, max_s) else {
        return "copy_stock_over=?\nfn_over_cap=?\n".into();
    };
    let over = records(text).filter(|l| l.starts_with("over ")).count();
    let mut caps = None;
    for l in records(text) {
        let Some((k, n)) = l.split_once('=') else {
            continue;
        };
        let key_ok =
            k.len() > "_fn_over_cap".len() && k.ends_with("_fn_over_cap") && !k.contains(' ');
        if key_ok && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            *caps.get_or_insert(0u64) += n.parse::<u64>().unwrap_or(u64::MAX);
        }
    }
    let caps = caps.map_or("?".into(), |n| n.to_string());
    format!("copy_stock_over={over}\nfn_over_cap={caps}\n")
}

/// A count command's answer (BENCH_DUPS_CMD, BENCH_BASH_LEFT_CMD; words split on blanks), none when
/// it fails or cannot start.
pub fn command_text(cmd: &str) -> Option<String> {
    let mut words = cmd.split_whitespace();
    let prog = words.next()?;
    let out = fleet_base::output(
        Command::new(prog)
            .args(words)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The port's figures from `lint-port-ratchet.py --bash-left`'s answer (tests/lint-port-ratchet.py
/// holds the one definition of a code line): for bash_left and code_total, its `<key>=` line when that
/// is a whole number, and its `<key>_note=` line; `<key>=?` alone when the command failed or printed no count.
pub fn port_figure_lines(text: Option<&str>) -> String {
    let text = text.unwrap_or_default();
    let line = |key: &str| records(text).find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    ["bash_left", "code_total"]
        .iter()
        .map(|k| match line(k) {
            Some(n) if agent_core::digits(n) => match line(&format!("{k}_note")) {
                Some(note) => format!("{k}={n}\n{k}_note={note}\n"),
                None => format!("{k}={n}\n"),
            },
            _ => format!("{k}=?\n"),
        })
        .collect()
}

/// The FAIL lines of the last notes doctor run that doctor_fail counts, as written. A stage-gate
/// FAIL (project-map doctor 6c, ending `; see: project-stage-check <name>`) is a project short of
/// its declared stage, and the gap rows the nightly project-index files own it; counted, it would
/// hide a new doctor break (ar-6518).
pub fn doctor_fails(doctor: &str) -> Vec<&str> {
    const GATE: &str = "; see: project-stage-check ";
    let gate = |l: &str| {
        l.rfind(GATE)
            .map(|i| &l[i + GATE.len()..])
            .is_some_and(|name| !name.is_empty() && !name.contains(' '))
    };
    doctor
        .lines()
        .filter(|l| l.starts_with("FAIL") && !gate(l))
        .collect()
}

/// chain_local's lines: doctor_fail from the doctor's last text (`?` when it is not current),
/// then the rest.
pub fn local_figures(l: &Local) -> String {
    let fails = current(l.t, l.doctor, l.doctor_max_s)
        .map_or("?".into(), |d| doctor_fails(d).len().to_string());
    format!(
        "doctor_fail={fails}\ndup_pairs={}\n{}",
        dup_pairs(l.dups),
        stock_lines(l.t, l.stock, l.stock_max_s)
    )
}

/// jq's `length`, which a boolean has none of.
fn jq_len(v: &Value) -> Result<Value, String> {
    match v {
        Value::Bool(b) => Err(format!("boolean ({b}) has no length")),
        v => Ok(Value::Num(v.len())),
    }
}

/// `x | if . == null then "?" else f end` as interpolated text.
fn or_q(v: &Value, f: impl Fn(&Value) -> Result<Value, String>) -> Result<String, String> {
    Ok(match v {
        Value::Null => "?".into(),
        v => f(v)?.text(),
    })
}

/// chain_board (plan P148): the board_links report's rows no step will move, as key=value lines.
pub fn board_kv(bl: &Value) -> Result<String, String> {
    let done = match idx(bl, "done_old")? {
        v if v.truthy() => v.text(),
        _ => "?".into(),
    };
    Ok(format!(
        "orphan_request_rows={}\nnext_up_blocked={}\ndone_inline_old={done}\n",
        or_q(idx(bl, "orphans")?, jq_len)?,
        or_q(idx(bl, "blocked")?, jq_len)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(t: &str) -> Vec<Value> {
        json::values(t)
    }

    #[test]
    fn board_kv_counts_each_report_field_and_marks_an_unread_one() {
        let bl = json::parse(r#"{"orphans":[1,2],"blocked":null,"done_old":7}"#).unwrap();
        assert_eq!(
            board_kv(&bl).unwrap(),
            "orphan_request_rows=2\nnext_up_blocked=?\ndone_inline_old=7\n"
        );
        let empty = json::parse(r#"{"orphans":{},"blocked":"ab","done_old":0}"#).unwrap();
        assert_eq!(
            board_kv(&empty).unwrap(),
            "orphan_request_rows=0\nnext_up_blocked=2\ndone_inline_old=0\n"
        );
        assert!(board_kv(&json::parse(r#"{"orphans":true}"#).unwrap()).is_err());
    }

    /// ar-13375: a landed red fix in review waits on its watch while that trips. NEGATIVE CONTROLS: a watch that reads OK,
    /// an item that is no red, and one not in review.
    #[test]
    fn a_review_red_is_marked_held_only_while_its_own_watch_trips() {
        let st = fleet_base::test_util::Scratch::new("chain-red-held");
        std::fs::write(st.0.join("spend.state"), "TRIP\n").unwrap();
        std::fs::write(st.0.join("quiet.state"), "OK\n").unwrap();
        let mut items = vals(
            r#"{"state":"review","tags":"red watch","title":"check(watch): spend tripped since 2026-11-20"}
{"state":"review","tags":"red watch","title":"check(watch): quiet tripped since 2026-11-20"}
{"state":"review","tags":"","title":"fix: spend"}
{"state":"running","tags":"red watch","title":"check(watch): spend tripped since 2026-11-20"}"#,
        );
        mark_red_held(&mut items, &crate::queue::redclose::NoRoutes, &st.0);
        let held: Vec<bool> = items.iter().map(|i| i.at("watch_held").truthy()).collect();
        assert_eq!(held, [true, false, false, false]);
    }

    #[test]
    fn items_owned_marks_review_items_a_live_validator_holds() {
        let items = vals(
            r#"{"slug":"a","state":"review","validate":"v1"}
{"slug":"v1","state":"running"}
{"slug":"b","state":"review","validate":"gone"}
{"slug":"c","state":"review"}
{"slug":"w","state":"queued","tags":"x validate","after":"c"}
{"slug":"d","state":"running","validate":"v1"}"#,
        );
        let got: Vec<String> = items_owned(&items)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            got[0],
            r#"{"slug":"a","state":"review","validate":"v1","validate_live":true}"#
        );
        assert_eq!(got[2], r#"{"slug":"b","state":"review","validate":"gone"}"#);
        assert_eq!(
            got[3],
            r#"{"slug":"c","state":"review","validate_live":true}"#
        );
        assert_eq!(got[5], r#"{"slug":"d","state":"running","validate":"v1"}"#);
        // A tag word that only contains validate is not the tag; a non-string tags is jq's error.
        let near = vals(r#"{"slug":"c","state":"review"} {"tags":"validated","after":"c"}"#);
        assert!(!items_owned(&near).unwrap()[0]
            .to_json()
            .contains("validate_live"));
        assert!(items_owned(&vals(r#"{"tags":3}"#)).is_err());
        assert!(items_owned(&vals(r#"[1]"#)).is_err());
    }

    #[test]
    fn prio_text_matches_the_jq() {
        let pd = json::parse(r#"{"total":3,"origins":[{"origin":"board","n":2,"ids":["ar-1","ar-2"]},{"origin":"x","n":1,"ids":[null,4]}]}"#).unwrap();
        assert_eq!(
            prio_text(&pd).unwrap(),
            "prio_default 3\n  board 2  ar-1 ar-2\n  x 1   4\n"
        );
        assert!(prio_text(&json::parse(r#"{"total":1,"origins":3}"#).unwrap()).is_err());
    }

    #[test]
    fn kv_overlay_takes_the_fix_keys_from_over() {
        let got = kv_overlay(" a  b ", "a=1\nc=9\nb=2\n", "a=0\nb=0\nc=3\n\nd=4");
        assert_eq!(got, "a=1\nb=2\nc=3\n\nd=4\n");
        assert_eq!(kv_overlay("a", "", ""), "");
    }

    fn local(dups: Option<&str>, stock: Option<&str>) -> String {
        let all = local_figures(&Local {
            t: 10_000,
            doctor: None,
            doctor_max_s: 3_600,
            dups,
            stock,
            stock_max_s: 3_600,
        });
        all.strip_prefix("doctor_fail=?\n").unwrap().to_string()
    }

    #[test]
    fn doctor_fail_counts_fail_lines_but_a_stage_gate() {
        let doc = "OK a\nFAIL b\nFAIL c; see: project-stage-check web\nFAIL d; see: project-stage-check \n\
                   FAIL e; see: project-stage-check two words\n  FAIL f\nFAILED g\n";
        assert_eq!(
            doctor_fails(doc),
            [
                "FAIL b",
                "FAIL d; see: project-stage-check ",
                "FAIL e; see: project-stage-check two words",
                "FAILED g"
            ]
        );
        let fail = |doctor: Option<String>| {
            let all = local_figures(&Local {
                t: 10_000,
                doctor: doctor.as_deref(),
                doctor_max_s: 3_600,
                dups: None,
                stock: None,
                stock_max_s: 0,
            });
            all.lines().next().unwrap().to_string()
        };
        let at = |epoch: i64, body: &str| Some(format!("# scanned {epoch} night 1 on h\n{body}"));
        assert_eq!(fail(at(9_000, doc)), "doctor_fail=4");
        assert_eq!(fail(at(9_000, "")), "doctor_fail=0");
        // at its bound it still reads; past it, undated or unread it is ?, never an old count
        assert_eq!(fail(at(6_400, doc)), "doctor_fail=4");
        assert_eq!(fail(at(6_399, doc)), "doctor_fail=?");
        assert_eq!(fail(Some(doc.into())), "doctor_fail=?");
        assert_eq!(fail(None), "doctor_fail=?");
    }

    #[test]
    fn port_figures_take_each_count_and_its_note_and_read_unread_as_a_question_mark() {
        let out = "bash_left=37952\nbash_left_note=start 70281 on 2026-12-17; 2 bash files\ncode_total=442029\ncode_total_note=start 293083 on 2026-12-17\nunmarked 9 a.sh\n";
        assert_eq!(
            port_figure_lines(Some(out)),
            "bash_left=37952\nbash_left_note=start 70281 on 2026-12-17; 2 bash files\ncode_total=442029\ncode_total_note=start 293083 on 2026-12-17\n"
        );
        assert_eq!(
            port_figure_lines(Some("bash_left=5\n")),
            "bash_left=5\ncode_total=?\n",
            "a figure the command did not print reads ?, never the other's"
        );
        for unread in [
            None,
            Some(""),
            Some("bash_left=\ncode_total=\n"),
            Some("bash_left=1.5\nbash_left_note=x\ncode_total=2.5\n"),
        ] {
            assert_eq!(
                port_figure_lines(unread),
                "bash_left=?\ncode_total=?\n",
                "{unread:?}"
            );
        }
    }

    #[test]
    fn local_figures_read_each_source_as_the_bash_did() {
        let stock = "# scanned 9000 host\nover a\nover b\nx_fn_over_cap=2\ny_fn_over_cap=3\nz fn_over_cap=9\n";
        assert_eq!(
            local(Some(r#"{"pairs":4}"#), Some(stock)),
            "dup_pairs=4\ncopy_stock_over=2\nfn_over_cap=5\n"
        );
        // missing files; failed or non-number dups; old, unstamped or pre-count scans
        let unread = "dup_pairs=?\ncopy_stock_over=?\nfn_over_cap=?\n";
        for (dups, stock) in [
            (None, None),
            (Some(r#"{"pairs":"4"}"#), None),
            (Some(""), Some("# scanned 1 h\n")),
            (Some("[1]"), Some("over a\n")),
        ] {
            assert_eq!(local(dups, stock), unread, "{dups:?} {stock:?}");
        }
        assert_eq!(
            local(None, Some("# scanned 9500 h\nover a\n")),
            "dup_pairs=?\ncopy_stock_over=1\nfn_over_cap=?\n"
        );
    }
}
