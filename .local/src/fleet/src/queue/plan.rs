//! A plan's `## Phases` checklist as agent-queue reads it: the wait markers of each line, its key and
//! its P<N> label, and the open phases grouped into queue items (`add --plan`). The one definition of
//! each: add --plan (planadd.rs, planrun.rs) reads them from the checklist plans.rs gives it.
//!
//! The markers a line carries: `(with N)` joins phase N's item, `(independent)` waits on --after alone
//! as an unmarked line does, `(after N[, M]; needs <result>)` waits on the items of those phases, wherever their lines sit (N a
//! [`Label`]: a number or a sub-phase's `1b`, each open line an item), `(at <date> <HH:MM>)`
//! holds it to a time, `(urgent)` asks for its item to file at urgent (additem::may_mark_urgent), and its `#needs/` and `#at/` tags reach its item (plantags). A phase's key is its words without those markers and the PR ticks a landing
//! appends, so it is found again when lines move or are reworded around it (ar-3190, ar-7789).

use super::planafter::unread_after;
use super::plantags::{self, line_tags};
use fleet_base::ere::word_char;
use fleet_base::json::{self, Value};

/// One checklist line as plan_phase_list gives it.
#[derive(Debug, Clone)]
pub struct Phase {
    /// open, done or deferred.
    pub state: String,
    pub name: String,
    /// Its P<N> label or its place (a number), or a sub-phase's label (`1b`, a string).
    pub n: Value,
    /// The board row its line names (`<!-- row:<id> -->`): the phase's identity, whatever its words.
    pub row: Option<String>,
    /// The open phase above it a sequential plan chains it on (sequence), when its line has no
    /// marker of its own; read as its `(after)` without touching its words, which name its line.
    pub chain: Option<Label>,
}

impl Phase {
    pub fn new(state: String, name: String, n: Value) -> Self {
        Phase {
            state,
            name,
            n,
            row: None,
            chain: None,
        }
    }
}

/// The checklist plan_phase_list printed: a JSON array of `{state, name, n[, row]}`.
pub fn phases(text: &str) -> Result<Vec<Phase>, String> {
    let v = json::parse(text).ok_or("the phase list on stdin is not JSON")?;
    let Value::Arr(list) = v else {
        return Err("the phase list on stdin is not an array".into());
    };
    list.iter()
        .map(|p| {
            let s = |k: &str| p.at(k).as_str().map(str::to_string);
            Ok(Phase {
                row: s("row"),
                ..Phase::new(
                    s("state").ok_or("a phase with no state")?,
                    s("name").ok_or("a phase with no name")?,
                    p.at("n").clone(),
                )
            })
        })
        .collect()
}

/// jq's `tostring` of a phase number: a string raw, a number as jq prints it.
pub fn n_text(n: &Value) -> String {
    n.text()
}

/// A phase's label as markers name it: its number, and a sub-phase's letter (`1b`, ar-11893). The
/// derived order is checklist order by label: 1 < 1b < 1c < 2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Label {
    pub n: u64,
    pub sub: Option<u8>,
}

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.n)?;
        match self.sub {
            Some(c) => write!(f, "{}", c as char),
            None => Ok(()),
        }
    }
}

impl Label {
    /// A whole-number label.
    pub fn num(n: u64) -> Label {
        Label { n, sub: None }
    }

    /// All of `s` as a label, `2` or `1b`: a phase word as `--phase` and a header's `phases:` write it.
    pub fn parse(s: &str) -> Option<Label> {
        label_at(s.as_bytes(), 0)
            .filter(|(e, _)| *e == s.len())
            .map(|(_, l)| l)
            .filter(|l| l.n != u64::MAX)
    }

    /// The bytes of the label `s` starts with, 0 with none.
    pub fn len_at_start(s: &str) -> usize {
        label_at(s.as_bytes(), 0).map_or(0, |(e, _)| e)
    }

    /// The labels of a brief's `2 and 3b`, None when one is no label.
    pub fn joined(s: &str) -> Option<Vec<&str>> {
        s.split(" and ")
            .map(|x| Label::parse(x).map(|_| x))
            .collect()
    }

    /// The label as plan_phase_list writes its `n`: a number, or a sub-phase's string.
    fn to_value(self) -> Value {
        match self.sub {
            None => Value::Num(self.n as f64),
            Some(_) => Value::Str(self.to_string()),
        }
    }
}

