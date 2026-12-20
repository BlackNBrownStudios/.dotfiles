//! chain.sh's depth-1 bodies that were jq, awk and sed over reads the bash already made (plan
//! P146): which review items a live validator holds (items_owned), prio-defaults' text, the
//! watermarked count lines over the full count's (chain_snapshot), and the local figures from the
//! doctor's last run, the fleet-cost state, the dups command and the last stock scan
//! (chain_local, P194). The bash keeps the queue and board reads.

use super::reds::key as idx;
use super::vals::each;
use crate::json::{self, Value};
use std::process::{Command, Stdio};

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

/// The lines of a text as awk reads them: a last line with no newline still counts.
fn lines(text: &str) -> Vec<&str> {
    match text {
        "" => Vec::new(),
        t => t.strip_suffix('\n').unwrap_or(t).split('\n').collect(),
    }
}

/// A `key=value` line's key, as awk -F= reads `$1`.
fn key_of(line: &str) -> &str {
    line.split('=').next().unwrap_or_default()
}

/// chain_snapshot's join: each line of `over` whose key is one of `keys`, then each line of
/// `base` whose key none of those printed.
pub fn kv_overlay(keys: &str, over: &str, base: &str) -> String {
    let fix: Vec<&str> = keys.split_whitespace().collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = String::new();
    for l in lines(over).into_iter().filter(|l| fix.contains(&key_of(l))) {
        seen.insert(key_of(l));
        out.push_str(l);
        out.push('\n');
    }
    for l in lines(base)
        .into_iter()
        .filter(|l| !seen.contains(key_of(l)))
    {
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// What chain_local reads: the last notes doctor run's text (none when it cannot be read), the fleet-cost state file's text (none when it
/// cannot be read), the epoch older than which its share is stale, the dups command's answer
/// (none when it failed), and the last stock scan's text with its age bound.
pub struct Local<'a> {
    pub t: i64,
    pub doctor: Option<&'a str>,
    pub cost: Option<&'a str>,
    pub cost_oldest: i64,
    pub dups: Option<&'a str>,
    pub stock: Option<&'a str>,
    pub stock_max_s: i64,
}

/// A value as `jq -r` prints it: a string raw, an array or object indented, the rest as JSON.
fn raw(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Arr(_) | Value::Obj(_) => v.to_pretty(),
        v => v.to_json(),
    }
}

