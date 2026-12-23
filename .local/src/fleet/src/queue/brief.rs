//! backfill-briefs' matching: which open agent row lacks the brief of the item that worked it, and
//! which open item has no row (briefops runs the verb). The board row is the task's one record and
//! holds its brief (plan holding-194-can-start-merry-whisper P3). A row whose details are empty, or
//! only `full:`/`was:` lines, gets the brief of the item that worked it: the newest open item first,
//! else the newest done one. A body is cut at the dispatch template (`Promoted by fleet-dispatch`: the
//! run's instructions, not the task's), its markers are stripped, and a first line that is the row's
//! own words is dropped.
//!
//! A body that adds 20 characters or fewer to the row is skipped: measured 2026-11-18, each such body
//! was the row's earlier wording before the triager re-typed it, not a brief. Only a body's new lines
//! count, and they must add more than 20 characters: a line already on the row (its words, a `was:` or
//! `full:` detail) or any `was:`/`full:` line is the row's own history, as in a dispatch promotion's
//! body, which copies the row (ar-5817), and is never written to it again. An open item with no row
//! (canary, trainee, auto:epics verify and ask: items excepted: their config, epic or ask is their
//! brief) gets a story row, unless it records `intake:`: its add's row went to the outbox, so intake
//! decides its row (61 items, 2026-12-08: improvements and drops counted as owed).
//!
//! This was the entry's BRIEF_JQ, a jq program on Oniguruma regexes. The matchers below are written
//! by hand (CI builds offline, with no regex crate) to the semantics jq 1.8.2 showed: `^` is the
//! string's start only, `$` its end or the place before a final newline, `.` any char but a newline,
//! `\s` `char::is_whitespace`, and ascii_downcase ASCII only.

use super::story::tag_end;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// The words of `<!--`, `-->` and the dispatch template a body is cut at.
const OPEN: &str = "<!--";
const CLOSE: &str = "-->";
const PROMOTED: &str = "Promoted by fleet-dispatch";
/// A body must add more than this many chars to the row to be its brief.
const MIN_NEW: usize = 20; // mechanism: the cut measured 2026-11-18 between a reworded row and a brief

/// One record of the match, as BRIEF_JQ's `out` gave its nine fields; a field jq read as null or
/// false is empty, any other non-string its JSON text.
#[derive(Debug, Default, PartialEq)]
pub struct Record {
    /// `row` (a row to write), `bare` (its items repeat it), `none` (no item worked it), `new` (an
    /// open item with no row), `intake` (one whose row intake decides).
    pub kind: &'static str,
    pub key: String,
    pub prof: String,
    pub proj: String,
    pub text: String,
    pub slug: String,
    pub stamp: String,
    pub brief: String,
    pub prio: String,
}

fn ws(c: char) -> bool {
    c.is_whitespace()
}

/// Where `-->` starts in `s` at or after `from`, before the next newline.
fn close_on_line(s: &str, from: usize) -> Option<usize> {
    let line = &s[from..];
    let line = &line[..line.find('\n').unwrap_or(line.len())];
    line.find(CLOSE).map(|j| from + j)
}

/// The start of the whitespace run that ends at `i`, no earlier than `floor`.
fn ws_back(s: &str, floor: usize, i: usize) -> usize {
    s[floor..i]
        .char_indices()
        .rev()
        .take_while(|(_, c)| ws(*c))
        .last()
        .map_or(i, |(j, _)| floor + j)
}

/// `gsub("<!--.*?-->"; "")`, or with `lead` `gsub("\\s*<!--.*?-->"; "")`: each marker that closes on
/// its own line, through its first `-->`, and with `lead` the whitespace before it.
fn cut_closed(s: &str, lead: bool) -> String {
    let mut out = String::new();
    let mut pos = 0;
    while let Some(i) = s[pos..].find(OPEN).map(|j| pos + j) {
        match close_on_line(s, i + OPEN.len()) {
            Some(e) => {
                let start = if lead { ws_back(s, pos, i) } else { i };
                out.push_str(&s[pos..start]);
                pos = e + CLOSE.len();
            }
            None => {
                out.push_str(&s[pos..i + OPEN.len()]);
                pos = i + OPEN.len();
            }
        }
    }
    out.push_str(&s[pos..]);
    out
}

