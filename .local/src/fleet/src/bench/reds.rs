//! The reds math reds.sh ran as jq: each red fix's outcome and due time and each cleanup merge's
//! (reds_json), the KPI lines (reds_counts) and the reds table (cmd_reds). reds.sh keeps the
//! reads: the queue items, the live reds, the holds, the parsed and routed titles, the watches.
//! A value jq could not have read the same way (a title or tags that are not text, a time that is
//! not a string) fails the call, as it failed the jq.

use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;

type R<T> = Result<T, String>;

/// What reds_json gathered beside the queue items, and its settings.
pub struct Facts {
    /// The keys of what is red now: a red's title starts with one.
    pub live: Vec<String>,
    /// Each watch's last trip, by name.
    pub watches: Value,
    /// The cleanup holds, each with the merges it holds.
    pub holds: Value,
    /// Each red title's area and name (`notes row parse`).
    pub parsed: Value,
    /// Each red title routed elsewhere, with the outcome that names.
    pub alerted: Value,
    /// Each quarantined watch, with when its quarantine was taken.
    pub quarantined: Value,
    pub now: f64,
    /// How long a merged cleanup holds before it reads held.
    pub hold_s: f64,
    /// Merged fixes it takes before a fix in hand gets a due time.
    pub samples: f64,
}

/// jq's `ep` (fleet-bench's JQ_LIB): null and "" are no time, a string its epoch or none, and
/// anything else fails as jq's `sub` does.
pub fn ep(v: &Value) -> R<Option<f64>> {
    match v {
        Value::Null => Ok(None),
        Value::Str(s) if s.is_empty() => Ok(None),
        Value::Str(s) => Ok(clock::iso_epoch(s).map(|t| t as f64)),
        other => Err(format!("{} is not a time", other.to_json())),
    }
}

/// `.key` where jq could index: an object's value, null's null; anything else fails.
fn key<'a>(v: &'a Value, k: &str) -> R<&'a Value> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(k)),
        other => Err(format!("cannot index {} with {k}", other.to_json())),
    }
}

/// `$obj[$k]` for a string key: null in null, the key's value in an object; anything else fails.
fn lookup<'a>(obj: &'a Value, k: &Value) -> R<&'a Value> {
    match (obj, k) {
        (Value::Null, _) => Ok(&Value::Null),
        (Value::Obj(_), Value::Str(s)) => Ok(obj.at(s)),
        _ => Err(format!(
            "cannot index {} with {}",
            obj.to_json(),
            k.to_json()
        )),
    }
}

/// `.[]` of an array; anything else fails.
fn each(v: &Value) -> R<&[Value]> {
    match v {
        Value::Arr(a) => Ok(a),
        other => Err(format!("cannot iterate over {}", other.to_json())),
    }
}

/// `.k // ""` as text: null and false read as "", a string as itself; anything else fails.
fn text_or_empty<'a>(item: &'a Value, k: &str) -> R<&'a str> {
    match key(item, k)? {
        Value::Null | Value::Bool(false) => Ok(""),
        Value::Str(s) => Ok(s),
        other => Err(format!("{k} {} is not text", other.to_json())),
    }
}

/// JQ_LIB's `tagged($t)`: the item's space-separated tags hold `t`.
fn tagged(item: &Value, t: &str) -> R<bool> {
    Ok(format!(" {} ", text_or_empty(item, "tags")?).contains(&format!(" {t} ")))
}

/// `.title // .task // ""`, which must be text.
fn title(item: &Value) -> R<&str> {
    let t = [item.at("title"), item.at("task")]
        .into_iter()
        .find(|v| v.truthy())
        .unwrap_or(&Value::Null);
    match t {
        Value::Null => Ok(""),
        Value::Str(s) => Ok(s),
        other => Err(format!("title {} is not text", other.to_json())),
    }
}

/// The first `n` codepoints of `s` (jq's `.[0:n]` on a string).
fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// The board row the item works as, its id alone (ar-5133): its row:, else the row it was
/// promoted from, past its last `:`; null when that is empty.
fn rowid(item: &Value) -> R<Value> {
    let row = match item.at("row") {
        Value::Null | Value::Bool(false) => "",
        Value::Str(s) => s.as_str(),
        other => return Err(format!("row {} is not text", other.to_json())),
    };
    let r = if !row.is_empty() {
        row
    } else {
        text_or_empty(item, "from")?
            .strip_prefix("board:")
            .unwrap_or("")
    };
    let id = r.rsplit(':').next().unwrap_or("");
    Ok(if id.is_empty() {
        Value::Null
    } else {
        Value::Str(id.into())
    })
}

