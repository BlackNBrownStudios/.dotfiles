//! The one parse of a plan's `## Phases` checklist, which bash callers reach through
//! the `agent-queue store` plan ops (queue/planfile.rs). `- [x]` landed and `- [-]` deferred count
//! as done, `- [ ]` does not; only unindented items are phases. A superseded plan's open phases
//! are another plan's now: they count as done and list as deferred. A phase line ends in the id of
//! the board row that stands for it, `<!-- row:<code>-<N> -->`, which `add --plan` writes
//! (queue/planstamp.rs); it is no part of the phase's name.

use crate::ere::{self, Ere};
use crate::json::{self, Value};
use crate::text::records;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// One phase of the checklist: `done`, `deferred` or `open`, its name (tabs as spaces, the row mark
/// taken out) and the board row its line names.
#[derive(Debug, PartialEq)]
pub struct Phase {
    pub state: &'static str,
    pub name: String,
    pub row: Option<String>,
}

const ROW_MARK: &str = "<!-- row:";
const MARK_END: &str = " -->";

/// A phase line's text around its row mark, and the mark's id: `(before, id, after)`, the spaces
/// before the mark in neither part. A landed tick writes its proof after the mark. The last mark on
/// the line is the one; a mark in a code span is words about marks. merge-plan.awk's `mark` reads it so.
fn row_mark(l: &str) -> Option<(&str, &str, &str)> {
    l.rmatch_indices(ROW_MARK).find_map(|(i, _)| {
        let before = &l[..i];
        let (id, after) = l[i + ROW_MARK.len()..].split_once(MARK_END)?;
        let quoted = before.matches('`').count() % 2 == 1 && after.contains('`');
        (is_epic_id(id) && !quoted).then(|| (before.trim_end_matches(' '), id, after))
    })
}

/// A phase line's words as its name, tabs as spaces, and the board row its mark names.
fn named(words: &str) -> (String, Option<String>) {
    let (name, row) = match row_mark(words) {
        Some((before, id, after)) => (format!("{before}{after}"), Some(id.to_string())),
        None => (words.to_string(), None),
    };
    (name.replace('\t', " "), row)
}

/// The file's text, or nothing for a path that is not a file. Bytes that are not UTF-8 read as
/// U+FFFD, as jq reads them.
pub(crate) fn read(file: &str) -> Option<String> {
    let p = Path::new(file);
    if !p.is_file() {
        return None;
    }
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// POSIX `[[:space:]]`.
fn space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r')
}

/// `_PLAN_SUP_AWK`: the first non-blank line under the `# ` title says `Superseded by`, in any case,
/// after any `>`, `*`, `_` or space.
fn superseded_text(text: &str) -> bool {
    let mut titled = false;
    for l in records(text) {
        if !titled {
            titled = l.starts_with("# ");
            continue;
        }
        if l.chars().all(space) {
            continue;
        }
        let l = l.to_lowercase();
        return l
            .trim_start_matches(['>', '*', '_', ' '])
            .starts_with("superseded by");
    }
    false
}

/// The plan file is there and superseded.
pub fn superseded(file: &str) -> bool {
    read(file).is_some_and(|t| superseded_text(&t))
}

/// A checklist line `[-*] [<mark>] <name>`: its mark and name, else nothing.
fn tick(l: &str) -> Option<(u8, &str)> {
    let b = l.as_bytes();
    let ok = b.len() >= 6
        && matches!(b[0], b'-' | b'*')
        && &b[1..3] == b" ["
        && matches!(b[3], b'x' | b'X' | b'-' | b' ')
        && &b[4..6] == b"] ";
    ok.then(|| (b[3], &l[6..]))
}

/// A `## ` heading, its hashes off, is that of a `## Phases` section.
fn heads_phases(h: &str) -> bool {
    h.strip_prefix("Phases")
        .is_some_and(|r| r.is_empty() || r.starts_with(space))
}

/// The plan has a `## Phases` section, the one place plans::phase_appended (queue planfile::append_phase) can add a phase.
pub fn has_phases(text: &str) -> bool {
    records(text).any(|l| l.strip_prefix("## ").is_some_and(heads_phases))
}

/// Each line inside a `## Phases` section, its line number from 0; no `## ` heading, the
/// section's own or the one that ends it, is a line of it.
fn section(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut inp = false;
    records(text).enumerate().filter(move |(_, l)| {
        if let Some(h) = l.strip_prefix("## ") {
            inp = heads_phases(h);
            return false;
        }
        inp
    })
}

/// The lines of the `## Phases` sections, prose under a phase too: where a plan names the PRs
/// that landed its phases (sessions/proof.rs).
pub fn section_lines(text: &str) -> Vec<&str> {
    section(text).map(|(_, l)| l).collect()
}

/// Each checklist line of the `## Phases` sections: its line number from 0, its mark and name.
fn checklist(text: &str) -> impl Iterator<Item = (usize, u8, &str)> {
    section(text).filter_map(|(i, l)| tick(l).map(|(mark, name)| (i, mark, name)))
}

/// The awk's list mode over a plan's text: each phase in file order. With `sup`, an open phase
/// lists as deferred.
fn phases_text(text: &str, sup: bool) -> Vec<Phase> {
    let mut out = Vec::new();
    for (_, mark, name) in checklist(text) {
        let state = match mark {
            b' ' if sup => "deferred",
            b' ' => "open",
            b'-' => "deferred",
            _ => "done",
        };
        let (name, row) = named(name);
        out.push(Phase { state, name, row });
    }
    out
}

/// The phases of the plan file, nothing for one that is not there. `sup` reads it superseded
/// when it is (plan_phase_list); off, every unchecked phase is open (phase_key).
pub fn phases(file: &str, sup: bool) -> Vec<Phase> {
    read(file).map_or_else(Vec::new, |t| phases_text(&t, sup && superseded_text(&t)))
}

/// plan_phases: `[done, total, first unchecked]`, the first one whose name is not empty, or `-`;
/// `[-, -, -]` for no file, no `## Phases` section or no checklist line in it.
pub fn counts(file: &str) -> [String; 3] {
    let ps = phases(file, true);
    if ps.is_empty() {
        return ["-".into(), "-".into(), "-".into()];
    }
    let done = ps.iter().filter(|p| p.state != "open").count();
    let next = ps
        .iter()
        .find(|p| p.state == "open" && !p.name.is_empty())
        .map_or("-", |p| p.name.as_str());
    [done.to_string(), ps.len().to_string(), next.to_string()]
}

/// The leading run of ASCII digits in `s`, by its length.
fn digit_run(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_digit).count()
}

/// After `P`/`p`: `<digits>` then the end or a byte that is not an ASCII letter or digit.
fn ends_word(s: &str, at: usize) -> bool {
    s.as_bytes()
        .get(at)
        .is_none_or(|c| !c.is_ascii_alphanumeric())
}

/// A sub-phase label: `3b.`, `3b:` or `3b)` leading the name, or `P3b` as a word.
fn sub_label(name: &str) -> Option<&str> {
    let b = name.as_bytes();
    let d = digit_run(name);
    if d > 0
        && b.get(d).is_some_and(u8::is_ascii_lowercase)
        && b.get(d + 1).is_some_and(|c| b".:)".contains(c))
    {
        return Some(&name[..=d]);
    }
    let rest = name.strip_prefix(['P', 'p'])?;
    let d = digit_run(rest);
    let lettered = d > 0 && rest.as_bytes().get(d).is_some_and(u8::is_ascii_lowercase);
    (lettered && ends_word(rest, d + 1)).then(|| &rest[..=d])
}

/// A numbered label, `P3` as a word: the label itself.
fn label(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(['P', 'p'])?;
    let d = digit_run(rest);
    (d > 0 && ends_word(rest, d)).then(|| &name[..=d])
}

fn number_label(name: &str) -> Option<f64> {
    label(name)?[1..].parse().ok()
}

