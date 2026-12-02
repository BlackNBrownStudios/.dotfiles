//! The rail as the hub draws it, heading the Flow tab: one point per state and arrow over
//! `hub_core::flow::Rail` (the same builder agent-web draws from), then a loops line and an exits
//! line, each entry with its 24h count, and the selected entry's detail. `[` and `]` move between
//! entries (steps, then loops, then exits) and the worst step starts open; `{` and `}` walk the
//! open step's problems and Enter opens the queue item the marked one names. Amber is a step
//! past its bound and red one nothing can leave; a `!` says the same with no colour. The
//! snapshot's headline, the worst step and why, leads under the title.

use hub_core::flow::{Node, Rail};
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::fit::clip_line;
use crate::fmt::Palette;

const ARROW: &str = " -> ";
const GAP: &str = "    ";
/// Problems listed under the open step. The header counts them all; more would push the table
/// off a laptop screen.
const SHOWN_PROBLEMS: usize = 4;
/// The narrow form's label column: `needs you`.
const LABEL_COLS: usize = 9;
// mechanism: a display width, the head's column (`loops 24h`) of the loops and exits lines.
const MOVES_HEAD: usize = 11;
const MOVES_GAP: &str = "  ";

/// What the human has picked on the line: a step by key, so a redraw keeps it, and the marked
/// problem of that step.
#[derive(Default)]
pub struct LineView {
    node: Option<String>,
    problem: Option<usize>,
}

#[derive(Debug, PartialEq)]
pub enum Took {
    No,
    Moved,
    /// Open the queue item with this slug.
    Open(String),
}

impl LineView {
    /// The picked entry's place among `Rail::all` (a step, then a loop, then an exit); the worst
    /// step until one is picked.
    fn at(&self, r: &Rail) -> usize {
        let picked = self.node.as_deref();
        picked
            .and_then(|k| r.all().position(|n| n.key == k))
            .unwrap_or(r.worst)
    }

    pub fn key(&mut self, code: KeyCode, r: &Rail) -> Took {
        let at = self.at(r);
        let Some(node) = r.all().nth(at) else {
            return Took::No;
        };
        let shown = node.problems.len().min(SHOWN_PROBLEMS);
        match code {
            KeyCode::Char(c @ ('[' | ']')) => {
                let to = if c == '[' {
                    at.saturating_sub(1)
                } else {
                    at + 1
                };
                if let Some(n) = r.all().nth(to) {
                    self.node = Some(n.key.to_string());
                    self.problem = None;
                }
            }
            KeyCode::Char('}') if shown > 0 => {
                self.node = Some(node.key.to_string());
                self.problem = Some(self.problem.map_or(0, |p| (p + 1).min(shown - 1)));
            }
            KeyCode::Char('{') if shown > 0 => {
                self.node = Some(node.key.to_string());
                self.problem = Some(self.problem.map_or(0, |p| p.saturating_sub(1)));
            }
            KeyCode::Esc if self.problem.is_some() => self.problem = None,
            KeyCode::Enter if self.problem.is_some() => {
                let item = self
                    .problem
                    .and_then(|p| node.problems.get(p)?.item.clone());
                self.problem = None;
                return item.map_or(Took::Moved, Took::Open);
            }
            _ => return Took::No,
        }
        Took::Moved
    }
}

fn style(n: &Node, p: Palette) -> Style {
    if n.stopped {
        p.bad()
    } else if n.hot {
        p.warn()
    } else {
        Style::default()
    }
}

fn count(n: &Node) -> String {
    let mark = if n.stopped || n.hot { "!" } else { "" };
    format!("{mark}{}", n.count.as_deref().unwrap_or("-"))
}

fn label(n: &Node, selected: bool) -> String {
    if selected {
        n.label.to_uppercase()
    } else {
        n.label.to_string()
    }
}

