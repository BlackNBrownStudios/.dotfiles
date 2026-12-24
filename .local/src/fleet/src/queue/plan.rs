//! A plan's `## Phases` checklist as agent-queue reads it: the wait markers of each line, its key and
//! its P<N> label, and the open phases grouped into queue items (`add --plan`). The one definition of
//! each: add --plan (planadd.rs, planrun.rs) reads them from the checklist plans.rs gives it.
//!
//! The markers a line carries: `(with N)` joins phase N's item, `(independent)` waits on --after alone
//! as an unmarked line does, `(after N[, M]; needs <result>)` waits on the items of those phases, wherever their lines sit, `(at <date> <HH:MM>)`
//! holds it to a time, `(urgent)` asks for its item to file at urgent (additem::may_mark_urgent). A phase's key is its words without those markers and the PR ticks a landing
//! appends, so it is found again when lines move or are reworded around it (ar-3190, ar-7789).

use super::planscan::same_plan;
use crate::ere::word_char;
use crate::json::{self, Value};
use agent_core::lines::one_line;
use std::cell::OnceCell;
use std::collections::HashSet;

/// One checklist line as plan_phase_list gives it.
#[derive(Debug, Clone)]
pub struct Phase {
    /// open, done or deferred.
    pub state: String,
    pub name: String,
    /// Its P<N> label or its place (a number), or a sub-phase's label (`1b`, a string).
    pub n: Value,
    /// titles_of this line, built once: plan-drift asks for them once per done item.
    titles: OnceCell<Vec<String>>,
}

impl Phase {
    pub fn new(state: String, name: String, n: Value) -> Self {
        Phase {
            state,
            name,
            n,
            titles: OnceCell::new(),
        }
    }
}

/// The checklist plan_phase_list printed: a JSON array of `{state, name, n}`.
pub fn phases(text: &str) -> Result<Vec<Phase>, String> {
    let v = json::parse(text).ok_or("the phase list on stdin is not JSON")?;
    let Value::Arr(list) = v else {
        return Err("the phase list on stdin is not an array".into());
    };
    list.iter()
        .map(|p| {
            let s = |k: &str| p.at(k).as_str().map(str::to_string);
            Ok(Phase::new(
                s("state").ok_or("a phase with no state")?,
                s("name").ok_or("a phase with no name")?,
                p.at("n").clone(),
            ))
        })
        .collect()
}

/// jq's `tostring` of a phase number: a string raw, a number as jq prints it.
pub fn n_text(n: &Value) -> String {
    n.text()
}

/// A whole phase number, none for a sub-phase label.
fn n_num(n: &Value) -> Option<u64> {
    match n {
        Value::Num(f) | Value::Lit(f, _) if f.fract() == 0.0 && *f >= 0.0 => Some(*f as u64),
        _ => None,
    }
}

fn digits_end(b: &[u8], i: usize) -> usize {
    let mut j = i;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    j
}

/// The number ASCII digits write (jq's tonumber), the largest one past u64.
fn digits_num(d: &[u8]) -> u64 {
    std::str::from_utf8(d)
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(u64::MAX)
}

fn lit(b: &[u8], i: usize, s: &str) -> bool {
    b.get(i..i + s.len()) == Some(s.as_bytes())
}

/// The end of `([;,][^)]*)?\)` at `i`: a `)` there, or a `;` or `,` and the text to the next `)`.
fn tail_close(b: &[u8], i: usize) -> Option<usize> {
    match b.get(i)? {
        b')' => Some(i + 1),
        b';' | b',' => b[i + 1..]
            .iter()
            .position(|&c| c == b')')
            .map(|p| i + 1 + p + 1),
        _ => None,
    }
}

/// `\(with [0-9]+([;,][^)]*)?\)` at `i`: its end and the phase it names.
fn with_at(b: &[u8], i: usize) -> Option<(usize, u64)> {
    if !lit(b, i, "(with ") {
        return None;
    }
    let d = digits_end(b, i + 6);
    (d > i + 6).then_some(())?;
    Some((tail_close(b, d)?, digits_num(&b[i + 6..d])))
}

/// `\(after [Pp]?[0-9][^)]*\)` at `i`: its end.
fn after_at(b: &[u8], i: usize) -> Option<usize> {
    if !lit(b, i, "(after ") {
        return None;
    }
    let mut j = i + 7;
    if matches!(b.get(j), Some(b'P' | b'p')) {
        j += 1;
    }
    b.get(j).filter(|c| c.is_ascii_digit())?;
    b[j + 1..]
        .iter()
        .position(|&c| c == b')')
        .map(|p| j + 1 + p + 1)
}

/// `<open>([;,][^)]*)?\)` at `i`, a marker with no value of its own: its end.
fn bare_at(b: &[u8], i: usize, open: &str) -> Option<usize> {
    lit(b, i, open)
        .then(|| tail_close(b, i + open.len()))
        .flatten()
}

/// `\(independent([;,][^)]*)?\)` at `i`: its end.
fn indep_at(b: &[u8], i: usize) -> Option<usize> {
    bare_at(b, i, "(independent")
}

/// `\(at YYYY-MM-DD HH:MM([;,][^)]*)?\)` at `i`: its end and the `at:YYYY-MM-DDTHH:MM` tag.
fn at_at(b: &[u8], i: usize) -> Option<(usize, String)> {
    if !lit(b, i, "(at ") {
        return None;
    }
    let shape = b"dddd-dd-dd dd:dd";
    let s = b.get(i + 4..i + 4 + shape.len())?;
    let fits = s.iter().zip(shape).all(|(c, want)| match want {
        b'd' => c.is_ascii_digit(),
        w => c == w,
    });
    fits.then_some(())?;
    let end = tail_close(b, i + 4 + shape.len())?;
    let s = String::from_utf8_lossy(s);
    Some((end, format!("at:{}T{}", &s[..10], &s[11..])))
}

/// `\(urgent([;,][^)]*)?\)` at `i`, outside a code span (a line may name the marker): its end.
fn urgent_at(b: &[u8], i: usize) -> Option<usize> {
    let end = bare_at(b, i, "(urgent")?;
    (b[..i].iter().filter(|&&c| c == b'`').count() % 2 == 0).then_some(end)
}

/// The first match of a marker anywhere in `s` (jq's `capture`/`test` of it).
fn first<T>(s: &str, m: impl Fn(&[u8], usize) -> Option<T>) -> Option<T> {
    let b = s.as_bytes();
    (0..b.len()).find_map(|i| m(b, i))
}

/// `gsub(" ?<marker>"; "")`: every match of the marker removed, with one space before it.
fn strip(s: &str, m: impl Fn(&[u8], usize) -> Option<usize>) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let at = if b[i] == b' ' { m(b, i + 1) } else { None };
        if let Some(e) = at.or_else(|| m(b, i)) {
            i = e;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    // Each cut starts at an ASCII space or `(` and ends after a `)`, so the rest is whole UTF-8.
    String::from_utf8(out).unwrap_or_default()
}

/// phase_unmarked: the line without its markers, each with the space before it.
pub fn unmarked(s: &str) -> String {
    let s = strip(s, |b, i| with_at(b, i).map(|(e, _)| e));
    let s = strip(&s, after_at);
    let s = strip(&s, indep_at);
    let s = strip(&s, urgent_at);
    strip(&s, |b, i| at_at(b, i).map(|(e, _)| e))
}