/// The first `cause:<word>` tag, or null.
fn cause(tags: &str) -> Value {
    let s = format!(" {tags} ");
    let mut from = 0;
    while let Some(i) = s[from..].find(" cause:") {
        let at = from + i + " cause:".len();
        let word = s[at..].split(' ').next().unwrap_or("");
        if !word.is_empty() {
            return Value::Str(word.into());
        }
        from += i + 1;
    }
    Value::Null
}

/// `{slug, ...}`: each key's value in the item, null when it has none.
fn pick(item: &Value, keys: &[&str]) -> Vec<(String, Value)> {
    keys.iter()
        .map(|k| (k.to_string(), item.at(k).clone()))
        .collect()
}

fn s(t: &str) -> Value {
    Value::Str(t.into())
}

/// What a merged cleanup did: its red went red again (a hold's merge), recovered (a hold fix
/// names it), is holding (merged less than the hold ago) or held.
fn cleanup_row(item: &Value, went: &[&Value], held: &[&str], f: &Facts) -> R<Value> {
    let slug = item.at("slug");
    let outcome = if went.contains(&slug) {
        "went red"
    } else if held
        .iter()
        .any(|t| t.contains(&format!(" {} (", slug.text())))
    {
        "recovered"
    } else if f.now - ep(item.at("finished"))?.unwrap_or(0.0) < f.hold_s {
        "holding"
    } else {
        "held"
    };
    let mut kv = pick(item, &["slug"]);
    kv.push(("row".into(), rowid(item)?));
    kv.push(("project".into(), item.or("project", &s("")).clone()));
    kv.push((
        "red".into(),
        s(&format!("cleanup {}", head(title(item)?, 60))),
    ));
    kv.push(("cause".into(), Value::Null));
    kv.extend(pick(item, &["state", "queued", "finished", "pr", "merged"]));
    kv.push(("fix_min".into(), Value::Null));
    kv.push(("cleanup".into(), Value::Bool(true)));
    kv.push(("outcome".into(), s(outcome)));
    Ok(Value::Obj(kv))
}

/// `(x // 0) > fin` in jq's order of values.
fn after(x: &Value, fin: f64) -> bool {
    let x = if x.truthy() {
        x.clone()
    } else {
        Value::Num(0.0)
    };
    json::cmp(&x, &Value::Num(fin)) == Ordering::Greater
}

/// A merged fix's outcome: fixed while nothing it was queued for is red; else its route's word
/// when its title is routed; owned when its watch was quarantined after the merge; came back when
/// its watch tripped after the merge; else still red.
fn merged_outcome(t: &str, parsed: &Value, red: bool, fin: Option<f64>, f: &Facts) -> R<Value> {
    if !red {
        return Ok(s("fixed"));
    }
    let routed = lookup(&f.alerted, &s(&t.replace('\n', " ")))?;
    if *routed != Value::Null {
        return Ok(routed.clone());
    }
    let (area, name) = (key(parsed, "area")?, key(parsed, "name")?);
    if let (true, Some(fin)) = (*area == s("watch"), fin) {
        if after(lookup(&f.quarantined, name)?, fin) {
            return Ok(s("owned"));
        }
        if after(lookup(&f.watches, name)?, fin) {
            return Ok(s("came back"));
        }
    }
    Ok(s("still red"))
}

/// A red fix's outcome: queued, fixing, the merged outcome, cancelled, needs merge, cleared or no fix.
fn outcome(
    item: &Value,
    t: &str,
    parsed: &Value,
    red: bool,
    fin: Option<f64>,
    f: &Facts,
) -> R<Value> {
    let is = |k: &str, v: &str| *item.at(k) == s(v);
    Ok(s(if is("state", "queued") {
        "queued"
    } else if !is("state", "done") {
        "fixing"
    } else if *item.at("merged") != Value::Null {
        return merged_outcome(t, parsed, red, fin, f);
    } else if is("status", "cancelled") {
        "cancelled"
    } else if *item.at("pr") != Value::Null {
        "needs merge"
    } else if is("status", "ok") {
        "cleared"
    } else {
        "no fix"
    }))
}