/// A phase's label from plan_phase_list's `n`: a whole number, or a sub-phase's `<digits><letter>`.
pub(super) fn n_label(n: &Value) -> Option<Label> {
    match n {
        Value::Num(f) | Value::Lit(f, _) if f.fract() == 0.0 && *f >= 0.0 => Some(Label {
            n: *f as u64,
            sub: None,
        }),
        Value::Str(s) => match label_at(s.as_bytes(), 0) {
            Some((e, l)) if e == s.len() && l.sub.is_some() => Some(l),
            _ => None,
        },
        _ => None,
    }
}

/// Whether all of `s` is a phase label, `2` or `1b`: the phase a `<prefix>-p<label>` slug names.
pub fn is_label(s: &str) -> bool {
    label_at(s.as_bytes(), 0).is_some_and(|(e, _)| e == s.len())
}

/// `[0-9]+([a-z](?![A-Za-z0-9]))?` at `i`: a phase label in a marker, its end and the label. A
/// letter is a sub-phase's only when it ends the word, as plans.rs sub_label reads `P3b`.
fn label_at(b: &[u8], i: usize) -> Option<(usize, Label)> {
    let d = digits_end(b, i);
    (d > i).then_some(())?;
    let n = digits_num(&b[i..d]);
    let sub = b
        .get(d)
        .copied()
        .filter(|c| c.is_ascii_lowercase() && !b.get(d + 1).is_some_and(u8::is_ascii_alphanumeric));
    Some((d + usize::from(sub.is_some()), Label { n, sub }))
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

/// `\(with <label>([;,][^)]*)?\)` at `i` (label_at): its end and the phase it names.
pub(super) fn with_at(b: &[u8], i: usize) -> Option<(usize, Label)> {
    if !lit(b, i, "(with ") {
        return None;
    }
    let (d, l) = label_at(b, i + 6)?;
    Some((tail_close(b, d)?, l))
}

/// `\(after [Pp]?[0-9][^)]*\)` at `i`: its end.
pub(super) fn after_at(b: &[u8], i: usize) -> Option<usize> {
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
pub(super) fn indep_at(b: &[u8], i: usize) -> Option<usize> {
    bare_at(b, i, "(independent")
}

/// `\(at YYYY-MM-DD HH:MM([;,][^)]*)?\)` at `i`: its end and the `at/YYYY-MM-DD/HHMM` gate, spelled
/// from the shape alone so a time that is no real one still reaches `check_tags`, which refuses it.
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
    Some((end, format!("at/{}/{}{}", &s[..10], &s[11..13], &s[14..16])))
}

/// `\(urgent([;,][^)]*)?\)` at `i`, outside a code span (a line may name the marker): its end.
pub(super) fn urgent_at(b: &[u8], i: usize) -> Option<usize> {
    let end = bare_at(b, i, "(urgent")?;
    (b[..i].iter().filter(|&&c| c == b'`').count() % 2 == 0).then_some(end)
}

/// The first match of a marker anywhere in `s` (jq's `capture`/`test` of it).
pub(super) fn first<T>(s: &str, m: impl Fn(&[u8], usize) -> Option<T>) -> Option<T> {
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

/// phase_label: the digits of a line's `P<N>` label (`^[Pp][0-9]+` not followed by a letter or digit).
pub fn phase_label(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    matches!(b.first(), Some(b'P' | b'p')).then_some(())?;
    let d = digits_end(b, 1);
    (d > 1 && !b.get(d).is_some_and(u8::is_ascii_alphanumeric)).then(|| &s[1..d])
}

/// The row a close-out phase line takes: `P<n> close out <row>: <title> (takes <row>)`, the line
/// planphase::loose_phase_text writes for a loose row (dispatch reapplans.rs plan_file_loose). Such a phase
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

/// `[Pp]?<label>(-[Pp]?<label>)?(, *[Pp]?<label>(-[Pp]?<label>)?)*` at the start of `b` (label_at): where
/// it ends and its labels. A range is a sub-phase run of one number, `13a-13e` for 13a to 13e (ar-12455);
/// any other (`1-3`, `13e-13a`) is left unread, so after_marker's error names it.
fn phase_list_at(b: &[u8]) -> Option<(usize, Vec<Label>)> {
    let num = |i: usize| -> Option<(usize, Label)> {
        let j = i + usize::from(matches!(b.get(i), Some(b'P' | b'p')));
        label_at(b, j)
    };
    // One item at `i`: a label, or the run its `-<label>` closes.
    let item = |i: usize| -> Option<(usize, Vec<Label>)> {
        let (end, first) = num(i)?;
        if b.get(end) != Some(&b'-') {
            return Some((end, vec![first]));
        }
        match num(end + 1) {
            Some((e, last))
                if last.n == first.n && first.sub.is_some() && last.sub >= first.sub =>
            {
                let (from, to) = (first.sub?, last.sub?);
                Some((
                    e,
                    (from..=to)
                        .map(|c| Label {
                            n: first.n,
                            sub: Some(c),
                        })
                        .collect(),
                ))
            }
            _ => Some((end, vec![first])),
        }
    };
    let (mut end, mut ns) = item(0)?;
    while b.get(end) == Some(&b',') {
        let mut j = end + 1;
        while b.get(j) == Some(&b' ') {
            j += 1;
        }
        let Some((e, more)) = item(j) else { break };
        end = e;
        ns.extend(more);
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
pub(super) fn before_needs(s: &str) -> &str {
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
pub(super) fn before_semicolon(s: &str) -> &str {
    match s.find(';') {
        Some(k) => s[..k].trim_end_matches(' '),
        None => s,
    }
}

/// after_marker: the phase labels a line's `(after N[, M]; needs <result>)` names (`1b` too), none without
/// one. A marker that gives no consumed result, names a shared file, or does not parse is an error:
/// the wait must be a result the phase uses, never a file two phases edit (a merge to resolve).
pub(super) fn after_marker(p: &Phase) -> Result<Vec<Label>, String> {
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
        return Err(format!("phase {n}: (after {body}) names no phase number, so it would hold nothing; for a phase of this plan write (after N; needs <result>); for a PR or a row outside it, take the marker off and queue the phase with its wait: agent-queue add --plan <plan> --phase P{n} --after <its row id or item slug>, or --tags pr/<owner>/<repo>/<N>"));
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
        Some((e, _)) if bb[e..].starts_with(b"-") => Err(format!("phase {n}: (after {body}) holds a range this cannot read; a run of one phase's sub-phases is written (after 13a-13e; needs <result>), any other range lists each phase: (after 1, 2, 3; needs <result>)")),
        _ => Err(format!("phase {n}: (after {body}) does not parse; write (after N; needs <result>) or (after N, M; needs <result>)")),
    }
}

/// One checklist line with what its markers say.
struct Line<'a> {
    idx: usize,
    p: &'a Phase,
    with: Option<Label>,
    indep: bool,
    after: Vec<Label>,
    at: Option<String>,
    /// The `needs:<x>` tags of its `#needs/` tags (plantags).
    needs: Vec<String>,
    /// The `size/<x>` of its `#size/` tag (plantags).
    size: Option<String>,
    urgent: bool,
}

impl Line<'_> {
    /// Whether its marker gives its item's wait. A chain link is unmarked: phases-resolve keeps the
    /// after: it was filed with. An (urgent) line is off the chain (planseq), so its filed wait is
    /// rewritten too.
    fn marked(&self) -> bool {
        self.indep || self.urgent || (!self.after.is_empty() && self.p.chain.is_none())
    }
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
    pub phases: Vec<Label>,
    /// Its first phase's `at/` gate, empty with none.
    pub at: String,
    /// A line of it carries `(urgent)`.
    pub urgent: bool,
    /// The `needs:` tags of its lines, each once.
    pub needs: Vec<String>,
    /// The first `size/<x>` its lines carry, empty with none: its row's `#size/` (ar-11986).
    pub size: String,
    pub names: Vec<String>,
}

/// A phase's name in a brief: no wait markers, no leading `3.`, `3)` or `P3:` label, nor a
/// sub-phase's `3b.` or `P3b` (label_at).
fn bare_name(s: &str) -> String {
    let u = unmarked(s);
    let b = u.as_bytes();
    let d = label_at(b, 0).map_or(0, |(e, _)| e);
    let past_label = if d > 0 && matches!(b.get(d), Some(b'.' | b')')) {
        Some(d + 1)
    } else if matches!(b.first(), Some(b'P' | b'p')) {
        let d = label_at(b, 1).map_or(1, |(e, _)| e);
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

    /// The names whole, each without a closing `.`, joined by `; `: the row's goal, which a cut left ending
    /// mid-word (ar-12921). The row's title is cut by its own rule (plans::phase_title).
    pub fn full(&self) -> String {
        let all: Vec<&str> = self
            .names
            .iter()
            .map(|n| n.strip_suffix('.').unwrap_or(n))
            .collect();
        all.join("; ")
    }

    /// The group as plan_groups prints it, one JSON object.
    pub fn to_value(&self) -> Value {
        let strs = |v: Vec<String>| Value::Arr(v.into_iter().map(Value::Str).collect());
        Value::obj(vec![
            ("dep", Value::Str(self.dep.clone())),
            ("marked", Value::Bool(self.marked)),
            (
                "phases",
                Value::Arr(self.phases.iter().map(|l| l.to_value()).collect()),
            ),
            ("at", Value::Str(self.at.clone())),
            ("urgent", Value::Bool(self.urgent)),
            ("needs", strs(self.needs.clone())),
            ("size", Value::Str(self.size.clone())),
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
    let byn = |k: Label| lines.iter().find(|l| n_label(&l.p.n) == Some(k));
    // of: a phase label -> the index of the item that carries it; items: each item's lines and dep.
    let mut of: Vec<(Label, usize)> = Vec::new();
    let mut items: Vec<(String, Vec<&Line>)> = Vec::new();
    let item_of =
        |of: &[(Label, usize)], k: Label| of.iter().find(|(n, _)| *n == k).map(|(_, g)| *g);
    for l in &lines {
        if let Some(n) = n_label(&l.p.n).filter(|_| l.p.state == "open") {
            line_check(l, n, &byn)?;
        }
    }
    for i in walk_order(&lines, &byn)? {
        let l = &lines[i];
        let n = n_label(&l.p.n).unwrap_or_default();
        let w = l.with.and_then(byn);
        if let Some(w) = w.filter(|w| w.idx < l.idx && w.p.state == "open") {
            let wn = l.with.unwrap_or_default();
            if l.indep || !l.after.is_empty() || l.at.is_some() {
                return Err(format!("phase {n}: a (with {wn}) line takes the wait of phase {wn}'s item; mark that line"));
            }
            let g = item_of(&of, n_label(&w.p.n).unwrap_or(wn))
                .ok_or(format!("phase {n}: (with {wn}) names a phase with no item"))?;
            of.push((n, g));
            items[g].1.push(l);
            continue;
        }
        let deps: Vec<Label> = l
            .after
            .iter()
            .filter(|&&k| byn(k).is_some_and(|t| t.p.state != "done"))
            .filter_map(|&k| item_of(&of, k))
            .filter_map(|g| items[g].1.first().and_then(|f| n_label(&f.p.n)))
            .collect();
        of.push((n, items.len()));
        items.push((dep_of(deps), vec![l]));
    }
    Ok(items
        .into_iter()
        .map(|(dep, ls)| Group {
            dep,
            marked: ls[0].marked(),
            phases: ls.iter().filter_map(|l| n_label(&l.p.n)).collect(),
            at: ls[0].at.clone().unwrap_or_default(),
            urgent: ls.iter().any(|l| l.urgent),
            needs: needs_of(&ls),
            size: ls.iter().find_map(|l| l.size.clone()).unwrap_or_default(),
            names: ls.iter().map(|l| bare_name(&l.p.name)).collect(),
        })
        .collect())
}

/// Why add --plan refuses an open numbered phase line's tags (plantags::refusal); `has_row` when
/// the line is kept on a board row. None for any other line.
pub fn tag_refusal(p: &Phase, has_row: bool) -> Option<String> {
    let n = n_label(&p.n).filter(|_| p.state == "open")?;
    let marker = first(&p.name, at_at).map(|(_, t)| t);
    plantags::refusal(&n.to_string(), &p.name, marker.as_deref(), has_row)
}

/// The `needs:` tags of an item's lines, in line order, each once.
fn needs_of(ls: &[&Line]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in ls.iter().flat_map(|l| &l.needs) {
        if !out.contains(t) {
            out.push(t.clone());
        }
    }
    out
}

/// Each checklist line with its markers read; an open numbered line's bad after-marker is the error.
fn lines_of(list: &[Phase]) -> Result<Vec<Line<'_>>, String> {
    let mut lines = Vec::with_capacity(list.len());
    for (idx, p) in list.iter().enumerate() {
        let open_num = p.state == "open" && n_label(&p.n).is_some();
        let at = first(&p.name, at_at).map(|(_, t)| t);
        let tags = line_tags(&p.name);
        lines.push(Line {
            idx,
            p,
            with: first(&p.name, with_at).map(|(_, w)| w),
            indep: first(&p.name, indep_at).is_some(),
            after: if open_num {
                let a = after_marker(p)?;
                if a.is_empty() {
                    p.chain.into_iter().collect()
                } else {
                    a
                }
            } else {
                Vec::new()
            },
            at: at.or(tags.at),
            needs: tags.needs,
            size: tags.size,
            urgent: first(&p.name, urgent_at).is_some(),
        });
    }
    Ok(lines)
}

/// An open phase n's contradictions: (independent) beside (after), an after on no phase or on itself,
/// an after on a deferred one.
fn line_check<'a>(
    l: &Line,
    n: Label,
    byn: &dyn Fn(Label) -> Option<&'a Line<'a>>,
) -> Result<(), String> {
    let al = l
        .after
        .iter()
        .map(Label::to_string)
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

/// The open numbered phases of `list` that wait on a deferred phase, each with the phase it waits on: by an
/// (after) or a chain link on a deferred phase, or by an (after), chain link or (with) on another phase of
/// this list. [`groups`] refuses a plan with any; plan-refresh reads the plan with them set aside (ar-12980).
pub fn deferred_waits(list: &[Phase]) -> Result<Vec<(Label, Label)>, String> {
    let lines = lines_of(list)?;
    let byn = |k: Label| lines.iter().find(|l| n_label(&l.p.n) == Some(k));
    let mut out: Vec<(Label, Label)> = Vec::new();
    loop {
        let aside = |k: Label| out.iter().any(|(n, _)| *n == k);
        let deferred = |k: Label| byn(k).is_some_and(|t| t.p.state == "deferred");
        let next = lines.iter().find_map(|l| {
            let n = n_label(&l.p.n).filter(|&n| l.p.state == "open" && !aside(n))?;
            let after = l.after.iter().copied().find(|&k| deferred(k) || aside(k));
            after.or(l.with.filter(|&k| aside(k))).map(|k| (n, k))
        });
        let Some(x) = next else {
            return Ok(out);
        };
        out.push(x);
    }
}

/// The open numbered lines in the order their items are cut: checklist order, except that a line
/// comes after every open line its (after) or (with) names, wherever that line sits, since a plan's
/// lines need not be in number order (ar-10699). A circle of waits is the error, naming it.
fn walk_order<'a>(
    lines: &[Line<'a>],
    byn: &dyn Fn(Label) -> Option<&'a Line<'a>>,
) -> Result<Vec<usize>, String> {
    let open = |l: &Line| l.p.state == "open" && n_label(&l.p.n).is_some();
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
fn dep_of(mut deps: Vec<Label>) -> String {
    deps.sort_unstable();
    deps.dedup();
    if deps.is_empty() {
        "base".to_string()
    } else {
        deps.iter()
            .map(Label::to_string)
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

/// The numbers of the lines whose titles are the ones a brief item_rows wrote names (`rest`: its text after
/// ` of the plan `), each title on exactly one line: none for a brief written by hand or a title on two lines (its
/// filed number tells those apart), empty when a title is on no line. Only planfollow reads it: two rows minted on
/// one id are the one case the id cannot tell apart.
pub fn titled_lines(list: &[Phase], rest: &str) -> Option<String> {
    let (_, words) = rest.split_once(": ")?;
    let (titles, _) = words.split_once(BRIEF_TAIL)?;
    let mut ns = Vec::new();
    let mut lost = false;
    for t in titles.split("; ") {
        let hits: Vec<&Phase> = list
            .iter()
            .filter(|p| title(&bare_name(&p.name)) == t)
            .collect();
        match hits[..] {
            [p] => ns.push(n_text(&p.n)),
            [] => lost = true,
            _ => return None,
        }
    }
    Some(if lost { String::new() } else { ns.join(" ") })
}

const GOAL_TAIL: &str = ", merged as the plan lays out";
const CHECK_HEAD: &str = "check: the plan's Phases checklist ticks ";

/// Whether detail line `l` is one goal_check wrote, which a narrowed row swaps; a goal or check
/// written by hand stays.
pub fn goal_check_line(l: &str) -> bool {
    (l.starts_with("goal: ") && l.ends_with(GOAL_TAIL)) || l.starts_with(CHECK_HEAD)
}

/// plan_item_rows: one TSV row per item of plan_groups' output: slug, dep, phases, brief, the full
/// name, the names joined by ` | `, the at/ gate (empty with none), `urgent` for a marked item (empty
/// with none), its needs: tags joined by a space, and its size/ tag (empty with none).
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
                Value::Str(text(g.at("needs")).join(" ")),
                g.at("size").clone(),
            ];
            Ok(cells
                .iter()
                .map(json::tsv_cell)
                .collect::<Result<Vec<_>, _>>()?
                .join("\t"))
        })
        .collect()
}

/// The phases of plan `file` as it reads now: none when it is gone.
pub fn of_file(file: &str) -> Vec<Phase> {
    phases(&Value::Arr(crate::plans::phase_list(file)).to_json()).unwrap_or_default()
}

/// The numbers of the lines that carry board row `id`, in checklist order and space-joined: the phases
/// the row stands for wherever they sit now and however they read. None when no line carries it.
pub fn at_row(list: &[Phase], id: &str) -> Option<String> {
    let ns: Vec<String> = list
        .iter()
        .filter(|p| p.row.as_deref() == Some(id))
        .map(|p| n_text(&p.n))
        .collect();
    (!ns.is_empty()).then(|| ns.join(" "))
}

/// The numbers of the lines whose P<N> label is their number, space-joined (phase_after); a
/// sub-phase's label (`1b`) is its line's own, never its place, so it is always one.
pub fn labelled(list: &[Phase]) -> String {
    list.iter()
        .filter(|p| {
            phase_label(&p.name) == Some(n_text(&p.n).as_str())
                || n_label(&p.n).is_some_and(|l| l.sub.is_some())
        })
        .map(|p| n_text(&p.n))
        .collect::<Vec<_>>()
        .join(" ")
}

/// close-check's open phases (close.rs): the open lines of `list` among the ones that carry board row
/// `row`, or for an item that works no row its phase numbers `words`, space-joined. None for a row no line
/// carries: that item is not judged.
pub fn open_of(list: &[Phase], words: &str, row: &str) -> Option<String> {
    let ns: Vec<String> = match row.rsplit(':').next().filter(|id| !id.is_empty()) {
        Some(id) => at_row(list, id)?.split(' ').map(str::to_string).collect(),
        None => words.split_whitespace().map(str::to_string).collect(),
    };
    let open = list
        .iter()
        .filter(|p| p.state == "open")
        .map(|p| n_text(&p.n))
        .filter(|n| ns.contains(n));
    Some(open.collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checklist as plan_phase_list numbers it: a P<N> label is its number, a `P<N><letter>`
    /// sub-phase label its string, else its place (a sub-phase takes none).
    fn list(lines: &[(&str, &str)]) -> Vec<Phase> {
        let mut pos = 0;
        lines
            .iter()
            .map(|(state, name)| {
                let sub = name
                    .split_whitespace()
                    .next()
                    .and_then(|w| w.strip_prefix('P'))
                    .filter(|w| n_label(&Value::Str(w.to_string())).is_some());
                let n = match sub {
                    Some(l) => Value::Str(l.to_string()),
                    None => {
                        pos += 1;
                        Value::Num(phase_label(name).map_or(pos as f64, |l| l.parse().unwrap()))
                    }
                };
                Phase::new(state.to_string(), name.to_string(), n)
            })
            .collect()
    }

    /// Each item's dep and its phases' labels as text.
    fn deps(lines: &[(&str, &str)]) -> Result<Vec<(String, Vec<String>)>, String> {
        Ok(groups(&list(lines))?
            .into_iter()
            .map(|g| (g.dep, g.phases.iter().map(Label::to_string).collect()))
            .collect())
    }

    fn g<T: ToString>(dep: &str, phases: &[T]) -> (String, Vec<String>) {
        (dep.to_string(), phases.iter().map(T::to_string).collect())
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
            "phase 1: (after #6784; needs its `build_run`) names no phase number, so it would hold nothing; for a phase of this plan write (after N; needs <result>); for a PR or a row outside it, take the marker off and queue the phase with its wait: agent-queue add --plan <plan> --phase P1 --after <its row id or item slug>, or --tags pr/<owner>/<repo>/<N>"
        );
        assert_eq!(
            one("P1 a (after the session line)"),
            Ok(vec![g("base", &[1])])
        );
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
    fn deferred_waits_names_each_phase_that_waits_on_a_deferred_one_through_any_link() {
        let ph = list(&[
            ("deferred", "P1 later"),
            ("open", "P2 next (after 1; needs x)"),
            ("open", "P3 apart"),
            ("open", "P4 then (after 2; needs y)"),
            ("open", "P5 beside (with 4)"),
            ("open", "P6 last (after 3; needs z)"),
        ]);
        let got: Vec<(u64, u64)> = deferred_waits(&ph)
            .unwrap()
            .iter()
            .map(|(n, k)| (n.n, k.n))
            .collect();
        assert_eq!(got, vec![(2, 1), (4, 2), (5, 4)]);
        // NEGATIVE CONTROL: no deferred phase, none set aside.
        let open = list(&[("open", "P1 one"), ("open", "P2 two (after 1; needs x)")]);
        assert!(deferred_waits(&open).unwrap().is_empty());
    }

    #[test]
    fn a_run_of_sub_phases_is_the_phases_it_names_and_another_range_is_refused() {
        // ar-11697 wrote (after 13a-13e; ...), and one unreadable marker made the whole plan unreadable (ar-12455).
        let plan = |after: &str| {
            let tail = format!("P14 z (after {after}; needs x)");
            let mut lines = vec![("open", "P13 a")];
            for l in ["P13a b", "P13b c", "P13c d", "P13d e", "P13e f"] {
                lines.push(("open", l));
            }
            lines.push(("open", tail.as_str()));
            deps(&lines)
        };
        assert!(plan("13a-13e").is_ok());
        assert_eq!(plan("13a-13e"), plan("13a, 13b, 13c, 13d, 13e"));
        assert_eq!(plan("P13a-P13b, 13e"), plan("13a, 13b, 13e"));
        for bad in ["13e-13a", "1-3", "13-13e"] {
            let e = plan(bad).unwrap_err();
            assert!(
                e.contains(&format!("(after {bad}; needs x)")) && e.contains("a range"),
                "{e}"
            );
        }
    }

    #[test]
    fn a_landed_wait_is_no_wait() {
        let got = deps(&[("done", "P1 a"), ("open", "P2 b (after 1; needs a)")]).unwrap();
        assert_eq!(got, vec![g("base", &[2])]);
    }

    #[test]
    fn a_sub_phase_is_an_item_and_gates_the_phase_after_it() {
        // hc-2407: P2 of pi5-master-cut-ci-api-load started before P1b ran, as 1b had no item (ar-11893).
        let lines = [
            ("open", "P1 a"),
            ("open", "P1b the probe (after 1; needs the cut)"),
            ("open", "P2 b (after 1b; needs the probe result)"),
        ];
        assert_eq!(
            deps(&lines).unwrap(),
            vec![g("base", &["1"]), g("1", &["1b"]), g("1b", &["2"])]
        );
        // Its row waits on the P1b item until that line is ticked, and on nothing once it is.
        let landed = [("done", "P1 a"), ("done", lines[1].1), ("open", lines[2].1)];
        assert_eq!(deps(&landed).unwrap(), vec![g("base", &[2])]);
        // A sub-phase sorts between its phase and the next: 1 < 1b < 2.
        let got = deps(&[
            ("open", "P1 a"),
            ("open", "P1b sub"),
            ("open", "P2 b"),
            ("open", "P3 c (after 2, P1b, 1; needs all three)"),
            ("open", "P1c joins (with 1b)"),
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![
                g("base", &["1"]),
                g("base", &["1b", "1c"]),
                g("base", &["2"]),
                g("1,1b,2", &["3"]),
            ]
        );
        // The group prints a sub-phase as plan_phase_list numbers it: a string beside numbers.
        let gs = groups(&list(&lines)).unwrap();
        assert_eq!(gs[1].to_value().at("phases").to_json(), r#"["1b"]"#);
        assert_eq!(gs[2].to_value().at("phases").to_json(), "[2]");
        let v = Value::Arr(gs.iter().map(Group::to_value).collect());
        let rows = item_rows("pi5", "/p/plan.md", &v).unwrap();
        let cells: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.split('\t').take(3).collect())
            .collect();
        assert_eq!(
            cells,
            vec![
                vec!["pi5-p1", "base", "1"],
                vec!["pi5-p1b", "1", "1b"],
                vec!["pi5-p2", "1b", "2"],
            ]
        );
    }

    #[test]
    fn a_sub_phase_marker_is_checked_as_a_phase_one_is() {
        let e = deps(&[("open", "P1 a"), ("open", "P2 b (after 1c; needs x)")]).unwrap_err();
        assert_eq!(e, "phase 2: (after 1c) names no phase of the checklist");
        let e = deps(&[("open", "P1b a (after 1b; needs x)")]).unwrap_err();
        assert_eq!(e, "phase 1b: (after 1b) names the phase itself");
        // A letter that does not end the word is no sub-phase label.
        let e = deps(&[("open", "P1 a"), ("open", "P2 b (after 1st; needs x)")]).unwrap_err();
        assert!(e.contains("does not parse"), "{e}");
        let e = deps(&[("open", "P1b a"), ("open", "P1b again")]).unwrap_err();
        assert_eq!(e, "two phases carry the same number; label each phase once");
        // A row tag refusal names the sub-phase by its label.
        let l = list(&[("open", "P1b a #after/ar-7")]);
        assert!(
            tag_refusal(&l[0], false).is_some_and(|r| r.starts_with("phase 1b: #after/ar-7")),
            "{:?}",
            tag_refusal(&l[0], false)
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
        assert_eq!(gs[0].at, "at/2026-12-01/0930");
        assert_eq!(
            gs[0].names,
            vec!["fix the thing. More words here", "the other"]
        );
        assert_eq!(gs[0].titles(), vec!["fix the thing", "the other"]);
        assert_eq!(gs[0].full(), "fix the thing. More words here; the other");
        assert_eq!(
            gs[0].to_value().to_json(),
            r#"{"dep":"base","marked":false,"phases":[1,2],"at":"at/2026-12-01/0930","urgent":false,"needs":[],"size":"","names":["fix the thing. More words here","the other"],"titles":["fix the thing","the other"],"full":"fix the thing. More words here; the other"}"#
        );
        assert_eq!(bare_name("3. step three"), "step three");
        assert_eq!(bare_name("3) step three"), "step three");
        assert_eq!(bare_name("P3 step"), "step");
        assert_eq!(bare_name("P3:step"), "P3:step");
        assert_eq!(bare_name("P2P sync"), "P2P sync");
        assert_eq!(bare_name("1b. Follow-up"), "Follow-up");
        assert_eq!(bare_name("P1b the probe (after 1; needs x)"), "the probe");
        assert_eq!(bare_name("P3b: three b"), "three b");
        assert_eq!(bare_name("3D models"), "3D models");
    }

    #[test]
    fn the_label_is_its_digits() {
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
        assert_eq!(cells[8], "");
    }

    #[test]
    fn a_lines_needs_and_start_tags_reach_its_item_and_a_second_time_is_refused() {
        let gs = groups(&list(&[
            ("open", "P1 one #needs/cluster #at/2026-12-23/0300"),
            ("open", "P2 two #needs/gpu (with 1)"),
        ]))
        .unwrap();
        assert_eq!(gs[0].at, "at/2026-12-23/0300");
        assert_eq!(gs[0].needs, vec!["needs:cluster", "needs:gpu"]);
        let v = Value::Arr(gs.iter().map(Group::to_value).collect());
        let rows = item_rows("pre", "/p/plan.md", &v).unwrap();
        let cells: Vec<&str> = rows[0].split('\t').collect();
        assert_eq!(
            (cells[6], cells[8]),
            ("at/2026-12-23/0300", "needs:cluster needs:gpu")
        );
        // A marker whose time is no real one still carries its gate, so add --plan refuses it
        // (tags::check, "a time tag is ...") instead of filing the phase with no hold.
        let bad = groups(&list(&[("open", "P1 one (at 2026-12-31 24:30)")])).unwrap();
        assert_eq!(bad[0].at, "at/2026-12-31/2430");
        assert!(crate::queue::tags::time_gate("2026-12-31T24:30").is_none());
        let two = list(&[("open", "P1 one (at 2026-12-23 03:00) #at/2026-12-24/0300")]);
        assert_eq!(
            tag_refusal(&two[0], false).as_deref(),
            Some("phase 1: its line names two start times; hold the phase to one")
        );
        // A gate tag never fails the groups, which phaseresolve reads too: only add --plan refuses it.
        let gated = list(&[
            ("done", "P1 one #after/ar-7"),
            ("open", "P2 two #after/ar-7"),
        ]);
        assert!(groups(&gated).is_ok());
        assert!(tag_refusal(&gated[1], false).is_some());
        // NEGATIVE CONTROL: a done line or a line kept on its row is never refused.
        assert_eq!(tag_refusal(&gated[0], false), None);
        assert_eq!(tag_refusal(&gated[1], true), None);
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
    fn a_row_id_finds_its_lines_whatever_their_words_or_place() {
        let mut l = list(&[
            ("done", "P1 one (#3)"),
            ("open", "P2 two reworded"),
            ("open", "P3 three"),
            ("open", "P4 four"),
        ]);
        l[1].row = Some("ab-2".into());
        l[2].row = Some("ab-2".into());
        l[0].row = Some("ab-1".into());
        assert_eq!(at_row(&l, "ab-2").as_deref(), Some("2 3"));
        assert_eq!(at_row(&l, "ab-1").as_deref(), Some("1"));
        assert_eq!(at_row(&l, "ab-9"), None);
        assert_eq!(labelled(&l), "1 2 3 4");
        let sub = list(&[("open", "P1 a"), ("open", "P1b b"), ("open", "plain")]);
        assert_eq!(labelled(&sub), "1 1b");
        assert!(is_label("12") && is_label("1b"));
        assert!(!is_label("1st") && !is_label("b") && !is_label("") && !is_label("1B"));
        assert_eq!(open_of(&l, "4", "p:ab-2").as_deref(), Some("2 3"));
        assert_eq!(open_of(&l, "1", "p:ab-1").as_deref(), Some(""));
        // A row no line carries judges nothing; an item with no row is judged by its numbers.
        assert_eq!(open_of(&l, "1 4", "p:ab-9"), None);
        assert_eq!(open_of(&l, "1 4", "").as_deref(), Some("4"));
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
