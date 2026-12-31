//! The Home tab: the work chain, what needs you, the day's decisions, what changed since last
//! night and what analysis proposes, as `hub_core::home_view` describes them for agent-web's Home
//! too, drawn by `pagedraw`. What is running is the Queue tab's. The machines, pools and CI are the
//! Infra tab's (`hub_core::layout`). The status cards are the Overview's, which draws them with
//! `cards` here.

use hub_core::briefing::Night;
use hub_core::cards::Card;
use hub_core::chain::Chain;
use hub_core::home::{Home, Level, Need, SHOWN};
use hub_core::home_view::{self, Fixes};
use hub_core::view::{Cell, Col, Part, Section};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::clip_line;
use crate::fmt::Palette;
use crate::pagedraw::{Draw, Keyed};

/// Home's one table with a view: Needs you.
#[derive(Debug, Default)]
pub struct HomeView {
    pub needs: DataTable,
}

impl HomeView {
    /// A query is being typed into the table.
    pub fn typing(&self) -> bool {
        self.needs.typing.is_some()
    }
}

/// Home as `home_view` describes it, under its errors and the work chain (`chain_lines`, None
/// while the queue is unread): Needs you under `view` (a page of `SHOWN`, the rest counted),
/// Decide, Since last night with the fixes queued here, and Proposals by stream (Enter opens the
/// records).
#[allow(clippy::too_many_arguments)]
pub fn page(
    h: &Home,
    chain: Option<&Chain>,
    view: &HomeView,
    night: Option<&Night>,
    fixes: &Fixes,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let (rows, summary) = view.needs.view.summary::<Need>(&h.needs);
    let left = rows.len().saturating_sub(SHOWN);
    let streams = hub_core::proposals::by_stream(&h.proposals);
    let page: Vec<_> = [
        Some(with_ids(
            home_view::needs(&rows[..rows.len() - left], summary, left, now),
            &rows[..rows.len() - left],
        )),
        home_view::decide(&h.decisions, now),
        Some(home_view::night(night, fixes)),
        Some(home_view::proposals(h, &streams, None, None, now)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut draw = Draw::plain(p, w);
    draw.keyed = Some(Keyed {
        id: "home-need",
        typing: view.needs.typing.as_deref(),
        keys: "/ query  f state  s/S sort  x clear",
    });
    let mut out = if h.errors.is_empty() {
        vec![]
    } else {
        draw.block(&[home_view::errors(&h.errors)])
    };
    out.extend(chain_lines(chain, p, w));
    out.push(Line::raw(""));
    out.extend(draw.block(&page));
    out
}

/// The work chain as Home's head: one line of the six nodes (`hub_core::chain::Chain`, the count
/// each state's own tab shows), each in its tone, then the worst node's words when one is off. None is a
/// queue not read yet.
pub fn chain_lines(c: Option<&Chain>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let head = |rest: Vec<Span<'static>>| {
        let mut spans = vec![Span::styled("CHAIN     ", p.head())];
        spans.extend(rest);
        clip_line(Line::from(spans), w)
    };
    let Some(c) = c else {
        return vec![head(vec![Span::styled("reading", p.dim())])];
    };
    if let Some(e) = &c.error {
        return vec![head(vec![Span::styled(e.full().to_string(), p.warn())])];
    }
    let mut spans = vec![];
    for (i, n) in c.nodes.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" > ", p.dim()));
        }
        let sub = n
            .sub
            .as_ref()
            .map(|s| format!(" ({s})"))
            .unwrap_or_default();
        spans.push(Span::styled(
            format!("{} {}{sub}", n.said(), n.plain()),
            p.hue(n.tone),
        ));
    }
    let mut out = vec![head(spans)];
    if let Some(why) = c.notice() {
        out.push(clip_line(
            Line::from(vec![Span::raw("          "), Span::styled(why, p.warn())]),
            w,
        ));
    }
    out
}