/// One red fix's row, without its due time.
fn red_row(item: &Value, f: &Facts) -> R<Value> {
    let t = title(item)?;
    let parsed = lookup(&f.parsed, &s(&t.replace('\n', " ")))?;
    let parsed = if parsed.truthy() {
        parsed
    } else {
        &Value::Obj(Vec::new())
    };
    let cause = cause(text_or_empty(item, "tags")?);
    let red = f.live.iter().any(|k| t.starts_with(k.as_str()));
    let fin = ep(item.at("finished"))?;
    let name = key(parsed, "name")?;
    let label = if name.truthy() {
        format!("{} {}", key(parsed, "area")?.text(), name.text())
    } else {
        head(t, 60).to_string()
    };
    let fix_min = match (*item.at("merged") != Value::Null, fin) {
        (true, Some(fin)) => match ep(item.at("queued"))? {
            Some(q) => Value::Num(((fin - q) / 60.0).floor()),
            None => Value::Null,
        },
        _ => Value::Null,
    };
    let mut kv = pick(item, &["slug"]);
    kv.push(("row".into(), rowid(item)?));
    kv.push(("project".into(), item.or("project", &s("")).clone()));
    kv.push(("red".into(), s(&label)));
    kv.push(("cause".into(), cause));
    kv.extend(pick(
        item,
        &["state", "session", "queued", "finished", "pr", "merged"],
    ));
    kv.push(("fix_min".into(), fix_min));
    kv.push(("outcome".into(), outcome(item, t, parsed, red, fin, f)?));
    Ok(Value::Obj(kv))
}

/// The fix minutes 9 in 10 of the merged fixes took (nearest rank); none with fewer than
/// `samples` of them.
fn p90(reds: &[Value], samples: f64) -> Option<f64> {
    let mut m: Vec<f64> = reds
        .iter()
        .filter_map(|r| r.at("fix_min").as_f64())
        .collect();
    m.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let n = m.len() as f64;
    if m.is_empty() || n < samples {
        return None;
    }
    m.get(((n * 0.9).ceil() - 1.0) as usize).copied()
}

/// reds_json's rows: each red fix's (with its due time: a fix in hand is due once it has taken
/// as long as 9 in 10 of the window's merged fixes did, counted from when it was queued), then
/// each merged cleanup's.
pub fn rows(items: &Value, f: &Facts) -> R<Vec<Value>> {
    let items = each(items)?;
    let (mut reds, mut cleanups, mut held) = (Vec::new(), Vec::new(), Vec::new());
    for it in items {
        if tagged(it, "red")? {
            let t = title(it)?;
            if t.starts_with("fix(hold): ") {
                held.push(t);
            }
            reds.push(it);
        } else if tagged(it, "cleanup")? && it.or("merged", &s("")) != &s("") {
            cleanups.push(it);
        }
    }
    let mut went = Vec::new();
    for h in each(&f.holds)? {
        for m in each(key(h, "merges")?)? {
            went.push(key(m, "slug")?);
        }
    }
    let cleanups = cleanups
        .into_iter()
        .map(|it| cleanup_row(it, &went, &held, f))
        .collect::<R<Vec<_>>>()?;
    let reds = reds
        .into_iter()
        .map(|it| red_row(it, f))
        .collect::<R<Vec<_>>>()?;
    let p90 = p90(&reds, f.samples);
    let mut out = Vec::with_capacity(reds.len() + cleanups.len());
    for r in reds {
        let in_hand = [s("queued"), s("fixing")].contains(r.at("outcome"));
        let due = match p90.filter(|_| in_hand) {
            Some(p) => ep(r.at("queued"))?.map_or(Value::Null, |q| Value::Num(q + p * 60.0)),
            None => Value::Null,
        };
        let Value::Obj(mut kv) = r else {
            unreachable!()
        };
        kv.push(("due".into(), due));
        out.push(Value::Obj(kv));
    }
    out.extend(cleanups);
    Ok(out)
}

/// reds_counts' KPI lines over `rows`: merged fixes whose red is back or never went, finished
/// since `fix` (`?` when `partial`, a hold unread), and the median minutes from queued to merged.
pub fn counts(rows: &[Value], fix: f64, partial: bool) -> R<String> {
    let unfixed = if partial {
        "?".to_string()
    } else {
        let mut n = 0;
        for r in rows {
            let o = key(r, "outcome")?;
            if (*o == s("still red") || *o == s("came back"))
                && ep(r.at("finished"))?.unwrap_or(fix) >= fix
            {
                n += 1;
            }
        }
        n.to_string()
    };
    let mut m = Vec::new();
    for r in rows {
        let v = key(r, "fix_min")?;
        if v.truthy() {
            m.push(v);
        }
    }
    m.sort_by(|a, b| json::cmp(a, b));
    let p50 = m
        .get(m.len().saturating_sub(1) / 2)
        .map_or("?".to_string(), |v| v.text());
    Ok(format!("reds_unfixed={unfixed}\nred_fix_min_p50={p50}\n"))
}