/// `(\s*\([^()]*#[0-9]+[^()]*\))+\s*$` matches all of `t`: one or more parenthesised PR ticks.
fn pr_ticks(t: &str) -> bool {
    let mut rest = t;
    let mut groups = 0;
    loop {
        let r = rest.trim_start_matches(char::is_whitespace);
        if r.is_empty() {
            return groups > 0;
        }
        let Some(inner) = r.strip_prefix('(') else {
            return false;
        };
        let Some(close) = inner.find(['(', ')']) else {
            return false;
        };
        let b = inner.as_bytes();
        let tick = b[..close]
            .windows(2)
            .any(|w| w[0] == b'#' && w[1].is_ascii_digit());
        if b[close] != b')' || !tick {
            return false;
        }
        groups += 1;
        rest = &inner[close + 1..];
    }
}

/// phase_key: the words of a line without its wait markers and the PR ticks a landing appends, its
/// runs of white space one space, none at either end.
pub fn phase_key(s: &str) -> String {
    let u = unmarked(s);
    let cut = u
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| pr_ticks(&u[i..]))
        .unwrap_or(u.len());
    let mut out = String::with_capacity(cut);
    let mut ws = false;
    for c in u[..cut].chars() {
        if c.is_whitespace() {
            ws = true;
            continue;
        }
        if ws {
            out.push(' ');
            ws = false;
        }
        out.push(c);
    }
    if ws {
        out.push(' ');
    }
    let out = out.strip_prefix(' ').unwrap_or(&out);
    out.strip_suffix(' ').unwrap_or(out).to_string()
}

/// phase_label: the digits of a line's `P<N>` label (`^[Pp][0-9]+` not followed by a letter or digit).
pub fn phase_label(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    matches!(b.first(), Some(b'P' | b'p')).then_some(())?;
    let d = digits_end(b, 1);
    (d > 1 && !b.get(d).is_some_and(u8::is_ascii_alphanumeric)).then(|| &s[1..d])
}

/// The row a close-out phase line takes: `P<n> close out <row>: <title> (takes <row>)`, the line
/// plan-phases.sh plan_loose_phase_text writes for a loose row (fleet-dispatch plan_file_loose). Such a phase
/// is the row's own work, so the row's gates are its real ones and a wait on the plan's other phases is plan
/// order (ar-10491). None for any other line.
pub fn close_out_row(line: &str) -> Option<&str> {
    let n = phase_label(line)?;
    let rest = line[1 + n.len()..]
        .trim_start()
        .strip_prefix("close out ")?;
    let (row, _) = rest.split_once(':')?;
    (!row.is_empty()
        && !row.contains(char::is_whitespace)
        && rest.contains(&format!("(takes {row})")))
    .then_some(row)
}

/// `[Pp]?[0-9]+(, *[Pp]?[0-9]+)*` at the start of `b`: where it ends and its numbers.
fn phase_list_at(b: &[u8]) -> Option<(usize, Vec<u64>)> {
    let num = |i: usize| -> Option<(usize, u64)> {
        let j = i + usize::from(matches!(b.get(i), Some(b'P' | b'p')));
        let d = digits_end(b, j);
        (d > j).then(|| (d, digits_num(&b[j..d])))
    };
    let (mut end, n) = num(0)?;
    let mut ns = vec![n];
    while b.get(end) == Some(&b',') {
        let mut j = end + 1;
        while b.get(j) == Some(&b' ') {
            j += 1;
        }
        let Some((e, n)) = num(j) else { break };
        end = e;
        ns.push(n);
    }
    Some((end, ns))
}

fn skip_spaces(b: &[u8], mut i: usize) -> usize {
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    i
}

/// `( *;( *needs)?)? *$` matches all of `b`: a marker that lists phases and names no result.
fn bare_tail(b: &[u8]) -> bool {
    let i = skip_spaces(b, 0);
    if i == b.len() {
        return true;
    }
    if b[i] != b';' {
        return false;
    }
    let mut j = skip_spaces(b, i + 1);
    if lit(b, j, "needs") {
        j += 5;
    }
    skip_spaces(b, j) == b.len()
}

/// `; *needs +[^ ]` at the start of `b`: the result a marker names.
fn needs_tail(b: &[u8]) -> bool {
    if b.first() != Some(&b';') {
        return false;
    }
    let i = skip_spaces(b, 1);
    if !lit(b, i, "needs") {
        return false;
    }
    let j = skip_spaces(b, i + 5);
    j > i + 5 && j < b.len()
}

/// `\b(<one of words>)\b` in `s`, case-insensitive: a word that stands alone.
fn has_word(s: &str, words: &[&str]) -> bool {
    let b = s.as_bytes();
    s.char_indices().any(|(i, _)| {
        let before = s[..i].chars().next_back().is_some_and(word_char);
        !before
            && words.iter().any(|w| {
                b.get(i..i + w.len())
                    .is_some_and(|t| t.eq_ignore_ascii_case(w.as_bytes()))
                    && !s[i + w.len()..].chars().next().is_some_and(word_char)
            })
    })
}

/// `sub("; *needs .*$"; "")`: the text before the first `; needs <result>`.
fn before_needs(s: &str) -> &str {
    let b = s.as_bytes();
    let cut = (0..b.len()).find(|&i| {
        b[i] == b';' && {
            let j = skip_spaces(b, i + 1);
            lit(b, j, "needs ")
        }
    });
    &s[..cut.unwrap_or(s.len())]
}

/// `sub(" *;.*$"; "")`: the phase list of a marker, before its first `;` and the spaces before it.
fn before_semicolon(s: &str) -> &str {
    match s.find(';') {
        Some(k) => s[..k].trim_end_matches(' '),
        None => s,
    }
}

/// Whether the body of an `(after ...)` that opens with no phase number is still written as a wait: it
/// names a `; needs <result>`, or before its `;` a PR (`#12`, `PR 12`), a phase (`P2`, `phase 2`), or a
/// row or item id (`ar-7`, `<plan>-p2`). Any other is prose of the line, `(after the session line)`.
fn names_wait(body: &str) -> bool {
    let head = before_semicolon(body);
    let pr = head
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'#' && w[1].is_ascii_digit());
    let number = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let lower_p = |s: &str| number(s.strip_prefix('p').unwrap_or(s));
    let words: Vec<&str> = head
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .collect();
    let named = words.windows(2).any(|w| {
        ["phase", "phases", "pr", "prs"].contains(&w[0].to_ascii_lowercase().as_str())
            && lower_p(&w[1].to_ascii_lowercase())
    });
    let one = |w: &&str| {
        w.strip_prefix('P').is_some_and(number)
            || (w.starts_with(|c: char| c.is_ascii_lowercase())
                && !w.bytes().any(|c| c.is_ascii_uppercase())
                && w.split('-').skip(1).any(lower_p))
    };
    pr || named || words.iter().any(one) || before_needs(body).len() < body.len()
}

/// The body of the line's first `(after ...)` that is written as a wait and names no phase number
/// ([`names_wait`]): read as no marker, its phase would start at once (ar-11241).
fn unread_after(s: &str) -> Option<&str> {
    s.match_indices("(after ")
        .filter(|(i, _)| after_at(s.as_bytes(), *i).is_none())
        .map(|(i, m)| {
            let rest = &s[i + m.len()..];
            &rest[..rest.find(')').unwrap_or(rest.len())]
        })
        .find(|body| names_wait(body))
}

