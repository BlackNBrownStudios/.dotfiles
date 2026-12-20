//! The canary harvest's joins (canary-harvest.sh): the pass's plan from its config and log, a
//! task built from its git half and its PR's text, and the line a dry run says for it. The git
//! reads, the stack regexes (Oniguruma, which `crate::ere` is not) and canary verify stay bash.

use crate::json::{self, cmp, num, tsv_cell, Value};
use std::cmp::Ordering;

/// canary_harvest's numbers and lists, one `key<TAB>value` line each: `days`, `kept` (this week's
/// kept rows), `left` (verify runs this pass may make), `per_week`, `per_run`, then `seen<TAB>id`
/// for each PR the log has decided on and `project<TAB>name<TAB>stack` for each project. A log
/// that does not read, or holds a row that is not an object, counts as none, as its jq's failure did.
pub fn plan(cfg: &Value, log: &str, week: &str) -> String {
    let rows: Option<Vec<Value>> = json::stream(log)
        .map(|r| {
            r.ok()
                .map(|(v, _)| v)
                .filter(|v| matches!(v, Value::Obj(_) | Value::Null))
        })
        .collect();
    let rows = rows.unwrap_or_default();
    let kept = rows
        .iter()
        .filter(|r| r.at("kept").truthy() && matches!(r.at("week"), Value::Str(w) if w == week))
        .count() as f64;
    let (per_week, per_run) = (cfg.at("per_week"), cfg.at("per_run"));
    let room = per_week.f() - kept;
    let left = if per_run.f() < room {
        per_run.to_json()
    } else {
        num(room)
    };
    let mut out = format!(
        "days\t{}\nkept\t{}\nleft\t{left}\nper_week\t{}\nper_run\t{}\n",
        cfg.or("days", &Value::Num(7.0)).text(),
        num(kept),
        per_week.to_json(),
        per_run.to_json()
    );
    let tries = cfg.or("retries", &Value::Num(2.0));
    for g in json::group_by(rows, |r| r.at("id").clone()) {
        let again = g.iter().all(|r| matches!(r.at("retry"), Value::Bool(true)));
        if !again || cmp(&Value::Num(g.len() as f64), tries) != Ordering::Less {
            out += &format!("seen\t{}\n", g[0].at("id").text());
        }
    }
    if let Value::Obj(kv) = cfg.at("projects") {
        for (i, (k, _)) in kv.iter().enumerate() {
            if kv[..i].iter().any(|(e, _)| e == k) {
                continue;
            }
            let Ok(stack) = tsv_cell(cfg.at("projects").at(k)) else {
                break;
            };
            out += &format!("project\t{}\t{stack}\n", json::tsv_escape(k));
        }
    }
    out
}

/// A PR body line the task leaves out: a trailer the fleet writes, or the tool's credit.
fn trailer(line: &str) -> bool {
    let l = line.to_lowercase();
    let lead = [
        "item",
        "task",
        "review",
        "after deploy",
        "dup",
        "split",
        "assumed",
        "co-authored-by",
    ];
    lead.iter()
        .any(|p| l.strip_prefix(p).is_some_and(|r| r.starts_with(':')))
        || l.contains("generated with")
}

/// `gsub("\\s+"; " ") | ltrimstr(" ")`.
fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            gap = true;
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        out.push(ch);
    }
    if gap {
        out.push(' ');
    }
    out.strip_prefix(' ').map(String::from).unwrap_or(out)
}

/// A PR url as the task names it: `owner/repo#N` (the host kept when it is not GitHub's).
fn pr_key(url: &str) -> String {
    let s = ["https://", "http://"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .map_or(url, |r| r.strip_prefix("github.com/").unwrap_or(r));
    let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (head, n) = s.split_at(s.len() - digits);
    match [head.strip_suffix("/pull/"), head.strip_suffix("/pulls/")] {
        [Some(h), _] | [None, Some(h)] if digits > 0 => format!("{h}#{n}"),
        _ => s.to_string(),
    }
}

fn nth(v: &Value, i: usize) -> Result<&Value, String> {
    match v {
        Value::Arr(a) => Ok(a.get(i).unwrap_or(&Value::Null)),
        Value::Null => Ok(&Value::Null),
        v => Err(format!("cannot index {} with a number", v.to_json())),
    }
}

fn string<'a>(v: &'a Value, what: &str) -> Result<&'a str, String> {
    match v {
        Value::Null | Value::Bool(false) => Ok(""),
        Value::Str(s) => Ok(s),
        v => Err(format!("the PR's {what} is {}, not text", v.to_json())),
    }
}