/// `N outcome, ...` for a set of rows, by outcome in jq's order.
fn words(rows: &[&Value]) -> String {
    let mut by: Vec<&Value> = rows.iter().map(|r| r.at("outcome")).collect();
    by.sort_by(|a, b| json::cmp(a, b));
    let mut out: Vec<(usize, &Value)> = Vec::new();
    for o in by {
        match out.last_mut() {
            Some((n, last)) if *last == o => *n += 1,
            _ => out.push((1, o)),
        }
    }
    let parts: Vec<String> = out
        .iter()
        .map(|(n, o)| format!("{n} {}", o.text()))
        .collect();
    parts.join(", ")
}

/// cmd_reds' text over `rows`: a count of red fixes and of cleanup merges in `days`, each by
/// outcome, then a row a line.
pub fn table(rows: &[Value], days: &str) -> R<String> {
    let (c, f): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|r| r.at("cleanup").truthy());
    let mut out = String::new();
    let plural = |n: usize, one: &str, many: &str| if n == 1 { one } else { many }.to_string();
    if !f.is_empty() {
        let fix = plural(f.len(), "fix", "fixes");
        out += &format!("{} red {fix} in {days}d: {}\n", f.len(), words(&f));
    }
    if !c.is_empty() {
        let merge = plural(c.len(), "merge", "merges");
        out += &format!("{} cleanup {merge} in {days}d: {}\n", c.len(), words(&c));
    }
    out += "\n| item | red | outcome | queued | fix min | PR |\n|---|---|---|---|---|---|\n";
    for r in rows {
        let queued = match key(r, "queued")? {
            Value::Null | Value::Bool(false) => "-",
            Value::Str(q) => head(q, 16),
            other => return Err(format!("queued {} is not text", other.to_json())),
        };
        let or_dash = |k: &str| r.or(k, &s("-")).text();
        out += &format!(
            "| {} | {} | {} | {queued} | {} | {} |\n",
            r.at("slug").text(),
            r.at("red").text(),
            r.at("outcome").text(),
            or_dash("fix_min"),
            or_dash("pr")
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn facts(live: &[&str], parsed: &str) -> Facts {
        Facts {
            live: live.iter().map(|s| s.to_string()).collect(),
            watches: v(r#"{"w1":2000000000}"#),
            holds: v(r#"[{"merges":[{"slug":"c-went"}]}]"#),
            parsed: v(parsed),
            alerted: v(r#"{"routed red":"alert route"}"#),
            quarantined: v("{}"),
            now: 1_796_741_527.0,
            hold_s: 86_400.0,
            samples: 2.0,
        }
    }

    #[test]
    fn ep_cuts_a_fraction_and_reads_null_and_empty_as_no_time() {
        assert_eq!(
            ep(&v(r#""2026-12-08T14:52:07.5Z""#)),
            Ok(Some(1_796_741_527.0))
        );
        assert_eq!(ep(&v("null")), Ok(None));
        assert_eq!(ep(&v(r#""""#)), Ok(None));
        assert_eq!(ep(&v(r#""soon""#)), Ok(None));
        assert!(ep(&v("5")).is_err());
    }

    #[test]
    fn rowid_and_cause_read_the_last_segment_and_the_first_cause() {
        assert_eq!(rowid(&v(r#"{"row":"agent-runtime:ar-1"}"#)), Ok(s("ar-1")));
        assert_eq!(rowid(&v(r#"{"from":"board:x:ar-2"}"#)), Ok(s("ar-2")));
        assert_eq!(rowid(&v(r#"{"from":"chat"}"#)), Ok(Value::Null));
        assert_eq!(rowid(&v(r#"{"row":"x:"}"#)), Ok(Value::Null));
        assert!(rowid(&v(r#"{"row":5}"#)).is_err());
        assert_eq!(cause("red cause: cause:ci #x"), s("ci"));
        assert_eq!(cause("red"), Value::Null);
    }

    #[test]
    fn a_red_reads_fixed_still_red_routed_or_came_back_and_a_fix_in_hand_gets_a_due_time() {
        let items = v(r#"[
          {"slug":"a","tags":"red cause:ci","title":"gone red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"},
          {"slug":"b","tags":"red","title":"live red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T10:30:00Z"},
          {"slug":"c","tags":"red","title":"routed red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T12:00:00Z"},
          {"slug":"d","tags":"red","title":"watch trip","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T10:10:00Z"},
          {"slug":"e","tags":"red","title":"new","state":"queued","queued":"2026-12-08T13:00:00Z"},
          {"slug":"f","tags":"red","title":"old","state":"done","status":"cancelled"},
          {"slug":"g","tags":"x"}]"#);
        let f = facts(
            &["live", "routed", "watch"],
            r#"{"watch trip":{"area":"watch","name":"w1"}}"#,
        );
        let got: Vec<String> = rows(&items, &f)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        let outcome = |i: usize| v(&got[i]).at("outcome").text();
        assert_eq!(
            (0..6).map(outcome).collect::<Vec<_>>(),
            [
                "fixed",
                "still red",
                "alert route",
                "came back",
                "queued",
                "cancelled"
            ]
        );
        assert_eq!(
            got[0],
            r#"{"slug":"a","row":null,"project":"","red":"gone red","cause":"ci","state":"done","session":null,"queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z","pr":null,"merged":"m","fix_min":60,"outcome":"fixed","due":null}"#
        );
        assert_eq!(v(&got[3]).at("red"), &s("watch w1"));
        // fix minutes 10, 30, 60, 120: the 90th percentile by nearest rank is 120
        assert_eq!(
            v(&got[4]).at("due").as_f64(),
            Some(1_796_734_800.0 + 7200.0)
        );
        assert_eq!(got.len(), 6);
    }

    #[test]
    fn a_cleanup_reads_went_red_recovered_holding_or_held() {
        let items = v(r#"[
          {"slug":"c-went","tags":"cleanup","title":"t","merged":"m","finished":"2026-12-08T14:00:00Z"},
          {"slug":"c-rec","tags":"cleanup","title":"t","merged":"m","finished":"2020-01-01T00:00:00Z"},
          {"slug":"c-hold","tags":"cleanup","title":"t","merged":"m","finished":"2026-12-08T14:00:00Z"},
          {"slug":"c-old","tags":"cleanup","title":"t","merged":"m","finished":"2020-01-01T00:00:00Z"},
          {"slug":"c-open","tags":"cleanup","title":"t","merged":""},
          {"slug":"h","tags":"red","title":"fix(hold): x c-rec (y)","state":"queued"}]"#);
        let got = rows(&items, &facts(&[], "{}")).unwrap();
        let outcomes: Vec<String> = got.iter().map(|r| r.at("outcome").text()).collect();
        assert_eq!(
            outcomes,
            ["queued", "went red", "recovered", "holding", "held"]
        );
        assert_eq!(got[1].at("red"), &s("cleanup t"));
        assert_eq!(got[1].at("cleanup"), &Value::Bool(true));
    }

    #[test]
    fn a_title_or_time_jq_could_not_read_fails_the_rows() {
        let f = facts(&[], "{}");
        assert!(rows(&v(r#"[{"tags":"red","title":5}]"#), &f).is_err());
        assert!(rows(&v(r#"[{"tags":"red","title":"t","finished":1}]"#), &f).is_err());
        assert!(rows(&v(r#"[{"tags":7}]"#), &f).is_err());
        assert!(rows(&v("{}"), &f).is_err());
    }

    #[test]
    fn counts_and_table_read_the_rows() {
        let rows = [
            v(
                r#"{"slug":"a","red":"r a","outcome":"still red","finished":"2026-12-08T11:00:00Z","fix_min":60,"queued":"2026-12-08T10:00:00.123Z","pr":"o/r#1"}"#,
            ),
            v(r#"{"slug":"b","red":"r b","outcome":"fixed","fix_min":10}"#),
            v(r#"{"slug":"c","red":"cleanup c","outcome":"held","cleanup":true}"#),
        ];
        assert_eq!(
            counts(&rows, 0.0, false).unwrap(),
            "reds_unfixed=1\nred_fix_min_p50=10\n"
        );
        assert_eq!(
            counts(&rows, 2e9, true).unwrap(),
            "reds_unfixed=?\nred_fix_min_p50=10\n"
        );
        assert_eq!(
            counts(&[], 0.0, false).unwrap(),
            "reds_unfixed=0\nred_fix_min_p50=?\n"
        );
        assert_eq!(
            table(&rows, "7").unwrap(),
            "2 red fixes in 7d: 1 fixed, 1 still red\n1 cleanup merge in 7d: 1 held\n\n\
             | item | red | outcome | queued | fix min | PR |\n|---|---|---|---|---|---|\n\
             | a | r a | still red | 2026-12-08T10:00 | 60 | o/r#1 |\n\
             | b | r b | fixed | - | 10 | - |\n\
             | c | cleanup c | held | - | - | - |\n"
        );
    }
}