/// after_marker: the phase numbers a line's `(after N[, M]; needs <result>)` names, none without
/// one. A marker that gives no consumed result, names a shared file, or does not parse is an error:
/// the wait must be a result the phase uses, never a file two phases edit (a merge to resolve).
fn after_marker(p: &Phase) -> Result<Vec<u64>, String> {
    let b = p.name.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if let Some(e) = after_at(b, i) {
            found.push(&p.name[i..e]);
            i = e;
        } else {
            i += 1;
        }
    }
    let n = n_text(&p.n);
    if let Some(body) = unread_after(&p.name) {
        return Err(format!("phase {n}: (after {body}) names no phase number, so it would hold nothing; for a phase of this plan write (after N; needs <result>); for a PR or a row outside it, take the marker off and queue the phase with its wait: agent-queue add --plan <plan> --phase P{n} --after <its row id or item slug>, or --tags pr:<owner>/<repo>#<N>"));
    }
    let m = match found.as_slice() {
        [] => return Ok(Vec::new()),
        [m] => *m,
        _ => return Err(format!("phase {n}: more than one (after ...) marker; list the phases in one: (after 1, 2; needs <result>)")),
    };
    let body = &m[7..m.len() - 1];
    let bb = body.as_bytes();
    if body.contains('(') {
        return Err(format!("phase {n}: (after {body}) has a parenthesis inside the marker; write the result without one: (after N; needs <result>)"));
    }
    let list = phase_list_at(bb);
    if list.as_ref().is_some_and(|(e, _)| bare_tail(&bb[*e..])) {
        return Err(format!(
            "phase {n}: (after {body}) names no result it consumes; write (after {}; needs <the output this phase uses>)",
            before_semicolon(body)
        ));
    }
    if has_word(body, &["same file", "shared file"])
        || has_word(
            before_needs(body),
            &["edits", "edit", "conflicts", "conflict"],
        )
    {
        return Err(format!("phase {n}: (after {body}) waits on a shared file, which is a merge to resolve, not a wait; mark the phase (independent), or name the result it consumes: (after N; needs <result>)"));
    }
    match list {
        Some((e, ns)) if needs_tail(&bb[e..]) => Ok(ns),
        _ => Err(format!("phase {n}: (after {body}) does not parse; write (after N; needs <result>) or (after N, M; needs <result>)")),
    }
}

/// One checklist line with what its markers say.
struct Line<'a> {
    idx: usize,
    p: &'a Phase,
    with: Option<u64>,
    indep: bool,
    after: Vec<u64>,
    at: Option<String>,
    urgent: bool,
}

/// One queue item of the plan's open phases: the phases it carries and what it waits on.
#[derive(Debug, PartialEq)]
pub struct Group {
    /// `base` waits on --after alone, else the comma list of the items it waits on, each by its first
    /// phase. A line's place is no wait: only a phase it names is (ar-10422).
    pub dep: String,
    /// Its first line carries `(independent)` or `(after ...)`: phases-resolve rewrites the after: of a
    /// marked line only, so an item filed while an unmarked line waited on the one before keeps it.
    pub marked: bool,
    pub phases: Vec<u64>,
    /// Its first phase's `at:` tag, empty with none.
    pub at: String,
    /// A line of it carries `(urgent)`.
    pub urgent: bool,
    pub names: Vec<String>,
}

/// A phase's name in a brief: no wait markers, no leading `3.`, `3)` or `P3:` label.
fn bare_name(s: &str) -> String {
    let u = unmarked(s);
    let b = u.as_bytes();
    let d = digits_end(b, 0);
    let past_label = if d > 0 && matches!(b.get(d), Some(b'.' | b')')) {
        Some(d + 1)
    } else if matches!(b.first(), Some(b'P' | b'p')) {
        let d = digits_end(b, 1);
        if d == 1 {
            None
        } else if matches!(b.get(d), Some(b'.' | b':' | b')')) && b.get(d + 1) == Some(&b' ') {
            Some(d + 1)
        } else {
            Some(d)
        }
    } else {
        None
    };
    match past_label {
        Some(e) if b.get(e) == Some(&b' ') => u[skip_spaces(b, e)..].to_string(),
        _ => u,
    }
}

/// A phase's title: its name up to the first `. ` or `: `, without a closing `.` or `:`, 80 characters.
fn title(name: &str) -> String {
    let b = name.as_bytes();
    let cut = (0..b.len())
        .find(|&i| matches!(b[i], b'.' | b':') && b.get(i + 1) == Some(&b' '))
        .unwrap_or(b.len());
    let t = &name[..cut];
    let t = t
        .strip_suffix('.')
        .or_else(|| t.strip_suffix(':'))
        .unwrap_or(t);
    json::head(t, 80).to_string()
}

impl Group {
    pub fn titles(&self) -> Vec<String> {
        self.names.iter().map(|n| title(n)).collect()
    }

    /// The names, each without a closing `.`, joined by `; `, 100 characters.
    pub fn full(&self) -> String {
        let all: Vec<&str> = self
            .names
            .iter()
            .map(|n| n.strip_suffix('.').unwrap_or(n))
            .collect();
        json::head(&all.join("; "), 100).to_string()
    }

    /// The group as plan_groups prints it, one JSON object.
    pub fn to_value(&self) -> Value {
        let strs = |v: Vec<String>| Value::Arr(v.into_iter().map(Value::Str).collect());
        Value::obj(vec![
            ("dep", Value::Str(self.dep.clone())),
            ("marked", Value::Bool(self.marked)),
            (
                "phases",
                Value::Arr(self.phases.iter().map(|&n| Value::Num(n as f64)).collect()),
            ),
            ("at", Value::Str(self.at.clone())),
            ("urgent", Value::Bool(self.urgent)),
            ("names", strs(self.names.clone())),
            ("titles", strs(self.titles())),
            ("full", Value::Str(self.full())),
        ])
    }
}

/// plan_groups: the plan's open phases grouped into queue items, in wait order (walk_order), or the
/// first marker error: a bad marker per line in order, then two open phases with one number, then a
/// line's contradictions, then a circle of waits. It depends on the checklist alone, so every caller reads the markers the same way.
pub fn groups(list: &[Phase]) -> Result<Vec<Group>, String> {
    let lines = lines_of(list)?;
    let dup = lines
        .iter()
        .any(|l| l.p.state == "open" && lines.iter().filter(|o| o.p.n == l.p.n).count() > 1);
    if dup {
        return Err("two phases carry the same number; label each phase once".into());
    }
    let byn = |k: u64| lines.iter().find(|l| n_num(&l.p.n) == Some(k));
    // of: a phase number -> the index of the item that carries it; items: each item's lines and dep.
    let mut of: Vec<(u64, usize)> = Vec::new();
    let mut items: Vec<(String, Vec<&Line>)> = Vec::new();
    let item_of = |of: &[(u64, usize)], k: u64| of.iter().find(|(n, _)| *n == k).map(|(_, g)| *g);
    for l in &lines {
        if let Some(n) = n_num(&l.p.n).filter(|_| l.p.state == "open") {
            line_check(l, n, &byn)?;
        }
    }
    for i in walk_order(&lines, &byn)? {
        let l = &lines[i];
        let n = n_num(&l.p.n).unwrap_or_default();
        let w = l.with.and_then(byn);
        if let Some(w) = w.filter(|w| w.idx < l.idx && w.p.state == "open") {
            let wn = l.with.unwrap_or_default();
            if l.indep || !l.after.is_empty() || l.at.is_some() {
                return Err(format!("phase {n}: a (with {wn}) line takes the wait of phase {wn}'s item; mark that line"));
            }
            let g = item_of(&of, n_num(&w.p.n).unwrap_or(wn))
                .ok_or(format!("phase {n}: (with {wn}) names a phase with no item"))?;
            of.push((n, g));
            items[g].1.push(l);
            continue;
        }
        let deps: Vec<u64> = l
            .after
            .iter()
            .filter(|&&k| byn(k).is_some_and(|t| t.p.state != "done"))
            .filter_map(|&k| item_of(&of, k))
            .filter_map(|g| items[g].1.first().and_then(|f| n_num(&f.p.n)))
            .collect();
        of.push((n, items.len()));
        items.push((dep_of(deps), vec![l]));
    }
    Ok(items
        .into_iter()
        .map(|(dep, ls)| Group {
            dep,
            marked: ls[0].indep || !ls[0].after.is_empty(),
            phases: ls.iter().filter_map(|l| n_num(&l.p.n)).collect(),
            at: ls[0].at.clone().unwrap_or_default(),
            urgent: ls.iter().any(|l| l.urgent),
            names: ls.iter().map(|l| bare_name(&l.p.name)).collect(),
        })
        .collect())
}