/// `FLOW  as of 09:41  [ ] entry  { } problem  o graph`, and a red line when the snapshot
/// cannot be trusted.
fn header(r: &Rail, graph: bool, p: Palette) -> Vec<Line<'static>> {
    let mut spans = vec![Span::styled("FLOW", p.head())];
    if let Some(t) = &r.as_of {
        let (text, st) = if r.stale {
            (format!("  as of {t} (stale)"), p.bad())
        } else {
            (format!("  as of {t}"), p.dim())
        };
        spans.push(Span::styled(text, st));
    }
    if r.stale && r.as_of.is_none() {
        spans.push(Span::styled("  age unknown", p.bad()));
    }
    if r.reading {
        spans.push(Span::styled("  reading", p.dim()));
    }
    let keys = format!(
        "  [ ] entry  {{ }} problem{}",
        if graph { "  o graph" } else { "" }
    );
    spans.push(Span::styled(keys, p.dim()));
    let mut out = vec![Line::from(spans)];
    // The worst step and why, from the snapshot: red when that step is stopped, else amber.
    if let Some(h) = &r.headline {
        let stopped = r.nodes.get(r.worst).is_some_and(|n| n.stopped);
        out.push(Line::styled(
            h.clone(),
            if stopped { p.bad() } else { p.warn() },
        ));
    }
    if let Some(e) = &r.error {
        out.push(Line::styled(format!("inbox, agent backlog: {e}"), p.bad()));
    }
    if r.absent {
        out.push(Line::styled("inbox, agent backlog: no snapshot", p.bad()));
    }
    // The stage registry or its holds: every stage arrow reads stopped, and this says why.
    if let Some(e) = &r.stages_error {
        out.push(Line::styled(format!("stages: {e}"), p.bad()));
    }
    out
}

/// The open step's lines: why it stopped, its counts, its problems, what it does not record.
fn detail(n: &Node, v: &LineView, p: Palette, out: &mut Vec<Line<'static>>) {
    if let Some(s) = &n.stop {
        out.push(Line::styled(format!("STOPPED {}: {s}", n.label), p.bad()));
    }
    for f in &n.facts {
        out.push(Line::raw(format!("  {f}")));
    }
    if n.problems_n > 0 {
        out.push(Line::styled(
            format!("  Problems, 24h: {}", n.problems_n),
            p.head(),
        ));
    }
    for (i, t) in n.problems.iter().take(SHOWN_PROBLEMS).enumerate() {
        out.push(if v.problem == Some(i) {
            Line::styled(format!("> {}", t.text), p.head())
        } else {
            Line::raw(format!("  {}", t.text))
        });
    }
    if let Some(e) = &n.elsewhere {
        out.push(Line::styled(format!("  {e}"), p.dim()));
    }
}

fn width(n: &Node) -> usize {
    [
        UnicodeWidthStr::width(n.label.as_str()),
        count(n).len(),
        n.sub.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0)
}

fn pad(text: String, w: usize) -> String {
    format!("{text:<w$}")
}

/// The line across the page: labels joined by arrows, each step's count and age under its label.
/// `at` is the open step, None while a loop or an exit is the open entry.
fn wide(r: &Rail, at: Option<usize>, widths: &[usize], p: Palette, out: &mut Vec<Line<'static>>) {
    let mut labels = vec![];
    let mut counts = vec![];
    let mut subs = vec![];
    for (i, (n, w)) in r.nodes.iter().zip(widths).enumerate() {
        if i > 0 {
            labels.push(Span::styled(ARROW, p.dim()));
            counts.push(Span::raw(GAP));
            subs.push(Span::raw(GAP));
        }
        labels.push(Span::styled(pad(label(n, Some(i) == at), *w), style(n, p)));
        counts.push(Span::styled(pad(count(n), *w), style(n, p)));
        subs.push(Span::styled(pad(n.sub.clone(), *w), p.dim()));
    }
    out.push(Line::from(labels));
    out.push(Line::from(counts));
    out.push(Line::from(subs));
    if let Some(at) = at {
        let before: usize = widths[..at].iter().map(|w| w + ARROW.len()).sum();
        out.push(Line::styled(
            format!(
                "{}{}",
                " ".repeat(before),
                "^".repeat(r.nodes[at].label.len())
            ),
            p.dim(),
        ));
    }
}