/// `gsub("<!--.*$"; "")`, or with `lead` `gsub("\\s*<!--.*$"; "")`: the first marker on the last line
/// (the one before a final newline) through to that line's end, which keeps the final newline.
fn cut_open(s: &str, lead: bool) -> String {
    let (body, nl) = match s.strip_suffix('\n') {
        Some(b) => (b, "\n"),
        None => (s, ""),
    };
    let last = body.rfind('\n').map_or(0, |j| j + 1);
    match body[last..].find(OPEN).map(|j| last + j) {
        Some(i) => {
            let start = if lead { ws_back(s, 0, i) } else { i };
            format!("{}{nl}", &s[..start])
        }
        None => s.to_string(),
    }
}

/// `gsub("(^|\\s)#[A-Za-z][A-Za-z0-9_/:.-]*"; " ")`: each tag, and the whitespace char before it, one space.
fn cut_tags(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut p = 0;
    while p < cs.len() {
        let end = if p == 0 { tag_end(&cs, 0) } else { None }
            .or_else(|| ws(cs[p]).then(|| tag_end(&cs, p + 1)).flatten());
        match end {
            Some(e) => {
                p = e;
                out.push(' ');
            }
            None => {
                out.push(cs[p]);
                p += 1;
            }
        }
    }
    out
}

/// `gsub("^\\s*- \\[.\\]\\s*"; "")`: a leading checkbox and the whitespace around it.
fn cut_checkbox(s: &str) -> &str {
    let rest = s.trim_start_matches(ws);
    let Some(rest) = rest.strip_prefix("- [") else {
        return s;
    };
    let mut cs = rest.chars();
    match (cs.next(), cs.next()) {
        (Some(c), Some(']')) if c != '\n' => cs.as_str().trim_start_matches(ws),
        _ => s,
    }
}

