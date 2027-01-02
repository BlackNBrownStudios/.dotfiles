//! The rules register's math, and the ledger's `--json` and baseline check. native/rules_run.rs and
//! native/ledger_run.rs do the reads: they anchor each row, run its measure and resolve its enforcer, and
//! hand those facts here. A field that is not the type the register promises (a source that is not text,
//! a row with no facts) fails the call.

use super::R;
use fleet_base::ere::has_word;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;

static EMPTY: Value = Value::Str(String::new());

/// `row.key // ""` as text: a missing, null or false field is "", any other non-text fails.
pub(super) fn text_or_empty(row: &Value, key: &str) -> R<String> {
    match row.or(key, &EMPTY) {
        Value::Str(s) => Ok(s.clone()),
        v => Err(format!("{key} {} is not text", v.to_json())),
    }
}

/// `put` on an object: the key's value replaced where the key stands, else appended (jq's `+` and
/// `.k = v`); an object read with a repeated key keeps its last value at the first place.
fn put(row: &mut Value, key: &str, v: Value) {
    if let Value::Obj(kv) = row {
        match kv.iter().position(|(k, _)| k == key) {
            Some(i) => {
                kv[i].1 = v;
                let mut at = 0;
                kv.retain(|(k, _)| {
                    at += 1;
                    k != key || at == i + 1
                });
            }
            None => kv.push((key.to_string(), v)),
        }
    }
}

/// An object read with every key once: the last value of a repeated key, at the first one's place.
fn once(v: &Value) -> R<Value> {
    let Value::Obj(kv) = v else {
        return Err(format!("a register row is not an object: {}", v.to_json()));
    };
    let mut out = Value::Obj(Vec::new());
    for (k, v) in kv {
        put(&mut out, k, v.clone());
    }
    Ok(out)
}

/// jq's `ascii_downcase | gsub("[^a-z0-9]+"; " ") | gsub("^ +| +$"; "")`.
fn norm(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// `sub("^~"; home)`.
pub(super) fn home_sub(s: &str, home: &str) -> String {
    match s.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => s.to_string(),
    }
}

/// jq's `test("\\.md$")`: Oniguruma's Perl_NT `$` also stands before one final newline.
fn ends_md(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.ends_with(".md")
}

/// A measure that counts or lists on its own: `\bwc\b|grep -c|\bstat\b|\bfind\b`.
fn counts_itself(measure: &str) -> bool {
    has_word(measure, "wc")
        || measure.contains("grep -c")
        || has_word(measure, "stat")
        || has_word(measure, "find")
}

/// What native/rules_run.rs read of one row.
#[derive(Clone, Default)]
pub struct Facts {
    /// The rule's text is still in its source; None when the source is not on this machine.
    pub anchored: Option<bool>,
    /// What the measure printed.
    pub value: String,
    /// GitHub did not answer the measure.
    pub limited: bool,
    /// What `enforced_by` names (rules_run.rs `enforcer`).
    pub enforcer: &'static str,
    /// Why the measure printed no number.
    pub why: String,
}

/// The register's global rows: the `.source` of each row in `globals` (a colon list, `~` the
/// home), as each of their anchors, normalised, that is 20 codepoints or more.
fn global_anchors(rows: &[Value], gl: &[String], home: &str) -> R<Vec<String>> {
    let mut out = Vec::new();
    for r in rows {
        if gl.contains(&home_sub(&text_or_empty(r, "source")?, home)) {
            let a = norm(&text_or_empty(r, "anchor")?);
            if a.chars().count() >= 20 {
                out.push(a);
            }
        }
    }
    Ok(out)
}

/// The `layer` text of a row: why its source file is the wrong layer, or "". It holds "narrowest layer
/// that covers every repo a rule applies to" (global CLAUDE.md) to a test. A row sourced in a global file
/// (RULES_GLOBAL_SOURCES) carries `applies`: "all" (a rule about how a session works anywhere) or the two
/// or more repos that need it; one repo means the rule belongs in that repo's own file. A rule row sourced
/// anywhere else whose anchor is a global row's anchor (or contains it, 20 characters or more, ignoring
/// case and punctuation) restates the wider layer; one that must stand alone says why in `layer_waiver`
/// (fleet-platform: teammates read its AGENTS.md without ours).
fn layer(r: &Value, src: &str, gl: &[String], ganchors: &[String]) -> R<String> {
    let applies = r.at("applies");
    if gl.iter().any(|g| g == src) {
        return Ok(match applies {
            Value::Str(s) if s == "all" => String::new(),
            Value::Arr(a) => {
                let n = json::distinct(a);
                let strings = a
                    .iter()
                    .all(|v| matches!(v, Value::Str(s) if !s.is_empty()));
                if n >= 2 && strings {
                    String::new()
                } else {
                    format!("applies lists {n} distinct repo(s); a rule for fewer than 2 belongs in that repo's own file")
                }
            }
            _ => "names no applies: give \"all\" or the repos that need it".into(),
        });
    }
    let waived = *r.at("layer_waiver") != EMPTY && r.at("layer_waiver").truthy();
    if *r.at("form") == Value::Str("rule".into()) && !waived {
        let a = norm(&text_or_empty(r, "anchor")?);
        if a.chars().count() >= 20 && ganchors.iter().any(|g| a.contains(g) || g.contains(&a)) {
            return Ok("restates a global row; keep the global one and link to it, or give layer_waiver the reason this file must stand alone".into());
        }
    }
    Ok(String::new())
}