/// One step per line, for a page too narrow for the arrows; the open step's detail under it.
fn narrow(r: &Rail, at: Option<usize>, v: &LineView, p: Palette, out: &mut Vec<Line<'static>>) {
    for (i, n) in r.nodes.iter().enumerate() {
        let stopped = if n.stopped { "  STOPPED" } else { "" };
        out.push(Line::styled(
            format!(
                "{:<LABEL_COLS$} {:>5}  {}{stopped}",
                label(n, Some(i) == at),
                count(n),
                n.sub
            ),
            style(n, p),
        ));
        if Some(i) == at {
            detail(n, v, p, out);
        }
    }
}

/// What the flow verdict says, each line under the step it names: that step's label first, a line
/// about the verdict itself (it could not be read) with none.
fn said(r: &Rail, p: Palette, out: &mut Vec<Line<'static>>) {
    let named = r
        .nodes
        .iter()
        .flat_map(|n| n.said.iter().map(move |s| (Some(n.label.as_str()), s)));
    for (who, s) in r.unplaced.iter().map(|s| (None, s)).chain(named) {
        let text = who.map_or(s.line.clone(), |w| format!("{w}: {}", s.line));
        out.push(Line::styled(text, p.hue(s.tone)));
    }
}

/// One line of the rail's loops or exits: its head, then each entry's words and 24h count in the
/// registry's order, wrapped under the head at `w` columns (0 for no limit). Nothing for a
/// registry that lists none.
fn moves(
    head: &str,
    list: &[Node],
    picked: Option<&str>,
    p: Palette,
    w: usize,
    out: &mut Vec<Line<'static>>,
) {
    if list.is_empty() {
        return;
    }
    let lead = format!("{head:<MOVES_HEAD$}");
    let mut spans = vec![Span::styled(lead.clone(), p.dim())];
    let mut used = lead.len();
    for n in list {
        let seg = format!("{} {}", label(n, picked == Some(n.key.as_str())), count(n));
        let cols = UnicodeWidthStr::width(seg.as_str());
        if w > 0 && used + cols + MOVES_GAP.len() > w && used > MOVES_HEAD {
            out.push(Line::from(std::mem::take(&mut spans)));
            spans.push(Span::raw(" ".repeat(MOVES_HEAD)));
            used = MOVES_HEAD;
        }
        spans.push(Span::styled(seg, style(n, p)));
        spans.push(Span::raw(MOVES_GAP));
        used += cols + MOVES_GAP.len();
    }
    out.push(Line::from(spans));
}