/// Needs you with the id each row acts on as a last column, which the terminal shows because it
/// has no opened record to show it in (the web's opened card names it). A red or nightly row is
/// its own id, so its cell is blank. It drops first as the terminal narrows.
fn with_ids(mut s: Section, rows: &[&Need]) -> Section {
    if let Some(Part::Table(t)) = s.parts.first_mut() {
        t.cols.push(Col::new("id", "id", false, 5).capped(34));
        for (r, n) in t.rows.iter_mut().zip(rows) {
            let id = if n.id == n.text.full() { "" } else { &n.id };
            r.cells.push(Cell::new(id));
        }
    }
    s
}

/// One card's width at `w` columns: 4 across from 160, 2 from 60, else 1, each with a 2-column gap.
fn card_cols(w: usize) -> usize {
    match w {
        160.. => 4,
        60.. => 2,
        _ => 1,
    }
}

const CARD_GAP: usize = 2;

pub(crate) fn level_style(l: Level, p: Palette) -> ratatui::style::Style {
    match l {
        Level::Ok => p.good(),
        Level::Warn => p.warn(),
        Level::Red => p.bad(),
        Level::Nodata => p.dim(),
    }
}

/// A card as four lines of `cw` columns: title, big number and unit; the bar of its counted
/// states (`=` ok, `+` needs a look, `!` broken, `.` nothing counted); the labelled counts; and
/// the first place to look (`> `), or why the read failed.
fn card_lines(c: &Card, p: Palette, cw: usize) -> [Line<'static>; 4] {
    let head = Line::from(vec![
        Span::styled(c.title.to_uppercase(), p.head()),
        Span::raw("  "),
        Span::styled(
            c.big.text().to_string(),
            level_style(c.level, p).add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(c.unit.clone(), p.dim()),
    ]);
    let total: usize = c.bar.iter().map(|s| s.n).sum();
    let bar = if total == 0 {
        Line::styled(".".repeat(cw), p.dim())
    } else {
        // Each run keeps at least one column, so a lone red is never rounded away.
        let mut left = cw;
        let n = c.bar.len();
        Line::from(
            c.bar
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let rest = n - i - 1;
                    let want = if rest == 0 {
                        left
                    } else {
                        (s.n * cw / total).max(1).min(left.saturating_sub(rest))
                    };
                    left -= want;
                    let ch = match s.level {
                        Level::Ok => "=",
                        Level::Warn => "+",
                        Level::Red => "!",
                        Level::Nodata => ".",
                    };
                    Span::styled(ch.repeat(want), level_style(s.level, p))
                })
                .collect::<Vec<_>>(),
        )
    };
    let mut parts = vec![];
    let drawn = c.clone().drawn();
    for (i, x) in drawn.parts.iter().enumerate() {
        if i > 0 {
            parts.push(Span::raw("  "));
        }
        parts.push(Span::styled(format!("{} ", x.label), p.dim()));
        let style = if x.level == Level::Ok {
            ratatui::style::Style::new()
        } else {
            level_style(x.level, p)
        };
        parts.push(Span::styled(x.value.text().to_string(), style));
    }
    // The worst row of any list, else the last list's first (the verdict list, as the web's compact card): the heads are the web's, 38 columns keep the row.
    let rows = || c.lists.iter().flat_map(|l| l.rows.iter());
    let look = rows()
        .find(|f| f.level != Level::Ok)
        .or_else(|| c.lists.last().and_then(|l| l.rows.first()));
    let last = match (&c.error, look) {
        (Some(e), _) => Line::styled(e.full().to_string(), p.warn()),
        (None, Some(f)) => Line::from(vec![
            Span::styled("> ", p.dim()),
            Span::styled(f.text.text().to_string(), level_style(f.level, p)),
            Span::styled(
                if f.sub.is_empty() {
                    String::new()
                } else {
                    format!("  {}", f.sub)
                },
                p.dim(),
            ),
        ]),
        (None, None) => Line::raw(""),
    };
    [head, bar, Line::from(parts), last].map(|l| clip_line(l, cw))
}