/// Each checklist line with its markers read; an open numbered line's bad after-marker is the error.
fn lines_of(list: &[Phase]) -> Result<Vec<Line<'_>>, String> {
    let mut lines = Vec::with_capacity(list.len());
    for (idx, p) in list.iter().enumerate() {
        let open_num = p.state == "open" && n_num(&p.n).is_some();
        lines.push(Line {
            idx,
            p,
            with: first(&p.name, with_at).map(|(_, w)| w),
            indep: first(&p.name, indep_at).is_some(),
            after: if open_num {
                after_marker(p)?
            } else {
                Vec::new()
            },
            at: first(&p.name, at_at).map(|(_, t)| t),
            urgent: first(&p.name, urgent_at).is_some(),
        });
    }
    Ok(lines)
}

/// An open phase n's contradictions: (independent) beside (after), an after on no phase or on itself,
/// an after on a deferred one.
fn line_check<'a>(
    l: &Line,
    n: u64,
    byn: &dyn Fn(u64) -> Option<&'a Line<'a>>,
) -> Result<(), String> {
    let al = l
        .after
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    if l.indep && !l.after.is_empty() {
        return Err(format!(
            "phase {n}: (independent) and (after {al}) contradict"
        ));
    }
    if let Some(k) = l.after.iter().find(|&&k| byn(k).is_none()) {
        return Err(format!(
            "phase {n}: (after {k}) names no phase of the checklist"
        ));
    }
    if l.after.contains(&n) {
        return Err(format!("phase {n}: (after {n}) names the phase itself"));
    }
    if let Some(k) = l
        .after
        .iter()
        .find(|&&k| byn(k).is_some_and(|t| t.p.state == "deferred"))
    {
        return Err(format!(
            "phase {n}: (after {k}) waits on a deferred phase; undefer it or drop the marker"
        ));
    }
    Ok(())
}

/// The open numbered lines in the order their items are cut: checklist order, except that a line
/// comes after every open line its (after) or (with) names, wherever that line sits, since a plan's
/// lines need not be in number order (ar-10699). A circle of waits is the error, naming it.
fn walk_order<'a>(
    lines: &[Line<'a>],
    byn: &dyn Fn(u64) -> Option<&'a Line<'a>>,
) -> Result<Vec<usize>, String> {
    let open = |l: &Line| l.p.state == "open" && n_num(&l.p.n).is_some();
    let waits = |l: &Line| -> Vec<usize> {
        let after = l.after.iter().filter_map(|&k| byn(k));
        let with = l.with.and_then(byn).filter(|t| t.idx < l.idx);
        after
            .chain(with)
            .filter(|t| open(t))
            .map(|t| t.idx)
            .collect()
    };
    let todo: Vec<usize> = lines.iter().filter(|l| open(l)).map(|l| l.idx).collect();
    let mut cut = vec![false; lines.len()];
    let mut order = Vec::with_capacity(todo.len());
    while order.len() < todo.len() {
        let next = todo
            .iter()
            .copied()
            .find(|&i| !cut[i] && waits(&lines[i]).iter().all(|&j| cut[j]));
        let Some(i) = next else {
            return Err(circle(lines, &todo, &cut, &waits));
        };
        cut[i] = true;
        order.push(i);
    }
    Ok(order)
}

/// The error for lines that wait on each other: from the first uncut line, follow an uncut wait
/// until a line repeats, and name that loop.
fn circle(
    lines: &[Line],
    todo: &[usize],
    cut: &[bool],
    waits: &dyn Fn(&Line) -> Vec<usize>,
) -> String {
    let mut path: Vec<usize> = todo.iter().copied().filter(|&i| !cut[i]).take(1).collect();
    while let Some(next) = path
        .last()
        .and_then(|&i| waits(&lines[i]).into_iter().find(|&j| !cut[j]))
    {
        if let Some(p) = path.iter().position(|&x| x == next) {
            path.drain(..p);
            path.push(next);
            break;
        }
        path.push(next);
    }
    let names: Vec<String> = path.iter().map(|&i| n_text(&lines[i].p.n)).collect();
    format!(
        "phases {} wait on each other in a circle; drop one marker",
        names.join(" -> ")
    )
}