pub fn lines(r: &Rail, v: &LineView, graph: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = header(r, graph, p);
    let at = v.at(r);
    // A step is open, or a loop or an exit is: its detail sits under its own line.
    let step = Some(at).filter(|i| *i < r.nodes.len());
    if !r.nodes.is_empty() {
        let widths: Vec<usize> = r.nodes.iter().map(width).collect();
        let total = widths.iter().sum::<usize>() + ARROW.len() * (widths.len() - 1);
        if w == 0 || total <= w {
            wide(r, step, &widths, p, &mut out);
            if let Some(n) = step.and_then(|i| r.nodes.get(i)) {
                detail(n, v, p, &mut out);
            }
        } else {
            narrow(r, step, v, p, &mut out);
        }
    }
    said(r, p, &mut out);
    let on_move = !r.nodes.is_empty() && step.is_none();
    let picked = r.all().nth(at).map(|n| n.key.as_str()).filter(|_| on_move);
    moves("loops 24h", &r.loops, picked, p, w, &mut out);
    moves("exits 24h", &r.exits, picked, p, w, &mut out);
    if let Some(n) = &r.moves_note {
        out.push(Line::styled(n.clone(), p.dim()));
    }
    if on_move {
        if let Some(n) = r.all().nth(at) {
            detail(n, v, p, &mut out);
        }
    }
    out.into_iter().map(|l| clip_line(l, w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::flow::{Said, Target, Trouble};

    const P: Palette = Palette { no_color: true };

    fn node(key: &'static str, label: &'static str, count: &str, sub: &str) -> Node {
        Node {
            key: key.into(),
            kind: "state",
            label: label.into(),
            count: Some(count.into()),
            sub: sub.into(),
            hot: false,
            stopped: false,
            to: Some(Target {
                tab: "flow",
                state: "",
                section: "",
            }),
            stop: None,
            facts: vec![],
            problems_n: 0,
            problems: vec![],
            elsewhere: None,
            said: vec![],
        }
    }

    fn rail() -> Rail {
        let mut q = node("queued", "queued", "272", "p90 2.8d");
        (q.hot, q.stopped, q.stop) = (true, true, Some("Dispatch stopped 9h50m".into()));
        q.facts = vec!["272 items, bound 12h (5.7x)".into()];
        q.elsewhere = Some("Problems at running, 24h: 11".into());
        let mut run = node("running", "running", "9", "p90 20h");
        run.problems_n = 11;
        run.problems = vec![
            Trouble {
                text: "01:16  ucp-412  failed  died".into(),
                item: Some("ucp-412".into()),
            },
            Trouble {
                text: "00:01  a line  refused  no".into(),
                item: None,
            },
        ];
        Rail {
            nodes: vec![
                node("inbox", "inbox", "1", "ok"),
                node("backlog", "agent backlog", "1234", "p90 18.8d"),
                q,
                run,
                node("waiting", "needs you", "7", "p90 1.2d"),
                node("done", "done today", "299", "shipped today"),
            ],
            worst: 2,
            as_of: Some("09:41".into()),
            ..Rail::default()
        }
    }

    fn text(r: &Rail, v: &LineView, w: usize) -> Vec<String> {
        lines(r, v, true, P, w)
            .iter()
            .map(|l| plain(l).trim_end().to_string())
            .collect()
    }

    #[test]
    fn at_80_columns_it_is_the_mockup_with_the_worst_step_open() {
        let t = text(&rail(), &LineView::default(), 80);
        assert_eq!(t[0], "FLOW  as of 09:41  [ ] entry  { } problem  o graph");
        assert_eq!(
            t[1],
            "inbox -> agent backlog -> QUEUED   -> running -> needs you -> done today"
        );
        assert_eq!(
            t[2],
            "1        1234             !272        9          7            299"
        );
        assert_eq!(
            t[3],
            "ok       p90 18.8d        p90 2.8d    p90 20h    p90 1.2d     shipped today"
        );
        assert_eq!(t[4], "                          ^^^^^^");
        assert_eq!(t[5], "STOPPED queued: Dispatch stopped 9h50m");
        assert_eq!(t[6], "  272 items, bound 12h (5.7x)");
        assert_eq!(t[7], "  Problems at running, 24h: 11");
        assert!(t.iter().all(|l| l.chars().count() <= 80), "{t:?}");
    }

    #[test]
    fn the_headline_leads_under_the_title_and_the_new_steps_draw_in_order() {
        let mut r = rail();
        r.headline = Some("Bottleneck: dispatch, stopped 1h04m (106% of 1h): slots.".into());
        r.nodes.insert(2, node("promote", "promote", "0", "0%"));
        r.nodes
            .insert(4, node("dispatch", "dispatch", "21", "106%"));
        r.worst = 4;
        r.nodes[4].stopped = true;
        let t = text(&r, &LineView::default(), 120);
        assert_eq!(
            t[1],
            "Bottleneck: dispatch, stopped 1h04m (106% of 1h): slots."
        );
        assert_eq!(
            t[2],
            "inbox -> agent backlog -> promote -> queued   -> DISPATCH -> running -> needs you -> done today"
        );
        // The control: a snapshot with no headline adds no line.
        r.headline = None;
        assert!(text(&r, &LineView::default(), 120)[1].starts_with("inbox ->"));
    }

    #[test]
    fn the_verdict_lines_sit_under_the_rail_each_named_by_its_step_and_a_verdict_about_itself_by_none(
    ) {
        let say = |line: &str| Said {
            line: line.into(),
            tone: hub_core::vocab::Level::Warn,
            to: String::new(),
            run: "",
        };
        let mut r = rail();
        r.nodes[2].said = vec![say("Dispatch paused 2h00m: load 31 is over its cap of 24.")];
        r.unplaced = vec![say("No flow verdict: prometheus is down.")];
        let t = text(&r, &LineView::default(), 80);
        let at = |s: &str| {
            t.iter()
                .position(|l| l == s)
                .unwrap_or_else(|| panic!("{s} not in {t:?}"))
        };
        let tail = at("  Problems at running, 24h: 11");
        assert!(at("No flow verdict: prometheus is down.") > tail);
        assert!(
            at("queued: Dispatch paused 2h00m: load 31 is over its cap of 24.")
                > at("No flow verdict: prometheus is down.")
        );
        // NEGATIVE CONTROL: a rail whose verdict says nothing draws none, wide or narrow.
        assert!(text(&rail(), &LineView::default(), 80)
            .iter()
            .all(|l| !l.contains("Dispatch paused")));
        let narrow = text(&r, &LineView::default(), 44);
        assert!(
            narrow
                .iter()
                .any(|l| l.starts_with("queued: Dispatch paused")),
            "{narrow:?}"
        );
    }

    #[test]
    fn at_phone_width_each_step_is_a_line_and_the_detail_sits_under_the_open_one() {
        let t = text(&rail(), &LineView::default(), 44);
        assert_eq!(t[1], "inbox         1  ok");
        assert_eq!(t[3], "QUEUED     !272  p90 2.8d  STOPPED");
        assert_eq!(t[4], "STOPPED queued: Dispatch stopped 9h50m");
        assert_eq!(t[7], "running       9  p90 20h");
        assert!(t.iter().all(|l| l.chars().count() <= 44), "{t:?}");
    }

    #[test]
    fn brackets_walk_the_steps_and_stop_at_the_ends_and_a_problem_opens_its_item() {
        let r = rail();
        let mut v = LineView::default();
        assert_eq!(v.key(KeyCode::Char('}'), &r), Took::No, "queued has none");
        assert_eq!(v.key(KeyCode::Char(']'), &r), Took::Moved);
        assert_eq!(r.nodes[v.at(&r)].key, "running");
        let mut moved = rail();
        let mut held = LineView {
            node: None,
            problem: None,
        };
        moved.worst = 3;
        held.key(KeyCode::Char('}'), &moved);
        moved.worst = 0;
        assert_eq!(
            moved.nodes[held.at(&moved)].key,
            "running",
            "a marked problem holds its step"
        );
        assert_eq!(v.key(KeyCode::Enter, &r), Took::No, "the table's Enter");
        v.key(KeyCode::Char('}'), &r);
        assert!(text(&r, &v, 80).iter().any(|l| l.starts_with("> 01:16")));
        assert_eq!(
            v.key(KeyCode::Enter, &r),
            Took::Open("ucp-412".into()),
            "the marked problem names its item"
        );
        v.key(KeyCode::Char('}'), &r);
        v.key(KeyCode::Char('}'), &r);
        assert_eq!(
            v.key(KeyCode::Enter, &r),
            Took::Moved,
            "an inbox line has no item"
        );
        v.key(KeyCode::Char('}'), &r);
        assert_eq!(v.key(KeyCode::Esc, &r), Took::Moved);
        assert_eq!(v.key(KeyCode::Esc, &r), Took::No, "then Esc is the table's");
        for _ in 0..9 {
            v.key(KeyCode::Char(']'), &r);
        }
        assert_eq!(r.nodes[v.at(&r)].key, "done");
        for _ in 0..9 {
            v.key(KeyCode::Char('['), &r);
        }
        assert_eq!(r.nodes[v.at(&r)].key, "inbox");
    }

    fn moved(
        kind: &'static str,
        id: &'static str,
        label: &'static str,
        count: Option<&str>,
    ) -> Node {
        let mut n = node(id, label, "", "24h");
        n.key = format!("{kind}:{id}");
        n.kind = kind;
        n.count = count.map(str::to_string);
        n
    }

    fn with_moves() -> Rail {
        let mut r = rail();
        r.loops = vec![
            moved("loop", "back-to-queue", "back to queue", Some("41")),
            moved("loop", "requeue", "requeue", Some("3")),
        ];
        r.exits = vec![
            moved("exit", "dropped", "dropped", Some("2")),
            moved("exit", "capped", "capped", None),
        ];
        r
    }

    #[test]
    fn a_loops_line_and_an_exits_line_follow_the_rail_one_entry_per_registry_entry() {
        let t = text(&with_moves(), &LineView::default(), 80);
        let at = t.iter().position(|l| l.starts_with("loops 24h")).unwrap();
        assert_eq!(t[at], "loops 24h  back to queue 41  requeue 3");
        assert_eq!(
            t[at + 1],
            "exits 24h  dropped 2  capped -",
            "a ledger it could not read is `-`, never 0"
        );
        // Negative control: a registry with no loops or exits draws neither line.
        let bare = text(&rail(), &LineView::default(), 80);
        assert!(bare
            .iter()
            .all(|l| !l.starts_with("loops") && !l.starts_with("exits")));
        // A planted loop is one more entry on its line.
        let mut r = with_moves();
        r.loops.push(moved("loop", "planted", "planted", Some("9")));
        let t = text(&r, &LineView::default(), 80);
        assert!(
            t.iter()
                .any(|l| l == "loops 24h  back to queue 41  requeue 3  planted 9"),
            "{t:?}"
        );
    }

    #[test]
    fn the_brackets_walk_on_into_the_loops_and_exits_and_the_open_one_has_its_detail() {
        let mut r = with_moves();
        r.loops[0].facts = vec!["review -> queued".into(), "24h: 41".into()];
        let mut v = LineView::default();
        for _ in 0..4 {
            assert_eq!(v.key(KeyCode::Char(']'), &r), Took::Moved);
        }
        // worst is queued (2): four steps on is the first loop, past the six steps' end.
        assert_eq!(r.all().nth(v.at(&r)).unwrap().key, "loop:back-to-queue");
        let t = text(&r, &v, 80);
        assert!(
            t.iter()
                .any(|l| l.starts_with("loops 24h  BACK TO QUEUE 41")),
            "{t:?}"
        );
        assert!(t.iter().any(|l| l == "  review -> queued"), "{t:?}");
        assert!(
            t.iter().all(|l| !l.starts_with("STOPPED queued")),
            "the step's detail is shut: {t:?}"
        );
        for _ in 0..9 {
            v.key(KeyCode::Char(']'), &r);
        }
        assert_eq!(
            r.all().nth(v.at(&r)).unwrap().key,
            "exit:capped",
            "stops at the last exit"
        );
        assert_eq!(
            v.key(KeyCode::Char('}'), &r),
            Took::No,
            "a loop has no problems to walk"
        );
    }

    #[test]
    fn at_phone_width_a_long_loops_line_wraps_under_its_head() {
        let t = text(&with_moves(), &LineView::default(), 30);
        assert!(
            t.iter().any(|l| l == "loops 24h  back to queue 41"),
            "{t:?}"
        );
        assert!(t.iter().any(|l| l == "           requeue 3"), "{t:?}");
        assert!(t.iter().all(|l| l.chars().count() <= 30), "{t:?}");
    }

    #[test]
    fn negative_control_a_bad_snapshot_says_so_in_the_line_and_never_a_zero() {
        let mut r = rail();
        (r.stale, r.as_of) = (true, Some("11-04 12:40".into()));
        assert!(text(&r, &LineView::default(), 80)[0].contains("as of 11-04 12:40 (stale)"));
        (r.stale, r.as_of) = (true, None);
        assert!(text(&r, &LineView::default(), 80)[0].contains("age unknown"));
        r.error = Some("snapshot cannot be read".into());
        r.absent = true;
        r.nodes[1].count = None;
        let t = text(&r, &LineView::default(), 80);
        assert_eq!(t[1], "inbox, agent backlog: snapshot cannot be read");
        assert_eq!(t[2], "inbox, agent backlog: no snapshot");
        assert!(t[4].contains('-') && !t[4].contains('0'), "{t:?}");
        r.stages_error = Some("holds: denied".into());
        assert_eq!(
            text(&r, &LineView::default(), 80)[3],
            "stages: holds: denied"
        );
    }
}