/// `gsub("\\s+"; " ")`.
fn squeeze(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.chars() {
        if ws(c) {
            gap = true;
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    if gap {
        out.push(' ');
    }
    out
}

/// BRIEF_JQ's `norm`: a text as rows compare it, markers, tags and a checkbox off, whitespace one
/// space, lower case, its ends trimmed.
pub fn norm(s: &str) -> String {
    let s = cut_tags(&cut_open(&cut_closed(s, false), false));
    squeeze(cut_checkbox(&s))
        .to_ascii_lowercase()
        .trim_matches(' ')
        .to_string()
}

/// A normed line without its `full:` or `was:` lead, and whether it had one (the row's history).
fn unlead(n: &str) -> (bool, &str) {
    for lead in ["full:", "was:"] {
        if let Some(r) = n.strip_prefix(lead) {
            return (true, r.strip_prefix(' ').unwrap_or(r));
        }
    }
    (false, n)
}

/// `held`: a line's words as a row holds them, a `full:` or `was:` lead off.
pub fn held(s: &str) -> String {
    unlead(&norm(s)).1.to_string()
}

fn blank(s: &str) -> bool {
    s.chars().all(ws)
}

/// Lines without the blank ones at either end (jq's `until` loops on `test("\\S")`).
fn trim_blank(lines: &[String]) -> &[String] {
    let a = lines.iter().position(|l| !blank(l)).unwrap_or(lines.len());
    let b = lines.iter().rposition(|l| !blank(l)).map_or(a, |j| j + 1);
    &lines[a..b]
}

/// `novel($on)`: the lines a row does not hold yet, `full:`/`was:` lines and those in `on` off.
pub fn novel(lines: &[String], on: &[String]) -> Vec<String> {
    let kept: Vec<String> = lines
        .iter()
        .filter(|l| {
            let n = norm(l);
            let (history, h) = unlead(&n);
            !(history || on.iter().any(|o| o == h))
        })
        .cloned()
        .collect();
    trim_blank(&kept).to_vec()
}

/// `body`: an item's task as lines, cut at the dispatch template, each line's markers and the
/// whitespace before them off, its trailing blank lines dropped. A task that is not a string reads as
/// none.
pub fn body(item: &Value) -> Vec<String> {
    let task = item.at("task").as_str().unwrap_or_default();
    if task.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = task.split('\n').collect();
    let cut = lines
        .iter()
        .position(|l| l.starts_with(PROMOTED))
        .unwrap_or(lines.len());
    let mut out: Vec<String> = lines[..cut]
        .iter()
        .map(|l| cut_open(&cut_closed(l, true), true))
        .collect();
    while out.last().is_some_and(|l| blank(l)) {
        out.pop();
    }
    out
}

/// `stamp`: `(<state>, queued <day>)`, the day `-` for none, as jq interpolated it.
pub fn stamp(item: &Value) -> String {
    let day = match item.at("queued") {
        Value::Null | Value::Bool(false) => "-".to_string(),
        Value::Str(s) if s.is_empty() => "null".to_string(),
        Value::Str(s) => s.split('T').next().unwrap_or_default().to_string(),
        v => v.text(),
    };
    format!("({}, queued {day})", item.at("state").text())
}

/// `.key // ""` then tostring.
fn field(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        String::new()
    }
}

/// An item that worked a row, as `$by` holds it.
struct Worked<'a> {
    item: &'a Value,
    open: bool,
    lines: Vec<String>,
    n: String,
}

/// `$by`: the items that name one of `keys` (the rows the backfill may write), by that row, each
/// group in the queue's order. Other rows are never looked up, so their items are not read.
fn by_row<'a>(items: &'a [Value], keys: &HashSet<String>) -> HashMap<String, Vec<Worked<'a>>> {
    let mut by: HashMap<String, Vec<Worked>> = HashMap::new();
    for i in items.iter().filter(|i| i.at("row").truthy()) {
        let row = i.at("row").text();
        if !keys.contains(&row) {
            continue;
        }
        let lines = body(i);
        let w = Worked {
            item: i,
            open: i.at("state").as_str() != Some("done"),
            n: norm(&lines.join("\n")),
            lines,
        };
        by.entry(row).or_default().push(w);
    }
    by
}

/// A row's `project:id`, as an item's `row` names it.
fn row_key(r: &Value) -> String {
    format!("{}:{}", r.at("project").text(), r.at("id").text())
}

/// A row the backfill may write: an agent's, with no detail but `full:`/`was:` lines.
fn bare_row(r: &Value) -> bool {
    r.at("owner").as_str() == Some("agent")
        && r.at("details").items().iter().all(|d| {
            let d = d.as_str().unwrap_or_default();
            d.starts_with("full:") || d.starts_with("was:")
        })
}

/// The sort key of an item a row may take its brief from: open first, then the newest queued.
fn newest(w: &Worked) -> (u8, Vec<i64>) {
    let q = match w.item.at("queued") {
        Value::Null | Value::Bool(false) => "0".to_string(),
        v => v.text(),
    };
    (
        u8::from(!w.open),
        q.chars().map(|c| -i64::from(u32::from(c))).collect(),
    )
}