/// A line's dep: base when it names no open phase (no marker, independent, or every after done),
/// else the first phases of the items it waits on, sorted and joined by commas.
fn dep_of(mut deps: Vec<u64>) -> String {
    deps.sort_unstable();
    deps.dedup();
    if deps.is_empty() {
        "base".to_string()
    } else {
        deps.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// The `goal:` and `check:` detail lines of the item holding `phases` (space-joined numbers), whose
/// full name is `full`: the brief the board's ready check (notes `needs_brief`) asks of a phase row
/// that waits with no `item:` line, which would otherwise go to the Inbox and stall the phases
/// gated on it (ar-10634). They never say "Phase N of the plan", the line the scans read.
pub fn goal_check(phases: &str, full: &str) -> String {
    let nums: Vec<&str> = phases.split_whitespace().collect();
    let (which, it) = match nums.as_slice() {
        [one] => (format!("phase {one}"), "it"),
        many => (format!("phases {}", many.join(" and ")), "them"),
    };
    format!(
        "goal: {full}{GOAL_TAIL}\n{CHECK_HEAD}{which} with the PR that landed {it}, and its checks ran green"
    )
}

/// What follows the phase titles in a brief item_rows wrote.
const BRIEF_TAIL: &str = ". Read the plan whole, then do ONLY ";

/// The phase titles in a brief item_rows wrote, from its text after `of the plan `: none for a brief
/// of another plan than `plan`, or one written by hand (it lacks item_rows' own sentence).
pub fn brief_titles(rest: &str, plan: &str) -> Option<String> {
    let (path, titles) = written_titles(rest)?;
    same_plan(path, plan).then_some(titles)
}

/// The path and the phase titles of a brief item_rows wrote, whatever plan it names.
pub(super) fn written_titles(rest: &str) -> Option<(&str, String)> {
    let (path, words) = rest.split_once(": ")?;
    let (titles, _) = words.split_once(BRIEF_TAIL)?;
    Some((path, one_line(titles)))
}

/// The titles item_rows gives `p`, with and without what a landing appended to its line (its PR
/// ticks, or `(no PR: ...)`).
fn titles_of(p: &Phase) -> &[String] {
    p.titles.get_or_init(|| {
        let bare = p.name.split(" (no PR").next().unwrap_or_default();
        [p.name.clone(), phase_key(&p.name), phase_key(bare)]
            .iter()
            .map(|n| one_line(&json::tsv_escape(&title(&bare_name(n)))))
            .collect()
    })
}

/// Whether the lines numbered `phases` are still the phases `titles` names: they have those titles, or they
/// are those lines reworded, each title against its own line (no line has the title, most of its words are
/// still on this one, and no other line holds more of them). Why the second: most live rows whose titles were gone stood for a line
/// someone had only edited, and one dropped for that would be filed again without its gates (ar-11114).
pub fn stands(list: &[Phase], phases: &str, titles: &str) -> bool {
    let ns: Vec<&str> = phases.split_whitespace().collect();
    if titled(list, &ns, titles) {
        return true;
    }
    let each: Vec<&str> = titles.split("; ").collect();
    if ns.len() > 1 && each.len() == ns.len() {
        return each.iter().zip(&ns).all(|(t, n)| stands(list, n, t));
    }
    let (here, other): (Vec<&Phase>, Vec<&Phase>) = list
        .iter()
        .partition(|p| ns.contains(&n_text(&p.n).as_str()));
    let want = words(titles);
    let held = |ps: &[&Phase]| {
        let have: HashSet<String> = ps.iter().flat_map(|p| words(&p.name)).collect();
        want.intersection(&have).count()
    };
    let near = held(&here);
    near > 0
        && near * 2 > want.len()
        && titled_at(list, titles).is_none()
        && other.iter().all(|p| held(&[p]) <= near)
}

/// Words of three characters or more that say nothing of which phase a line is.
const FILLER: [&str; 12] = [
    "the", "and", "for", "with", "from", "into", "its", "that", "each", "per", "are", "not",
];

/// The words of `s` that tell one phase from another: three characters or more, lower case, no [`FILLER`].
pub(super) fn words(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_lowercase)
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect()
}

/// Whether `titles` (brief_titles) are the titles of the lines numbered `ns`, in that order.
fn titled(list: &[Phase], ns: &[&str], titles: &str) -> bool {
    let Some((n, more)) = ns.split_first() else {
        return false;
    };
    list.iter()
        .filter(|p| n_text(&p.n) == *n)
        .flat_map(titles_of)
        .filter_map(|t| titles.strip_prefix(t.as_str()))
        .any(|r| match (more.is_empty(), r.strip_prefix("; ")) {
            (true, _) => r.is_empty(),
            (false, Some(r)) => titled(list, more, r),
            (false, None) => false,
        })
}

/// The number of the one line titled `titles`, or of each line of the titles joined in it: none when a title
/// is on no line, or on two.
pub fn titled_at(list: &[Phase], titles: &str) -> Option<String> {
    one_titled(list, titles).or_else(|| {
        let ns: Option<Vec<String>> = titles.split("; ").map(|t| one_titled(list, t)).collect();
        ns.map(|ns| ns.join(" "))
    })
}

fn one_titled(list: &[Phase], titles: &str) -> Option<String> {
    let mut hit = list
        .iter()
        .filter(|p| titles_of(p).iter().any(|t| t == titles));
    let p = hit.next()?;
    hit.next().is_none().then(|| n_text(&p.n))
}

const GOAL_TAIL: &str = ", merged as the plan lays out";
const CHECK_HEAD: &str = "check: the plan's Phases checklist ticks ";

/// Whether detail line `l` is one goal_check wrote, which a narrowed row swaps; a goal or check
/// written by hand stays.
pub fn goal_check_line(l: &str) -> bool {
    (l.starts_with("goal: ") && l.ends_with(GOAL_TAIL)) || l.starts_with(CHECK_HEAD)
}

/// plan_item_rows: one TSV row per item of plan_groups' output: slug, dep, phases, brief, the full
/// name, the names joined by ` | `, the at: tag (empty with none), and `urgent` for a marked item.
pub fn item_rows(prefix: &str, plan: &str, groups: &Value) -> Result<Vec<String>, String> {
    let Value::Arr(gs) = groups else {
        return Err("the groups on stdin are not an array".into());
    };
    let text = |v: &Value| v.items().iter().map(json::join_cell).collect::<Vec<_>>();
    gs.iter()
        .map(|g| {
            let phases = text(g.at("phases"));
            let many = phases.len() > 1;
            let first = phases.first().cloned().unwrap_or_else(|| "null".into());
            let which = if many {
                format!("Phases {}", phases.join(" and "))
            } else {
                format!("Phase {first}")
            };
            let brief = format!(
                "{which} of the plan {plan}: {}{BRIEF_TAIL}{}, to merged. When it lands, tick its box{} in the plan's Phases checklist with the PR number and add a Results line. If other work already landed the phase, tick its box with the PR that landed it, ending the line `(<owner>/<repo>#N)`, and stop: the queue closes the item. A phase that by its design opens no PR (board rows, a data pass, a decision) ticks its box ending `(no PR: <what it did>)` before its item closes, so the close reads as a check and not a missed PR. If something it waits on (a named PR, an earlier phase, a deploy) is not in place, stop and say what is missing instead of working around it.",
                text(g.at("titles")).join("; "),
                if many { "these phases, on one branch" } else { "this phase" },
                if many { "es" } else { "" },
            );
            let cells = [
                Value::Str(format!("{prefix}-p{first}")),
                Value::Str(g.at("dep").text()),
                Value::Str(phases.join(" ")),
                Value::Str(brief),
                g.at("full").clone(),
                Value::Str(text(g.at("names")).join(" | ")),
                g.at("at").clone(),
                Value::Str(match g.at("urgent") {
                    Value::Bool(true) => "urgent".into(),
                    _ => String::new(),
                }),
            ];
            Ok(cells
                .iter()
                .map(json::tsv_cell)
                .collect::<Result<Vec<_>, _>>()?
                .join("\t"))
        })
        .collect()
}

/// phase_keys_of: the keys of the phases numbered `words`, in that order; none when a number names
/// no line, or two.
pub fn keys_of(list: &[Phase], words: &str) -> Option<Vec<String>> {
    words
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let hit: Vec<&Phase> = list.iter().filter(|p| n_text(&p.n) == w).collect();
            match hit.as_slice() {
                [p] => Some(phase_key(&p.name)),
                _ => None,
            }
        })
        .collect()
}

/// The strings of a keys value (an item's phase_keys:), none for one that is not a list of strings.
fn key_strings(keys: &Value) -> Option<Vec<&str>> {
    let vals: Vec<&Value> = match keys {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => return None,
    };
    vals.into_iter().map(Value::as_str).collect()
}

/// The lines `key` finds: by its words, else by its P<N> label.
fn lines_of_key<'a>(list: &'a [Phase], key: &str) -> Vec<&'a Phase> {
    let w = phase_key(key);
    let hit: Vec<&Phase> = list.iter().filter(|p| phase_key(&p.name) == w).collect();
    match phase_label(&w).filter(|_| hit.is_empty()) {
        Some(lab) => list
            .iter()
            .filter(|p| phase_label(&p.name) == Some(lab))
            .collect(),
        None => hit,
    }
}