/// The row with the facts read of it set on it.
fn with_facts(row: &Value, seen: &Facts) -> R<Value> {
    let mut r = once(row)?;
    let anchored = seen.anchored.map_or(Value::Null, Value::Bool);
    put(&mut r, "anchored", anchored);
    let value = json::tonumber(&seen.value).unwrap_or(Value::Null);
    put(&mut r, "value", value);
    put(&mut r, "limited", Value::Bool(seen.limited));
    put(&mut r, "enforcer", Value::Str(seen.enforcer.into()));
    put(&mut r, "err", Value::Str(seen.why.clone()));
    Ok(r)
}

/// Whether a bounded row's measure reads its own source file (so its bound copies the reading).
fn restates(r: &Value, raw: &str, src: &str, home: &str) -> R<bool> {
    let bounded = *r.at("max") != Value::Null || *r.at("min") != Value::Null;
    if !(bounded && !raw.is_empty() && *r.at("measure") != Value::Null) {
        return Ok(false);
    }
    let m = r.at("measure").as_str().ok_or("measure is not text")?;
    let reads = m
        .replace("${HOME}", "~")
        .replace("$HOME", "~")
        .replace('~', home);
    Ok(!counts_itself(m) && reads.contains(src))
}

/// Whether a bounded row's value is inside its bounds: null for any other row.
fn holds(r: &Value) -> Value {
    let (v, max, min) = (r.at("value"), r.at("max"), r.at("min"));
    if (*max == Value::Null && *min == Value::Null) || *v == Value::Null {
        return Value::Null;
    }
    let within = (*max == Value::Null || json::cmp(v, max) != Ordering::Greater)
        && (*min == Value::Null || json::cmp(v, min) != Ordering::Less);
    Value::Bool(within)
}

/// Whether no check holds the row: its enforcer is missing, bad or dead. It is judged wherever the
/// row's source is, since the enforcer is a path of its own (ar-13464).
fn unheld(r: &Value) -> bool {
    matches!(r.at("enforcer").as_str(), Some("missing" | "bad" | "dead"))
}

/// The first of the states a derived row is in.
fn state_name(r: &Value) -> &'static str {
    let flag = |k: &str| *r.at(k) == Value::Bool(true);
    let unheld = unheld(r);
    let anchored = r.at("anchored");
    if *anchored == Value::Bool(false) {
        "stale"
    } else if !unheld && (*anchored == Value::Null || flag("limited")) {
        "absent"
    } else if flag("dead") {
        "dead"
    } else if flag("restates") {
        "restates"
    } else if flag("moved") {
        "moved"
    } else if *r.at("layer") != EMPTY {
        "layer"
    } else if unheld {
        "enforcer"
    } else {
        "ok"
    }
}

/// One register row with the facts read of it, and its derived fields, in the order readers know.
fn state(row: &Value, seen: &Facts, gl: &[String], ganchors: &[String], home: &str) -> R<Value> {
    let mut r = with_facts(row, seen)?;
    let raw = text_or_empty(&r, "source")?;
    let src = home_sub(&raw, home);
    let form = match r.at("form") {
        v if v.truthy() => v.clone(),
        _ => Value::Str(if ends_md(&raw) { "rule" } else { "mechanism" }.into()),
    };
    put(&mut r, "form", form);
    let mut enforcer = r.at("enforcer").clone();
    if enforcer.as_str() == Some("none") {
        let own = r.at("form").as_str() == Some("mechanism");
        enforcer = Value::Str(if own { "self" } else { "missing" }.into());
    }
    put(&mut r, "enforcer", enforcer);
    let no_value = *r.at("value") == Value::Null;
    let limited = r.at("limited").truthy() && no_value;
    put(&mut r, "limited", Value::Bool(limited));
    // a source not on this machine (anchored null) ran no measure, so no value is no fault (ar-10318)
    let dead =
        *r.at("measure") != Value::Null && no_value && *r.at("anchored") != Value::Null && !limited;
    put(&mut r, "dead", Value::Bool(dead));
    if !dead {
        put(&mut r, "err", EMPTY.clone());
    }
    text_or_empty(&r, "measure")?;
    let restates = restates(&r, &raw, &src, home)?;
    put(&mut r, "restates", Value::Bool(restates));
    let why = layer(&r, &src, gl, ganchors)?;
    put(&mut r, "layer", Value::Str(why));
    let holds = holds(&r);
    put(&mut r, "holds", holds.clone());
    let calm = *r.at("confidence") != Value::Str("low".into());
    let moved = holds != Value::Null && holds != Value::Bool(calm);
    put(&mut r, "moved", Value::Bool(moved));
    let name = state_name(&r);
    put(&mut r, "state", Value::Str(name.into()));
    Ok(r)
}

/// Each register row with its facts, one a row in the same order, and its derived fields. `globals` is
/// RULES_GLOBAL_SOURCES, a colon list.
pub fn states(register: &[Value], facts: &[Facts], globals: &str, home: &str) -> R<Vec<Value>> {
    let gl: Vec<String> = globals
        .split(':')
        .filter(|g| !g.is_empty())
        .map(|g| home_sub(g, home))
        .collect();
    let ganchors = global_anchors(register, &gl, home)?;
    register
        .iter()
        .zip(facts)
        .map(|(row, seen)| state(row, seen, &gl, &ganchors, home))
        .collect()
}