/// harvest_one's task: its id, project, PR key, text (the PR's title and body less its trailers,
/// cut to `max_chars`) and week, then the git half's fields. `pr` is so_pr_view's
/// `[title, body, url]`; a shape that is not that is an error, a PR left for the next pass.
pub fn task(
    git: &Value,
    pr: &Value,
    id: &str,
    project: &str,
    week: &str,
    cfg: &Value,
) -> Result<Value, String> {
    let body = string(nth(pr, 1)?, "body")?;
    let body = body
        .split('\n')
        .filter(|l| !trailer(l))
        .collect::<Vec<_>>()
        .join(" ");
    let body = squeeze(&body);
    let url = string(nth(pr, 2)?, "url")?;
    let text = format!(
        "{}{}",
        nth(pr, 0)?.text(),
        if body.is_empty() {
            String::new()
        } else {
            format!(". {body}")
        }
    );
    let max = cfg.at("max_chars").as_f64().unwrap_or(1500.0);
    let mut out = Value::obj(vec![
        ("id", Value::Str(id.into())),
        ("project", Value::Str(project.into())),
        ("pr", Value::Str(pr_key(url))),
        (
            "task",
            Value::Str(json::head(&text, max.max(0.0) as usize).into()),
        ),
        ("harvested", Value::Str(week.into())),
    ]);
    match git {
        Value::Obj(kv) => kv.iter().for_each(|(k, v)| out.put(k, v.clone())),
        Value::Null => {}
        v => {
            return Err(format!(
                "the task's git half is {}, not an object",
                v.to_json()
            ))
        }
    }
    Ok(out)
}

/// jq's `@sh` of one value.
fn sh(v: &Value) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(format!("'{}'", s.replace('\'', "'\\''"))),
        Value::Arr(_) | Value::Obj(_) => {
            Err(format!("{} can not be escaped for shell", v.to_json()))
        }
        v => Ok(v.to_json()),
    }
}

/// A dry run's line for a task it would verify.
pub fn dry(t: &Value) -> Result<String, String> {
    let o = t.at("oracle");
    let cmd = o
        .at("cmd")
        .items()
        .iter()
        .map(sh)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!(
        "{} pts, {} new tests, lays {} files, runs {}",
        t.at("pts").text(),
        num(t.at("accept").len()),
        num(o.at("paths").len()),
        cmd.join(" ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn plan_counts_the_week_and_the_decided() {
        let cfg = v(
            r#"{"per_week":5,"per_run":2,"retries":2,"projects":{"a":"rust","b":"go","a":"py"},"stacks":{}}"#,
        );
        let log = concat!(
            r#"{"id":"x","week":"2026w51","kept":true}"#,
            r#"{"id":"y","week":"2026w51","kept":false,"retry":true}"#,
            r#"{"id":"z","week":"2026w50","kept":true}"#,
            r#"{"id":"y","week":"2026w51","kept":false,"retry":true}"#,
            r#"{"id":"w","week":"2026w51","kept":false,"retry":true}"#,
        );
        assert_eq!(
            plan(&cfg, log, "2026w51"),
            "days\t7\nkept\t1\nleft\t2\nper_week\t5\nper_run\t2\nseen\tx\nseen\ty\nseen\tz\nproject\ta\tpy\nproject\tb\tgo\n"
        );
        let full = plan(&cfg, "not json", "2026w51");
        assert!(full.starts_with("days\t7\nkept\t0\nleft\t2\n") && !full.contains("seen"));
    }

    #[test]
    fn task_drops_trailers_and_keys_the_pr() {
        let pr = v(
            r#"["Fix it","Body  line\nItem: ar-1\nmore\ttext\n\nGenerated with Claude","https://github.com/o/r/pull/12"]"#,
        );
        let git = v(
            r#"{"base":"b","merge":"m","pts":2,"accept":["t1"],"oracle":{"paths":["x"],"cmd":["go","it's"]}}"#,
        );
        let t = task(&git, &pr, "p-pr12", "p", "2026w51", &v("{}")).unwrap();
        assert_eq!(
            t.to_json(),
            r#"{"id":"p-pr12","project":"p","pr":"o/r#12","task":"Fix it. Body line more text ","harvested":"2026w51","base":"b","merge":"m","pts":2,"accept":["t1"],"oracle":{"paths":["x"],"cmd":["go","it's"]}}"#
        );
        assert_eq!(
            dry(&t).unwrap(),
            r#"2 pts, 1 new tests, lays 1 files, runs 'go' 'it'\''s'"#
        );
        assert_eq!(pr_key("https://forge.x/o/r/pulls/7"), "forge.x/o/r#7");
        let cut = task(&git, &pr, "i", "p", "w", &v(r#"{"max_chars":3}"#)).unwrap();
        assert_eq!(cut.at("task").as_str(), Some("Fix"));
        assert!(task(&git, &v(r#"{"title":"x"}"#), "i", "p", "w", &v("{}")).is_err());
    }
}