/// PHASE_LIST_JQ's numbering over phases: each `{state, name, n}`, `n` a sub-phase's label (a
/// string, which takes no place), else its `P<n>` label, else its place among the rest; and `row`,
/// the board row its line names, when it names one.
pub fn numbered(ps: &[Phase]) -> Vec<Value> {
    let mut pos = 0.0;
    ps.iter()
        .map(|p| {
            let n = match sub_label(&p.name) {
                Some(l) => Value::Str(l.to_string()),
                None => {
                    pos += 1.0;
                    Value::Num(number_label(&p.name).unwrap_or(pos))
                }
            };
            let mut o = vec![
                ("state", Value::Str(p.state.to_string())),
                ("name", Value::Str(p.name.clone())),
                ("n", n),
            ];
            o.extend(p.row.iter().map(|r| ("row", Value::Str(r.clone()))));
            Value::obj(o)
        })
        .collect()
}

/// plan_phase_list: the plan's phases numbered, `[]` for no file.
pub fn phase_list(file: &str) -> Vec<Value> {
    numbered(&phases(file, true))
}

/// plan_phase_list over a plan's text already read: its phases numbered, a superseded plan's open
/// ones deferred.
pub fn phase_list_text(text: &str) -> Vec<Value> {
    numbered(&phases_text(text, superseded_text(text)))
}

/// How a caller names a box of a plan.
pub enum Pick<'a> {
    /// Its phase number, as `numbered` counts.
    Number(u64),
    /// A sub-phase's label (`1b`), the string `numbered` gives its `n`.
    Sub(&'a str),
    /// Its words: the lines with the same `P<n>` label when they open with one, whatever the rest
    /// now says, else the lines they start, a row mark in neither.
    Named(&'a str),
}

/// Each `## Phases` line `pick` names, ticked or not: its line number from 0, its mark and name.
pub fn picked<'a>(text: &'a str, pick: &Pick) -> Vec<(usize, u8, &'a str)> {
    match pick {
        Pick::Number(n) => checklist(text)
            .zip(numbered(&phases_text(text, false)))
            .filter(|(_, p)| p.at("n").as_f64() == Some(*n as f64))
            .map(|(line, _)| line)
            .collect(),
        Pick::Sub(s) => checklist(text)
            .zip(numbered(&phases_text(text, false)))
            .filter(|(_, p)| p.at("n").as_str() == Some(*s))
            .map(|(line, _)| line)
            .collect(),
        Pick::Named(words) => checklist(text)
            .filter(|(_, _, name)| match label(words) {
                Some(l) => label(name).is_some_and(|m| m.eq_ignore_ascii_case(l)),
                None => named(name).0.starts_with(&named(words).0),
            })
            .collect(),
    }
}

/// `text` with the box on line `row` (from `picked` or `open_row`) ticked and `(proof)` after its
/// line. Bytes, so a plan keeps one that is not UTF-8; its lossy read has the same lines.
pub fn ticked(text: &[u8], row: usize, proof: &str) -> Vec<u8> {
    boxed(text, row, b'x', proof)
}

/// `text` with the box on line `row` marked `mark` (`x` landed, `-` deferred) and `(note)` after its line.
pub fn boxed(text: &[u8], row: usize, mark: u8, note: &str) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = text.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    lines[row][3] = mark;
    lines[row].extend_from_slice(format!(" ({note})").as_bytes());
    lines.join(&b'\n')
}

/// The line of the open phase `pick` names (a number or a sub-phase's label); none when no line, or
/// two, carry it, the one that does is not open, or the plan is superseded.
pub fn open_row(text: &str, pick: &Pick) -> Option<usize> {
    match picked(text, pick)[..] {
        [(row, b' ', _)] if !superseded_text(text) => Some(row),
        _ => None,
    }
}

/// The board row that stands for a phase: the phase as its plan listed it, `n` and `name`, and the
/// row's id.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub n: String,
    pub name: String,
    pub id: String,
}

/// `text` with each mark's id on its phase's line, in place of one it named before; none when every
/// line reads so already. A line is marked only while it is open and the one line with the mark's
/// number and name: a plan edited since it was listed keeps its line as it is.
pub fn marked(text: &str, marks: &[Mark]) -> Option<String> {
    let list = phase_list_text(text);
    let at: Vec<usize> = checklist(text).map(|(row, ..)| row).collect();
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mut changed = false;
    for m in marks.iter().filter(|m| is_epic_id(&m.id)) {
        let mut hits = list.iter().enumerate().filter(|(_, p)| {
            p.at("state").as_str() == Some("open")
                && p.at("n").text() == m.n
                && p.at("name").as_str() == Some(m.name.as_str())
        });
        let Some((i, p)) = hits.next().filter(|_| hits.next().is_none()) else {
            continue;
        };
        if p.at("row").as_str() != Some(m.id.as_str()) {
            lines[at[i]] = with_row(&lines[at[i]], &m.id);
            changed = true;
        }
    }
    changed.then(|| lines.join("\n"))
}

/// The line `l` naming the row `id`: its mark's id swapped, else a mark before its trailing space.
fn with_row(l: &str, id: &str) -> String {
    let (before, after) = match row_mark(l) {
        Some((before, _, after)) => (before, after),
        None => l.split_at(l.trim_end_matches(space).len()),
    };
    format!("{before} {ROW_MARK}{id}{MARK_END}{after}")
}

/// `name` without the PR references a landed tick appends: the trailing run of `(...#N...)` groups
/// with no parens inside, each with the space before it, and the space after the last; the whole
/// name for none.
fn unticked(name: &str) -> &str {
    let mut end = name.trim_end_matches(space).len();
    let mut cut = None;
    while name[..end].ends_with(')') {
        let Some(open) = name[..end - 1].rfind(['(', ')']) else {
            break;
        };
        let inner = &name[open + 1..end - 1];
        let refd = inner
            .match_indices('#')
            .any(|(i, _)| inner[i + 1..].starts_with(|c: char| c.is_ascii_digit()));
        if name.as_bytes()[open] != b'(' || !refd {
            break;
        }
        end = name[..open].trim_end_matches(space).len();
        cut = Some(end);
    }
    cut.map_or(name, |c| &name[..c])
}

/// The plan's phase names without their PR references, nothing for a plan with fewer than
/// two phases, too few to tell two plans apart.
pub fn phase_key(file: &str) -> Vec<String> {
    let ps = phases(file, false);
    if ps.len() < 2 {
        return Vec::new();
    }
    ps.iter().map(|p| unticked(&p.name).to_string()).collect()
}

/// The `<path>.md` a stub line names after `Phase N of `: `~` or `/`, then the longest run before
/// any `(` or `:` that ends in `.md`.
fn pointed(rest: &str) -> Option<&str> {
    if !rest.starts_with(['~', '/']) {
        return None;
    }
    let run = rest[1..].find(['(', ':']).map_or(rest.len(), |i| i + 1);
    rest[1..run].rfind(".md").map(|i| &rest[..i + 4])
}

/// `(canonical plan, N)` when `file` is a pointer stub, a file of at most 40 lines
/// whose first 8 hold a line `Phase N of <path>.md` (agent-queue writes one into ~/.claude*/plans/)
/// whose plan exists (`~` read as `home`); else None. The queue items name the canonical plan and
/// hold its phase numbers, so a stub's open phase is the canonical's phase N. 2026-11-14: three
/// sessions with a stub read LANDED, next phase, while their phases were queue items.
pub fn pointer(file: &str, home: &str) -> Option<(String, u64)> {
    let text = read(file)?;
    if text.matches('\n').count() > 40 {
        return None;
    }
    let (n, path) = records(&text).take(8).find_map(|l| {
        let rest = l.strip_prefix("Phase ")?;
        let d = rest.bytes().take_while(u8::is_ascii_digit).count();
        let path = pointed(rest[d..].strip_prefix(" of ").filter(|_| d > 0)?)?;
        Some((rest[..d].parse::<u64>().ok()?, path))
    })?;
    let path = match path.strip_prefix('~') {
        Some(r) => format!("{home}{r}"),
        None => path.to_string(),
    };
    let path = agent_core::paths::plan_file(&path);
    if !Path::new(&path).is_file() {
        return None;
    }
    let real = std::fs::canonicalize(&path).map_or(path, |r| r.to_string_lossy().into_owned());
    Some((real, n))
}