/// jq's `test("^(ask:[A-Za-z0-9_-]+|human:.{8,}|agent:.{2,})$")`: `$` also stands before one
/// final newline, and `.` is no newline.
fn asked_by_ok(s: &str) -> bool {
    let fits = |t: &str| {
        let word = |rest: &str, n: usize| rest.chars().count() >= n && !rest.contains('\n');
        t.strip_prefix("ask:").is_some_and(|r| {
            !r.is_empty()
                && r.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        }) || t.strip_prefix("human:").is_some_and(|r| word(r, 8))
            || t.strip_prefix("agent:").is_some_and(|r| word(r, 2))
    };
    fits(s) || s.strip_suffix('\n').is_some_and(fits)
}

/// A date that `strptime | mktime | strftime("%Y-%m-%d")` returns unchanged: written
/// `YYYY-MM-DD` (year 1000 or later), and a day that is on the calendar.
/// Whether the bytes read `DDDD-DD-DD` (digits and the two hyphens, ten bytes).
fn ymd_shape(b: &[u8]) -> bool {
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Whether the text is one or more ASCII digits.
fn all_digits(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())
}

fn real_date(s: &str) -> bool {
    let b = s.as_bytes();
    if !ymd_shape(b) {
        return false;
    }
    let (y, m, d) = (&s[..4], &s[5..7], &s[8..]);
    let (y, m, d): (u32, u32, u32) = match (y.parse(), m.parse(), d.parse()) {
        (Ok(y), Ok(m), Ok(d)) => (y, m, d),
        _ => return false,
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    y >= 1000 && (1..=days).contains(&d)
}

/// rules_gate_problem: what is wrong with a gate row (one with an `id`), as lines.
fn gate_problems(row: &Value, today: &str, out: &mut Vec<String>) -> R<()> {
    let id = row.at("id").text();
    let asked = row.or("asked_by", &EMPTY);
    let Value::Str(asked_s) = asked else {
        return Err(format!("asked_by {} is not text", asked.to_json()));
    };
    if !asked_by_ok(asked_s) {
        let shown = row.or("asked_by", &Value::Str("missing".into())).text();
        out.push(format!("gate asked_by: {id}: {shown} is not ask:<id>, human:<their words or the rule that says it> or agent:<PR or incident>"));
    } else if *row.at("routes") == Value::Str("human".into()) && asked_s.starts_with("agent:") {
        let (item, by) = (row.or("remove_item", &EMPTY), row.or("remove_by", &EMPTY));
        if *item == EMPTY || *by == EMPTY {
            out.push(format!("agent route: {id}: it routes work to the human and an agent added it; remove it, get the human's ask, or name the item that removes it (remove_item, remove_by)"));
        } else if json::cmp(row.at("remove_by"), &Value::Str(today.into())) == Ordering::Less {
            out.push(format!(
                "agent route: {id}: its removal by {} was due {}; delete the gate",
                row.at("remove_item").text(),
                row.at("remove_by").text()
            ));
        }
    }
    let added = row.or("added", &EMPTY);
    if !matches!(added, Value::Str(s) if real_date(s)) {
        let shown = row.or("added", &Value::Str("missing".into())).text();
        out.push(format!("gate added: {id}: {shown} is not the YYYY-MM-DD the gate first merged, which rules --new reads"));
    }
    Ok(())
}

/// The last `/` part of a source, as jq's `split("/") | last` (null for no text).
fn file_of(source: &Value) -> R<String> {
    match source {
        Value::Str(s) if s.is_empty() => Ok("null".into()),
        Value::Str(s) => Ok(s.rsplit('/').next().unwrap_or("").to_string()),
        v => Err(format!("source {} cannot be split", v.to_json())),
    }
}

/// One line per row --check fails on. The lines before a row that cannot be read
/// come back with its error, as jq printed them before it failed.
pub fn problems(states: &[Value], today: &str) -> (Vec<String>, Option<String>) {
    let mut out = Vec::new();
    let err = states
        .iter()
        .find_map(|r| row_problems(r, today, &mut out).err());
    (out, err)
}

fn row_problems(r: &Value, today: &str, out: &mut Vec<String>) -> R<()> {
    let f = file_of(r.at("source"))?;
    let (anchor, state) = (r.at("anchor").text(), r.at("state").as_str().unwrap_or(""));
    match state {
        "stale" => out.push(format!("stale: {f}: {anchor}")),
        "dead" => {
            let err = r.at("err");
            let why = if *err != EMPTY { format!(" ({})", err.text()) } else { String::new() };
            out.push(format!("dead measure: {f}: {anchor}{why}"));
        }
        "restates" => out.push(format!("restates: {f}: {anchor}: its bound is a copy of the number its measure reads from {f}; drop max/min, the reading is the number")),
        "moved" => {
            let bound = if *r.at("max") != Value::Null {
                format!("max {}", r.at("max").text())
            } else {
                format!("min {}", r.at("min").text())
            };
            out.push(format!(
                "moved: {f}: {anchor}: {} against {bound}, recorded {}",
                r.at("value").text(),
                r.at("confidence").text()
            ));
        }
        "layer" => out.push(format!("layer: {f}: {anchor}: {}", r.at("layer").text())),
        _ => {}
    }
    if unheld(r) {
        let enforced_by = r.at("enforced_by").text();
        let why = match r.at("enforcer").as_str() {
            Some("missing") => "names no enforced_by; give test:<path>, hook:<path>, ci:<path>, or review when only a reader holds it".to_string(),
            Some("bad") => format!("enforced_by {enforced_by} is not review, test:<path>[::<test name>], hook:<path> or ci:<path>"),
            _ => format!("enforced_by {enforced_by} does not resolve: no such file, or the test name is not in it"),
        };
        out.push(format!("enforcer: {f}: {anchor}: {why}"));
    }
    let form = r.at("form");
    if !["rule", "mechanism"]
        .iter()
        .any(|e| *form == Value::Str((*e).into()))
    {
        out.push(format!(
            "form: {f}: {anchor}: {} is neither rule nor mechanism",
            form.text()
        ));
    }
    if *r.at("id") != Value::Null {
        gate_problems(r, today, out)?;
    }
    Ok(())
}

/// The rows whose `form` is "rule" and whose enforced_by is `review`.
fn prose_only(states: &[Value]) -> usize {
    let (rule, review) = (Value::Str("rule".into()), Value::Str("review".into()));
    states
        .iter()
        .filter(|r| *r.at("form") == rule && *r.at("enforced_by") == review)
        .count()
}

/// rules_prose_problems: the line --check fails on when the prose-only rule rows are not exactly
/// the baseline file's last `review=N`. `baseline` is the file's text (None when unreadable) and
/// `path` what the line calls it. `unregistered` is how many rules have no row: each is one more.
pub fn prose_problems(
    states: &[Value],
    unregistered: usize,
    baseline: Option<&str>,
    path: &str,
) -> R<Option<String>> {
    let n = prose_only(states) + unregistered;
    let base = baseline
        .into_iter()
        .flat_map(|t| t.split('\n'))
        .filter_map(|l| l.strip_prefix("review="))
        .rfind(|d| all_digits(d));
    let base = match base {
        Some(b) => Some(
            b.parse::<usize>()
                .map_err(|_| format!("review={b} is too large"))?,
        ),
        None => None,
    };
    Ok(match base {
        None if n == 0 => None,
        None => Some(format!("prose-only: {n} rules name no check but review, and {path} has no review=N line")),
        Some(b) if n > b => Some(format!("prose-only: {n} rules name no check but review, over the baseline {b}; give the new rule a test, hook or ci enforcer")),
        Some(b) if n < b => Some(format!("prose-only: {n} rules name no check but review, under the baseline {b}; lower review= in {path} to {n}")),
        Some(_) => None,
    })
}

/// rules_summary: the counts, key=value, a line each. `prose_only` is every rule no check holds: the
/// `review` rows and the `unregistered` rules, which have no row.
pub fn summary(states: &[Value], unregistered: usize) -> Vec<String> {
    let n = |k: &str, v: Value| states.iter().filter(|r| *r.at(k) == v).count();
    let s = |v: &str| Value::Str(v.into());
    let measured = states
        .iter()
        .filter(|r| *r.at("holds") != Value::Null)
        .count();
    let limited = states.iter().filter(|r| r.at("limited").truthy()).count();
    let scenarios = states
        .iter()
        .filter(|r| *r.or("scenario", &EMPTY) != EMPTY)
        .count();
    vec![
        format!("rules={}", states.len()),
        format!("invariant={}", n("kind", s("invariant"))),
        format!("provisional={}", n("kind", s("provisional"))),
        format!("confidence_high={}", n("confidence", s("high"))),
        format!("confidence_med={}", n("confidence", s("med"))),
        format!("confidence_low={}", n("confidence", s("low"))),
        format!("keep={}", n("action", s("keep"))),
        format!("rewrite={}", n("action", s("rewrite"))),
        format!("drop={}", n("action", s("drop"))),
        format!("measured={measured}"),
        format!("holds={}", n("holds", Value::Bool(true))),
        format!("past={}", n("holds", Value::Bool(false))),
        format!("mechanisms={}", n("form", s("mechanism"))),
        format!("prose_only={}", prose_only(states) + unregistered),
        format!("unregistered={unregistered}"),
        format!("limited={limited}"),
        format!("scenarios={scenarios}"),
    ]
}

/// rules_scenarios: a line a hard scenario (ok, stale or absent; the source, the scenario, the
/// anchor, tab-separated), and whether none is stale.
pub fn scenarios(states: &[Value]) -> (Vec<String>, bool) {
    let lines: Vec<String> = states
        .iter()
        .filter(|r| *r.or("scenario", &EMPTY) != EMPTY)
        .map(|r| {
            let word = match r.at("anchored") {
                Value::Bool(true) => "ok",
                Value::Bool(false) => "stale",
                _ => "absent",
            };
            let [s, c, a] = ["source", "scenario", "anchor"].map(|k| r.at(k).text());
            format!("{word}\t{s}\t{c}\t{a}")
        })
        .collect();
    let stale = lines.join("\n").lines().any(|l| l.starts_with("stale"));
    (lines, !stale)
}

/// `ledger --json`: the `key=value` lines of the counts as one object, a value that jq's
/// `tonumber` reads as the number it makes, any other as text.
pub fn ledger_json(counts: &str) -> R<Value> {
    let mut obj = Value::Obj(Vec::new());
    let mut lines: Vec<&str> = counts.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    for line in lines {
        let mut parts = if line.is_empty() {
            Vec::new()
        } else {
            line.split('=').collect()
        }
        .into_iter();
        let key = parts
            .next()
            .ok_or("a counts line is empty: jq cannot key an object by null")?;
        let value = match parts.next() {
            Some(v) => json::tonumber(v).unwrap_or_else(|| Value::Str(v.into())),
            None => Value::Null,
        };
        put(&mut obj, key, value);
    }
    Ok(obj)
}

/// ledger_base: the baseline's count for `key`: its last `key=N` line plus each `key+=N` or
/// `key-=N` line after it (each needs a date and a name); the raw value when that is not a
/// number, and `bad delta: <line>` for a delta without a date and name.
pub fn ledger_base(baseline: &str, key: &str) -> String {
    let mut base: Option<&str> = None;
    let mut sum: i128 = 0;
    let prefix = format!("{key}=");
    for line in baseline.split('\n') {
        if line.starts_with(&prefix) {
            base = Some(&line[prefix.len()..]);
            sum = 0;
            continue;
        }
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(sign) = rest.chars().next().filter(|c| matches!(c, '+' | '-')) else {
            continue;
        };
        let Some(rest) = rest[1..].strip_prefix('=') else {
            continue;
        };
        let Some(n) = delta(rest) else {
            return format!("bad delta: {line}");
        };
        sum += if sign == '+' { n } else { -n };
    }
    let base = base.unwrap_or("");
    match base.parse::<i128>() {
        Ok(b) if all_digits(base) => (b + sum).to_string(),
        _ => base.to_string(),
    }
}

/// The count of a delta's `N YYYY-MM-DD name` (what follows `key+=`), or None when it is not one.
fn delta(rest: &str) -> Option<i128> {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (n, tail) = rest.split_at(digits);
    let tail = tail.strip_prefix(' ')?;
    let date = tail.get(..10)?;
    let shaped = ymd_shape(date.as_bytes());
    let name = tail.get(10..)?.strip_prefix(' ')?;
    (digits > 0 && shaped && !name.is_empty() && !name.starts_with(' ')).then_some(())?;
    n.parse().ok()
}

/// The gated counts over their baseline: a line for each that grew, and an `Err` line for one that could
/// not be compared. None means no count grew.
pub fn ledger_check(counts: &str, baseline: &str, keys: &str) -> R<Vec<Result<String, String>>> {
    let mut out = Vec::new();
    for k in keys.split_whitespace() {
        let prefix = format!("{k}=");
        let seen: Vec<&str> = counts
            .split('\n')
            .filter_map(|l| l.strip_prefix(&prefix))
            .collect();
        let joined = seen.iter().map(|l| format!("{l}\n")).collect::<String>();
        let cur: String = joined
            .trim_end_matches('\n')
            .chars()
            .filter(|c| !matches!(c, ' ' | '\t'))
            .collect();
        let base = ledger_base(baseline, k);
        if !all_digits(&base) {
            out.push(Err(format!("baseline has no number for {k}: '{base}'")));
            continue;
        }
        if !all_digits(&cur) {
            out.push(Err(format!("no single count for {k}: '{cur}'")));
            continue;
        }
        let (c, b): (i128, i128) = (
            cur.parse()
                .map_err(|_| format!("{k}: {cur} is too large"))?,
            base.parse()
                .map_err(|_| format!("{k}: {base} is too large"))?,
        );
        if c > b {
            out.push(Ok(format!("{k} grew: {cur} > baseline {base}")));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn facts(
        anchored: Option<bool>,
        value: &str,
        limited: bool,
        enforcer: &'static str,
        why: &str,
    ) -> Facts {
        Facts {
            anchored,
            value: value.into(),
            limited,
            enforcer,
            why: why.into(),
        }
    }

    fn row(register: &str, seen: Facts) -> Value {
        let rows = vec![v(register)];
        let got = states(&rows, &[seen], "/g/CLAUDE.md", "/home/u").unwrap();
        got.into_iter().next().unwrap()
    }

    #[test]
    fn a_row_gets_the_fields_in_the_order_the_jq_set_them() {
        let r = row(
            r#"{"source":"/s/A.md","anchor":"x"}"#,
            facts(Some(true), "", false, "review", ""),
        );
        assert_eq!(
            r.to_json(),
            r#"{"source":"/s/A.md","anchor":"x","anchored":true,"value":null,"limited":false,"enforcer":"review","err":"","form":"rule","dead":false,"restates":false,"layer":"","holds":null,"moved":false,"state":"ok"}"#
        );
    }

    #[test]
    fn the_state_is_the_first_of_stale_absent_dead_restates_moved_layer_enforcer() {
        let f = |anchored, value: &str, limited, enf| facts(anchored, value, limited, enf, "boom");
        let at = |reg: &str, seen: Facts| row(reg, seen).at("state").text();
        let reg = r#"{"source":"/s/A.md","anchor":"x","measure":"m","max":3,"confidence":"high"}"#;
        assert_eq!(at(reg, f(Some(false), "9", false, "ok")), "stale");
        assert_eq!(at(reg, f(None, "9", false, "ok")), "absent");
        assert_eq!(
            at(reg, f(None, "", false, "dead")),
            "enforcer",
            "no source here excuses no dead enforcer (ar-13464)"
        );
        assert_eq!(
            *row(reg, f(None, "", false, "ok")).at("dead"),
            Value::Bool(false),
            "a source not on this machine ran no measure (ar-10318)"
        );
        assert_eq!(at(reg, f(Some(true), "", true, "ok")), "absent", "limited");
        assert_eq!(at(reg, f(Some(true), "", false, "ok")), "dead");
        assert_eq!(at(reg, f(Some(true), "9", false, "ok")), "moved");
        assert_eq!(at(reg, f(Some(true), "2", false, "ok")), "ok");
        assert_eq!(at(reg, f(Some(true), "2", false, "bad")), "enforcer");
        assert_eq!(
            at(reg, f(Some(true), "2", false, "none")),
            "enforcer",
            "none reads as missing"
        );
        let r = row(reg, f(Some(true), "", false, "ok"));
        assert_eq!(r.at("err").text(), "boom", "a dead row keeps its error");
        let r = row(reg, f(Some(true), "2", false, "ok"));
        assert_eq!(r.at("err").text(), "", "a live one drops it");
        assert_eq!(*r.at("holds"), Value::Bool(true));
    }

    #[test]
    fn a_measure_that_reads_its_own_source_restates_its_bound() {
        let reg =
            |m: &str| format!(r#"{{"source":"~/a/B.md","anchor":"x","measure":"{m}","max":3}}"#);
        let state = |m: &str| {
            let seen = facts(Some(true), "2", false, "ok", "");
            row(&reg(m), seen).at("state").text()
        };
        assert_eq!(state("sed -n 1p $HOME/a/B.md"), "restates");
        assert_eq!(state("sed -n 1p ~/a/B.md"), "restates");
        assert_eq!(state("wc -l ~/a/B.md"), "ok");
        assert_eq!(state("grep -c x ${HOME}/a/B.md"), "ok");
        assert_eq!(state("find ~/a/B.md"), "ok");
        assert_eq!(state("echo wcx ~/a/B.md"), "restates", "wcx is no wc");
        assert_eq!(state("sed -n 1p ~/other"), "ok");
    }

    #[test]
    fn a_global_row_needs_two_repos_and_a_copy_of_one_must_link() {
        let gl = "/g/CLAUDE.md";
        let reg = vec![
            v(
                r#"{"source":"/g/CLAUDE.md","anchor":"Never force push anything at all","applies":"all"}"#,
            ),
            v(r#"{"source":"/g/CLAUDE.md","anchor":"b","applies":["r"]}"#),
            v(r#"{"source":"/g/CLAUDE.md","anchor":"c"}"#),
            v(r#"{"source":"/g/CLAUDE.md","anchor":"d","applies":["r","s"]}"#),
            v(r#"{"source":"/s/B.md","anchor":"never force push anything at all, please"}"#),
            v(
                r#"{"source":"/s/B.md","anchor":"never force push anything at all, please","layer_waiver":"w"}"#,
            ),
        ];
        let seen = vec![facts(Some(true), "", false, "review", ""); reg.len()];
        let got = states(&reg, &seen, gl, "/h").unwrap();
        let layers: Vec<String> = got.iter().map(|r| r.at("layer").text()).collect();
        assert_eq!(layers[0], "");
        assert_eq!(layers[1], "applies lists 1 distinct repo(s); a rule for fewer than 2 belongs in that repo's own file");
        assert_eq!(
            layers[2],
            "names no applies: give \"all\" or the repos that need it"
        );
        assert_eq!(layers[3], "");
        assert!(
            layers[4].starts_with("restates a global row"),
            "{}",
            layers[4]
        );
        assert_eq!(layers[5], "", "a waiver stands alone");
    }

    #[test]
    fn a_register_row_that_is_no_object_fails() {
        assert!(states(&[v("3")], &[Facts::default()], "", "/h").is_err());
    }

    #[test]
    fn a_value_is_the_number_tonumber_makes_of_it() {
        let reg = r#"{"source":"/s/A.md","anchor":"x","max":3}"#;
        let value = |s: &str| {
            row(reg, facts(Some(true), s, false, "ok", ""))
                .at("value")
                .to_json()
        };
        assert_eq!(value("007"), "7");
        assert_eq!(value("1.50"), "1.50");
        assert_eq!(value("1e2"), "1E+2");
        assert_eq!(value("twelve"), "null");
        assert_eq!(value(" 5"), "null");
    }

    fn solved(register: &str) -> Value {
        let mut r = row(register, facts(Some(true), "", false, "ok", ""));
        put(&mut r, "enforcer", Value::Str("ok".into()));
        r
    }

    #[test]
    fn the_problem_lines_name_the_file_the_anchor_and_the_state() {
        let mut stale = solved(r#"{"source":"/a/b/C.md","anchor":"x"}"#);
        put(&mut stale, "state", Value::Str("stale".into()));
        let mut dead = solved(r#"{"source":"/a/b/C.md","anchor":"y"}"#);
        put(&mut dead, "state", Value::Str("dead".into()));
        put(&mut dead, "err", Value::Str("boom".into()));
        let mut moved =
            solved(r#"{"source":"/a/b/C.md","anchor":"z","max":3,"confidence":"high"}"#);
        put(&mut moved, "state", Value::Str("moved".into()));
        put(&mut moved, "value", Value::Num(9.0));
        let (lines, err) = problems(&[stale, dead, moved], "2026-12-08");
        assert_eq!(err, None);
        assert_eq!(
            lines,
            [
                "stale: C.md: x",
                "dead measure: C.md: y (boom)",
                "moved: C.md: z: 9 against max 3, recorded high"
            ]
        );
    }

    #[test]
    fn an_enforcer_and_a_form_that_are_wrong_are_problems_of_their_own() {
        let mut r =
            solved(r#"{"source":"/C.md","anchor":"x","form":"zine","enforced_by":"test:t"}"#);
        put(&mut r, "enforcer", Value::Str("dead".into()));
        let (lines, _) = problems(&[r.clone()], "2026-12-08");
        assert_eq!(
            lines,
            [
                "enforcer: C.md: x: enforced_by test:t does not resolve: no such file, or the test name is not in it",
                "form: C.md: x: zine is neither rule nor mechanism"
            ]
        );
        put(&mut r, "anchored", Value::Null);
        assert_eq!(
            problems(&[r], "2026-12-08").0,
            lines,
            "a row whose source is not here still has its enforcer judged"
        );
    }

    #[test]
    fn a_row_with_no_source_stops_the_lines_where_jq_did() {
        let a = solved(r#"{"source":"/C.md","anchor":"x","form":"zine"}"#);
        let b = v(r#"{"anchor":"y"}"#);
        let c = solved(r#"{"source":"/C.md","anchor":"z","form":"zine"}"#);
        let (lines, err) = problems(&[a, b, c], "2026-12-08");
        assert_eq!(lines.len(), 1);
        assert!(err.unwrap().contains("source"));
    }

    #[test]
    fn a_gate_row_is_checked_for_who_asked_it_and_when_it_merged() {
        let gate = |extra: &str| {
            let r = solved(&format!(
                r#"{{"source":"/C.md","anchor":"x","id":"g1",{extra}}}"#
            ));
            problems(&[r], "2026-12-08").0
        };
        let ok = r#""asked_by":"ask:abc-1","added":"2026-11-02""#;
        assert!(gate(ok).is_empty());
        assert_eq!(gate(r#""asked_by":"me","added":"2026-11-02""#).len(), 1);
        assert!(gate(r#""asked_by":"me","added":"2026-11-02""#)[0]
            .starts_with("gate asked_by: g1: me is not"));
        assert!(gate(r#""added":"2026-11-02""#)[0].contains("missing is not"));
        assert!(gate(r#""asked_by":"human:short","added":"2026-11-02""#)[0]
            .starts_with("gate asked_by"));
        assert!(gate(r#""asked_by":"human:eight chars","added":"2026-11-02""#).is_empty());
        let agent = r#""asked_by":"agent:PR 12","routes":"human","added":"2026-11-02""#;
        assert!(gate(agent)[0].starts_with("agent route: g1: it routes work"));
        let due = format!(r#"{agent},"remove_item":"ar-1","remove_by":"2026-12-01""#);
        assert_eq!(
            gate(&due),
            ["agent route: g1: its removal by ar-1 was due 2026-12-01; delete the gate"]
        );
        let later = format!(r#"{agent},"remove_item":"ar-1","remove_by":"2026-12-08""#);
        assert!(gate(&later).is_empty(), "due today is not yet due");
        assert!(gate(r#""asked_by":"ask:a","added":"2026-02-30""#)[0]
            .starts_with("gate added: g1: 2026-02-30"));
    }

    #[test]
    fn a_date_is_real_only_in_its_written_form() {
        for good in ["2026-12-08", "2024-02-29", "1000-01-01", "9999-12-31"] {
            assert!(real_date(good), "{good}");
        }
        for bad in [
            "",
            "2026-2-8",
            "2026-12-8",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2025-02-29",
            "1900-02-29",
            "0999-01-01",
            "2026-12-08\n",
            " 2026-12-08",
            "2026/12/08",
            "+026-12-08",
        ] {
            assert!(!real_date(bad), "{bad:?}");
        }
        assert!(real_date("2000-02-29"));
    }

    #[test]
    fn asked_by_follows_the_regex_with_its_final_newline() {
        for good in [
            "ask:a",
            "ask:A_b-9",
            "human:12345678",
            "agent:xy",
            "ask:a\n",
            "human:12345678\n",
        ] {
            assert!(asked_by_ok(good), "{good:?}");
        }
        for bad in [
            "",
            "ask:",
            "ask:a b",
            "human:1234567",
            "agent:x",
            "agent:x\n",
            "xask:a",
            "ask:a\n\n",
            "human:1234\n5678",
            "Ask:a",
        ] {
            assert!(!asked_by_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn prose_only_rows_must_match_the_baseline_count() {
        let rows = vec![
            v(r#"{"form":"rule","enforced_by":"review"}"#),
            v(r#"{"form":"rule","enforced_by":"test:x"}"#),
            v(r#"{"form":"mechanism","enforced_by":"review"}"#),
        ];
        let p = |b: Option<&str>| prose_problems(&rows, 0, b, "/b").unwrap();
        assert_eq!(p(Some("x\nreview=1\n")), None);
        assert_eq!(p(Some("review=0\nreview=1")), None, "the last line wins");
        assert!(p(Some("review=0\n"))
            .unwrap()
            .contains("over the baseline 0"));
        assert!(p(Some("review=3\n"))
            .unwrap()
            .contains("under the baseline 3; lower review= in /b to 1"));
        assert!(p(None).unwrap().contains("/b has no review=N line"));
        assert!(
            p(Some("review=x\nreview=\n")).is_some(),
            "no number is no baseline"
        );
        assert_eq!(prose_problems(&[], 0, None, "/b").unwrap(), None);
        let one_more = prose_problems(&rows, 1, Some("review=1"), "/b").unwrap();
        assert!(one_more
            .unwrap()
            .contains("2 rules name no check but review, over the baseline 1"));
    }

    #[test]
    fn the_summary_counts_each_way_a_row_can_be_read() {
        let rows = vec![
            v(
                r#"{"kind":"invariant","confidence":"high","action":"keep","holds":true,"form":"rule","enforced_by":"review","scenario":"s"}"#,
            ),
            v(
                r#"{"kind":"provisional","confidence":"low","action":"drop","holds":false,"form":"mechanism","limited":true,"scenario":""}"#,
            ),
            v(r#"{"confidence":"med","action":"rewrite","holds":null}"#),
        ];
        assert_eq!(
            summary(&rows, 2).join(" "),
            "rules=3 invariant=1 provisional=1 confidence_high=1 confidence_med=1 confidence_low=1 keep=1 rewrite=1 drop=1 measured=2 holds=1 past=1 mechanisms=1 prose_only=3 unregistered=2 limited=1 scenarios=1"
        );
    }

    #[test]
    fn a_scenario_is_listed_with_its_state_and_a_stale_one_fails_the_call() {
        let rows = vec![
            v(r#"{"source":"/a.md","scenario":"one","anchor":"x","anchored":true}"#),
            v(r#"{"source":"/b.md","scenario":"two","anchor":"y","anchored":null}"#),
            v(r#"{"source":"/c.md","anchor":"z","anchored":false}"#),
        ];
        let (lines, ok) = scenarios(&rows);
        assert_eq!(lines, ["ok\t/a.md\tone\tx", "absent\t/b.md\ttwo\ty"]);
        assert!(ok);
        let stale = vec![v(
            r#"{"source":"/a.md","scenario":"one","anchor":"x","anchored":false}"#,
        )];
        assert_eq!(
            scenarios(&stale),
            (vec!["stale\t/a.md\tone\tx".to_string()], false)
        );
        let multi = vec![v(
            r#"{"source":"/a.md","scenario":"one\nstale","anchor":"x","anchored":true}"#,
        )];
        assert!(
            !scenarios(&multi).1,
            "grep read the second line of a multi-line scenario"
        );
    }

    #[test]
    fn the_ledger_object_reads_a_count_as_the_number_it_is() {
        let j = |t: &str| ledger_json(t).unwrap().to_json();
        assert_eq!(
            j("a=1\nb=2.0\nc=x\nd=007\ne=1e2\n"),
            r#"{"a":1,"b":2.0,"c":"x","d":7,"e":1E+2}"#
        );
        assert_eq!(j("a=1\na=2\n"), r#"{"a":2}"#);
        assert_eq!(j("a=1=2\nb\n"), r#"{"a":1,"b":null}"#);
        assert_eq!(j("a= 5\nb=\n"), r#"{"a":" 5","b":""}"#);
        assert_eq!(
            j("a=nan\nb=-Infinity\nc=infinity\n"),
            r#"{"a":null,"b":-1.7976931348623157e+308,"c":1.7976931348623157e+308}"#
        );
        assert_eq!(j(""), "{}");
        assert!(
            ledger_json("a=1\n\nb=2\n").is_err(),
            "an empty line is a null key"
        );
        assert_eq!(j("a=1"), r#"{"a":1}"#);
    }

    const BASE: &str = "# header\nruns=34\nruns+=2 2026-11-01 ar-1\nruns-=1 2026-11-02 ar-2\nother=9\nlate=5\nlate+=1 2026-12-01 x\nlate=7\n";

    #[test]
    fn the_baseline_is_its_last_absolute_line_plus_the_deltas_after_it() {
        assert_eq!(ledger_base(BASE, "runs"), "35");
        assert_eq!(ledger_base(BASE, "other"), "9");
        assert_eq!(
            ledger_base(BASE, "late"),
            "7",
            "an absolute line resets the sum"
        );
        assert_eq!(ledger_base(BASE, "none"), "");
        assert_eq!(ledger_base("k=abc\n", "k"), "abc");
        assert_eq!(ledger_base("k=3\nk-=5 2026-01-01 n\n", "k"), "-2");
        assert_eq!(ledger_base("k=3\nk+=1\n", "k"), "bad delta: k+=1");
        assert_eq!(
            ledger_base("k=3\nk+=1 2026-1-1 n\n", "k"),
            "bad delta: k+=1 2026-1-1 n"
        );
        assert_eq!(
            ledger_base("k=3\nk+=1 2026-01-01 \n", "k"),
            "bad delta: k+=1 2026-01-01 "
        );
        assert_eq!(
            ledger_base("k=3\nk+=1 2026-01-01  x\n", "k"),
            "bad delta: k+=1 2026-01-01  x"
        );
        assert_eq!(ledger_base("kk=3\nk=4\n", "k"), "4");
        assert_eq!(
            ledger_base("k+=1 2026-01-01 n\n", "k"),
            "",
            "a delta with no base"
        );
    }

    #[test]
    fn a_count_over_its_baseline_is_a_line_and_a_count_that_is_no_number_is_a_say() {
        let check = |counts: &str, keys: &str| ledger_check(counts, BASE, keys).unwrap();
        assert!(check("runs=35\nother=9\n", "runs other").is_empty());
        assert_eq!(
            check("runs=36\n", "runs"),
            [Ok("runs grew: 36 > baseline 35".to_string())]
        );
        assert_eq!(
            check("runs= 36\n", "runs"),
            [Ok("runs grew: 36 > baseline 35".to_string())],
            "BSD wc pads"
        );
        assert_eq!(
            check("runs=x\n", "runs"),
            [Err("no single count for runs: 'x'".to_string())]
        );
        assert_eq!(
            check("other=1\n", "runs"),
            [Err("no single count for runs: ''".to_string())]
        );
        assert_eq!(
            check("runs=1\nruns=2\n", "runs"),
            [Err("no single count for runs: '1\n2'".to_string())]
        );
        assert_eq!(
            check("zzz=1\n", "zzz"),
            [Err("baseline has no number for zzz: ''".to_string())]
        );
        assert_eq!(check("runs=36\nother=10\n", "runs other").len(), 2);
        assert!(check("runs=999999\n", "").is_empty());
    }
}