/// The status grid: the cards side by side, `card_cols` across, each row of cards four lines.
pub fn cards(cards: &[Card], p: Palette, w: usize) -> Vec<Line<'static>> {
    let across = card_cols(w);
    let cw = (w.saturating_sub(CARD_GAP * (across - 1)) / across).max(1);
    let mut out = vec![];
    for row in cards.chunks(across) {
        let drawn: Vec<[Line<'static>; 4]> = row.iter().map(|c| card_lines(c, p, cw)).collect();
        for i in 0..4 {
            let mut spans = vec![];
            for (j, c) in drawn.iter().enumerate() {
                let l = &c[i];
                spans.extend(l.spans.iter().cloned());
                if j + 1 < drawn.len() {
                    let used: usize = l.spans.iter().map(|s| crate::fit::len(&s.content)).sum();
                    spans.push(Span::raw(" ".repeat(cw - used.min(cw) + CARD_GAP)));
                }
            }
            out.push(clip_line(Line::from(spans), w));
        }
        out.push(Line::raw(""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::briefing::{self, NightRow};
    use hub_core::home::{Kind, NeedKind, Score};
    use ratatui::crossterm::event::KeyCode;

    fn home() -> Home {
        Home {
            needs: vec![Need {
                queue_item: None,
                kind: Kind::Ask,
                need: NeedKind::Ask,
                rank: 1,
                ask: None,
                project: "dodginballs".into(),
                text: hub_core::display::Shown::note("Which lobby?"),
                id: "a1".into(),
                target: None,
                since: Some(1_000 - 120),
                recommend: None,
                score: Some(Score::new(true, true, 3, 0, 2)),
            }],
            ..Default::default()
        }
    }

    fn text(h: &Home) -> String {
        viewed_at(h, &HomeView::default(), None, &Fixes::new(), 120)
    }

    fn viewed(h: &Home, view: &HomeView, w: usize) -> String {
        viewed_at(h, view, None, &Fixes::new(), w)
    }

    fn viewed_at(h: &Home, view: &HomeView, n: Option<&Night>, fixes: &Fixes, w: usize) -> String {
        page(
            h,
            None,
            view,
            n,
            fixes,
            Palette { no_color: true },
            1_000,
            w,
        )
        .iter()
        .map(plain)
        .collect::<Vec<_>>()
        .join("\n")
    }

    /// Three rows: a question on `dodginballs`, your turn on `hub`, a failing `repo`.
    fn three() -> Home {
        let mut h = home();
        let mut turn = h.needs[0].clone();
        (turn.need, turn.rank, turn.kind) = (NeedKind::Turn, 2, Kind::Session);
        (turn.project, turn.id, turn.text) = (
            "hub".into(),
            "hub/x:1".into(),
            hub_core::display::Shown::note("Go on?"),
        );
        turn.since = Some(1_000 - 3_900);
        let mut red = h.needs[0].clone();
        (red.need, red.rank, red.kind) = (NeedKind::Red, 3, Kind::Nightly);
        (red.project, red.id, red.text) = (
            "repo".into(),
            "repo".into(),
            hub_core::display::Shown::note("red: Tests"),
        );
        (red.since, red.score) = (None, None);
        h.needs.extend([turn, red]);
        h
    }

    fn typed(view: &mut DataTable, q: &str) {
        view.key::<Need>(KeyCode::Char('/'));
        view.typing = Some(String::new());
        for c in q.chars() {
            view.key::<Need>(KeyCode::Char(c));
        }
        view.key::<Need>(KeyCode::Enter);
    }

    #[test]
    fn needs_draw_in_rank_with_the_columns_of_the_shared_table() {
        let out = text(&three());
        assert!(
            out.contains("rank") && out.contains("kind") && out.contains("waited"),
            "{out}"
        );
        assert!(
            out.contains("all 3  Question 1  Your turn 1  Failing 1"),
            "{out}"
        );
        assert!(
            !out.contains("Permission"),
            "an empty chip is left out: {out}"
        );
        assert!(out.find("Which lobby?") < out.find("Go on?"), "{out}");
        assert!(out.find("Go on?") < out.find("red: Tests"), "{out}");
        assert!(out.contains("1h05m"), "the wait is exact: {out}");
    }

    #[test]
    fn a_row_shows_the_id_it_acts_on() {
        let out = text(&three());
        assert!(out.lines().any(|l| l.trim_end().ends_with(" id")), "{out}");
        let line = |t: &str| out.lines().find(|l| l.contains(t)).unwrap().to_string();
        assert!(line("Which lobby?").contains("a1"), "{out}");
        assert!(line("Go on?").contains("hub/x:1"), "{out}");
    }

    #[test]
    fn a_view_narrows_the_rows_and_says_how_many_of_how_many() {
        let h = three();
        let mut v = HomeView::default();
        typed(&mut v.needs, "project:hub");
        let out = viewed(&h, &v, 120);
        assert!(out.contains("NEEDS YOU (1 of 3)"), "{out}");
        assert!(
            out.contains("Go on?") && !out.contains("Which lobby?"),
            "{out}"
        );
        assert!(out.contains("/project:hub"), "{out}");
        typed(&mut v.needs, "nothing-here");
        let out = viewed(&h, &v, 120);
        assert!(out.contains("no row matches"), "{out}");
    }

    #[test]
    fn a_sort_is_asked_for_and_reorders_the_rows() {
        let h = three();
        let mut v = HomeView::default();
        for _ in 0..4 {
            v.needs.key::<Need>(KeyCode::Char('s'));
        }
        let out = viewed(&h, &v, 120);
        assert!(out.contains("sort waited"), "{out}");
        assert!(out.find("Go on?") < out.find("Which lobby?"), "{out}");
    }

    #[test]
    fn what_is_typed_shows_at_eighty_columns_however_many_chips_there_are() {
        let mut h = three();
        for need in NeedKind::ALL {
            let mut n = h.needs[0].clone();
            n.need = need;
            h.needs.push(n);
        }
        let mut v = HomeView::default();
        v.needs.key::<Need>(KeyCode::Char('/'));
        v.needs.key::<Need>(KeyCode::Char('k'));
        let out = viewed_at(&h, &v, Some(&night()), &Fixes::new(), 80);
        assert!(out.lines().all(|l| l.chars().count() <= 80), "{out}");
        assert!(out.contains("/k_"), "{out}");
        assert!(out.contains("kind") && out.contains("what"), "{out}");
        assert!(out.contains("Workers overnight"), "{out}");
    }

    fn node(
        key: &str,
        chip: &str,
        label: &str,
        count: Option<&str>,
        tone: hub_core::vocab::Level,
    ) -> hub_core::chain::ChainNode {
        hub_core::chain::ChainNode {
            key: key.into(),
            chip: hub_core::display::Shown::chip(chip),
            label: hub_core::display::Shown::name(label),
            count: count.map(str::to_string),
            sub: None,
            tone,
            why: None,
            summary: vec![],
            rows: vec![],
            more: 0,
            to: None,
            head: vec![],
            table: vec![],
            table_at: 0,
        }
    }

    #[test]
    fn the_chain_head_is_one_line_of_counts_and_the_worst_nodes_words() {
        use hub_core::vocab::Level as L;
        let mut stuck = node("running", "\u{f06a9}", "running", Some("5"), L::Warn);
        (stuck.sub, stuck.why) = (
            Some(hub_core::display::Shown::sub("2 stuck")),
            Some(hub_core::display::Shown::note_kept("2 past the bound")),
        );
        stuck.rows = vec![hub_core::display::Shown::note_kept("ar-1 stalled 41m")];
        let c = hub_core::chain::Chain {
            nodes: vec![
                node("backlog", "In", "inbox", Some("1448"), L::Ok),
                node("queued", "Q", "queued", None, L::Bad),
                stuck,
            ],
            ..Default::default()
        };
        let t: Vec<String> = chain_lines(Some(&c), Palette { no_color: true }, 100)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(
            t[0], "CHAIN     1.4k In > - Q > 5 Running (2 stuck)",
            "{t:#?}"
        );
        // The red node outranks the amber one; its words are whatever it has, here none.
        assert!(t[1].trim_start().starts_with("queued:"), "{t:#?}");
        assert_eq!(
            chain_lines(None, Palette { no_color: true }, 40)
                .iter()
                .map(plain)
                .collect::<Vec<_>>(),
            ["CHAIN     reading"]
        );
        let ok = hub_core::chain::Chain {
            nodes: vec![node("backlog", "In", "inbox", Some("3"), L::Ok)],
            ..Default::default()
        };
        assert_eq!(
            chain_lines(Some(&ok), Palette { no_color: true }, 100).len(),
            1
        );
    }

    // A chain that could not be drawn says its whole error, cut only by the width.
    #[test]
    fn a_long_chain_error_is_drawn_whole() {
        let why = format!(
            "{}; the pipeline has no chip",
            "queue read failed ".repeat(14)
        );
        let e = hub_core::display::Shown::note(&why);
        assert_ne!(e.text(), why, "the note cuts it");
        let c = hub_core::chain::Chain {
            error: Some(e),
            ..Default::default()
        };
        let t = plain(&chain_lines(Some(&c), Palette { no_color: true }, 400)[0]);
        assert!(t.ends_with("the pipeline has no chip"), "{t}");
    }

    #[test]
    fn needs_you_leads_and_home_draws_no_card_of_the_overviews() {
        let out = text(&home());
        // The chain heads the page, then Needs you: every status card is the Overview's.
        assert!(
            out.starts_with("CHAIN     reading\n\nNEEDS YOU (1)"),
            "{out}"
        );
        for gone in [
            "BOARD", "PROJECTS", "FLOW", "SPEND", "HEALTH", "ALERTS", "COSTS",
        ] {
            assert!(!out.contains(gone), "{gone}: {out}");
        }
        assert!(!out.contains("RUNNING"), "Running is the Flow tab's: {out}");
        assert!(out.contains("Question") && out.contains("dodginballs") && out.contains("2m"));
    }

    fn card(tab: &'static str, level: Level, bar: &[(Level, usize)]) -> Card {
        let mut c = hub_core::cards::Card::reading(tab, "Alerts");
        (c.big, c.unit, c.level) = (hub_core::display::Shown::note("3"), "firing".into(), level);
        c.bar = bar
            .iter()
            .map(|&(level, n)| hub_core::cards::Seg { level, n })
            .collect();
        c
    }

    fn grid_text(cards: &[Card], w: usize) -> Vec<String> {
        super::cards(cards, Palette { no_color: true }, w)
            .iter()
            .map(plain)
            .collect()
    }

    #[test]
    fn the_grid_is_two_across_at_eighty_and_four_from_one_sixty() {
        let all = hub_core::cards::grid(&Default::default());
        let at80 = grid_text(&all, 80);
        // Fifteen cards, including Providers, two across in eight rows.
        assert_eq!(at80.len(), 8 * 5, "{at80:#?}");
        assert!(
            at80[0].starts_with("HEALTH  - reading") && at80[0].contains("PROVIDERS  - reading")
        );
        assert_eq!(at80[0].find("PROVIDERS"), Some(39 + 2), "{:?}", at80[0]);
        for (i, first, second) in [
            (5, "INBOX", "PROJECTS"),
            (10, "QUEUE", "CI"),
            (15, "DONE TODAY", "TRADER"),
            (20, "FLOW", "TASKS"),
            (25, "SESSIONS", "ALERTS"),
            (30, "COSTS", "RELEASES"),
        ] {
            assert!(
                at80[i].starts_with(first) && at80[i].contains(second),
                "{}",
                at80[i]
            );
        }
        assert!(at80[35].starts_with("SCHEDULES"));
        assert!(at80.iter().all(|l| l.chars().count() <= 80));
        let at160 = grid_text(&all, 160);
        assert_eq!(at160.len(), 4 * 5);
        assert!(at160[0].contains("PROVIDERS") && at160[0].contains("INBOX"));
        assert!(
            at160[5].starts_with("QUEUE") && at160[5].contains("CI") && at160[5].contains("TRADER")
        );
        assert!(at160[10].starts_with("FLOW") && at160[10].contains("ALERTS"));
        assert!(
            at160[15].starts_with("COSTS")
                && at160[15].contains("RELEASES")
                && at160[15].contains("SCHEDULES")
        );
        assert!(at160.iter().all(|l| l.chars().count() <= 160));
    }

    #[test]
    fn a_lone_red_keeps_its_column_and_a_failed_read_says_why() {
        let c = card("alerts", Level::Red, &[(Level::Ok, 500), (Level::Red, 1)]);
        let bar = &grid_text(&[c], 40)[1];
        assert!(bar.ends_with('!') && bar.matches('!').count() == 1, "{bar}");
        assert_eq!(bar.chars().count(), 40);
        // Narrower than its runs, the bar is cut short and never panics on an underflow.
        let three = card(
            "alerts",
            Level::Red,
            &[(Level::Ok, 1), (Level::Warn, 1), (Level::Red, 1)],
        );
        assert_eq!(grid_text(&[three], 1)[1].chars().count(), 1);
        let f = hub_core::cards::Card::failed("costs", "Costs", "", "prometheus: timeout");
        let out = grid_text(&[f], 40);
        assert!(out[0].starts_with("COSTS  NO DATA"), "{out:?}");
        assert_eq!(
            out[1],
            ".".repeat(40),
            "nothing counted is no bar, never green"
        );
        assert_eq!(out[3], "prometheus: timeout");
    }

    #[test]
    fn a_card_draws_no_chip_for_a_count_of_none_and_no_filler_under_it() {
        let mut c = card("alerts", Level::Ok, &[(Level::Ok, 4)]);
        let part = |label: &str, value: &str| hub_core::cards::Part {
            label: hub_core::display::Shown::name(label),
            value: hub_core::display::Shown::note(value),
            level: Level::Ok,
            link: None,
        };
        c.parts = vec![
            part("Unfixed", "0"),
            part("Firing", "36"),
            part("Stuck", "0"),
        ];
        let out = grid_text(&[c.clone()], 60);
        assert_eq!(out[2], "Firing 36", "{out:?}");
        assert!(
            out[0].starts_with("ALERTS  3 firing"),
            "the headline stays: {out:?}"
        );
        assert_eq!(out[3], "", "nothing to look at first is not said: {out:?}");
        c.parts = vec![part("Unfixed", "0")];
        assert_eq!(
            grid_text(&[c], 60)[2],
            "",
            "a card of only zeros has no chip line text"
        );
    }

    #[test]
    fn proposals_are_one_row_per_stream_with_their_count_and_ages() {
        let mut h = home();
        let prop = |id: &str, created: &str| hub_core::proposals::Proposal {
            id: id.into(),
            stream: "ci-failures".into(),
            project: "unity-core-playground".into(),
            title: hub_core::display::Shown::name(&format!("Fix {id}")),
            created: created.into(),
            ..Default::default()
        };
        h.proposals = vec![
            prop("a1", "1970-01-01T00:10:00Z"),
            prop("a2", "1970-01-01T00:05:00Z"),
            prop("a3", "1970-01-01T00:00:00Z"),
        ];
        h.proposals_head =
            hub_core::display::Shown::sub(&hub_core::proposals::heading(&h.proposals));
        let out = text(&h);
        let row = out
            .lines()
            .find(|l| l.contains("unity-core-playground"))
            .unwrap_or_else(|| panic!("{out}"));
        assert!(row.starts_with("ci-failures"), "{out}");
        assert!(row.trim_end().ends_with(" 3"), "the count: {out}");
        assert!(out.contains("newest") && out.contains("oldest"), "{out}");
        assert_eq!(
            out.matches("ci-failures").count(),
            1,
            "one row, not three: {out}"
        );
        assert!(!out.contains("Fix a1"), "the records open on Enter: {out}");
    }

    #[test]
    fn nothing_waiting_says_so() {
        let mut h = home();
        h.needs.clear();
        let out = text(&h);
        assert!(out.contains("Nothing waits on you."), "{out}");
    }

    #[test]
    fn a_long_needs_list_shows_the_cap_and_counts_the_rest() {
        let mut h = home();
        let one = h.needs[0].clone();
        h.needs = (0..SHOWN + 3).map(|_| one.clone()).collect();
        let out = text(&h);
        assert_eq!(out.matches("Which lobby?").count(), SHOWN, "{out}");
        assert!(out.contains("+3 more"), "{out}");
    }

    #[test]
    fn a_row_says_what_it_holds_and_a_machine_answerable_one_is_marked() {
        let mut h = home();
        let mut auto = h.needs[0].clone();
        auto.id = "b2".into();
        auto.text = hub_core::display::Shown::note("Keep the alias?");
        auto.score = Some(Score::new(false, false, 0, 0, 2));
        h.needs.push(auto);
        let out = text(&h);
        assert!(out.contains("holds"), "{out}");
        assert!(out.contains("session, 3 phases"), "{out}");
        let line = out.lines().find(|l| l.contains("Keep the alias?")).unwrap();
        assert!(line.contains("~Question") && line.contains(" - "), "{out}");
        // The server's order is kept: the human's row first.
        assert!(
            out.find("Which lobby?") < out.find("Keep the alias?"),
            "{out}"
        );
    }

    fn night() -> Night {
        let area = |name, level, line: &str| briefing::Area {
            name,
            level,
            line: hub_core::display::Shown::note(line),
            details: vec![],
            link: "#sessions/runners",
        };
        let fix = |task: &str| {
            Some(briefing::Fix {
                project: briefing::FIX_PROJECT,
                item_text: task.into(),
                queue_item: None,
            })
        };
        Night {
            since_label: hub_core::display::When::day_clock(0),
            rows: vec![
                NightRow {
                    area: briefing::Area {
                        details: vec![hub_core::display::Shown::note("shepherd failed 02:10")],
                        ..area(
                            "Workers overnight",
                            briefing::Level::Bad,
                            "21 of 23 ok, $77",
                        )
                    },
                    fix: fix("fix workers"),
                },
                NightRow {
                    area: area("Nightly", briefing::Level::Bad, "playground Tests red"),
                    fix: fix("fix nightly"),
                },
                NightRow {
                    area: area("Sessions", briefing::Level::Warn, "2 stalled over 2h"),
                    fix: None,
                },
            ],
            ok_line: hub_core::display::Shown::note("Infra, Delivery, Costs ok"),
            errors: vec![hub_core::display::Shown::note("watches: no such dir")],
            ..Default::default()
        }
    }

    #[test]
    fn since_last_night_sits_under_needs_you_and_only_names_what_is_not_ok() {
        let n = night();
        let mut fixes = Fixes::new();
        let out = viewed_at(&home(), &HomeView::default(), Some(&n), &fixes, 120);
        let at = |t: &str| out.find(t).unwrap_or_else(|| panic!("{t} missing: {out}"));
        assert!(
            at("NEEDS YOU") < at(&format!("SINCE LAST NIGHT  since {}", n.since_label.text())),
            "{out}"
        );
        assert!(at("SINCE LAST NIGHT") < at("PROPOSALS"), "{out}");
        assert!(out.contains("watches: no such dir"), "{out}");
        let row = |out: &str, t: &str| out.lines().find(|l| l.contains(t)).unwrap().to_string();
        let w = row(&out, "Workers overnight");
        assert!(
            w.contains("bad") && w.contains("21 of 23 ok, $77") && w.contains("F queue a fix"),
            "{out}"
        );
        let nl = row(&out, "playground Tests red");
        assert!(
            nl.contains("queue a fix") && !nl.contains("F queue"),
            "only the next one is F: {out}"
        );
        assert!(
            !row(&out, "2 stalled").contains("queue a fix"),
            "a warn row has no fix: {out}"
        );
        assert!(out.contains("Infra, Delivery, Costs ok"), "{out}");

        // A fix queued here says so where the key offered it.
        fixes.insert(
            "Workers overnight".into(),
            Some(Ok("2026-fix-workers".into())),
        );
        let out = viewed_at(&home(), &HomeView::default(), Some(&n), &fixes, 120);
        assert!(
            row(&out, "Workers overnight").contains("queued 2026-fix-workers"),
            "{out}"
        );

        // Not read yet: it says so, never an all-clear.
        let out = viewed_at(&home(), &HomeView::default(), None, &Fixes::new(), 120);
        assert!(out.contains("SINCE LAST NIGHT  reading"), "{out}");
    }
}