fn row_record(r: &Value, by: &HashMap<String, Vec<Worked>>) -> Record {
    let raw = r.at("raw").as_str().unwrap_or_default();
    let t = norm(raw);
    let details: Vec<String> = r
        .at("details")
        .items()
        .iter()
        .map(|d| d.as_str().unwrap_or_default().to_string())
        .collect();
    let on: Vec<String> = std::iter::once(raw.to_string())
        .chain(details.iter().cloned())
        .map(|l| held(&l))
        .filter(|l| !l.is_empty())
        .collect();
    let key = row_key(r);
    let all: &[Worked] = by.get(&key).map_or(&[], Vec::as_slice);
    let tlen = t.chars().count();
    // The first of the open-first, newest-queued order, as jq's stable sort_by then first.
    let best = all
        .iter()
        .filter(|w| w.n != t && !t.contains(&w.n) && w.n.chars().count() > tlen + MIN_NEW)
        .filter_map(|w| {
            let nv = novel(&w.lines, &on);
            (norm(&nv.join("\n")).chars().count() > MIN_NEW).then_some((w, nv))
        })
        .min_by_key(|(w, _)| newest(w));
    let Some((w, nv)) = best else {
        return Record {
            kind: if all.is_empty() { "none" } else { "bare" },
            key,
            ..Record::default()
        };
    };
    let st = stamp(w.item);
    let mut brief = details;
    brief.push(format!("from item {} {st}", w.item.at("slug").text()));
    brief.extend(nv);
    Record {
        kind: "row",
        key,
        prof: field(r.at("profile")),
        proj: field(r.at("project")),
        text: raw.to_string(),
        slug: field(w.item.at("slug")),
        stamp: st,
        brief: brief.join("\n"),
        prio: String::new(),
    }
}

/// Work with its own record, so add files it no row: a job item (its command is its record: a row
/// would let a failed job un-start it), a board row's item, an ask's resume (ask-resume sets its
/// row), a canary or a trainee review (the trainee's row). The briefs check reads the same set, so
/// an open job is not a missing row (ar-9974).
pub fn own_record(mode: &str, from: &str) -> bool {
    mode == "job"
        || from.starts_with("board:")
        || from.starts_with("ask:")
        || matches!(from, "canary" | "trainee")
}

/// An open item that may need a row: none named, and not one whose origin or tags is its brief.
fn rowless(i: &Value) -> bool {
    let from = field(i.at("from"));
    i.at("state").as_str() != Some("done")
        && !i.at("row").truthy()
        && !own_record(&field(i.at("mode")), &from)
        && from != "auto:epics"
        && !tags_canary(&field(i.at("tags")))
}

/// `test("(^| )canary( |$)")`: `$` also matches before a final newline.
fn tags_canary(tags: &str) -> bool {
    let t = tags.strip_suffix('\n').unwrap_or(tags);
    t.split(' ').any(|w| w == "canary")
}

fn new_record(i: &Value) -> Record {
    let key = field(i.at("slug"));
    if *i.or("intake", &Value::Str(String::new())) != Value::Str(String::new()) {
        return Record {
            kind: "intake",
            key,
            ..Record::default()
        };
    }
    Record {
        kind: "new",
        slug: key.clone(),
        key,
        proj: field(i.at("project")),
        brief: body(i).join("\n"),
        prio: field(i.at("priority")),
        ..Record::default()
    }
}

/// Every record, the board's rows first in its order, then the row-less items in the queue's.
pub fn records(items: &[Value], board: &Value) -> Vec<Record> {
    let rows: Vec<&Value> = board
        .at("rows")
        .items()
        .iter()
        .filter(|r| bare_row(r))
        .collect();
    let by = by_row(items, &rows.iter().map(|r| row_key(r)).collect());
    let mut out: Vec<Record> = rows.iter().map(|r| row_record(r, &by)).collect();
    out.extend(items.iter().filter(|i| rowless(i)).map(new_record));
    out
}