/// The share line's value: each value's answer, and `?` after them when a value could not be read
/// (the bash's `|| echo '?'`); `?` alone for a file that cannot be read. As in jq, a value that
/// fails is skipped and the rest are read, while text that does not parse ends the read.
fn token_share(text: Option<&str>, oldest: i64) -> String {
    let Some(text) = text else { return "?".into() };
    let one = |v: &Value| -> Result<String, String> {
        let at = idx(v, "as_of_epoch")?;
        let at = if at.truthy() {
            at.clone()
        } else {
            Value::Num(0.0)
        };
        if json::cmp(&at, &Value::Num(oldest as f64)).is_lt() {
            return Ok("?".into());
        }
        let share = idx(idx(v, "coverage")?, "estimated_token_share")?;
        Ok(if share.truthy() {
            raw(share)
        } else {
            "?".into()
        })
    };
    let (mut out, mut failed) = (Vec::new(), false);
    for r in json::stream(text) {
        match r.map(|(v, _)| one(&v)) {
            Ok(Ok(s)) => out.push(s),
            Ok(Err(_)) => failed = true,
            Err(_) => {
                failed = true;
                break;
            }
        }
    }
    if failed {
        out.push("?".into());
    }
    out.join("\n")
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

/// The stock lines: the over-copy count and the summed over-cap functions of a scan no older than
/// its bound, both `?` for a scan with no stamp or a stale one; `fn_over_cap` `?` too for a night
/// from before shape-grow printed it.
fn stock_lines(t: i64, text: Option<&str>, max_s: i64) -> String {
    let at = text.and_then(|s| {
        let first = *lines(s).first()?;
        let rest = first.strip_prefix("# scanned ")?;
        let (n, _) = rest.split_once(' ')?;
        n.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| n.parse::<i64>().ok())?
    });
    let (Some(text), Some(at)) = (text, at) else {
        return "copy_stock_over=?\nfn_over_cap=?\n".into();
    };
    if t - at > max_s {
        return "copy_stock_over=?\nfn_over_cap=?\n".into();
    }
    let over = lines(text)
        .iter()
        .filter(|l| l.starts_with("over "))
        .count();
    let mut caps = None;
    for l in lines(text) {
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

/// The dups command's answer (BENCH_DUPS_CMD, words split on blanks), none when it fails or
/// cannot start.
pub fn dups(cmd: &str) -> Option<String> {
    let mut words = cmd.split_whitespace();
    let prog = words.next()?;
    let out = crate::output(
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

/// The FAIL lines of the last notes doctor run that doctor_fail counts, as written. A stage-gate
/// FAIL (project-map-doctor 6c, ending `; see: project-stage-check <name>`) is a project short of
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

/// chain_local's lines: doctor_fail from the doctor's last text (`?` when it cannot be read),
/// then the rest.
pub fn local_figures(l: &Local) -> String {
    let fails = l
        .doctor
        .map_or("?".into(), |d| doctor_fails(d).len().to_string());
    format!(
        "doctor_fail={fails}\nestimated_token_share={}\ndup_pairs={}\n{}",
        token_share(l.cost, l.cost_oldest),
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

/// `x // 0`.
fn or_zero(v: &Value) -> Value {
    match v {
        v if v.truthy() => v.clone(),
        _ => Value::Num(0.0),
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
    let ub = idx(bl, "urgent_boards")?;
    let stale = match ub {
        Value::Null => "?".into(),
        _ => or_zero(idx(idx(bl, "urgent")?, "days")?).text(),
    };
    let per_board = or_q(ub, |v| {
        let ns = each(v)?
            .into_iter()
            .map(|b| idx(b, "n"))
            .collect::<Result<Vec<_>, _>>()?;
        let max = ns.into_iter().fold(None, |m: Option<&Value>, n| match m {
            Some(m) if json::cmp(n, m) == std::cmp::Ordering::Less => Some(m),
            _ => Some(n),
        });
        Ok(max.map_or(Value::Num(0.0), or_zero))
    })?;
    let done = match idx(bl, "done_old")? {
        v if v.truthy() => v.text(),
        _ => "?".into(),
    };
    Ok(format!(
        "orphan_request_rows={}\nnext_up_blocked={}\nstale_urgent_d={stale}\nurgent_per_board={per_board}\ndone_inline_old={done}\n",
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
        let bl = json::parse(r#"{"orphans":[1,2],"blocked":null,"urgent_boards":[{"n":2},{"n":5},{"n":3}],"urgent":{"days":4},"done_old":7}"#).unwrap();
        assert_eq!(
            board_kv(&bl).unwrap(),
            "orphan_request_rows=2\nnext_up_blocked=?\nstale_urgent_d=4\nurgent_per_board=5\ndone_inline_old=7\n"
        );
        let empty = json::parse(
            r#"{"orphans":{},"blocked":"ab","urgent_boards":[],"urgent":null,"done_old":0}"#,
        )
        .unwrap();
        assert_eq!(
            board_kv(&empty).unwrap(),
            "orphan_request_rows=0\nnext_up_blocked=2\nstale_urgent_d=0\nurgent_per_board=0\ndone_inline_old=0\n"
        );
        assert!(board_kv(&json::parse(r#"{"orphans":true}"#).unwrap()).is_err());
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

    fn local<'a>(cost: Option<&'a str>, dups: Option<&'a str>, stock: Option<&'a str>) -> String {
        let all = local_figures(&Local {
            t: 10_000,
            doctor: None,
            cost,
            cost_oldest: 5_000,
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
        let l = |doctor| Local {
            t: 0,
            doctor,
            cost: None,
            cost_oldest: 0,
            dups: None,
            stock: None,
            stock_max_s: 0,
        };
        assert!(local_figures(&l(Some(doc))).starts_with("doctor_fail=4\nestimated_token_share="));
        assert!(local_figures(&l(Some(""))).starts_with("doctor_fail=0\n"));
        assert!(local_figures(&l(None)).starts_with("doctor_fail=?\n"));
    }

    #[test]
    fn local_figures_read_each_source_as_the_bash_did() {
        let stock = "# scanned 9000 host\nover a\nover b\nx_fn_over_cap=2\ny_fn_over_cap=3\nz fn_over_cap=9\n";
        assert_eq!(
            local(
                Some(r#"{"as_of_epoch":6000,"coverage":{"estimated_token_share":0.25}}"#),
                Some(r#"{"pairs":4}"#),
                Some(stock)
            ),
            "estimated_token_share=0.25\ndup_pairs=4\ncopy_stock_over=2\nfn_over_cap=5\n"
        );
        // stale cost, no share, a missing file; failed or non-number dups; old, unstamped or pre-count scans
        assert!(
            local(Some(r#"{"as_of_epoch":10}"#), None, None).starts_with(
                "estimated_token_share=?\ndup_pairs=?\ncopy_stock_over=?\nfn_over_cap=?\n"
            )
        );
        assert!(local(
            Some(r#"{"as_of_epoch":6000}"#),
            Some(r#"{"pairs":"4"}"#),
            None
        )
        .starts_with("estimated_token_share=?\ndup_pairs=?\n"));
        assert!(local(None, Some(""), Some("# scanned 1 h\n"))
            .starts_with("estimated_token_share=?\ndup_pairs=?\ncopy_stock_over=?"));
        assert!(local(Some(""), Some("[1]"), Some("over a\n"))
            .starts_with("estimated_token_share=\ndup_pairs=?\ncopy_stock_over=?"));
        assert!(local(
            Some("{\"as_of_epoch\":\"x\",\"coverage\":{\"estimated_token_share\":\"hi\"}}"),
            None,
            Some("# scanned 9500 h\nover a\n")
        )
        .ends_with("estimated_token_share=hi\ndup_pairs=?\ncopy_stock_over=1\nfn_over_cap=?\n"));
        // a value jq cannot index is skipped and marked; text that does not parse ends the read
        let two = r#"[1] {"as_of_epoch":6000,"coverage":{"estimated_token_share":1}} {"#;
        assert!(local(Some(two), None, None).starts_with("estimated_token_share=1\n?\ndup_pairs=?"));
        // a value that cannot be indexed ends the answers with ?
        assert!(local(
            Some(r#"{"as_of_epoch":6000,"coverage":{"estimated_token_share":1}} 3"#),
            None,
            None
        )
        .starts_with("estimated_token_share=1\n?\n"));
    }
}
