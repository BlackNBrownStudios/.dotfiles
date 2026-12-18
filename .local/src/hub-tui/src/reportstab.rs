//! The Reports tab: every report an agent filed for the human, from `hub_core::reports`, the
//! reader agent-web's Reports tab uses. Today holds what needs the human, then the stream, then
//! the day's digests and the human's own captures, one line each; Archive is every other day;
//! Rundowns lists the shepherd's kept sum-ups (`hub_core::boards::rundowns`, Log's until P5).
//! Read-only: `notes report read` is agent-web's open, so the terminal never marks a report read.

use hub_core::boards::Rundown;
use hub_core::layout::FOLD_ROWS;
use hub_core::outbox::clock;
use hub_core::reports::{Row, Section, View};
use ratatui::text::{Line, Span};

use crate::fit::{clip_line, len};
use crate::fmt::{older, Palette};
use crate::innertabs;

/// The inner tab a request's word names: `archive`, or a date that is not today's (a day's
/// reports, which only Archive lists); else Today.
pub fn inner_of(word: &str, today: &str) -> &'static str {
    let w = word.trim();
    let is_date = w.len() == 10 && w.as_bytes()[4] == b'-' && w.as_bytes()[7] == b'-';
    match innertabs::named(innertabs::of("reports"), w) {
        Some(id) => id,
        None if is_date && w != today => "archive",
        None => "today",
    }
}

/// The strip, the page's first line on every path (loading and error too, dashboards rule 3);
/// `needs` flags Today when something needs the human.
pub fn strip(inner: &str, needs: bool, p: Palette, w: usize) -> Line<'static> {
    let flagged: &[&str] = if needs { &["reports"] } else { &[] };
    innertabs::strip(innertabs::of("reports"), inner, flagged, p, w)
}

/// Every report agents filed, read-only (agent-web marks one read): the strip with the loading
/// line or the error while the read has not landed, else the page.
pub fn lines(
    view: Option<&Result<View, String>>,
    inner: &str,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let said = match view {
        Some(Ok(v)) => return page(v, inner, p, w),
        Some(Err(e)) => Line::styled(e.clone(), p.warn()),
        None => Line::styled("Reading the reports...", p.dim()),
    };
    vec![strip(inner, false, p, w), said]
}

/// Whether something in the view needs the human, which flags Today on the strip.
fn needs(v: &View) -> bool {
    v.sections
        .iter()
        .any(|s| s.id == "needs" && !s.rows.is_empty())
}

/// The page: the strip, the headline counts, then the inner tab's sections.
pub fn page(v: &View, inner: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![strip(inner, needs(v), p, w)];
    out.push(clip_line(tiles(v, p), w));
    if inner == "archive" {
        out.extend(archive(v, p, w));
    } else {
        for s in &v.sections {
            out.extend(section(s, p, w));
        }
    }
    out
}

fn tiles(v: &View, p: Palette) -> Line<'static> {
    let mut s = vec![Span::styled("REPORTS", p.head())];
    for t in &v.tiles {
        let style = if t.level == "warn" { p.warn() } else { p.dim() };
        s.push(Span::styled(format!("  {} {}", t.n, t.label), style));
    }
    Line::from(s)
}

/// `HEAD  n`, a blank line before it.
/// The Rundowns inner tab: the strip, then the kept rundowns (`kept`, the board files' read with
/// how many there are; None while it runs), newest first, when and its title, every one the
/// read kept (at most `FOLD_ROWS`), then how many it left out; agent-web shows the body.
pub fn rundowns(
    view: Option<&Result<View, String>>,
    kept: Option<(&[Rundown], usize)>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let flagged = matches!(view, Some(Ok(v)) if needs(v));
    let mut out = vec![strip("rundowns", flagged, p, w)];
    let Some((rs, total)) = kept else {
        out.push(Line::styled("Reading the rundowns...", p.dim()));
        return out;
    };
    out.extend(head("Rundowns", total, p, w));
    if rs.is_empty() {
        out.push(Line::styled(
            "  none kept yet: fleet-shepherd log --rundown writes one",
            p.dim(),
        ));
        return out;
    }
    out.extend(rs.iter().take(FOLD_ROWS).map(|r| {
        clip_line(
            Line::from(vec![
                Span::styled(format!("  {}  ", r.stamp), p.dim()),
                Span::raw(r.title.text().to_string()),
            ]),
            w,
        )
    }));
    out.extend(older(total, rs.len().min(FOLD_ROWS), p));
    out
}

fn head(title: &str, n: usize, p: Palette, w: usize) -> Vec<Line<'static>> {
    vec![
        Line::raw(""),
        clip_line(
            Line::from(vec![
                Span::styled(title.to_uppercase(), p.head()),
                Span::styled(format!("  {n}"), p.dim()),
            ]),
            w,
        ),
    ]
}