/// Whether the plan lost one of an item's phases, `phases` as filed: its key finds no line, and the line at
/// its number is not that one reworded ([`stands`]), by the whole key or by the title a brief gives it, as
/// the item's row is read. A line written twice is not lost ([`resolve`] gives
/// `?` for both).
pub fn key_gone(list: &[Phase], keys: &Value, phases: &str) -> bool {
    let ns = phases.split_whitespace();
    key_strings(keys).is_some_and(|ks| {
        ks.iter().zip(ns).any(|(k, n)| {
            let short = one_line(&title(&bare_name(k)));
            lines_of_key(list, k).is_empty() && !stands(list, n, k) && !stands(list, n, &short)
        })
    })
}

/// phases_resolve's match: each key found again by its words, else by its P<N> label when exactly one
/// line carries it. `?` when a key finds no line or two; else `<numbers>\t<keys now>`, the keys as
/// their lines read now. None for keys that are not a list of strings.
pub fn resolve(list: &[Phase], keys: &Value) -> Option<String> {
    let mut found = Vec::new();
    for k in key_strings(keys)? {
        match lines_of_key(list, k).as_slice() {
            [p] => found.push(*p),
            _ => return Some("?".into()),
        }
    }
    let ns: Vec<String> = found.iter().map(|p| n_text(&p.n)).collect();
    let now = Value::Arr(
        found
            .iter()
            .map(|p| Value::Str(phase_key(&p.name)))
            .collect(),
    );
    Some(format!("{}\t{}", ns.join(" "), now.to_json()))
}

/// The numbers of the lines whose P<N> label is their number, space-joined (phase_after).
pub fn labelled(list: &[Phase]) -> String {
    list.iter()
        .filter(|p| phase_label(&p.name) == Some(n_text(&p.n).as_str()))
        .map(|p| n_text(&p.n))
        .collect::<Vec<_>>()
        .join(" ")
}