/// `/^```/`: a line that opens or closes a code fence, inside which an `epic:` line is an example.
fn fence(l: &str) -> bool {
    l.starts_with("```")
}

/// An `epic: new epic(<system>): <outcome>` line (planning.md, Epic:): the proposal from `epic(` on.
fn proposal(l: &str) -> Option<&str> {
    let r = l
        .strip_prefix("epic:")?
        .trim_start_matches(space)
        .strip_prefix("new")?;
    let p = r.trim_start_matches(space);
    (p.len() < r.len() && p.starts_with("epic(")).then_some(p)
}

/// plan_epic_new: the epic a plan proposes on its first `epic: new` line outside code fences, its
/// trailing space cut.
pub fn epic_new(text: &str) -> Option<String> {
    let mut f = false;
    for l in records(text) {
        if fence(l) {
            f = !f;
        } else if let Some(p) = proposal(l).filter(|_| !f) {
            return Some(p.trim_end_matches(space).to_string());
        }
    }
    None
}

/// `_EPIC_LINE_AWK` (key `epic`): the `<code>-<N>` that opens the first `epic:` line outside code
/// fences that has one, so an example in a fence is no epic.
pub fn epic_id(text: &str) -> Option<String> {
    key_id(text, "epic")
}

/// `_EPIC_LINE_AWK` with key `k`: the `<code>-<N>` that opens the first `<k>:` line outside code
/// fences that has one (a brief's `Epic:`, epic_projects).
pub fn key_id(text: &str, k: &str) -> Option<String> {
    let mut f = false;
    for l in records(text) {
        if fence(l) {
            f = !f;
            continue;
        }
        let Some(r) = l
            .strip_prefix(k)
            .and_then(|r| r.strip_prefix(':'))
            .filter(|_| !f)
        else {
            continue;
        };
        let r = r.trim_start_matches([' ', '\t']);
        let code = r
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            .count();
        let n = r[code..].strip_prefix('-').map_or(0, digit_run);
        if code > 0 && n > 0 {
            return Some(r[..code + 1 + n].to_string());
        }
    }
    None
}

/// plan_epic_tag: `#plan/<file name without .md>`, the tag an approval puts on a proposal and its
/// verdict is found by.
pub fn epic_tag(file: &str) -> String {
    let b = file.rsplit('/').next().unwrap_or(file);
    format!("#plan/{}", b.strip_suffix(".md").unwrap_or(b))
}

/// `^[a-z][a-z0-9]*-[0-9]+$`: the id a settled `epic:` line holds.
pub fn is_epic_id(s: &str) -> bool {
    s.split_once('-').is_some_and(|(code, n)| {
        code.starts_with(|c: char| c.is_ascii_lowercase())
            && code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && ere::digits(n)
            && !n.is_empty()
    })
}

/// plan_epic_board over what `notes board --json --epics` printed: for each of `tags` that an epic
/// row names as a word of its text or of a `was: ` detail line (triage's file and dup verdicts keep the
/// proposal's words there), that row's id. Each value of the feed read in turn, `.done` before
/// `.rows`, a later epic overwriting, so an open epic wins over a closed one, then the last in sheet
/// order. The board is the synced vault: a plan approved on one machine reads the epic inbox-triage
/// filed on another (ar-8334). A feed that stops parsing gives what came before it.
pub fn board_epics(feed: &str, tags: &[String]) -> HashMap<String, String> {
    let want: BTreeSet<&str> = tags.iter().map(String::as_str).collect();
    let mut hit = HashMap::new();
    for v in json::stream(feed) {
        let Ok((v, _)) = v else { break };
        for r in v.at("done").items().iter().chain(v.at("rows").items()) {
            let id = r.at("id");
            if !agent_core::rows::is_epic(r.at("type").as_str())
                || !id.truthy()
                || id.as_str() == Some("")
            {
                continue;
            }
            let was = r
                .at("details")
                .items()
                .iter()
                .filter_map(Value::as_str)
                .filter(|d| d.starts_with("was: "));
            let words = r.at("text").as_str().into_iter().chain(was);
            for w in words.flat_map(str::split_whitespace) {
                if want.contains(w) {
                    hit.insert(w.to_string(), id.text());
                }
            }
        }
    }
    hit
}

/// `(^|\s)epic\(`: a text that opens an epic row.
fn opens_epic(t: &str) -> bool {
    t.match_indices("epic(")
        .any(|(i, _)| i == 0 || t[..i].ends_with(char::is_whitespace))
}

/// A value jq's `(.k // "") != ""` holds.
fn set(e: &Value, k: &str) -> bool {
    let v = e.at(k);
    v.truthy() && v.as_str() != Some("")
}

/// plan_epic_verdict's read of the record (the events of `notes log --trace <tag> --json`): `none`
/// with no event whose text holds `tag` as a word; else the last that filed it (a dup with an id, an
/// epic row added on a lane with an id) or dropped it, as `epic <id>` or `dropped <why>`, `pending`
/// with neither yet. None for an event jq could not read (not an object, a text that is not a
/// string): the record reads as unknown.
pub fn verdict(events: &[Value], tag: &str) -> Option<String> {
    let mut mine = Vec::new();
    for e in events {
        let t = match e.at("text") {
            _ if !matches!(e, Value::Obj(_) | Value::Null) => return None,
            v if !v.truthy() => "",
            Value::Str(s) => s.as_str(),
            _ => return None,
        };
        if t.split_whitespace().any(|w| w == tag) {
            mine.push(e);
        }
    }
    if mine.is_empty() {
        return Some("none".into());
    }
    let act = |e: &Value, a: &str| e.at("action").as_str() == Some(a);
    let last = mine.into_iter().rfind(|e| {
        (act(e, "dup") && set(e, "id"))
            || (act(e, "added")
                && set(e, "lane")
                && set(e, "id")
                && opens_epic(e.at("text").as_str().unwrap_or("")))
            || act(e, "dropped")
    });
    let no_why = Value::Str("no why".into());
    Some(match last {
        None => "pending".into(),
        Some(v) if act(v, "dropped") => format!("dropped {}", v.or("why", &no_why).text()),
        Some(v) => format!("epic {}", v.at("id").text()),
    })
}

/// A settled plan's text: the first `epic: new` line outside code fences reads `epic: <id>`, so
/// the epic reads from the plan itself once settled, not from a log that keeps a week. Each line ends
/// in a newline, as awk prints it.
pub fn settle_text(text: &str, id: &str) -> String {
    let (mut f, mut done) = (false, false);
    let mut out = String::with_capacity(text.len() + id.len());
    for l in records(text) {
        f ^= fence(l);
        if !f && !done && proposal(l).is_some() {
            done = true;
            out.push_str("epic: ");
            out.push_str(id);
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    out
}

/// plan-row-follow's text, once the board row `old` is `id`: with `epic`, the first `epic: <old>` line
/// outside code fences, the id ending at a space or the line's end, reads `epic: <id>`, any words after
/// the old id kept (ar-10171); and the mark of each phase line that names `old` and is one of `phases`,
/// by number and name (two lines can read alike), reads `id`. None when no line changes.
pub fn follow_text(
    text: &str,
    old: &str,
    id: &str,
    epic: bool,
    phases: &BTreeSet<(String, String)>,
) -> Option<String> {
    let phases: Vec<usize> = checklist(text)
        .zip(numbered(&phases_text(text, false)))
        .filter(|((_, _, words), p)| {
            let (name, row) = named(words);
            row.as_deref() == Some(old) && phases.contains(&(p.at("n").text(), name))
        })
        .map(|((row, ..), _)| row)
        .collect();
    let (mut f, mut done) = (false, !epic);
    let mut out = String::with_capacity(text.len() + id.len());
    for (i, l) in records(text).enumerate() {
        f ^= fence(l);
        match (!f && !done).then(|| names_epic(l, old)).flatten() {
            Some(rest) => {
                done = true;
                out.push_str("epic: ");
                out.push_str(id);
                out.push_str(rest);
            }
            None if phases.contains(&i) => out.push_str(&with_row(l, id)),
            None => out.push_str(l),
        }
        out.push('\n');
    }
    ((epic && done) || !phases.is_empty()).then_some(out)
}

/// What follows `old` on an `epic: <old>` line whose id ends at a space or the line's end.
fn names_epic<'a>(l: &'a str, old: &str) -> Option<&'a str> {
    let r = l
        .strip_prefix("epic:")?
        .trim_start_matches(space)
        .strip_prefix(old)?;
    (r.is_empty() || r.starts_with(space)).then_some(r)
}