/// A row's first line: its title, the time it was filed and its state when it is not a plain
/// unread report.
fn first(r: &Row, indent: &str, p: Palette, w: usize) -> Line<'static> {
    let style = match (r.level, r.unread) {
        ("warn", _) => p.warn(),
        (_, true) => p.head(),
        _ => p.dim(),
    };
    let state = match r.state {
        "unread" => String::new(),
        s => format!("  {s}"),
    };
    // A report's title is read whole, so a long one gives way first: the time and state stay.
    let tail = format!("  {}{state}", clock(&r.at));
    let title = Line::from(Span::styled(format!("{indent}{}", r.title.text()), style));
    let mut spans = clip_line(title, w.saturating_sub(len(&tail)).max(1)).spans;
    spans.push(Span::styled(tail, p.dim()));
    clip_line(Line::from(spans), w)
}

fn section(s: &Section, p: Palette, w: usize) -> Vec<Line<'static>> {
    // An empty section is left out, but the two the human checks first say so, as the web does.
    if s.rows.is_empty() {
        let empty = match s.id {
            "needs" => "Nothing needs you.",
            "stream" => "No reports.",
            _ => return vec![],
        };
        let mut out = head(s.title, 0, p, w);
        out.push(Line::styled(format!("  {empty}"), p.dim()));
        return out;
    }
    let mut out = head(s.title, s.rows.len(), p, w);
    if s.folded {
        // The reference reads fold to one line naming them.
        let names: Vec<&str> = s.rows.iter().map(|r| r.title.text()).collect();
        out.push(clip_line(
            Line::styled(format!("  {}", names.join(" . ")), p.dim()),
            w,
        ));
        return out;
    }
    for r in &s.rows {
        out.push(first(r, "  ", p, w));
        let sub = r.summary.text();
        if !sub.is_empty() {
            out.push(clip_line(Line::styled(format!("    {sub}"), p.dim()), w));
        }
    }
    out
}

