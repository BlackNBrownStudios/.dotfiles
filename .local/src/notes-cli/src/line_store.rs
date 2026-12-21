//! A store of lines: a section with the inbox grammar ([`sheet::lines_in`]) plus the file's
//! `## Dropped`. A line leaves its section for `## Dropped` with a stamp, `## Dropped` lists what
//! went and why, and a restore puts a line back where it was. The project Inbox is the first
//! store (`ptask <p> inbox`); the outbox and captures reuse these functions. Each function takes
//! the file's text and returns new text, so the caller owns the lock, the write and the event.

use crate::md;
use crate::project_tasks::{Pick, Writer};
use crate::sheet::{self, InboxLine};
use chrono::NaiveDate;

/// The section a dropped line moves to, at the foot of its own file.
pub(crate) const DROPPED: &str = "Dropped";

/// The marker token holding a dropped line's place in its section (0-based), for a restore.
const AT: &str = "at:";

/// The marker token holding a dropped line's checkbox (`box:_` open, `box:/`, `box:x`), so the
/// entry stays a bare bullet and a restore puts the checkbox back.
const BOX: &str = "box:";

/// Each checkbox a line can start with, and the character its [`BOX`] token keeps.
const BOXES: [(&str, char); 4] = [
    ("- [ ]", '_'),
    ("- [/]", '/'),
    ("- [x]", 'x'),
    ("- [X]", 'X'),
];

/// The marker token that starts a drop's stamp: `dropped: <why> <day> by <who>`, the token a
/// dropped board row carries too ([`md::is_dropped`]).
const STAMP: &str = "dropped:";

/// Who dropped a line, when, and why.
pub(crate) struct Stamp<'a> {
    pub why: &'a str,
    pub on: NaiveDate,
    /// One word: `human`, a runner's name, or `agent`.
    pub by: &'a str,
}

impl Stamp<'_> {
    /// The stamp's words, `<why> <day> by <who>`, `who` one word: what follows `dropped:` in a
    /// line store's marker and in a report's frontmatter.
    pub(crate) fn words(&self) -> String {
        let by: String = self.by.split_whitespace().collect::<Vec<_>>().join("-");
        format!("{} {} by {by}", self.why.trim(), self.on.format("%Y-%m-%d"))
    }
}

/// One entry of `## Dropped`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dropped {
    /// The entry as it is in `## Dropped`.
    pub entry: InboxLine,
    /// The words as they read before the drop, the stamp and place taken off.
    pub text: String,
    pub why: String,
    /// None for an entry with no dated stamp (moved there by hand).
    pub on: Option<NaiveDate>,
    pub by: String,
    /// Its place among the lines of its section when it was dropped.
    pub at: usize,
}

/// Who a drop is stamped by, from the environment ([`Writer::stamp_name`]).
pub(crate) fn who() -> String {
    Writer::from_env(None).stamp_name()
}

/// `edit --to`'s words as one trimmed line; none is refused, since `<store> drop` takes a line out.
pub(crate) fn new_words(to: &str, store: &str) -> anyhow::Result<String> {
    let to = agent_core::lines::one_line(to);
    if to.trim().is_empty() {
        anyhow::bail!("--to needs words; `{store} drop` takes a line out");
    }
    Ok(to.trim().to_string())
}

/// `drop --why`'s reason as one trimmed line; a drop with none is refused.
pub(crate) fn reason(why: &str) -> anyhow::Result<String> {
    let why = agent_core::lines::one_line(why);
    if why.trim().is_empty() {
        anyhow::bail!(
            "--why needs a reason (vague, dup, done, stale, not-work, split, or your own words)"
        );
    }
    Ok(why.trim().to_string())
}

/// The stamp of a drop made today by `by` for `why`.
pub(crate) fn stamp_today<'a>(why: &'a str, by: &'a str) -> Stamp<'a> {
    Stamp {
        why,
        on: chrono::Local::now().date_naive(),
        by,
    }
}

/// The line of `lines` that `pick` names ([`crate::project_tasks::picked_line`]), if any.
pub(crate) fn picked<'a>(
    pick: &Pick,
    lines: &'a [InboxLine],
) -> anyhow::Result<Option<&'a InboxLine>> {
    let n = crate::project_tasks::picked_line(pick, lines)?;
    Ok(n.and_then(|n| lines.iter().find(|l| l.line == n)))
}

/// What a `show` verb prints: the line's words, then its detail lines.
pub(crate) fn print_line(line: &InboxLine) {
    println!("{}", line.text);
    for d in &line.details {
        println!("{d}");
    }
}