/// A `rows:` token that is a row id, any case (`grep -xiE '[a-z0-9]+-[0-9]+'`).
fn row_id(t: &str) -> bool {
    t.split_once('-').is_some_and(|(c, n)| {
        !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric()) && ere::digits(n)
    })
}

/// plan_rows: each `<code>-<N>` on the plan's first `rows:` line, lowercase, sorted, once each: the
/// open rows the plan answers (a request row like ucp-134), which close once its last phase lands
/// (`rows_due`), so the row the human filed closes with the work and not by hand.
pub fn rows(text: &str) -> Vec<String> {
    let Some(l) = records(text).find_map(|l| l.strip_prefix("rows:")) else {
        return Vec::new();
    };
    let ids: BTreeSet<String> = l
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|t| row_id(t))
        .map(str::to_ascii_lowercase)
        .collect();
    ids.into_iter().collect()
}

/// plan_rows_add's text: `id` on the first `rows:` line, or a new `rows: <id>` line under the first
/// `epic:` line, else the first `# ` title, else at the top, so agent-land closes that row with the
/// plan's last phase; None when it is on the line already. Trailing blank lines are cut and one
/// newline ends it, as the bash's `$(...)` and printf wrote it.
pub fn rows_add_text(text: &str, id: &str) -> Option<String> {
    if rows(text).iter().any(|r| r == id) {
        return None;
    }
    let mut lines: Vec<String> = records(text).map(String::from).collect();
    let first = |p: &str| lines.iter().position(|l| l.starts_with(p));
    match first("rows:") {
        Some(i) => lines[i] = format!("{} {id}", lines[i].trim_end_matches(space)),
        None => {
            let at = first("epic:").or_else(|| first("# ")).map_or(0, |i| i + 1);
            lines.insert(at, format!("rows: {id}"));
        }
    }
    let joined = lines.join("\n");
    Some(format!("{}\n", joined.trim_end_matches('\n')))
}