/// The items of `list --json`: every value in its output.
pub fn read_items(text: &str) -> Option<Vec<Value>> {
    json::stream(text).map(|r| r.ok().map(|(v, _)| v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &[&str]) -> Vec<String> {
        s.iter().map(|l| l.to_string()).collect()
    }

    fn item(slug: &str, extra: &str) -> Value {
        let base = format!(
            r#"{{"slug":"{slug}","state":"queued","project":"game","queued":"2026-11-10T00:00:00Z","tags":"","task":"body of {slug}","priority":"low"{extra}}}"#
        );
        json::parse(&base).unwrap()
    }

    #[test]
    fn a_marker_goes_through_its_first_close_on_its_own_line_and_an_open_one_on_the_last_line_to_its_end(
    ) {
        assert_eq!(cut_closed("a<!--x-->b<!--y-->c", false), "abc");
        assert_eq!(cut_closed("a<!-- x --> y -->", false), "a y -->");
        assert_eq!(cut_closed("<!---->x<!-->y", false), "x<!-->y");
        // A newline ends a marker's search: the next one may still close.
        assert_eq!(cut_closed("x<!--a\nb-->y", false), "x<!--a\nb-->y");
        assert_eq!(cut_closed("x<!--a\n<!--b-->y", false), "x<!--a\ny");
        assert_eq!(cut_open("x<!--a\nb-->y", false), "x<!--a\nb-->y");
        // Greedy from the first marker on the last line (jq: "x").
        assert_eq!(cut_open("x<!--a-->y<!--b", false), "x");
        assert_eq!(cut_open("a\nx <!--b\n", false), "a\nx \n");
        assert_eq!(cut_open("a\nx <!--b\n\n", false), "a\nx <!--b\n\n");
        // The leading form takes the whitespace run before the marker, and only that run.
        assert_eq!(cut_closed("a  <!-- x -->b", true), "ab");
        assert_eq!(cut_closed("a<!--x--> \t<!--y-->b", true), "ab");
        assert_eq!(cut_open("a \t<!-- open", true), "a");
        assert_eq!(norm("x<!--a-->y<!--b"), "xy");
    }

    #[test]
    fn a_tag_is_one_space_and_needs_the_string_start_or_whitespace_before_it() {
        assert_eq!(cut_tags("#a#b #c\n#d"), " #b  ");
        assert_eq!(cut_tags("a#b #1x #size/m.x:y-z_q tail"), "a#b #1x  tail");
        assert_eq!(cut_tags("\u{a0}#tag"), " ");
        assert_eq!(norm("Fix #size/m  the thing #high"), "fix the thing");
    }

    #[test]
    fn a_checkbox_goes_only_at_the_start_and_takes_any_one_char_but_a_newline() {
        assert_eq!(cut_checkbox("  - [x]  do it"), "do it");
        assert_eq!(cut_checkbox("- [ ]do it"), "do it");
        assert_eq!(cut_checkbox("- [\u{e9}] do"), "do");
        assert_eq!(cut_checkbox("- [\n] do"), "- [\n] do");
        assert_eq!(cut_checkbox("- [xx] do"), "- [xx] do");
        assert_eq!(cut_checkbox("a - [x] do"), "a - [x] do");
        assert_eq!(norm("- [x] - [ ] Twice"), "- [ ] twice");
    }

    #[test]
    fn whitespace_is_rusts_and_case_is_ascii_only() {
        // U+0085, U+00A0, U+2028 and U+3000 are \s to Oniguruma; U+200B and U+FEFF are not.
        assert_eq!(norm("A\u{85}B\u{a0}C\u{2028}D\u{3000}E"), "a b c d e");
        assert_eq!(norm("a\u{200b}b\u{feff}c"), "a\u{200b}b\u{feff}c");
        assert_eq!(norm("\u{c4}B"), "\u{c4}b");
        assert_eq!(norm("  \t one \n\n two  "), "one two");
        assert_eq!(norm(""), "");
    }

    #[test]
    fn held_drops_one_full_or_was_lead() {
        assert_eq!(held("was: Old words"), "old words");
        assert_eq!(held("full:New"), "new");
        assert_eq!(held("Was: was: x"), "was: x");
        assert_eq!(held("wasnt: x"), "wasnt: x");
    }

    #[test]
    fn novel_drops_history_and_lines_on_the_row_then_blank_ends() {
        let on = lines(&["the row", "old words"]);
        let got = novel(
            &lines(&[
                "",
                "The   Row",
                "was: anything",
                "  ",
                "new line",
                "",
                "Old words #x",
                " ",
            ]),
            &on,
        );
        assert_eq!(got, lines(&["new line"]));
        assert_eq!(novel(&lines(&["a", "", "b"]), &[]), lines(&["a", "", "b"]));
        assert!(novel(&lines(&[" ", "\t"]), &[]).is_empty());
    }

    #[test]
    fn a_canary_tag_is_a_whole_word_and_a_final_newline_ends_it() {
        assert!(tags_canary("x canary"));
        assert!(tags_canary("canary\n"));
        assert!(!tags_canary("canary\n\n"));
        assert!(!tags_canary("x\ncanary"));
        assert!(!tags_canary("canaryx"));
    }

    #[test]
    fn a_body_is_cut_at_the_dispatch_template_and_loses_its_markers_and_trailing_blanks() {
        let it = |task: &str| item("x", &format!(r#","task":{}"#, json::quote(task)));
        assert_eq!(
            body(&it(
                "Do it  <!-- n -->\nmore <!-- open\n\nPromoted by fleet-dispatch: run\nafter"
            )),
            lines(&["Do it", "more"])
        );
        assert!(body(&it("Promoted by fleet-dispatch first")).is_empty());
        assert!(body(&it("")).is_empty());
        assert_eq!(body(&it("a\n\n b\n \n")), lines(&["a", "", " b"]));
        assert!(body(&item("x", r#","task":null"#)).is_empty());
    }

    #[test]
    fn a_stamp_reads_as_jq_interpolated_it() {
        assert_eq!(stamp(&item("x", "")), "(queued, queued 2026-11-10)");
        assert_eq!(
            stamp(&item("x", r#","queued":null,"state":null"#)),
            "(null, queued -)"
        );
        assert_eq!(
            stamp(&item("x", r#","queued":"""#)),
            "(queued, queued null)"
        );
    }

    // The two cases of tests/unit/agent_queue/agent_queue_backfill_filter.bats, moved here.
    fn kinds(items: &[Value]) -> Vec<(String, String)> {
        let board = json::parse(r#"{"rows":[]}"#).unwrap();
        records(items, &board)
            .into_iter()
            .map(|r| (r.kind.to_string(), r.key))
            .collect()
    }

    #[test]
    fn an_item_whose_origin_tags_or_job_is_its_brief_gets_no_row() {
        let items = [
            item("verify-ep-3", r#","from":"auto:epics""#),
            item("ask-abc", r#","from":"ask:abc""#),
            item("probe", r#","from":"canary""#),
            item("tagged", r#","from":"human","tags":"x canary""#),
            item("deploy-step", r#","from":"item:ar-1","mode":"job""#),
            item("docs-pass", r#","from":"auto:docs-cleanup""#),
            item("plain", r#","from":"human""#),
        ];
        assert_eq!(
            kinds(&items),
            [
                ("new".into(), "docs-pass".into()),
                ("new".into(), "plain".into())
            ]
        );
        let r = &records(&items[6..], &json::parse(r#"{"rows":[]}"#).unwrap())[0];
        assert_eq!(
            (
                r.proj.as_str(),
                r.slug.as_str(),
                r.brief.as_str(),
                r.prio.as_str()
            ),
            ("game", "plain", "body of plain", "low")
        );
    }

    #[test]
    fn an_item_that_records_intake_is_intakes_to_row() {
        let items = [
            item(
                "adopt-pr",
                r#","from":"auto:adopt","intake":"2026-12-08T00:00:00Z""#,
            ),
            item("plain", r#","from":"human""#),
        ];
        assert_eq!(
            kinds(&items),
            [
                ("intake".into(), "adopt-pr".into()),
                ("new".into(), "plain".into())
            ]
        );
    }

    fn board(rows: &str) -> Value {
        json::parse(&format!(r#"{{"rows":[{rows}]}}"#)).unwrap()
    }

    fn row(id: &str, raw: &str, details: &str) -> String {
        format!(
            r#"{{"project":"game","id":"{id}","owner":"agent","profile":"lab","raw":{},"details":[{details}]}}"#,
            json::quote(raw)
        )
    }

    #[test]
    fn a_bare_row_takes_the_newest_open_items_new_lines() {
        let long = "Build the title screen with a menu.\nUse the house palette and the logo art.";
        let items = [
            item(
                "old",
                &format!(
                    r#","row":"game:gm-1","state":"done","queued":"2026-11-12T00:00:00Z","task":{}"#,
                    json::quote(long)
                ),
            ),
            item(
                "new-a",
                &format!(
                    r#","row":"game:gm-1","queued":"2026-11-10T00:00:00Z","task":{}"#,
                    json::quote(long)
                ),
            ),
            item(
                "new-b",
                &format!(
                    r#","row":"game:gm-1","queued":"2026-11-11T00:00:00Z","task":{}"#,
                    json::quote(long)
                ),
            ),
        ];
        let b = board(
            &[
                row("gm-1", "Title screen", r#""was: the menu""#),
                row("gm-2", "Other", ""),
                row("gm-3", "Briefed", r#""real brief""#),
            ]
            .join(","),
        );
        let rs = records(&items, &b);
        assert_eq!(rs.len(), 2);
        assert_eq!(
            rs[0],
            Record {
                kind: "row",
                key: "game:gm-1".into(),
                prof: "lab".into(),
                proj: "game".into(),
                text: "Title screen".into(),
                slug: "new-b".into(),
                stamp: "(queued, queued 2026-11-11)".into(),
                brief: format!(
                    "was: the menu\nfrom item new-b (queued, queued 2026-11-11)\n{long}"
                ),
                prio: String::new(),
            }
        );
        assert_eq!((rs[1].kind, rs[1].key.as_str()), ("none", "game:gm-2"));
    }

    #[test]
    fn a_body_that_repeats_the_row_or_adds_twenty_chars_or_fewer_is_no_brief() {
        let b = board(&row(
            "gm-1",
            "Fix the cache step",
            r#""was: cache the image""#,
        ));
        let with = |task: &str| {
            [item(
                "a",
                &format!(r#","row":"game:gm-1","task":{}"#, json::quote(task)),
            )]
        };
        // A body the row's words already hold.
        assert_eq!(records(&with("Fix the cache step"), &b)[0].kind, "bare");
        // Long enough as a whole, but its new lines add 20 chars or fewer.
        assert_eq!(
            records(
                &with("Fix the cache step\nwas: cache the image\nshort new line"),
                &b
            )[0]
            .kind,
            "bare"
        );
        assert_eq!(
            records(&with("Fix the cache step\nCache the tests image so an outage stops redding PRs"), &b)[0].brief,
            "was: cache the image\nfrom item a (queued, queued 2026-11-10)\nCache the tests image so an outage stops redding PRs"
        );
        // A row with a real detail, or the human's, is not read.
        let other = board(&format!(
            r#"{},{}"#,
            row("gm-2", "x", r#""a brief""#),
            r#"{"project":"game","id":"gm-3","owner":"human","raw":"y","details":[]}"#
        ));
        assert!(records(&[], &other).is_empty());
    }

    #[test]
    fn the_queue_list_reads_as_a_stream_of_values() {
        assert_eq!(
            read_items("{\"a\":1}\n{\"a\":2}\n").map(|v| v.len()),
            Some(2)
        );
        assert_eq!(read_items("").map(|v| v.len()), Some(0));
        assert!(read_items("{\"a\":1} nope").is_none());
    }
}