/// close-check's open phases (close.rs): the open lines an item's keys find (by key), or with no keys its
/// phase numbers, space-joined. None for keys that are not a list.
pub fn open_of(list: &[Phase], words: &str, keys: &Value) -> Option<String> {
    let keyed = match keys {
        Value::Null => None,
        k => Some(match k {
            Value::Arr(a) => a.iter().collect::<Vec<_>>(),
            Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
            _ => return None,
        }),
    };
    let ws: Vec<&str> = words.split(' ').filter(|w| !w.is_empty()).collect();
    Some(
        list.iter()
            .filter(|p| p.state == "open")
            .filter(|p| match &keyed {
                Some(ks) => {
                    let nk = Value::Str(phase_key(&p.name));
                    ks.iter().any(|k| **k == nk)
                }
                None => ws.contains(&n_text(&p.n).as_str()),
            })
            .map(|p| n_text(&p.n))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checklist as plan_phase_list numbers it: a P<N> label is its number, else its place.
    fn list(lines: &[(&str, &str)]) -> Vec<Phase> {
        let mut pos = 0;
        lines
            .iter()
            .map(|(state, name)| {
                pos += 1;
                let n = phase_label(name).map_or(pos as f64, |l| l.parse().unwrap());
                Phase::new(state.to_string(), name.to_string(), Value::Num(n))
            })
            .collect()
    }

    fn deps(lines: &[(&str, &str)]) -> Result<Vec<(String, Vec<u64>)>, String> {
        Ok(groups(&list(lines))?
            .into_iter()
            .map(|g| (g.dep, g.phases))
            .collect())
    }

    fn g(dep: &str, phases: &[u64]) -> (String, Vec<u64>) {
        (dep.to_string(), phases.to_vec())
    }

    #[test]
    fn only_markers_set_the_wait_and_an_unmarked_line_waits_on_after_alone() {
        let got = deps(&[
            ("done", "P1 first"),
            ("open", "P2 second"),
            ("open", "P3 third (independent)"),
            ("open", "P4 fourth (after 2; needs the parser)"),
            ("open", "P5 fifth (with 4)"),
            ("open", "P6 sixth (after 1; needs the data)"),
            ("open", "P7 seventh (after P2, 4; needs both)"),
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![
                g("base", &[2]),
                g("base", &[3]),
                g("2", &[4, 5]),
                g("base", &[6]),
                g("2,4", &[7]),
            ]
        );
        // marked: what phases-resolve reads to leave an unmarked line's filed after: alone.
        let marked: Vec<bool> = groups(&list(&[
            ("open", "P1 a"),
            ("open", "P2 b (independent)"),
            ("open", "P3 c (after 1; needs a)"),
        ]))
        .unwrap()
        .iter()
        .map(|g| g.marked)
        .collect();
        assert_eq!(marked, vec![false, true, true]);
    }

    #[test]
    fn a_marker_with_no_result_a_shared_file_or_no_parse_is_refused() {
        let err = |name: &str| deps(&[("open", "P1 a"), ("open", name)]).unwrap_err();
        assert_eq!(
            err("P2 b (after 1)"),
            "phase 2: (after 1) names no result it consumes; write (after 1; needs <the output this phase uses>)"
        );
        assert_eq!(
            err("P2 b (after 1 ; needs )"),
            "phase 2: (after 1 ; needs ) names no result it consumes; write (after 1; needs <the output this phase uses>)"
        );
        assert_eq!(
            err("P2 b (after 1; same File as P1)"),
            "phase 2: (after 1; same File as P1) waits on a shared file, which is a merge to resolve, not a wait; mark the phase (independent), or name the result it consumes: (after N; needs <result>)"
        );
        assert_eq!(
            err("P2 b (after 1; it edits core.sh)"),
            "phase 2: (after 1; it edits core.sh) waits on a shared file, which is a merge to resolve, not a wait; mark the phase (independent), or name the result it consumes: (after N; needs <result>)"
        );
        assert!(
            deps(&[
                ("open", "P1 a"),
                ("open", "P2 b (after 1; needs the edits)")
            ])
            .is_ok(),
            "a word after needs is the result, not a shared file"
        );
        assert!(
            deps(&[("open", "P1 a"), ("open", "P2 b (after 1; needs reedits)")]).is_ok(),
            "edits inside a word is no word"
        );
        assert_eq!(
            err("P2 b (after 1 then 3)"),
            "phase 2: (after 1 then 3) does not parse; write (after N; needs <result>) or (after N, M; needs <result>)"
        );
        assert_eq!(
            err("P2 b (after 1; needs x (y))"),
            "phase 2: (after 1; needs x (y) has a parenthesis inside the marker; write the result without one: (after N; needs <result>)"
        );
        assert_eq!(
            err("P2 b (after 1; needs x) (after 1; needs y)"),
            "phase 2: more than one (after ...) marker; list the phases in one: (after 1, 2; needs <result>)"
        );
    }

    #[test]
    fn a_marker_that_names_no_phase_number_is_refused_and_prose_is_not() {
        let one = |name: &str| deps(&[("open", name)]);
        // The line that started while #6784 was still open (ar-11241).
        assert_eq!(
            one("P1 build-run (after #6784; needs its `build_run`)").unwrap_err(),
            "phase 1: (after #6784; needs its `build_run`) names no phase number, so it would hold nothing; for a phase of this plan write (after N; needs <result>); for a PR or a row outside it, take the marker off and queue the phase with its wait: agent-queue add --plan <plan> --phase P1 --after <its row id or item slug>, or --tags pr:<owner>/<repo>#<N>"
        );
        for body in [
            "ar-11029",
            "ar-6697 lands",
            "o/r#12",
            "PR #5191 and private #326 land: same registry",
            "ucp-4319-p2",
            "`some-plan-p7`",
            "tpo-p3, #2532",
            "row ar-7",
            "ar-7's merge",
            "PR 5191 lands",
            "Phase 1",
            "phase P2",
            "phases P1, P2",
            "outreach Phase 2",
            "mighty-dawn P9",
            "the gate; needs its table",
        ] {
            let e = one(&format!("P1 a (after {body})")).unwrap_err();
            assert!(
                e.starts_with(&format!("phase 1: (after {body}) names no phase number")),
                "{e}"
            );
        }
        // One good marker does not hide the other, and an unclosed one is no less a wait.
        let e = deps(&[
            ("open", "P1 a"),
            ("open", "P2 b (after 1; needs a) (after #5)"),
        ])
        .unwrap_err();
        assert!(e.starts_with("phase 2: (after #5) names no phase"), "{e}");
        let e = one("P1 a (after ar-7").unwrap_err();
        assert!(e.starts_with("phase 1: (after ar-7) names no phase"), "{e}");
        for prose in [
            "the session line",
            "the human's token",
            "GO",
            "in-flight work",
            "UTF-8 output",
            "a p99 drop",
            "the 2-1 vote",
        ] {
            assert_eq!(
                one(&format!("P1 a (after {prose})")),
                Ok(vec![g("base", &[1])]),
                "{prose}"
            );
        }
        // A landed line's words hold nothing back.
        assert!(deps(&[("done", "P1 a (after #5)"), ("open", "P2 b")]).is_ok());
    }

    #[test]
    fn a_marker_may_name_a_phase_lower_in_the_checklist() {
        // The hamster plan's P94 (after 114, 167) sat above P114 (ar-10699): the walk cuts 114 first.
        let got = deps(&[
            (
                "open",
                "P94 core (after 114, 167; needs plan.sh and settle gone)",
            ),
            ("done", "P167 settle verbs"),
            ("open", "P95 beside it"),
            ("open", "P96 joins 94 (with 94)"),
            ("open", "P114 add --plan native"),
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![g("base", &[95]), g("base", &[114]), g("114", &[94, 96])]
        );
    }

    #[test]
    fn errors_come_in_order_markers_then_numbers_then_contradictions() {
        // A bad marker on a later line wins over two lines with one number above it.
        let e = deps(&[
            ("open", "P1 a"),
            ("open", "P1 again"),
            ("open", "P3 c (after 1)"),
        ])
        .unwrap_err();
        assert!(e.starts_with("phase 3: (after 1) names no result"), "{e}");
        let e = deps(&[("open", "P1 a"), ("done", "P1 again")]).unwrap_err();
        assert_eq!(e, "two phases carry the same number; label each phase once");
        let e = deps(&[
            ("open", "P1 a"),
            ("open", "P2 b (independent) (after 1; needs x)"),
        ])
        .unwrap_err();
        assert_eq!(e, "phase 2: (independent) and (after 1) contradict");
        let e = deps(&[("open", "P1 a (after 3; needs x)"), ("open", "P2 b")]).unwrap_err();
        assert_eq!(e, "phase 1: (after 3) names no phase of the checklist");
        let e = deps(&[("open", "P1 a (after 1; needs x)"), ("open", "P2 b")]).unwrap_err();
        assert_eq!(e, "phase 1: (after 1) names the phase itself");
        let e = deps(&[
            ("open", "P1 a (after 3; needs x)"),
            ("open", "P2 b (after 1; needs y)"),
            ("open", "P3 c (after 2; needs z)"),
        ])
        .unwrap_err();
        assert_eq!(
            e,
            "phases 1 -> 3 -> 2 -> 1 wait on each other in a circle; drop one marker"
        );
        let e = deps(&[("deferred", "P1 a"), ("open", "P2 b (after 1; needs x)")]).unwrap_err();
        assert_eq!(
            e,
            "phase 2: (after 1) waits on a deferred phase; undefer it or drop the marker"
        );
        let e = deps(&[
            ("open", "P1 a"),
            ("open", "P2 b (with 1) (at 2026-12-01 09:00)"),
        ])
        .unwrap_err();
        assert_eq!(
            e,
            "phase 2: a (with 1) line takes the wait of phase 1's item; mark that line"
        );
    }

    #[test]
    fn a_landed_wait_is_no_wait_and_a_sub_phase_is_no_item() {
        // 1b is a sub-phase: plan_phase_list gives it a string number, so it is no item.
        let mut l = list(&[
            ("done", "P1 a"),
            ("open", "1b a sub-phase"),
            ("open", "P2 b (after 1; needs a)"),
        ]);
        l[1].n = Value::Str("1b".into());
        let gs = groups(&l).unwrap();
        assert_eq!(gs.len(), 1);
        assert_eq!(
            (gs[0].dep.as_str(), gs[0].phases.clone()),
            ("base", vec![2])
        );
    }

    #[test]
    fn names_titles_and_the_at_tag() {
        let gs = groups(&list(&[
            (
                "open",
                "P1: fix the thing. More words here (at 2026-12-01 09:30; why)",
            ),
            ("open", "P2 the other (with 1)"),
        ]))
        .unwrap();
        assert_eq!(gs.len(), 1);
        assert_eq!(gs[0].at, "at:2026-12-01T09:30");
        assert_eq!(
            gs[0].names,
            vec!["fix the thing. More words here", "the other"]
        );
        assert_eq!(gs[0].titles(), vec!["fix the thing", "the other"]);
        assert_eq!(gs[0].full(), "fix the thing. More words here; the other");
        assert_eq!(
            gs[0].to_value().to_json(),
            r#"{"dep":"base","marked":false,"phases":[1,2],"at":"at:2026-12-01T09:30","urgent":false,"names":["fix the thing. More words here","the other"],"titles":["fix the thing","the other"],"full":"fix the thing. More words here; the other"}"#
        );
        assert_eq!(bare_name("3. step three"), "step three");
        assert_eq!(bare_name("3) step three"), "step three");
        assert_eq!(bare_name("P3 step"), "step");
        assert_eq!(bare_name("P3:step"), "P3:step");
        assert_eq!(bare_name("P2P sync"), "P2P sync");
    }

    #[test]
    fn a_key_drops_markers_and_pr_ticks_and_the_label_is_its_digits() {
        assert_eq!(
            phase_key(
                "P4 store  core (after 3; needs x) (#5004) (kblack0610-lab/.dotfiles#5013)  "
            ),
            "P4 store core"
        );
        assert_eq!(phase_key("P4 a (see #12) b"), "P4 a (see #12) b");
        assert_eq!(phase_key("P4 a (no PR: none)"), "P4 a (no PR: none)");
        assert_eq!(phase_label("P12 x"), Some("12"));
        assert_eq!(phase_label("p3:"), Some("3"));
        assert_eq!(phase_label("P2P sync"), None);
        assert_eq!(phase_label("P"), None);
        assert_eq!(unmarked("a (with 2; b) c (independent)"), "a c");
    }

    #[test]
    fn item_rows_write_the_brief_and_the_tsv() {
        let gs = groups(&list(&[
            ("open", "P1 one. detail"),
            ("open", "P2 two\tx (with 1)"),
        ]))
        .unwrap();
        let v = Value::Arr(gs.iter().map(Group::to_value).collect());
        let rows = item_rows("pre", "/p/plan.md", &v).unwrap();
        assert_eq!(rows.len(), 1);
        let cells: Vec<&str> = rows[0].split('\t').collect();
        assert_eq!(cells[0], "pre-p1");
        assert_eq!(cells[1], "base");
        assert_eq!(cells[2], "1 2");
        assert!(cells[3].starts_with("Phases 1 and 2 of the plan /p/plan.md: one; two\\tx. Read the plan whole, then do ONLY these phases, on one branch, to merged. When it lands, tick its boxes in"));
        assert_eq!(cells[4], "one. detail; two\\tx");
        assert_eq!(cells[5], "one. detail | two\\tx");
        assert_eq!(cells[6], "");
        assert_eq!(cells[7], "");
    }

    #[test]
    fn an_urgent_marker_marks_its_item_and_leaves_no_word_in_it() {
        let gs = groups(&list(&[
            (
                "open",
                "P1 fix the crash (urgent; a player hit it) (independent)",
            ),
            ("open", "P2 release it (after 1; needs the fix)"),
            ("open", "P3 rank the (urgent seat) row"),
            ("open", "P4 document the `(urgent)` mark"),
        ]))
        .unwrap();
        assert_eq!(
            gs.iter().map(|g| g.urgent).collect::<Vec<_>>(),
            vec![true, false, false, false]
        );
        assert_eq!(gs[3].names, vec!["document the `(urgent)` mark"]);
        assert_eq!(gs[0].names, vec!["fix the crash"]);
        assert_eq!(gs[2].names, vec!["rank the (urgent seat) row"]);
        assert_eq!(
            phase_key("P1 fix (urgent) the crash (#12)"),
            "P1 fix the crash"
        );
        let v = Value::Arr(gs.iter().map(Group::to_value).collect());
        let rows = item_rows("pre", "/p/plan.md", &v).unwrap();
        assert_eq!(rows[0].split('\t').nth(7), Some("urgent"));
        assert_eq!(rows[1].split('\t').nth(7), Some(""));
    }

    #[test]
    fn goal_check_names_the_phases_and_never_the_line_the_scans_read() {
        assert_eq!(
            goal_check("2", "Second thing: details"),
            "goal: Second thing: details, merged as the plan lays out\ncheck: the plan's Phases checklist ticks phase 2 with the PR that landed it, and its checks ran green"
        );
        let two = goal_check("4 5", "four; five");
        assert!(two.contains("ticks phases 4 and 5 with the PR that landed them"));
        assert!(!two.contains("of the plan"));
        assert!(super::super::planscan::brief_at(&two).is_none());
        assert!(two.lines().all(goal_check_line));
        assert!(!goal_check_line("goal: the dashboard shows X live"));
        assert!(!goal_check_line("check: the dashboard shows X live"));
    }

    #[test]
    fn a_brief_stands_for_its_line_until_the_line_is_other_work() {
        let one = |path: &str| {
            format!(
                "{path}: move the reader. Read the plan whole, then do ONLY this phase, to merged."
            )
        };
        assert_eq!(
            brief_titles(&one("/x/../x/p.md"), "/x/p.md").as_deref(),
            Some("move the reader")
        );
        assert_eq!(brief_titles(&one("/y/p.md"), "/x/p.md"), None);
        assert_eq!(
            brief_titles(&one("/a dir/p.md"), "/a dir/p.md").as_deref(),
            Some("move the reader")
        );
        // By hand: no sentence of item_rows.
        assert_eq!(brief_titles("/x/p.md: move the reader.", "/x/p.md"), None);

        let l = list(&[
            ("done", "P1 move the reader: all of it (o/r#3)"),
            (
                "open",
                "P2 port the writer (after 1; needs it) and its tests",
            ),
            ("open", "flip the switch"),
            ("done", "measure the lag (no PR: measured)"),
        ]);
        assert!(stands(&l, "1", "move the reader"));
        assert!(stands(&l, "3 4", "flip the switch; measure the lag"));
        // Reworded: most of its words are still on its line, and on no line more.
        assert!(stands(&l, "2", "port the writer"));
        assert!(stands(&l, "2", "port the old writer, tests too"));
        // Another line has the words, or no line does.
        assert!(!stands(&l, "1", "flip the switch"));
        assert_eq!(titled_at(&l, "flip the switch").as_deref(), Some("3"));
        assert!(!stands(&l, "2", "draw the hub page"));
        assert_eq!(titled_at(&l, "draw the hub page"), None);
        assert!(!stands(&l, "9", "port the writer"));
        // One word of two is other work: `the` says nothing.
        assert!(!stands(&l, "2", "port the reader"));
        // Joined titles are read each on its own line, not pooled.
        assert!(!stands(&l, "2 3", "flip the switch; measure the lag"));
        assert_eq!(
            titled_at(&l, "flip the switch; measure the lag").as_deref(),
            Some("3 4")
        );
    }

    #[test]
    fn a_key_is_gone_when_neither_words_label_nor_number_find_its_line() {
        let l = list(&[("open", "P1 one thing"), ("open", "port the writer now")]);
        let keys = |k: &str| Value::Arr(vec![Value::Str(k.into())]);
        assert!(!key_gone(&l, &keys("P1 anything"), "2"));
        assert!(!key_gone(&l, &keys("port the writer"), "2"));
        assert!(key_gone(&l, &keys("draw the hub page"), "2"));
        // Its description rewritten, its title the same: the item stands as its row does.
        let l = list(&[("open", "port the writer: in one pass, native")]);
        let was =
            "port the writer: read each header, then write every file under the exclusive lock";
        assert!(!key_gone(&l, &keys(was), "1"));
    }

    #[test]
    fn keys_resolve_by_words_then_by_label() {
        let l = list(&[
            ("done", "P1 one (#3)"),
            ("open", "P2 two reworded"),
            ("open", "P3 three"),
        ]);
        assert_eq!(
            keys_of(&l, "1 3"),
            Some(vec!["P1 one".into(), "P3 three".into()])
        );
        assert_eq!(keys_of(&l, "9"), None);
        let keys = json::parse(r#"["P1 one","P2 two"]"#).unwrap();
        assert_eq!(
            resolve(&l, &keys).unwrap(),
            "1 2\t[\"P1 one\",\"P2 two reworded\"]"
        );
        let gone = json::parse(r#"["no such line"]"#).unwrap();
        assert_eq!(resolve(&l, &gone).unwrap(), "?");
        assert_eq!(resolve(&l, &Value::Str("x".into())), None);
        assert_eq!(labelled(&l), "1 2 3");
        let keys = json::parse(r#"["P3 three"]"#).unwrap();
        assert_eq!(open_of(&l, "", &keys).unwrap(), "3");
        assert_eq!(open_of(&l, "1 2", &Value::Null).unwrap(), "2");
    }

    #[test]
    fn close_out_row_reads_only_a_close_out_line_that_takes_its_row() {
        let l = "P13 close out ar-10164: feat(dispatch): list.sh read verbs native (P9) (takes ar-10164)";
        assert_eq!(close_out_row(l), Some("ar-10164"));
        assert_eq!(
            close_out_row(&format!("{l} (independent)")),
            Some("ar-10164")
        );
        // NEGATIVE CONTROL: a phase that takes a row by its own words, or another row, is no close-out.
        assert_eq!(
            close_out_row("P2 Second (after 1; needs its fix), takes lv-2"),
            None
        );
        assert_eq!(close_out_row("P3 close out lv-3: x (takes lv-4)"), None);
        assert_eq!(close_out_row("close out lv-3: x (takes lv-3)"), None);
    }
}