/// What a line verb prints and exits with when its query names no `what` (`outbox line`).
pub(crate) fn no_match(what: &str, pick: &Pick) -> anyhow::Result<i32> {
    eprintln!("no {what} matches '{pick}'");
    Ok(1)
}

/// One dropped entry as `<store> dropped --json` prints it.
pub(crate) fn dropped_json(d: &Dropped) -> serde_json::Value {
    serde_json::json!({
        "line": d.entry.line, "raw": d.entry.raw, "text": d.text, "why": d.why, "day": dropped_day(d),
        "by": d.by, "details": d.entry.details,
    })
}

/// One dropped entry as `<store> dropped` prints it: `day<TAB>by<TAB>why<TAB>text`, `-` undated.
pub(crate) fn dropped_tsv(d: &Dropped) -> String {
    let on = dropped_day(d).unwrap_or_else(|| "-".into());
    format!("{on}\t{}\t{}\t{}", d.by, d.why, d.text)
}

/// A store's `## Dropped` printed by its `dropped` verb: a JSON array or one TSV row each.
pub(crate) fn print_dropped(gone: &[Dropped], json: bool) {
    if json {
        let rows: Vec<serde_json::Value> = gone.iter().map(dropped_json).collect();
        println!("{}", serde_json::Value::Array(rows));
    } else {
        for d in gone {
            println!("{}", dropped_tsv(d));
        }
    }
}

fn dropped_day(d: &Dropped) -> Option<String> {
    d.on.map(|on| on.format("%Y-%m-%d").to_string())
}

/// Whether `pick` names this dropped entry: its words hold the query, or with `--exact` its
/// whole line or its words as they read before the drop are the query.
pub(crate) fn dropped_hits(pick: &Pick, d: &Dropped) -> bool {
    match pick {
        Pick::Words(q) | Pick::Id(q) => d.text.to_lowercase().contains(q.as_str()),
        Pick::Exact(whole) => d.entry.raw == *whole || d.text == *whole,
    }
}

/// `content` with the first line of `## <heading>` that `hits` accepts moved to the end of
/// `## Dropped` (the section added at the file's foot when it has none), and that line. The
/// entry is a bare bullet, so no reader of open or closed rows takes it for one, stamped
/// `<!-- [box:<c>] at:<n> dropped: <why> <day> by <who> -->` after any marker the line had; its detail lines
/// go with it as written. None when nothing in the section matches.
pub(crate) fn drop<P>(
    content: &str,
    heading: &str,
    hits: P,
    stamp: &Stamp,
) -> Option<(String, InboxLine)>
where
    P: Fn(&InboxLine) -> bool,
{
    let live = sheet::lines_in(content, heading);
    let at = live.iter().position(&hits)?;
    let line = live[at].clone();
    let lines: Vec<&str> = content.lines().collect();
    let raw = line.raw.trim_start();
    let boxed = BOXES
        .iter()
        .find(|(b, _)| raw.starts_with(b))
        .map_or(String::new(), |(_, c)| format!("{BOX}{c} "));
    let mut block = vec![md::add_marker(
        &format!("- {}", line.text),
        &format!("{boxed}{AT}{at} {STAMP} {}", stamp.words()),
    )];
    block.extend(details_of(&lines, &line));
    let mut out: Vec<&str> = lines[..line.line - 1].to_vec();
    out.extend_from_slice(&lines[line.last..]);
    Some((append_dropped(&out, &block), line))
}

/// The entries of `## Dropped`, oldest first.
pub(crate) fn dropped(content: &str) -> Vec<Dropped> {
    sheet::lines_in(content, DROPPED)
        .into_iter()
        .map(|entry| {
            let (why, on, by) = stamp_of(&entry.raw);
            Dropped {
                text: sheet::inbox_text(&undropped(&entry.raw)),
                at: place_of(&entry.raw),
                entry,
                why,
                on,
                by,
            }
        })
        .collect()
}

/// `content` with the first entry of `## Dropped` that `hits` accepts back in `## <heading>`, at
/// the place it was dropped from (the end when the section is shorter now), stamp and place
/// taken off, and that entry. `## Dropped` goes when it is left empty. None when nothing matches.
pub(crate) fn restore<P>(content: &str, heading: &str, hits: P) -> Option<(String, Dropped)>
where
    P: Fn(&Dropped) -> bool,
{
    let found = dropped(content).into_iter().find(|d| hits(d))?;
    let lines: Vec<&str> = content.lines().collect();
    let mut block = vec![undropped(&found.entry.raw)];
    block.extend(details_of(&lines, &found.entry));
    let mut rest: Vec<&str> = lines[..found.entry.line - 1].to_vec();
    rest.extend_from_slice(&lines[found.entry.last..]);
    let rest = without_empty_dropped(&joined(&rest));
    let out = match sheet::lines_in(&rest, heading).get(found.at) {
        Some(next) => {
            let mut v: Vec<String> = rest.lines().map(str::to_string).collect();
            let at = next.line - 1;
            v.splice(at..at, block);
            joined(&v)
        }
        None => sheet::put_in(&rest, heading, &block),
    };
    Some((out, found))
}