/// title_clean: `#`, `<`, `>` and every character outside printable ASCII dropped, each run of
/// spaces one, none at either end, or a title would add tags or a marker.
pub fn title_clean(s: &str) -> String {
    let kept: String = s
        .chars()
        .filter(|c| (' '..='~').contains(c) && !matches!(c, '#' | '<' | '>'))
        .collect();
    kept.split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `_PLAN_HEADING_AWK` for one plan (plan_heading): its first `# ` heading outside a leading `---`
/// front matter block and code fences (``` or ~~~, indented too), cleaned (title_clean); None for a
/// plan with none.
pub fn heading(text: &str) -> Option<String> {
    let (mut fm, mut fenced) = (false, false);
    for (i, l) in records(text).enumerate() {
        let rule = l.strip_prefix("---").is_some_and(|r| r.chars().all(space));
        if fm || (i == 0 && rule) {
            fm = i == 0 || !rule;
            continue;
        }
        let t = l.trim_start_matches(space);
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        let Some(h) = l.strip_prefix('#').filter(|_| !fenced) else {
            continue;
        };
        let name = h.trim_start_matches(' ');
        if name.len() < h.len() && name.starts_with(|c: char| !space(c)) {
            return Some(title_clean(name)).filter(|h| !h.is_empty());
        }
    }
    None
}

/// title_cut: a clean (ASCII) title cut to `room` characters at a word, the separators it then ends
/// in dropped; the whole title when it fits.
fn title_cut(h: &str, room: usize) -> &str {
    if h.len() <= room {
        return h;
    }
    let mut c = &h[..room];
    if h.as_bytes()[room] != b' ' {
        c = c.rfind(' ').map_or(c, |i| &c[..i]);
    }
    title_balance(c.trim_end_matches([' ', ':', ',', ';', '-']))
}

/// title_balance: the title, or when a cut left a `(` or a backtick span open, the text before the
/// first one left open, the separators it then ends in dropped; the title whole when nothing would be
/// left. Why: a phase name cut to 80 read `runs (playground branch `readmit-multi-ucp-3444` (P3)`
/// (ar-10402).
fn title_balance(t: &str) -> &str {
    let (mut depth, mut open, mut tick) = (0usize, 0usize, None::<usize>);
    for (i, c) in t.char_indices() {
        match c {
            '`' => tick = if tick.is_some() { None } else { Some(i) },
            _ if tick.is_some() => {}
            '(' => {
                if depth == 0 {
                    open = i;
                }
                depth += 1;
            }
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let paren = (depth > 0).then_some(open);
    let cut = match (paren, tick) {
        (Some(p), Some(k)) => Some(p.min(k)),
        (p, k) => p.or(k),
    };
    let Some(cut) = cut else { return t };
    let s = t[..cut].trim_end_matches([' ', ':', ',', ';', '-']);
    if s.is_empty() {
        t
    } else {
        s
    }
}

/// The words of `s` without its board tags: a word that opens with `#` and a letter (after any `(`, as
/// queue::plantags reads one), outside a code span.
/// A tag is the row's header (queue::plantags carries it there), never a word of its title, where the
/// cut to 80 halved `#at/2027-01-06/0900` and title_clean left `size/s` as a word (ar-11986).
fn untagged(s: &str) -> String {
    let mut ticks = 0;
    let mut kept = Vec::new();
    for w in s.split(' ') {
        let tag = ticks % 2 == 0
            && w.trim_start_matches('(')
                .strip_prefix('#')
                .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()));
        ticks += w.matches('`').count();
        if !tag {
            kept.push(w);
        }
    }
    kept.join(" ")
}

/// plan_phase_title: the title of a phase's story row, the phase name then `(P<n>, <heading>)`. The
/// name leads and the heading is cut to what is left of the 80 characters (dropped under 12), so the
/// row says the work, never the session slug the plan file is named for (2026-11-24, ar-5462).
/// `phases` is the item's `phases:` value ("2" or "2 3"). The name's board tags are dropped (untagged).
pub fn phase_title(heading: Option<&str>, phases: &str, name: &str) -> String {
    let name = title_clean(&untagged(name));
    let name = title_balance(&name);
    let tag = format!("P{}", phases.replace(' ', "+"));
    let room = 80 - name.len() as i64 - tag.len() as i64 - 5;
    match heading {
        Some(h) if room >= 12 => format!("{name} ({tag}, {})", title_cut(h, room as usize)),
        _ => format!(
            "{} ({tag})",
            title_cut(name, 80usize.saturating_sub(tag.len() + 3))
        ),
    }
}

/// phase_takes, a list for each line of `text`: each board row the phase line says it takes
/// (`takes ucp-2701`, `takes board row ucp-2701`, `takes row ucp-2701`), lowercase, once each in
/// order. agent-queue add --plan ranks the phase by those rows, and agent-land closes them when it
/// merges. A bare `takes <row-id>` in prose names no row (an id needs digits), so a plan that
/// documents the marker is safe.
pub fn phase_takes(line: &str) -> Vec<String> {
    let marker = Ere::icase("(^|[^a-z])takes (board )?(row )?[a-z]{2,4}-[0-9]+");
    let mut ids: Vec<String> = Vec::new();
    // a match ends in its id, the one word of it with no space
    for m in marker.each(line) {
        let id = m.rsplit(' ').next().unwrap_or("").to_ascii_lowercase();
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// The plan's `rows:` ids once its last phase is ticked (a checklist with none left
/// open), not superseded and with no phase deferred. Else the exit code that says why, which agent-land
/// reads: 1 a phase open, no checklist or no `rows:` line; 2 superseded; 3 a deferred phase. Those rows
/// stay open.
pub fn rows_due(file: &str) -> Result<Vec<String>, i32> {
    let ids = read(file)
        .map(|t| rows(&t))
        .filter(|r| !r.is_empty())
        .ok_or(1)?;
    let [done, total, _] = counts(file);
    if total == "-" || done != total {
        return Err(1);
    }
    if superseded(file) {
        return Err(2);
    }
    let deferred = phase_list(file)
        .iter()
        .any(|p| p.at("state").as_str() == Some("deferred"));
    if deferred {
        return Err(3);
    }
    Ok(ids)
}

/// The canonical plan a pointer stub names (pointer), else `file` itself, each where it is now (`plan_file`): `open` and the closerows reads judge a stub as the plan it names.
pub fn canon(file: &str, home: &str) -> String {
    let f = agent_core::paths::plan_file(file);
    pointer(&f, home).map_or(f, |(c, _)| c)
}

/// plan_open: the plan is live work: a file (a pointer stub is judged as the plan it names), not
/// superseded, and a phase still unchecked, or no checklist and no `## Results` heading yet (a
/// single-change plan gets one when it lands).
pub fn open(file: &str, home: &str) -> bool {
    let f = canon(file, home);
    let Some(text) = read(&f) else {
        return false;
    };
    if superseded_text(&text) {
        return false;
    }
    let [done, total, _] = counts(&f);
    if total == "-" {
        return !text.lines().any(|l| {
            l.get(..10)
                .is_some_and(|h| h.eq_ignore_ascii_case("## results"))
        });
    }
    matches!((done.parse::<usize>(), total.parse::<usize>()), (Ok(d), Ok(t)) if d < t)
}

/// `text` with `- [ ] <phase>` after the last line of its `## Phases` section that is not blank, so no
/// phase moves (a chain in the queue carries `phases: <position>`); None with no such section. Each line
/// ends in a newline, a last one with none too.
pub fn phase_appended(text: &str, phase: &str) -> Option<String> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = match text.is_empty() {
        true => Vec::new(),
        false => body.split('\n').collect(),
    };
    let start = lines.iter().position(|l| {
        l.strip_prefix("## Phases")
            .is_some_and(|r| r.is_empty() || r.starts_with(space))
    })?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("## "))
        .map_or(lines.len(), |i| start + 1 + i);
    let at = (start + 1..end)
        .rev()
        .find(|&i| !lines[i].chars().all(space))
        .unwrap_or(start);
    let mut out = String::with_capacity(text.len() + phase.len() + 8);
    for (i, l) in lines.iter().enumerate() {
        out.push_str(l);
        out.push('\n');
        if i == at {
            out.push_str("- [ ] ");
            out.push_str(phase);
            out.push('\n');
        }
    }
    Some(out)
}

/// The number after the highest phase number of a checklist ([`phase_list`]), for a new `P<n>` line: a
/// sub-phase like 3a counts by its digits.
pub fn next_label(list: &[Value]) -> u64 {
    list.iter()
        .filter_map(|p| {
            let n = p.at("n").text();
            let d = n.len() - n.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            n[..d].parse::<u64>().ok()
        })
        .max()
        .unwrap_or(0)
        + 1
}

/// The checklist text of the phase that takes a loose row: `P<n> close out <row>: <title> (takes <row>)
/// (independent)`. agent-queue add --plan ranks and closes the row by the takes marker
/// (queue/plan.rs close_out_row); (independent) waits on --after alone, since a row whose own #after names
/// a later close-out phase closed a cycle with a serial chain (ar-10183).
pub fn loose_phase_text(n: u64, row: &str, title: &str) -> String {
    format!("P{n} close out {row}: {title} (takes {row}) (independent)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn a_phase_goes_after_the_last_line_of_the_phases_section() {
        let t = "# Plan\n\n## Phases\n\n- [x] P1 one\n\n## Results\nr\n";
        assert_eq!(
            phase_appended(t, "P2 two").unwrap(),
            "# Plan\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n\n## Results\nr\n"
        );
        // a backslash is kept, one line, and the file keeps its blank last line
        let t = "# Plan\n\n## Phases\n\n- [x] P1 one\n\n";
        let out = phase_appended(t, r"P2 close out ar-1: C:\new\temp (takes ar-1)").unwrap();
        assert!(out.contains("\n- [ ] P2 close out ar-1: C:\\new\\temp (takes ar-1)\n"));
        assert_eq!(out.lines().count(), 7);
        // an empty section takes it under its heading; a last line with no newline gets one
        assert_eq!(
            phase_appended("## Phases", "P1 a").unwrap(),
            "## Phases\n- [ ] P1 a\n"
        );
        // NEGATIVE CONTROL: no Phases section, nothing to add to; a longer heading is another section
        assert_eq!(
            phase_appended("# Plan\n\n## Notes\n- [ ] x\n", "P1 a"),
            None
        );
        assert_eq!(phase_appended("## Phasesx\n", "P1 a"), None);
    }

    #[test]
    fn the_next_label_follows_the_highest_phase_number() {
        let list = phase_list_text("## Phases\n- [x] P1 one\n- [ ] P3a sub\n- [ ] P2 two\n");
        assert_eq!(next_label(&list), 4);
        assert_eq!(next_label(&[]), 1);
        assert_eq!(
            loose_phase_text(4, "ar-9", "fix(x): y"),
            "P4 close out ar-9: fix(x): y (takes ar-9) (independent)"
        );
        assert_eq!(
            crate::queue::plan::close_out_row(&loose_phase_text(4, "ar-9", "t")),
            Some("ar-9")
        );
    }

    #[test]
    fn a_stub_follows_its_plan_into_the_archive() {
        let s = Scratch::new("plans-archived-stub");
        let root = std::fs::canonicalize(&s.0).unwrap();
        let at = |r: &str| root.join(r).to_string_lossy().into_owned();
        std::fs::create_dir_all(at("_live")).unwrap();
        std::fs::create_dir_all(at("_archive/_live")).unwrap();
        std::fs::write(at("_archive/_live/old.md"), "# Old\n").unwrap();
        let stub = format!("# s\nPhase 2 of {}: x\n", at("_live/old.md"));
        std::fs::write(at("_live/stub.md"), stub).unwrap();
        let old = at("_archive/_live/old.md");
        assert_eq!(pointer(&at("_live/stub.md"), "/h"), Some((old.clone(), 2)));
        assert_eq!(canon(&at("_live/stub.md"), "/h"), old);
        assert_eq!(canon(&at("_live/old.md"), "/h"), old);
        assert_eq!(canon(&at("_live/none.md"), "/h"), at("_live/none.md"));
    }

    #[test]
    fn the_section_lines_leave_out_both_headings() {
        let text = "# p\n#1 above\n## Phases (#2)\n- [x] P1 (#3)\n  landed in #4\n## Results #5\n#6\n## Phases\n- [ ] P2\n";
        assert_eq!(
            section_lines(text),
            ["- [x] P1 (#3)", "  landed in #4", "- [ ] P2"],
            "a PR in the heading after the section is not a phase's"
        );
        assert!(section_lines("# p\n## Phasesless\n- [ ] x\n").is_empty());
    }

    fn plan(s: &Scratch, name: &str, body: &str) -> String {
        let p = s.0.join(name);
        write(&p, body);
        p.to_string_lossy().into_owned()
    }

    fn json(v: &[Value]) -> String {
        Value::Arr(v.to_vec()).to_json()
    }

    fn mark(n: &str, name: &str, id: &str) -> Mark {
        Mark {
            n: n.into(),
            name: name.into(),
            id: id.into(),
        }
    }

    #[test]
    fn a_row_mark_is_read_apart_from_the_phases_name() {
        let t = "## Phases\n- [ ] P1 a (after 2; needs b) <!-- row:ab-1 -->\n- [x] P2 b <!-- row:ab-2 --> (#7)\n- [ ] P3 c <!-- a note -->\n";
        let l = phase_list_text(t);
        let at = |i: usize, k: &str| l[i].at(k).as_str().map(str::to_string);
        assert_eq!(at(0, "name").as_deref(), Some("P1 a (after 2; needs b)"));
        assert_eq!(at(0, "row").as_deref(), Some("ab-1"));
        assert_eq!(at(1, "name").as_deref(), Some("P2 b (#7)"));
        // NEGATIVE CONTROL: another comment is part of the name, and names no row
        assert_eq!(at(2, "name").as_deref(), Some("P3 c <!-- a note -->"));
        assert_eq!(at(2, "row"), None);
        // a landed tick keeps the mark and puts its proof after it
        let done = String::from_utf8(ticked(t.as_bytes(), 1, "#9")).unwrap();
        assert!(
            done.contains("- [x] P1 a (after 2; needs b) <!-- row:ab-1 --> (#9)\n"),
            "{done}"
        );
    }

    #[test]
    fn marked_writes_each_id_once_on_the_one_open_line_that_reads_as_its_phase() {
        let t = "# t\n\n## Phases\n\n- [ ] P1 a\r\n- [ ] P2 b <!-- row:ab-9 -->\n- [x] P3 c\n- [ ] P4 d\n- [ ] P4 d\n";
        let ms = [
            mark("1", "P1 a", "ab-1"),
            mark("2", "P2 b", "ab-2"),
            mark("3", "P3 c", "ab-3"),
            mark("4", "P4 d", "ab-4"),
        ];
        let ms1: Vec<Mark> = phase_list_text(t)
            .iter()
            .zip(&ms)
            .map(|(p, m)| mark(&m.n, p.at("name").as_str().unwrap(), &m.id))
            .collect();
        let new = marked(t, &ms1).unwrap();
        // closed P3 and the two lines that both read P4 d are left
        assert_eq!(
            new,
            "# t\n\n## Phases\n\n- [ ] P1 a <!-- row:ab-1 -->\r\n- [ ] P2 b <!-- row:ab-2 -->\n- [x] P3 c\n- [ ] P4 d\n- [ ] P4 d\n"
        );
        assert_eq!(marked(&new, &ms1[1..]), None);
        // a line reworded since it was listed, and an id that is not one
        assert_eq!(marked(t, &[mark("1", "P1 z", "ab-1")]), None);
        assert_eq!(marked(t, &[mark("2", "P2 b", "x --> y")]), None);
    }

    #[test]
    fn a_line_whose_words_name_a_mark_keeps_them_and_gains_one_mark() {
        let word = "- [ ] P1 end each line in `<!-- row:ab-7 -->`, or `<!-- row:<id> -->`";
        let id_of = |l: &str| row_mark(l).map(|(_, id, _)| id.to_string());
        assert_eq!(id_of(word), None);
        let t = format!("## Phases\n\n{word}\n");
        let name = phase_list_text(&t)[0]
            .at("name")
            .as_str()
            .unwrap()
            .to_string();
        let ms = [mark("1", &name, "ab-1")];
        let new = marked(&t, &ms).unwrap();
        assert_eq!(new, format!("## Phases\n\n{word} <!-- row:ab-1 -->\n"));
        assert_eq!(marked(&new, &ms), None);
        let all = BTreeSet::from([("1".to_string(), name)]);
        assert_eq!(follow_text(&new, "ab-7", "ab-8", true, &all), None);
        // a stray backtick opens no span
        assert_eq!(
            id_of("- [ ] P1 a ` b <!-- row:ab-2 -->").as_deref(),
            Some("ab-2")
        );
    }

    #[test]
    fn counts_reads_only_the_phases_section() {
        let s = Scratch::new("plans-counts");
        let f = plan(
            &s,
            "a.md",
            "# A\n- [ ] not a phase\n## Phases\n- [x] one (#1)\n- [-] two\n  - [ ] a step\n* [X] three\n- [ ] four\n- [ ] five\n## Results\n- [ ] after\n",
        );
        assert_eq!(counts(&f), ["3", "5", "four"].map(String::from));
        let none = plan(&s, "b.md", "# B\n## Phases\nprose only\n");
        assert_eq!(counts(&none), ["-", "-", "-"].map(String::from));
        assert_eq!(
            counts("/no/such/plan.md"),
            ["-", "-", "-"].map(String::from)
        );
        let crlf = plan(&s, "c.md", "# C\r\n## Phases\r\n- [ ] one\r\n- [x] two\r\n");
        assert_eq!(counts(&crlf), ["1", "2", "one\r"].map(String::from));
        let blank = plan(&s, "d.md", "## Phases\n- [ ] \n- [ ] real\n");
        assert_eq!(counts(&blank), ["0", "2", "real"].map(String::from));
        let headed = plan(
            &s,
            "e.md",
            "## Phases (P1-P3)\n- [ ] one\n## Phasesx\n- [ ] no\n",
        );
        assert_eq!(counts(&headed), ["0", "1", "one"].map(String::from));
    }

    #[test]
    fn a_superseded_plan_has_no_open_phase() {
        let s = Scratch::new("plans-sup");
        let f = plan(
            &s,
            "a.md",
            "# A\n\n> **Superseded by** b.md\n## Phases\n- [ ] one\n- [x] two\n",
        );
        assert!(superseded(&f));
        assert_eq!(counts(&f), ["2", "2", "-"].map(String::from));
        assert_eq!(
            json(&phase_list(&f)),
            r#"[{"state":"deferred","name":"one","n":1},{"state":"done","name":"two","n":2}]"#
        );
        let late = plan(
            &s,
            "b.md",
            "# B\nfirst line\nSuperseded by c.md\n## Phases\n- [ ] one\n",
        );
        assert!(!superseded(&late));
        let untitled = plan(&s, "c.md", "Superseded by d.md\n");
        assert!(!superseded(&untitled));
        assert_eq!(phase_key(&f), ["one", "two"]);
    }

    #[test]
    fn phase_list_numbers_labels_and_places() {
        let s = Scratch::new("plans-list");
        let f = plan(
            &s,
            "a.md",
            "## Phases\n- [x] P4 four\n- [ ] 4b. sub\n- [ ] P4c: sub\n- [ ] plain\n- [-] P2P sync\n- [ ] p10 ten\n",
        );
        assert_eq!(
            json(&phase_list(&f)),
            concat!(
                r#"[{"state":"done","name":"P4 four","n":4},{"state":"open","name":"4b. sub","n":"4b"},"#,
                r#"{"state":"open","name":"P4c: sub","n":"4c"},{"state":"open","name":"plain","n":2},"#,
                r#"{"state":"deferred","name":"P2P sync","n":3},{"state":"open","name":"p10 ten","n":10}]"#
            )
        );
        assert_eq!(json(&phase_list("/no/such/plan.md")), "[]");
    }

    #[test]
    fn phase_key_drops_the_pr_ticks() {
        let s = Scratch::new("plans-key");
        let f = plan(
            &s,
            "a.md",
            "## Phases\n- [x] one (#2651)\n- [x] two (o/r#5, #6) (#7)  \n- [ ] three (see notes)\n- [ ] four (a)(#9)\n",
        );
        assert_eq!(
            phase_key(&f),
            ["one", "two", "three (see notes)", "four (a)"]
        );
        let one = plan(&s, "b.md", "## Phases\n- [ ] only\n");
        assert!(phase_key(&one).is_empty());
    }

    #[test]
    fn pointer_reads_a_short_stub_through_to_its_plan() {
        let s = Scratch::new("plans-pointer");
        let canon = plan(&s, "canon.md", "## Phases\n- [ ] one\n");
        let home = s.0.to_string_lossy().into_owned();
        let stub = plan(
            &s,
            "stub.md",
            "# stub\n\nPhase 07 of ~/canon.md (see: it.md): go\n",
        );
        assert_eq!(pointer(&stub, &home), Some((canon.clone(), 7)));
        let abs = plan(&s, "abs.md", &format!("Phase 3 of {canon}: run\n"));
        assert_eq!(pointer(&abs, "/nowhere"), Some((canon.clone(), 3)));
        // a plan that is not there, a line past the eighth, a long file and no number read as none
        let gone = plan(&s, "gone.md", "Phase 2 of /no/such/plan.md\n");
        assert_eq!(pointer(&gone, &home), None);
        let late = plan(
            &s,
            "late.md",
            &format!("{}Phase 2 of {canon}\n", "x\n".repeat(8)),
        );
        assert_eq!(pointer(&late, &home), None);
        let long = plan(
            &s,
            "long.md",
            &format!("Phase 2 of {canon}\n{}", "x\n".repeat(40)),
        );
        assert_eq!(pointer(&long, &home), None);
        let bare = plan(&s, "bare.md", &format!("Phase of {canon}\n"));
        assert_eq!(pointer(&bare, &home), None);
        assert_eq!(pointer("/no/such/stub.md", &home), None);
    }

    #[test]
    fn phase_title_leads_with_the_phase_name_then_its_tag_and_heading_cut_to_80() {
        // ar-5462: the phase name leads, then (P<n>, heading); never the session slug
        let h = heading("# Pasted intake gate\n\n## Phases\n");
        assert_eq!(h.as_deref(), Some("Pasted intake gate"));
        let t = phase_title(h.as_deref(), "2", "Intake gate");
        assert_eq!(t, "Intake gate (P2, Pasted intake gate)");
        assert_eq!(
            phase_title(h.as_deref(), "4 5", "Fourth; Fifth"),
            "Fourth; Fifth (P4+5, Pasted intake gate)"
        );
        // a long heading is cut at a word to what the phase name leaves; the name is never cut for it
        let long = heading(&format!("# {}\n", "word ".repeat(30)));
        let t = phase_title(long.as_deref(), "3", "Intake gate");
        assert!(
            t.len() <= 80 && t.starts_with("Intake gate (P3, word word ") && t.ends_with("word)"),
            "{t}"
        );
        // a name that leaves under 12 drops the heading; one over 80 is cut with its tag whole
        let x = "x".repeat(70);
        assert_eq!(phase_title(long.as_deref(), "3", &x), format!("{x} (P3)"));
        let t = phase_title(long.as_deref(), "3", &"word ".repeat(30));
        assert!(t.len() <= 80 && t.ends_with("word (P3)"), "{t}");
        // a name carrying a marker or non-ASCII is cleaned as the heading is, and its tags are dropped
        let t = phase_title(long.as_deref(), "3", "wire #after/lv-2 <gate> \u{e9}");
        assert_eq!(&t[..24], "wire gate (P3, word word");
        // ar-11986: P5's name; a tag in a code span is prose and stays
        assert_eq!(
            phase_title(
                None,
                "5",
                "Keep or delete the hint, decided on 7 days of the KPI #size/s #at/2027-01-06/0900"
            ),
            "Keep or delete the hint, decided on 7 days of the KPI (P5)"
        );
        assert_eq!(
            phase_title(None, "2", "wire it (#size/s) now (#6784)"),
            "wire it now (6784) (P2)"
        );
        assert_eq!(
            phase_title(None, "2", "drop `#size/s` words"),
            "drop `size/s` words (P2)"
        );
        // NEGATIVE CONTROL: a plan with no heading gets the name and the tag only
        assert_eq!(
            phase_title(heading("## Phases\n").as_deref(), "2", "Intake gate"),
            "Intake gate (P2)"
        );
    }

    #[test]
    fn a_cut_never_leaves_a_paren_or_a_backtick_span_open() {
        let bare = heading("## Phases\n");
        // the P3 name of ucp-readmit-extended.md as the queue hands it over, already cut to 80
        let n = "Multi two-process proof runs (playground branch `readmit-multi-ucp-3444`, multi";
        assert_eq!(
            phase_title(bare.as_deref(), "3", n),
            "Multi two-process proof runs (P3)"
        );
        assert_eq!(
            phase_title(
                bare.as_deref(),
                "3",
                "Run the gate on `scripts/ci-gate.sh --lane"
            ),
            "Run the gate on (P3)"
        );
        assert_eq!(title_cut("Fix the (very long) parser", 15), "Fix the");
        // NEGATIVE CONTROL: closed spans stay whole, and a name that is one open span stays as it is
        assert_eq!(
            phase_title(bare.as_deref(), "3", "Gate (P2 first) on `ci-gate.sh`"),
            "Gate (P2 first) on `ci-gate.sh` (P3)"
        );
        assert_eq!(title_balance("(all of it"), "(all of it");
    }

    #[test]
    fn heading_skips_front_matter_fences_and_subheadings() {
        assert_eq!(
            heading("---\ntitle: x\n---\n# Real <one> #tag\n").as_deref(),
            Some("Real one tag")
        );
        assert_eq!(heading("---\n# in front matter\n"), None);
        assert_eq!(
            heading("  ~~~\n# no\n  ~~~\n## sub\n#nospace\n#  Two\t \n").as_deref(),
            Some("Two")
        );
        assert_eq!(heading("# \u{e9}\n# later\n"), None);
        assert_eq!(title_cut("a: b, c;- d", 8), "a: b");
    }

    #[test]
    fn the_epic_lines_are_read_outside_code_fences() {
        let t = "```\nepic: new epic(x): example\nepic: ar-9\n```\nepic: new  epic(ui): a lobby  \nepic: gm-12abc\n";
        assert_eq!(epic_new(t).as_deref(), Some("epic(ui): a lobby"));
        assert_eq!(epic_id(t).as_deref(), Some("gm-12"));
        assert_eq!(epic_new("epic: newepic(x)\nepic: new thing\n"), None);
        assert_eq!(epic_id("epic:\tar-1x\n").as_deref(), Some("ar-1"));
        assert_eq!(epic_id("epic: ar-\nEpic: ar-2\n"), None);
        assert_eq!(
            key_id("epic: ar-\nEpic: ar-2x\n", "Epic").as_deref(),
            Some("ar-2")
        );
        assert_eq!(key_id("```\nEpic: ar-1\n```\nEpics: ar-3\n", "Epic"), None);
        assert_eq!(epic_tag("/p/_live/my-plan.md"), "#plan/my-plan");
        assert_eq!(epic_tag("notes"), "#plan/notes");
        let settled = settle_text(
            "a\n```\nepic: new epic(x): f\n```\nepic: new epic(y): z\nepic: new epic(w): q",
            "ab-1",
        );
        assert_eq!(
            settled,
            "a\n```\nepic: new epic(x): f\n```\nepic: ab-1\nepic: new epic(w): q\n"
        );
        let followed = follow_text(
            "```\nepic: ab-1\n```\nepic:\tab-12\nepic: ab-1 (words)\nepic: ab-1",
            "ab-1",
            "ab-2",
            true,
            &BTreeSet::new(),
        );
        assert_eq!(
            followed.as_deref(),
            Some("```\nepic: ab-1\n```\nepic:\tab-12\nepic: ab-2 (words)\nepic: ab-1\n")
        );
        let none = BTreeSet::new();
        assert_eq!(
            follow_text("epic: ab-12\n", "ab-1", "ab-2", true, &none),
            None
        );
        // a phase row's id follows on the lines named and marked with it, and an epic: line only with `epic`
        let p = "epic: ab-1\n## Phases\n- [ ] P1 a <!-- row:ab-1 -->\n- [ ] P2 b <!-- row:ab-12 -->\n- [ ] P3 c <!-- row:ab-1 -->\n";
        let names = BTreeSet::from([
            ("1".to_string(), "P1 a".to_string()),
            ("2".into(), "P2 b".into()),
        ]);
        assert_eq!(
            follow_text(p, "ab-1", "ab-2", false, &names),
            Some(p.replace("P1 a <!-- row:ab-1 ", "P1 a <!-- row:ab-2 "))
        );
        assert_eq!(follow_text(p, "ab-1", "ab-2", false, &none), None);
        assert!(is_epic_id("gm-12") && is_epic_id("a1-0"));
        assert!(
            !is_epic_id("1a-2")
                && !is_epic_id("ab-")
                && !is_epic_id("Ab-1")
                && !is_epic_id("ab-1-2")
        );
    }

    #[test]
    fn board_epics_index_the_tags_an_epic_row_names_the_later_one_winning() {
        let tags: Vec<String> = ["#plan/a", "#plan/b"].map(String::from).to_vec();
        let feed = r##"{"done": [{"id": "gm-1", "type": "epic", "text": "old #plan/a"}],
            "rows": [{"id": "gm-2", "type": "epic", "text": "epic(x) #plan/a"},
                     {"id": "", "type": "epic", "text": "#plan/b"},
                     {"id": "gm-3", "type": "fix", "text": "#plan/b"},
                     {"id": "gm-4", "type": "epic", "text": "y", "details": ["was: z #plan/b", "#plan/a"]}]}
            {"rows": [{"id": "gm-5", "type": "epic", "text": "#plan/b"}]} not json"##;
        let hit = board_epics(feed, &tags);
        assert_eq!(hit.get("#plan/a").map(String::as_str), Some("gm-2"));
        assert_eq!(hit.get("#plan/b").map(String::as_str), Some("gm-5"));
        assert!(board_epics("", &tags).is_empty());
    }

    #[test]
    fn verdict_reads_the_last_filing_or_drop_of_the_events_naming_the_tag() {
        let ev = |s: &str| json::stream(s).map(|v| v.unwrap().0).collect::<Vec<_>>();
        let es = ev(
            r##"{"action":"added","lane":"agent","id":"gm-6","text":"fix(x): #plan/a"}
            {"action":"added","lane":"","id":"gm-7","text":"epic(x): #plan/a"}"##,
        );
        assert_eq!(verdict(&es, "#plan/a").as_deref(), Some("pending"));
        let es =
            ev(r##"{"action":"added","lane":"agent","id":7,"text":"x epic(y) #plan/a"} null"##);
        assert_eq!(verdict(&es, "#plan/a").as_deref(), Some("epic 7"));
        let es = ev(r##"{"action":"dropped","text":"#plan/a"}"##);
        assert_eq!(verdict(&es, "#plan/a").as_deref(), Some("dropped no why"));
        assert_eq!(verdict(&es, "#plan/ab").as_deref(), Some("none"));
        assert_eq!(verdict(&ev(r##"{"text": 3}"##), "#plan/a"), None);
        assert_eq!(verdict(&ev("[1]"), "#plan/a"), None);
    }

    #[test]
    fn rows_reads_the_first_rows_line_and_rows_add_writes_one() {
        assert_eq!(
            rows("x\nrows: ar-1, AR-02 x-y 12-3 a-1-2 ar-1\nrows: zz-9\n"),
            ["12-3", "ar-02", "ar-1"]
        );
        assert!(rows("# t\n").is_empty());
        assert_eq!(
            rows_add_text("# t\nrows: ar-1 \t\n", "ar-2").as_deref(),
            Some("# t\nrows: ar-1 ar-2\n")
        );
        assert_eq!(rows_add_text("# t\nrows: ar-1\n", "ar-1"), None);
        // under the epic: line, else the title, else the top; trailing blank lines cut
        assert_eq!(
            rows_add_text("# t\n\nepic: ar-5\nbody\n\n\n", "ar-3").as_deref(),
            Some("# t\n\nepic: ar-5\nrows: ar-3\nbody\n")
        );
        assert_eq!(
            rows_add_text("x\n# t\nbody", "ar-3").as_deref(),
            Some("x\n# t\nrows: ar-3\nbody\n")
        );
        assert_eq!(rows_add_text("", "ar-3").as_deref(), Some("rows: ar-3\n"));
    }

    #[test]
    fn phase_takes_reads_the_marker_once_each_in_order() {
        let got = phase_takes("takes ar-12 and takes board row UCP-2701, takes ar-12");
        assert_eq!(got, ["ar-12", "ucp-2701"]);
        assert!(phase_takes("nothing").is_empty());
        let got = phase_takes("Retakes ab-1 (Takes row ab-3) takes abcde-1 takes row-5");
        assert_eq!(got, ["ab-3", "row-5"]);
        // NEGATIVE CONTROL: the marker documented in prose names no row
        assert!(phase_takes("a phase `takes <row-id>` closes it").is_empty());
    }

    #[test]
    fn open_row_finds_the_one_open_line_with_that_number() {
        let plan =
            "# t\n\n## Phases\n- [x] P1 a (#3)\n- [ ] P2 b\n* [ ] c\n\n## Notes\n- [ ] P2 b\n";
        assert_eq!(open_row(plan, &Pick::Number(2)), Some(4));
        assert_eq!(open_row(plan, &Pick::Number(3)), Some(5));
        assert_eq!(open_row(plan, &Pick::Number(1)), None, "a ticked box");
        assert_eq!(open_row(plan, &Pick::Number(9)), None, "no such phase");
        let twice = "## Phases\n- [ ] P1 a\n- [ ] P1 b\n";
        assert_eq!(
            open_row(twice, &Pick::Number(1)),
            None,
            "two lines carry P1"
        );
        let old = "# t\n\nSuperseded by x\n\n## Phases\n- [ ] a\n";
        assert_eq!(open_row(old, &Pick::Number(1)), None, "a superseded plan");
    }

    #[test]
    fn ticked_changes_its_line_alone_and_keeps_bytes_that_are_not_utf8() {
        let plan = b"caf\xe9\n## Phases\n* [ ] c\n- [ ] d\n";
        assert_eq!(
            ticked(plan, 2, "#12"),
            b"caf\xe9\n## Phases\n* [x] c (#12)\n- [ ] d\n"
        );
    }

    #[test]
    fn rows_due_once_the_last_phase_is_ticked_and_none_deferred() {
        let s = Scratch::new("plans-rows-due");
        let done = plan(
            &s,
            "d.md",
            "# D\nrows: ab-2, AB-1\n## Phases\n- [x] one (#1)\n",
        );
        assert_eq!(rows_due(&done), Ok(vec!["ab-1".into(), "ab-2".into()]));
        let open = plan(
            &s,
            "o.md",
            "# O\nrows: ab-1\n## Phases\n- [x] one\n- [ ] two\n",
        );
        assert_eq!(rows_due(&open), Err(1));
        let none = plan(&s, "n.md", "# N\nrows: ab-1\n");
        assert_eq!(rows_due(&none), Err(1));
        let bare = plan(&s, "b.md", "# B\n## Phases\n- [x] one\n");
        assert_eq!(rows_due(&bare), Err(1));
        let sup = plan(
            &s,
            "s.md",
            "# S\n\nSuperseded by other.md\nrows: ab-1\n## Phases\n- [ ] one\n",
        );
        assert_eq!(rows_due(&sup), Err(2));
        let def = plan(
            &s,
            "f.md",
            "# F\nrows: ab-1\n## Phases\n- [x] one\n- [-] two\n",
        );
        assert_eq!(rows_due(&def), Err(3));
        assert_eq!(rows_due(&format!("{done}.gone")), Err(1));
        assert_eq!(canon(&done, "/nowhere"), done);
    }

    #[test]
    fn open_is_a_file_not_superseded_with_a_phase_left_or_no_results() {
        let s = Scratch::new("plans-open");
        let o = |name: &str, body: &str| open(&plan(&s, name, body), "/nohome");
        assert!(o("a.md", "# A\n## Phases\n- [x] one\n- [ ] two\n"));
        assert!(!o("b.md", "# B\n## Phases\n- [x] one\n"));
        assert!(!o(
            "c.md",
            "# C\n\nSuperseded by ar-1.\n## Phases\n- [ ] one\n"
        ));
        assert!(o("d.md", "# D\n\nno checklist yet\n"));
        assert!(!o("e.md", "# E\n\n## Results\nlanded\n"));
        assert!(!open(&s.0.join("none.md").to_string_lossy(), "/nohome"));
    }
}