fn archive(v: &View, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if !v.moved.is_empty() {
        out.push(Line::raw(""));
        out.push(clip_line(
            Line::styled(v.moved.full().to_string(), p.warn()),
            w,
        ));
    }
    if v.archive.is_empty() {
        out.push(Line::raw(""));
        out.push(Line::styled("Nothing archived yet.", p.dim()));
    }
    for d in &v.archive {
        out.push(Line::raw(""));
        out.push(clip_line(
            Line::from(vec![
                Span::styled(d.date.clone(), p.head()),
                Span::styled(format!("  {}", d.count), p.dim()),
            ]),
            w,
        ));
        for r in &d.rows {
            out.push(first(r, "  ", p, w));
        }
    }
    if v.older_days > 0 {
        out.push(Line::raw(""));
        out.push(Line::styled(
            format!("+{} older days", v.older_days),
            p.dim(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::reports::{build, parse};

    // A needs-you report, a read one, an unread one a day old, a digest and a capture today,
    // and a read report from a past day.
    const LIST: &str = concat!(
        r#"{"id":"2026-11-24-ups","kind":"report","date":"2026-11-24","title":"UPS switch","summary":"Load fell 76% -> 41%\nUSB link down","needs_you":true,"created":"2026-11-24T15:40:00-08:00","read":null,"stream":true}"#,
        "\n",
        r#"{"id":"2026-11-24-board","kind":"report","date":"2026-11-24","title":"Board cleanup pass 3","summary":"212 -> 168 open rows","created":"2026-11-24T11:15:00-08:00","read":"2026-11-24T12:00:00-08:00","stream":true}"#,
        "\n",
        r#"{"id":"2026-11-23-flake","kind":"report","date":"2026-11-23","title":"Nightly flake readout","summary":"4 flaky specs","created":"2026-11-23T07:02:00-08:00","read":null,"stream":true}"#,
        "\n",
        r#"{"id":"2026-11-24-briefing","kind":"digest","date":"2026-11-24","title":"Briefing","created":"2026-11-24T06:00:00-08:00","stream":false}"#,
        "\n",
        r#"{"id":"2026-11-24-paste","kind":"capture","date":"2026-11-24","title":"Pasted transcript","created":"2026-11-24T09:00:00-08:00","stream":false}"#,
        "\n",
        r#"{"id":"2026-11-20-old","kind":"report","date":"2026-11-20","title":"Old report","summary":"x","created":"2026-11-20T09:00:00-08:00","read":"2026-11-20T10:00:00-08:00","stream":false}"#,
    );

    fn view() -> View {
        build(&parse(LIST).unwrap(), "2026-11-24")
    }

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(crate::fit::plain).collect()
    }

    #[test]
    fn a_long_title_gives_way_to_the_time_and_state_on_a_narrow_pane() {
        let list = LIST.replace(
            r#""title":"UPS switch""#,
            r#""title":"UPS switch: did moving the CI boxes cut the load?""#,
        );
        let v = build(&parse(&list).unwrap(), "2026-11-24");
        let t = text(&page(&v, "today", Palette { no_color: true }, 40));
        let row = t
            .iter()
            .find(|l| l.contains("UPS switch"))
            .expect("the row");
        assert!(row.ends_with("15:40  needs you"), "{row:?}");
        assert!(len(row) <= 40, "{row:?}");
    }

    #[test]
    fn today_lists_needs_you_then_the_stream_then_one_line_for_the_folds() {
        let t = text(&page(&view(), "today", Palette { no_color: true }, 80));
        let at = |s: &str| t.iter().position(|l| l.contains(s)).unwrap_or(usize::MAX);
        assert!(t[0].contains("Today") && t[0].contains("Archive"), "{t:?}");
        assert!(t[1].starts_with("REPORTS  2 unread  1 needs you"), "{t:?}");
        assert!(
            at("NEEDS YOU") < at("UPS switch  15:40  needs you"),
            "{t:?}"
        );
        assert_eq!(t[at("UPS switch") + 1], "    Load fell 76% -> 41%", "{t:?}");
        assert!(at("UPS switch") < at("Board cleanup pass 3  11:15  read"));
        assert!(at("Board cleanup pass 3") < at("Nightly flake readout  07:02"));
        // The digest and the capture are one line each under their heads, not a row apiece.
        assert!(t.contains(&"  Briefing".to_string()), "{t:?}");
        assert!(t.contains(&"  Pasted transcript".to_string()), "{t:?}");
        assert!(!t.iter().any(|l| l.contains("Old report")), "archive only");
    }

    #[test]
    fn archive_lists_each_past_day_with_its_count() {
        let t = text(&page(&view(), "archive", Palette { no_color: true }, 80));
        assert!(
            t.contains(&"2026-11-20  1 report".to_string()),
            "the day and its count: {t:?}"
        );
        assert!(t.iter().any(|l| l.starts_with("  Old report")), "{t:?}");
        assert!(!t.iter().any(|l| l.contains("UPS switch")), "{t:?}");
    }

    #[test]
    fn an_empty_day_says_so_for_needs_and_stream_only_and_a_line_never_passes_the_width() {
        let t = text(&page(
            &build(&[], "2026-11-24"),
            "today",
            Palette::default(),
            40,
        ));
        assert!(t.contains(&"  Nothing needs you.".to_string()), "{t:?}");
        assert!(t.contains(&"  No reports.".to_string()), "{t:?}");
        assert!(!t.iter().any(|l| l.contains("DIGESTS")), "{t:?}");
        let t = text(&page(&view(), "today", Palette::default(), 30));
        assert!(t.iter().all(|l| l.chars().count() <= 30), "{t:?}");
    }

    #[test]
    fn rundowns_list_stamp_and_title_and_count_the_rest() {
        let p = Palette { no_color: true };
        let r = |n: usize| Rundown {
            file: format!("2026-11-05T12{n:02}Z.md"),
            title: hub_core::display::Shown::name(&format!("what needs me {n}")),
            stamp: format!("2026-11-05 12:{n:02} UTC"),
            body_md: "x".into(),
        };
        let v = Ok(view());
        let t = text(&rundowns(Some(&v), Some((&[r(1), r(0)], 4)), p, 120)).join("\n");
        assert!(
            t.lines().next().unwrap().contains("Rundowns"),
            "the strip leads: {t}"
        );
        assert!(t.contains("RUNDOWNS  4"), "{t}");
        assert!(t.find("12:01 UTC  what needs me 1") < t.find("12:00 UTC  what needs me 0"));
        assert!(t.ends_with("+2 older"), "{t}");
        let none = text(&rundowns(None, Some((&[], 0)), p, 120)).join("\n");
        assert!(none.contains("none kept yet"), "{none}");
        let reading = text(&rundowns(None, None, p, 120)).join("\n");
        assert!(reading.contains("Reading the rundowns"), "{reading}");
    }

    #[test]
    fn a_request_word_picks_the_inner_tab() {
        assert_eq!(inner_of("rundowns", "2026-11-24"), "rundowns");
        assert_eq!(inner_of("archive", "2026-11-24"), "archive");
        assert_eq!(inner_of("2026-11-20", "2026-11-24"), "archive");
        assert_eq!(inner_of("2026-11-24", "2026-11-24"), "today");
        assert_eq!(inner_of("2026-11-24-ups", "2026-11-24"), "today");
        assert_eq!(inner_of("", "2026-11-24"), "today");
    }
}