/// `content` with the words of the first line of `## <heading>` that `hits` accepts replaced by
/// `words`; its bullet or checkbox, its marker and its detail lines stay. The line as it was, or
/// None when nothing matches.
pub(crate) fn edit<P>(
    content: &str,
    heading: &str,
    hits: P,
    words: &str,
) -> Option<(String, InboxLine)>
where
    P: Fn(&InboxLine) -> bool,
{
    let line = sheet::lines_in(content, heading)
        .into_iter()
        .find(|l| hits(l))?;
    let mut v: Vec<String> = content.lines().map(str::to_string).collect();
    v[line.line - 1] = reworded(&line.raw, words);
    Some((joined(&v), line))
}

/// The line ranges (0-based, each an entry and its detail lines) of the `## Dropped` entries
/// the Done window no longer keeps: dropped `days` or more before `today`, or undated, as a
/// closed row with no `done:` leaves `## Tasks`. The sweep rolls them into the version note.
pub(crate) fn old_dropped(
    content: &str,
    today: NaiveDate,
    days: i64,
) -> Vec<std::ops::Range<usize>> {
    dropped(content)
        .into_iter()
        .filter(|d| d.on.is_none_or(|on| (today - on).num_days() >= days))
        .map(|d| d.entry.line - 1..d.entry.last)
        .collect()
}

/// `content` without a `## Dropped` heading that has no entry left under it, and the blank
/// lines before it.
pub(crate) fn without_empty_dropped(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let Some(span) = md::section_span(&lines, DROPPED) else {
        return content.to_string();
    };
    if lines[span.clone()].iter().any(|l| !l.trim().is_empty()) {
        return content.to_string();
    }
    let mut start = span.start - 1;
    while start > 0 && lines[start - 1].trim().is_empty() {
        start -= 1;
    }
    let mut out: Vec<&str> = lines[..start].to_vec();
    out.extend_from_slice(&lines[span.end..]);
    joined(&out)
}

/// The detail lines under `line` as the file has them, trailing blanks off.
fn details_of(lines: &[&str], line: &InboxLine) -> Vec<String> {
    let mut d: Vec<String> = lines[line.line..line.last]
        .iter()
        .map(|l| (*l).to_string())
        .collect();
    while d.last().is_some_and(|l| l.trim().is_empty()) {
        d.pop();
    }
    d
}

/// `lines` with `block` after the last entry of `## Dropped`, the section added at the foot when
/// there is none.
fn append_dropped<S: AsRef<str>>(lines: &[S], block: &[String]) -> String {
    let mut v: Vec<String> = lines.iter().map(|l| l.as_ref().to_string()).collect();
    let refs: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
    match md::section_span(&refs, DROPPED) {
        Some(span) => {
            let mut at = span.end;
            while at > span.start && v[at - 1].trim().is_empty() {
                at -= 1;
            }
            v.splice(at..at, block.iter().cloned());
        }
        None => {
            while v.last().is_some_and(|l| l.trim().is_empty()) {
                v.pop();
            }
            if !v.is_empty() {
                v.push(String::new());
            }
            v.push(format!("## {DROPPED}"));
            v.extend(block.iter().cloned());
        }
    }
    joined(&v)
}

/// The marker tokens of `line` and the index of its [`STAMP`], when it has one.
fn marker_tokens(line: &str) -> (Vec<String>, Option<usize>) {
    let toks: Vec<String> = md::marker_of(line)
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let k = toks.iter().position(|t| t == STAMP);
    (toks, k)
}

/// The why, day and who of an entry's stamp. An entry with no `<day> by <who>` tail reads as
/// all why, undated.
fn stamp_of(line: &str) -> (String, Option<NaiveDate>, String) {
    let (toks, Some(k)) = marker_tokens(line) else {
        return (String::new(), None, String::new());
    };
    stamp_parts(&toks[k + 1..])
}

/// The why, day and who of a stamp's words ([`Stamp::words`]); words with no `<day> by <who>`
/// tail read as all why, undated.
pub(crate) fn stamp_parts(rest: &[String]) -> (String, Option<NaiveDate>, String) {
    let n = rest.len();
    if n >= 3 && rest[n - 2] == "by" {
        if let Ok(on) = NaiveDate::parse_from_str(&rest[n - 3], "%Y-%m-%d") {
            return (rest[..n - 3].join(" "), Some(on), rest[n - 1].clone());
        }
    }
    (rest.join(" "), None, String::new())
}

/// The `at:` place a drop stamped just before its [`STAMP`]; past the end when it has none.
fn place_of(line: &str) -> usize {
    let (toks, k) = marker_tokens(line);
    k.filter(|&k| k > 0)
        .and_then(|k| toks[k - 1].strip_prefix(AT)?.parse().ok())
        .unwrap_or(usize::MAX)
}

/// An entry's line as it was before the drop: its checkbox back from a [`BOX`] token, the marker
/// without the stamp and the `at:` and `box:` tokens just before it, and gone when nothing else
/// is left in it.
fn undropped(line: &str) -> String {
    let t = line.trim_end();
    let (toks, Some(mut k)) = marker_tokens(t) else {
        return t.to_string();
    };
    if k > 0 && toks[k - 1].starts_with(AT) {
        k -= 1;
    }
    let mut checkbox = None;
    if k > 0 {
        if let Some(c) = toks[k - 1].strip_prefix(BOX) {
            checkbox = BOXES
                .iter()
                .find(|(_, b)| c == b.to_string())
                .map(|(b, _)| *b);
            k -= 1;
        }
    }
    let head = t[..t.rfind("<!--").unwrap_or(t.len())].trim_end();
    let head = match (checkbox, head.strip_prefix("- ")) {
        (Some(b), Some(words)) => format!("{b} {words}"),
        _ => head.to_string(),
    };
    if k == 0 {
        head
    } else {
        format!("{head} <!-- {} -->", toks[..k].join(" "))
    }
}

/// `raw` with its words replaced by `words`, its bullet or checkbox and its marker kept.
fn reworded(raw: &str, words: &str) -> String {
    let t = raw.trim_end();
    let bullet = ["- [ ]", "- [/]", "- [x]", "- [X]", "-", "*"]
        .into_iter()
        .find(|b| t.starts_with(b));
    let marker = match (t.rfind("<!--"), t.ends_with("-->")) {
        (Some(i), true) => Some(&t[i..]),
        _ => None,
    };
    let words = agent_core::lines::one_line(words.trim());
    let mut out = bullet.map_or(String::new(), |b| format!("{b} "));
    out.push_str(&words);
    if let Some(m) = marker {
        out.push(' ');
        out.push_str(m);
    }
    out
}

/// `lines` as file text, ending in a newline.
fn joined<S: AsRef<str>>(lines: &[S]) -> String {
    let mut out = lines
        .iter()
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = "# game\n\n## Inbox\n\n- first ask\n- second ask\n  why it matters\n  - a sub point\n- third ask\n\n## Tasks\n\n- [ ] feat(x): a row <!-- id:g-1 -->\n\n---\n\n### Done\n\n- [x] fix(y): closed <!-- id:g-2 done:2026-12-01 -->\n";

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn stamp() -> Stamp<'static> {
        Stamp {
            why: "dup of g-1",
            on: day("2026-12-19"),
            by: "inbox-triage",
        }
    }

    #[test]
    fn drop_then_restore_puts_the_line_back_where_it_was() {
        let (out, line) = drop(SHEET, sheet::INBOX, |l| l.text == "second ask", &stamp()).unwrap();
        assert_eq!(line.text, "second ask");
        assert!(!sheet::lines_in(&out, sheet::INBOX)
            .iter()
            .any(|l| l.text == "second ask"));
        assert!(out.ends_with(
            "### Done\n\n- [x] fix(y): closed <!-- id:g-2 done:2026-12-01 -->\n\n## Dropped\n- second ask <!-- at:1 dropped: dup of g-1 2026-12-19 by inbox-triage -->\n  why it matters\n  - a sub point\n"
        ));

        let gone = dropped(&out);
        assert_eq!(gone.len(), 1);
        let d = &gone[0];
        assert_eq!(
            (d.text.as_str(), d.why.as_str(), d.on, d.by.as_str(), d.at),
            (
                "second ask",
                "dup of g-1",
                Some(day("2026-12-19")),
                "inbox-triage",
                1
            )
        );
        assert_eq!(d.entry.details, ["why it matters", "- a sub point"]);
        let json = dropped_json(d);
        let pick = Pick::Exact(json["raw"].as_str().unwrap().into());
        assert!(dropped_hits(&pick, d));

        let (back, was) = restore(&out, sheet::INBOX, |d| dropped_hits(&pick, d)).unwrap();
        assert_eq!(was.text, "second ask");
        assert_eq!(back, SHEET);
        assert!(dropped(&back).is_empty());
    }

    #[test]
    fn a_checkbox_line_drops_as_a_bare_bullet_and_restores_with_its_checkbox() {
        for b in ["- [ ]", "- [/]", "- [x]"] {
            let s = SHEET.replace("- first ask", &format!("{b} first ask <!-- from:ar-9 -->"));
            let (out, _) =
                drop(&s, sheet::INBOX, |l| l.text.starts_with("first"), &stamp()).unwrap();
            let entry = &dropped(&out)[0];
            assert!(
                entry
                    .entry
                    .raw
                    .starts_with("- first ask <!-- from:ar-9 box:"),
                "{b}: {}",
                entry.entry.raw
            );
            assert_eq!(entry.at, 0);
            let (back, _) = restore(&out, sheet::INBOX, |d| d.text.starts_with("first")).unwrap();
            assert_eq!(back, s, "{b}");
        }
    }

    #[test]
    fn the_last_line_restores_to_the_end_and_a_line_keeps_its_own_marker() {
        let s = SHEET.replace("- third ask", "- third ask <!-- from:ar-9 -->");
        let (out, _) = drop(&s, sheet::INBOX, |l| l.text.starts_with("third"), &stamp()).unwrap();
        assert!(out.contains(
            "- third ask <!-- from:ar-9 at:2 dropped: dup of g-1 2026-12-19 by inbox-triage -->"
        ));
        let (back, _) = restore(&out, sheet::INBOX, |d| d.text.starts_with("third")).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn a_second_drop_joins_the_section_and_a_stale_place_restores_at_the_end() {
        let (one, _) = drop(SHEET, sheet::INBOX, |l| l.text == "third ask", &stamp()).unwrap();
        let (two, _) = drop(&one, sheet::INBOX, |l| l.text == "first ask", &stamp()).unwrap();
        let texts: Vec<String> = dropped(&two).into_iter().map(|d| d.text).collect();
        assert_eq!(texts, ["third ask", "first ask"]);
        // "third ask" was at 2; only one line is left, so it goes to the end.
        let (back, _) = restore(&two, sheet::INBOX, |d| d.text == "third ask").unwrap();
        let live: Vec<String> = sheet::lines_in(&back, sheet::INBOX)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(live, ["second ask", "third ask"]);
        assert_eq!(dropped(&back).len(), 1);
    }

    #[test]
    fn a_hand_written_entry_reads_undated_and_restores_at_the_end() {
        let s = "## Inbox\n\n## Dropped\n- typed by hand\n";
        let d = &dropped(s)[0];
        assert_eq!((d.why.as_str(), d.on, d.at), ("", None, usize::MAX));
        let (out, _) = restore(s, sheet::INBOX, |_| true).unwrap();
        assert_eq!(out, "## Inbox\n- typed by hand\n");
    }

    #[test]
    fn edit_keeps_the_bullet_marker_and_details() {
        let s = SHEET.replace("- second ask", "- [ ] second ask <!-- from:ar-9 -->");
        let (out, was) = edit(
            &s,
            sheet::INBOX,
            |l| l.text.starts_with("second"),
            "better words",
        )
        .unwrap();
        assert!(was.text.starts_with("second ask"));
        assert!(out.contains("- [ ] better words <!-- from:ar-9 -->\n  why it matters\n"));
    }

    #[test]
    fn old_dropped_takes_entries_past_the_window_and_undated_ones() {
        let s = "## Dropped\n- a <!-- at:0 dropped: stale 2026-12-01 by human -->\n  detail\n- b <!-- at:0 dropped: vague 2026-12-18 by agent -->\n- c by hand\n";
        let old = old_dropped(s, day("2026-12-19"), 7);
        assert_eq!(old, [1..3, 4..5]);
        let cut = crate::project_tasks::cut_rows(s, &old);
        assert_eq!(
            cut,
            "## Dropped\n- b <!-- at:0 dropped: vague 2026-12-18 by agent -->\n"
        );
    }

    #[test]
    fn an_empty_dropped_heading_goes() {
        let s = "## Tasks\n\n- [ ] x\n\n## Dropped\n\n";
        assert_eq!(without_empty_dropped(s), "## Tasks\n\n- [ ] x\n");
    }
}
