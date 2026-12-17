//! The rail as the hub draws it, heading the Flow tab, over `hub_core::flow::Rail` (the same
//! builder agent-web draws from): the six states joined by arrows, each with its count and the
//! sublines that need action, then a links line (each stage between two states with its 24h moves,
//! and `held` or `paused` when it does not run), and the open entry's detail. `[` and `]` walk the
//! states and links in flow order and the head's entry starts open; `{` and `}` walk the open
//! entry's problems and Enter opens the queue item the marked one names. Done's detail carries
//! today's merges per project per hour, the Log tab's grid (`day::hour_grid`). An arrow is red into a
//! state its link's hold stops and amber when a gate paused it; a state is amber past its bound
//! and red when nothing can leave it. The head, the one worst thing, leads under the title.

use hub_core::boards::HourGrid;
use hub_core::flow::{Fact, Link, LinkState, Move, Node, Pick, Rail, Toggle, Trouble};
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::fit::{clip, clip_line, labelled};
use crate::fmt::Palette;

const ARROW: &str = " -> ";
const GAP: &str = "    ";
/// Problems listed under the open entry. The header counts them all; more would push the table
/// off a laptop screen.
const SHOWN_PROBLEMS: usize = 4;
/// The narrow form's label column: `agent backlog`.
const LABEL_COLS: usize = 13;
/// A problem's time column: `01:16`.
// mechanism: a display width, the `HH:MM` stamp, not an operator choice.
const TIME_COLS: usize = 5;
/// The room a problem's subject keeps when its cause would take the line.
// mechanism: a display width, a slug's readable head, not an operator choice.
const SUBJECT_COLS: usize = 12;
// mechanism: a display width, the head's column (`links 24h`) of the links line.
const LINKS_HEAD: usize = 11;
const LINKS_GAP: &str = "  ";

/// What the human has picked on the rail: a state or link by key, so a redraw keeps it, and the
/// marked problem of that entry.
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

fn problems<'a>(e: &Pick<'a>) -> &'a [Trouble] {
    match e {
        Pick::Node(n) => &n.problems,
        Pick::Link(l) => &l.problems,
    }
}

impl LineView {
    /// The picked entry's place in `Rail::walk`; the rail's open entry until one is picked.
    fn at(&self, r: &Rail) -> usize {
        let walk = r.walk();
        let find = |k: &str| walk.iter().position(|e| e.key() == k);
        self.node
            .as_deref()
            .and_then(find)
            .or_else(|| find(&r.open_key))
            .unwrap_or(0)
    }

    /// Pick the entry with this key, as the human would.
    pub fn pick(&mut self, key: &str) {
        self.node = Some(key.to_string());
        self.problem = None;
    }

    /// The entry picked: the human's, else the rail's open one.
    pub fn picked<'a>(&self, r: &'a Rail) -> Option<Pick<'a>> {
        r.walk().get(self.at(r)).copied()
    }

    pub fn key(&mut self, code: KeyCode, r: &Rail) -> Took {
        let walk = r.walk();
        let at = self.at(r);
        let Some(e) = walk.get(at) else {
            return Took::No;
        };
        let shown = problems(e).len().min(SHOWN_PROBLEMS);
        match code {
            KeyCode::Char(c @ ('[' | ']')) => {
                let to = if c == '[' {
                    at.saturating_sub(1)
                } else {
                    at + 1
                };
                if let Some(n) = walk.get(to) {
                    self.node = Some(n.key().to_string());
                    self.problem = None;
                }
            }
            KeyCode::Char('}') if shown > 0 => {
                self.node = Some(e.key().to_string());
                self.problem = Some(self.problem.map_or(0, |p| (p + 1).min(shown - 1)));
            }
            KeyCode::Char('{') if shown > 0 => {
                self.node = Some(e.key().to_string());
                self.problem = Some(self.problem.map_or(0, |p| p.saturating_sub(1)));
            }
            KeyCode::Esc if self.problem.is_some() => self.problem = None,
            KeyCode::Enter if self.problem.is_some() => {
                let item = self
                    .problem
                    .and_then(|p| problems(e).get(p)?.queue_item.clone());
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

fn link_style(l: &Link, p: Palette) -> Style {
    match l.state {
        LinkState::Held => p.bad(),
        LinkState::Paused => p.warn(),
        _ if l.hot => p.warn(),
        _ => p.dim(),
    }
}

fn count(n: &Node) -> String {
    n.count.as_deref().unwrap_or("-").to_string()
}

fn subs(n: &Node) -> String {
    n.subs
        .iter()
        .map(|s| s.text.full())
        .collect::<Vec<_>>()
        .join(", ")
}

fn label(text: &str, selected: bool) -> String {
    if selected {
        text.to_uppercase()
    } else {
        text.to_string()
    }
}

/// `dispatch 1068 paused`: a link's label, its 24h moves, and its state when it does not run.
fn link_seg(l: &Link, selected: bool) -> String {
    let n = l.count.map_or("-".to_string(), |n| n.to_string());
    let state = if l.state == LinkState::On {
        String::new()
    } else {
        format!(" {}", l.state.as_str())
    };
    format!("{} {n}{state}", label(l.label.full(), selected))
}

/// `FLOW  as of 09:41  [ ] entry  { } problem  o graph`, the head, and a red line when the
/// snapshot or the registry cannot be trusted.
fn header(r: &Rail, graph: bool, p: Palette) -> Vec<Line<'static>> {
    let mut spans = vec![Span::styled("FLOW", p.head())];
    if r.human_in_loop {
        spans.push(Span::styled("  human in loop: on", p.warn()));
    }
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
    if let Some(h) = &r.head {
        out.push(Line::styled(h.text.full().to_string(), p.hue(h.tone)));
    }
    if let Some(e) = &r.error {
        out.push(Line::styled(format!("inbox: {}", e.full()), p.bad()));
    }
    if r.absent {
        out.push(Line::styled("inbox: no snapshot", p.bad()));
    }
    // The stage registry or its holds: every link reads held, and this says why.
    if let Some(e) = &r.stages_error {
        out.push(Line::styled(format!("stages: {}", e.full()), p.bad()));
    }
    out
}

/// The open entry's facts as a grid: each label padded to the panel's widest (muted), then its
/// value, wrapped under the value column at `w` (0 for no limit).
fn fact_lines(facts: &[Fact], p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    let label_w = facts
        .iter()
        .map(|f| f.label.full().width())
        .max()
        .unwrap_or(0)
        + 1;
    let value_w = if w == 0 {
        0
    } else {
        w.saturating_sub(label_w + 3).max(1)
    };
    for f in facts {
        out.extend(labelled(
            f.label.full(),
            f.value.full(),
            label_w,
            value_w,
            p.dim(),
        ));
    }
}

/// A problem's cause as the web draws it: its kind, the repeat count past one, then why.
fn cause(t: &Trouble) -> String {
    let n = if t.n > 1 {
        format!(" {}x", t.n)
    } else {
        String::new()
    };
    format!("{}{n} {}", t.kind, t.why.full())
}

/// The problems as columns `time  kind why  subject`, the cause clipped so the subject keeps
/// `SUBJECT_COLS` at `w` (0 for no limit); the marked one leads with `>`.
fn trouble_lines(
    t: &[Trouble],
    n: usize,
    v: &LineView,
    p: Palette,
    w: usize,
    out: &mut Vec<Line<'static>>,
) {
    if n > 0 {
        out.push(Line::styled(format!("  Problems, 24h: {n}"), p.head()));
    }
    let shown = &t[..t.len().min(SHOWN_PROBLEMS)];
    let causes: Vec<String> = shown.iter().map(cause).collect();
    let widest = causes.iter().map(|c| c.width()).max().unwrap_or(0);
    let why_w = match w {
        0 => widest,
        w => widest.min(w.saturating_sub(2 + TIME_COLS + 4 + SUBJECT_COLS).max(1)),
    };
    for (i, t) in shown.iter().enumerate() {
        let marked = v.problem == Some(i);
        let (lead, time, rest) = if marked {
            ("> ", p.head(), p.head())
        } else {
            ("  ", p.dim(), Style::default())
        };
        let why = clip(&causes[i], why_w);
        out.push(Line::from(vec![
            Span::styled(format!("{lead}{:<TIME_COLS$}  ", t.at), time),
            Span::styled(format!("{why:<why_w$}  "), rest),
            Span::styled(t.subject.full().to_string(), rest),
        ]));
    }
}

/// Where the open inbox's lines are on this page.
const INBOX_POINTER: &str = "  its lines and triage: the INBOX fold below (I opens it, a acts)";

/// The registry's question for the open entry, muted, under its title line.
fn question(q: Option<&hub_core::display::Shown>, p: Palette, out: &mut Vec<Line<'static>>) {
    if let Some(q) = q {
        out.push(Line::styled(format!("  {}", q.full()), p.dim()));
    }
}

/// The open state's lines: why nothing leaves it, its question, its facts, the loops and exits
/// that leave it, its problems.
fn node_detail(
    n: &Node,
    v: &LineView,
    grid: Option<&HourGrid>,
    p: Palette,
    w: usize,
    out: &mut Vec<Line<'static>>,
) {
    if let Some(s) = &n.stop {
        out.push(Line::styled(
            format!("STOPPED {}: {}", n.label.full(), s.full()),
            p.bad(),
        ));
    }
    question(n.question.as_ref(), p, out);
    // The inbox's lines and their triage are the Flow tab's Inbox fold (queuetab), as they are
    // agent-web's `#flow/inbox` section.
    if n.table
        .is_some_and(|t| t.tab == "flow" && t.section == hub_core::flow::INBOX_TABLE)
    {
        out.push(Line::styled(INBOX_POINTER, p.dim()));
    }
    fact_lines(&n.facts, p, w, out);
    // What landed today, per project per hour: the grid the Log tab draws from the day record.
    if let Some(g) = grid.filter(|_| n.key == "done") {
        out.extend(
            crate::day::hour_grid(g, p, w.saturating_sub(2))
                .into_iter()
                .map(|l| {
                    let mut spans = vec![Span::raw("  ")];
                    spans.extend(l.spans);
                    Line::from(spans).style(l.style)
                }),
        );
    }
    for m in &n.moves {
        let c = m.count.map_or("-".to_string(), |c| c.to_string());
        out.push(Line::styled(
            format!(
                "  {} {} {c}: {}{}",
                m.kind,
                m.label.full(),
                m.path,
                move_switch(m)
            ),
            p.dim(),
        ));
    }
    trouble_lines(&n.problems, n.problems_n, v, p, w, out);
}

/// The open link's lines: why it does not run, its question, its path and owner, its facts, its
/// problems.
fn link_detail(l: &Link, v: &LineView, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    if let Some(s) = &l.stop {
        let st = link_style(l, p);
        out.push(Line::styled(
            format!(
                "{} {}: {}",
                l.state.as_str().to_uppercase(),
                l.label.full(),
                s.full()
            ),
            st,
        ));
    }
    question(l.question.as_ref(), p, out);
    out.push(Line::styled(
        format!("  {}, owner: {}", l.path, l.owner),
        p.dim(),
    ));
    // Its switch is `H` (queuetab::acts::link), as a click on agent-web's rail.
    let switch = match l.switch {
        Toggle::Hold => Some("  H holds it"),
        Toggle::Release => Some("  H releases it"),
        Toggle::Locked => Some("  a session's claim: its holder releases it"),
        Toggle::HumanInLoop => Some("  human in loop: the human sets human.in_loop off"),
        Toggle::None => None,
    };
    if let Some(s) = switch {
        out.push(Line::styled(s, p.dim()));
    }
    if let Some(g) = &l.passes {
        out.push(Line::styled(
            format!("  while held, gets through: {}", g.full()),
            p.dim(),
        ));
    }
    fact_lines(&l.facts, p, w, out);
    trouble_lines(&l.problems, l.problems_n, v, p, w, out);
}

/// The switch that governs a loop or exit, after its path: `, dispatch switch (held)`.
fn move_switch(m: &Move) -> String {
    match &m.switch {
        Some(s) if m.held => format!(", {s} switch (held)"),
        Some(s) => format!(", {s} switch"),
        None => String::new(),
    }
}

fn detail(
    e: &Pick,
    v: &LineView,
    grid: Option<&HourGrid>,
    p: Palette,
    w: usize,
    out: &mut Vec<Line<'static>>,
) {
    match e {
        Pick::Node(n) => node_detail(n, v, grid, p, w, out),
        Pick::Link(l) => link_detail(l, v, p, w, out),
    }
}

fn width(n: &Node) -> usize {
    [
        UnicodeWidthStr::width(n.label.full()),
        count(n).len(),
        UnicodeWidthStr::width(subs(n).as_str()),
    ]
    .into_iter()
    .max()
    .unwrap_or(0)
}

fn pad(text: String, w: usize) -> String {
    format!("{text:<w$}")
}

/// The arrow into `n`: red when the link feeding it is held, amber when paused or past bound.
fn arrow(r: &Rail, n: &Node, p: Palette) -> Style {
    r.links
        .iter()
        .find(|l| l.to == n.key)
        .map_or(p.dim(), |l| link_style(l, p))
}

/// The states across the page: labels joined by arrows, each count and its sublines under it.
/// `at` is the open state, None while a link is the open entry.
fn wide(r: &Rail, at: Option<usize>, widths: &[usize], p: Palette, out: &mut Vec<Line<'static>>) {
    let mut labels = vec![];
    let mut counts = vec![];
    let mut under = vec![];
    for (i, (n, w)) in r.nodes.iter().zip(widths).enumerate() {
        if i > 0 {
            labels.push(Span::styled(ARROW, arrow(r, n, p)));
            counts.push(Span::raw(GAP));
            under.push(Span::raw(GAP));
        }
        labels.push(Span::styled(
            pad(label(n.label.full(), Some(i) == at), *w),
            style(n, p),
        ));
        counts.push(Span::styled(pad(count(n), *w), style(n, p)));
        let hot = n.subs.iter().any(|s| s.hot);
        under.push(Span::styled(
            pad(subs(n), *w),
            if hot { p.warn() } else { p.dim() },
        ));
    }
    out.push(Line::from(labels));
    out.push(Line::from(counts));
    if r.nodes.iter().any(|n| !n.subs.is_empty()) {
        out.push(Line::from(under));
    }
    if let Some(at) = at {
        let before: usize = widths[..at].iter().map(|w| w + ARROW.len()).sum();
        out.push(Line::styled(
            format!(
                "{}{}",
                " ".repeat(before),
                "^".repeat(UnicodeWidthStr::width(r.nodes[at].label.full()))
            ),
            p.dim(),
        ));
    }
}

/// The links line: each stage's words, 24h moves and state, wrapped under the head at `w` columns
/// (0 for no limit). Nothing for a registry that lists none.
fn links(r: &Rail, picked: Option<&str>, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    if r.links.is_empty() {
        return;
    }
    let lead = format!("{:<LINKS_HEAD$}", "links 24h");
    let mut spans = vec![Span::styled(lead.clone(), p.dim())];
    let mut used = lead.len();
    for l in &r.links {
        let seg = link_seg(l, picked == Some(l.key.as_str()));
        let cols = UnicodeWidthStr::width(seg.as_str());
        if w > 0 && used + cols + LINKS_GAP.len() > w && used > LINKS_HEAD {
            out.push(Line::from(std::mem::take(&mut spans)));
            spans.push(Span::raw(" ".repeat(LINKS_HEAD)));
            used = LINKS_HEAD;
        }
        let st = if l.state == LinkState::On && !l.hot {
            Style::default()
        } else {
            link_style(l, p)
        };
        spans.push(Span::styled(seg, st));
        spans.push(Span::raw(LINKS_GAP));
        used += cols + LINKS_GAP.len();
    }
    out.push(Line::from(spans));
}

/// One entry per line in flow order, for a page too narrow for the arrows: a state with its count
/// and sublines, a link indented under the arrow; the open entry's detail under it.
fn narrow(
    r: &Rail,
    at: usize,
    v: &LineView,
    grid: Option<&HourGrid>,
    p: Palette,
    w: usize,
    out: &mut Vec<Line<'static>>,
) {
    for (i, e) in r.walk().iter().enumerate() {
        match e {
            Pick::Node(n) => {
                let stopped = if n.stopped { "  STOPPED" } else { "" };
                out.push(Line::styled(
                    format!(
                        "{:<LABEL_COLS$} {:>5}  {}{stopped}",
                        label(n.label.full(), i == at),
                        count(n),
                        subs(n)
                    ),
                    style(n, p),
                ));
            }
            Pick::Link(l) => {
                out.push(Line::styled(
                    format!("  -> {}", link_seg(l, i == at)),
                    link_style(l, p),
                ));
            }
        }
        if i == at {
            detail(e, v, grid, p, w, out);
        }
    }
}

/// What the flow verdict says, each line under the entry it names: that entry's label first, a
/// line about the verdict itself (it could not be read) with none.
fn said(r: &Rail, p: Palette, out: &mut Vec<Line<'static>>) {
    let named = r.walk().into_iter().flat_map(|e| {
        let (label, said) = match e {
            Pick::Node(n) => (n.label.full(), &n.said),
            Pick::Link(l) => (l.label.full(), &l.said),
        };
        said.iter().map(move |s| (Some(label), s))
    });
    for (who, s) in r.unplaced.iter().map(|s| (None, s)).chain(named) {
        let text = who.map_or(s.line.full().to_string(), |w| {
            format!("{w}: {}", s.line.full())
        });
        out.push(Line::styled(text, p.hue(s.tone)));
    }
}

/// `grid` is today's merges by hour, drawn in done's detail when done is open.
pub fn lines(
    r: &Rail,
    v: &LineView,
    graph: bool,
    grid: Option<&HourGrid>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = header(r, graph, p);
    let walk = r.walk();
    let at = v.at(r);
    let open = walk.get(at);
    if !r.nodes.is_empty() {
        let widths: Vec<usize> = r.nodes.iter().map(width).collect();
        let total = widths.iter().sum::<usize>() + ARROW.len() * (widths.len() - 1);
        if w == 0 || total <= w {
            let node = match open {
                Some(Pick::Node(n)) => r.nodes.iter().position(|x| x.key == n.key),
                _ => None,
            };
            wide(r, node, &widths, p, &mut out);
            if let Some(e @ Pick::Node(_)) = open {
                detail(e, v, grid, p, w, &mut out);
            }
            let link = match open {
                Some(Pick::Link(l)) => Some(l.key.as_str()),
                _ => None,
            };
            links(r, link, p, w, &mut out);
            if let Some(e @ Pick::Link(_)) = open {
                detail(e, v, grid, p, w, &mut out);
            }
        } else {
            narrow(r, at, v, grid, p, w, &mut out);
        }
    }
    said(r, p, &mut out);
    if let Some(n) = &r.moves_note {
        out.push(Line::styled(n.full().to_string(), p.dim()));
    }
    out.into_iter().map(|l| clip_line(l, w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::display::Shown;
    use hub_core::flow::{Head, Said, Sub, Target, Trouble};
    use hub_core::vocab::Level;

    const P: Palette = Palette { no_color: true };

    fn node(key: &str, label: &str, count: &str) -> Node {
        Node {
            key: key.into(),
            label: Shown::name(label),
            count: Some(count.into()),
            subs: vec![],
            hot: false,
            stopped: false,
            to: Some(Target {
                tab: "flow",
                state: "",
                section: "",
                only: "",
            }),
            table: None,
            stop: None,
            question: None,
            facts: vec![],
            problems_n: 0,
            problems: vec![],
            moves: vec![],
            said: vec![],
            strip: vec![],
        }
    }

    fn fact(label: &str, value: &str) -> Fact {
        Fact {
            label: Shown::chip(label),
            value: Shown::note(value),
        }
    }

    fn trouble(time: &str, subject: &str, kind: &str, why: &str, item: Option<&str>) -> Trouble {
        Trouble {
            at: time.into(),
            subject: Shown::name(subject),
            kind: kind.into(),
            n: 1,
            why: Shown::note(why),
            text: Shown::note(&format!("{time} {subject} {kind} {why}")),
            queue_item: item.map(Into::into),
        }
    }

    fn sub(text: &str, hot: bool) -> Sub {
        Sub {
            text: Shown::note(text),
            to: None,
            hot,
        }
    }

    fn link(key: &str, from: &str, to: &str, count: Option<u64>) -> Link {
        Link {
            key: key.into(),
            label: Shown::name(key),
            from: from.into(),
            to: to.into(),
            path: format!("{from} -> {to}"),
            owner: "fleet-dispatch".into(),
            passes: None,
            count,
            state: LinkState::On,
            resource: key.into(),
            switch: Toggle::Hold,
            stop: None,
            held: None,
            hot: false,
            question: None,
            facts: vec![],
            problems_n: 0,
            problems: vec![],
            said: vec![],
        }
    }

    /// The mockup: up next past its bound, running with its waiting part, a requeue loop and two
    /// problems, and dispatch paused by a gate, which heads the rail and starts open.
    fn rail() -> Rail {
        let mut q = node("queued", "up next", "272");
        q.hot = true;
        q.subs = vec![sub("past bound", true)];
        q.facts = vec![fact("Age", "p90 2.8d, oldest 3.8d, limit 12h00m")];
        let mut run = node("running", "running", "9");
        run.subs = vec![sub("1 waiting", false)];
        run.moves = vec![Move {
            id: "requeue".into(),
            kind: "loop",
            label: Shown::name("requeue"),
            count: Some(64),
            path: "running -> up next".into(),
            to: Some("queued".into()),
            switch: Some("dispatch".into()),
            held: false,
        }];
        run.problems_n = 11;
        run.problems = vec![
            trouble("01:16", "ucp-412", "failed", "died", Some("ucp-412")),
            trouble("00:01", "a line", "refused", "no project", None),
        ];
        let mut d = link("dispatch", "queued", "running", Some(1068));
        (d.state, d.stop) = (LinkState::Paused, Some(Shown::note("no account has room")));
        d.question = Some(Shown::note("What starts an up-next item in a session?"));
        d.facts = vec![
            fact("Passes, last hour", "14 held by slots"),
            fact("Clears", "when a session ends"),
        ];
        Rail {
            nodes: vec![
                node("inbox", "inbox", "1"),
                node("backlog", "agent backlog", "1234"),
                q,
                run,
                node("review", "on a PR", "4"),
                node("done", "done today", "299"),
            ],
            links: vec![
                link("intake", "want", "backlog", None),
                link("promote", "backlog", "queued", Some(12)),
                d,
                link("land", "review", "done", Some(40)),
            ],
            head: Some(Head {
                text: Shown::note("Bottleneck: dispatch paused."),
                tone: Level::Warn,
                key: "dispatch".into(),
                said: None,
            }),
            open_key: "dispatch".into(),
            as_of: Some("09:41".into()),
            ..Rail::default()
        }
    }

    #[test]
    fn the_head_says_human_in_loop_only_while_it_is_on() {
        let mut r = rail();
        assert!(!text(&r, &LineView::default(), 80)[0].contains("human in loop"));
        r.human_in_loop = true;
        assert!(text(&r, &LineView::default(), 80)[0].starts_with("FLOW  human in loop: on"));
    }

    fn text(r: &Rail, v: &LineView, w: usize) -> Vec<String> {
        lines(r, v, true, None, P, w)
            .iter()
            .map(|l| plain(l).trim_end().to_string())
            .collect()
    }

    fn walked(v: &mut LineView, r: &Rail, key: char, n: usize) {
        for _ in 0..n {
            v.key(KeyCode::Char(key), r);
        }
    }

    #[test]
    fn at_80_columns_the_states_then_the_links_and_the_heads_link_open() {
        let t = text(&rail(), &LineView::default(), 80);
        assert_eq!(t[0], "FLOW  as of 09:41  [ ] entry  { } problem  o graph");
        assert_eq!(t[1], "Bottleneck: dispatch paused.");
        assert_eq!(
            t[2],
            "inbox -> agent backlog -> up next    -> running   -> on a PR -> done today"
        );
        assert_eq!(
            t[3],
            "1        1234             272           9            4          299"
        );
        assert_eq!(t[4], "                          past bound    1 waiting");
        assert_eq!(
            t[5],
            "links 24h  intake -  promote 12  DISPATCH 1068 paused  land 40"
        );
        assert_eq!(t[6], "PAUSED dispatch: no account has room");
        assert_eq!(t[7], "  What starts an up-next item in a session?");
        assert_eq!(t[8], "  queued -> running, owner: fleet-dispatch");
        assert_eq!(t[9], "  H holds it");
        assert_eq!(t[10], "  Passes, last hour  14 held by slots");
        assert_eq!(t[11], "  Clears             when a session ends");
        assert!(t.iter().all(|l| l.chars().count() <= 80), "{t:?}");
        assert!(
            t.iter().all(|l| !l.contains('!') && !l.contains('%')),
            "no mark and no percent: {t:?}"
        );
    }

    #[test]
    fn open_done_draws_todays_merges_by_hour_under_its_facts() {
        let rec = serde_json::json!({"merged": [
            {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-03T16:07:38Z"},
            {"repo": "trader", "project": "trader", "merged_at": "2026-11-03T17:04:06Z"}
        ]});
        let g = hub_core::boards::merges_by_hour(&rec, &chrono::Utc);
        let mut r = rail();
        r.open_key = "done".into();
        let t: Vec<String> = lines(&r, &LineView::default(), true, Some(&g), P, 80)
            .iter()
            .map(plain)
            .collect();
        let head = t
            .iter()
            .position(|l| l.starts_with("  hour"))
            .expect("grid head");
        assert_eq!(
            t[head..head + 4],
            [
                "  hour     16 17  all",
                "  dotfiles  1  .    1",
                "  trader    .  1    1",
                "  merged    1  1    2",
            ],
            "{t:?}"
        );
        // NEGATIVE CONTROL: another state open, or done with no grid, draws none.
        r.open_key = "running".into();
        let t = lines(&r, &LineView::default(), true, Some(&g), P, 80);
        assert!(t.iter().all(|l| !plain(l).contains("merged ")), "{t:?}");
        r.open_key = "done".into();
        assert!(text(&r, &LineView::default(), 80)
            .iter()
            .all(|l| !l.contains("merged ")));
    }

    #[test]
    fn the_open_inbox_points_at_its_fold() {
        let mut r = rail();
        let inbox = r.nodes.iter_mut().find(|n| n.key == "inbox").unwrap();
        inbox.table = Some(Target {
            tab: "flow",
            state: "",
            section: hub_core::flow::INBOX_TABLE,
            only: "",
        });
        r.open_key = "inbox".into();
        let t = text(&r, &LineView::default(), 80);
        assert!(t.iter().any(|l| l == INBOX_POINTER), "{t:?}");
        // NEGATIVE CONTROL: another state open names no table.
        r.open_key = "running".into();
        let t = text(&r, &LineView::default(), 80);
        assert!(t.iter().all(|l| !l.contains("its lines")), "{t:?}");
    }

    #[test]
    fn an_open_state_says_its_facts_the_moves_that_leave_it_and_its_problems() {
        let r = rail();
        let mut v = LineView::default();
        assert_eq!(v.key(KeyCode::Char(']'), &r), Took::Moved);
        let t = text(&r, &v, 80);
        let caret = t
            .iter()
            .position(|l| l.trim_start().starts_with('^'))
            .unwrap();
        assert_eq!(t[caret - 3], t[2].replace("running", "RUNNING"));
        assert_eq!(t[caret], format!("{}^^^^^^^", " ".repeat(40)));
        assert_eq!(
            t[caret + 1],
            "  loop requeue 64: running -> up next, dispatch switch"
        );
        assert_eq!(t[caret + 2], "  Problems, 24h: 11");
        assert_eq!(t[caret + 3], "  01:16  failed died         ucp-412");
        assert_eq!(t[caret + 4], "  00:01  refused no project  a line");
        // NEGATIVE CONTROL: a state with no question draws none.
        assert!(t.iter().all(|l| !l.contains("What starts")), "{t:?}");
        assert!(
            t.iter()
                .any(|l| l.starts_with("links 24h  intake -  promote 12  dispatch")),
            "the link is shut: {t:?}"
        );
        assert!(t.iter().all(|l| !l.starts_with("PAUSED")), "{t:?}");
    }

    #[test]
    fn brackets_walk_states_and_links_in_flow_order_and_a_problem_opens_its_item() {
        let r = rail();
        let walk: Vec<_> = r.walk().iter().map(|e| e.key().to_string()).collect();
        assert_eq!(
            walk,
            [
                "inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review",
                "land", "done"
            ]
        );
        let mut v = LineView::default();
        assert_eq!(v.key(KeyCode::Char('}'), &r), Took::No, "dispatch has none");
        v.key(KeyCode::Char(']'), &r);
        assert_eq!(v.key(KeyCode::Enter, &r), Took::No, "the table's Enter");
        v.key(KeyCode::Char('}'), &r);
        assert!(text(&r, &v, 80).iter().any(|l| l.starts_with("> 01:16")));
        assert_eq!(
            v.key(KeyCode::Enter, &r),
            Took::Open("ucp-412".into()),
            "the marked problem names its item"
        );
        walked(&mut v, &r, '}', 2);
        assert_eq!(
            v.key(KeyCode::Enter, &r),
            Took::Moved,
            "an inbox line has no item"
        );
        v.key(KeyCode::Char('}'), &r);
        assert_eq!(v.key(KeyCode::Esc, &r), Took::Moved);
        assert_eq!(v.key(KeyCode::Esc, &r), Took::No, "then Esc is the table's");
        walked(&mut v, &r, ']', 12);
        assert_eq!(r.walk()[v.at(&r)].key(), "done");
        walked(&mut v, &r, '[', 12);
        assert_eq!(r.walk()[v.at(&r)].key(), "inbox");
    }

    #[test]
    fn a_held_link_says_held_and_a_rail_that_runs_names_no_state() {
        let mut r = rail();
        r.links[1].state = LinkState::Held;
        r.links[1].stop = Some(Shown::note("held by human since Dec 01 10:00: verify"));
        r.open_key = "promote".into();
        let t = text(&r, &LineView::default(), 80);
        assert!(
            !t.iter().any(|l| l.contains("its holder releases it")),
            "{t:?}"
        );
        r.links[1].switch = Toggle::Locked;
        let locked = text(&r, &LineView::default(), 80);
        assert!(
            locked
                .iter()
                .any(|l| l == "  a session's claim: its holder releases it"),
            "{locked:?}"
        );
        assert!(t.iter().any(|l| l.contains("PROMOTE 12 held")), "{t:?}");
        assert!(
            t.iter()
                .any(|l| l == "HELD promote: held by human since Dec 01 10:00: verify"),
            "{t:?}"
        );
        // NEGATIVE CONTROL: with every link on, no line says held or paused.
        let mut on = rail();
        on.links[2].state = LinkState::On;
        on.links[2].stop = None;
        on.links[2].facts.clear();
        on.head = None;
        let t = text(&on, &LineView::default(), 80);
        assert!(
            t.iter()
                .all(|l| !l.contains("held ") && !l.contains("paused")),
            "{t:?}"
        );
        assert!(t[1].starts_with("inbox ->"), "no head, no line: {t:?}");
    }

    #[test]
    fn the_verdict_lines_sit_under_the_rail_each_named_by_its_entry_and_one_about_itself_by_none() {
        let say = |line: &str| Said {
            line: Shown::note(line),
            tone: Level::Warn,
            to: String::new(),
            run: "",
        };
        let mut r = rail();
        r.links[2].said = vec![say("Dispatch slow 2h00m.")];
        r.nodes[3].said = vec![say("2 asks unanswered.")];
        r.unplaced = vec![say("No flow verdict: prometheus is down.")];
        let t = text(&r, &LineView::default(), 80);
        let at = |s: &str| {
            t.iter()
                .position(|l| l == s)
                .unwrap_or_else(|| panic!("{s} not in {t:?}"))
        };
        assert!(
            at("No flow verdict: prometheus is down.")
                > at("  Passes, last hour  14 held by slots")
        );
        assert!(at("dispatch: Dispatch slow 2h00m.") > at("No flow verdict: prometheus is down."));
        assert!(at("running: 2 asks unanswered.") > at("dispatch: Dispatch slow 2h00m."));
        // NEGATIVE CONTROL: a rail whose verdict says nothing draws none.
        assert!(text(&rail(), &LineView::default(), 80)
            .iter()
            .all(|l| !l.contains("Dispatch slow")));
    }

    #[test]
    fn at_phone_width_each_entry_is_a_line_and_the_detail_sits_under_the_open_one() {
        let t = text(&rail(), &LineView::default(), 44);
        assert_eq!(t[2], "inbox             1");
        assert_eq!(t[3], "  -> intake -");
        assert_eq!(t[6], "up next         272  past bound");
        assert_eq!(t[7], "  -> DISPATCH 1068 paused");
        assert_eq!(t[8], "PAUSED dispatch: no account has room");
        assert!(
            t.iter().any(|l| l == "running           9  1 waiting"),
            "{t:?}"
        );
        assert!(t.iter().all(|l| l.chars().count() <= 44), "{t:?}");
    }

    #[test]
    fn at_phone_width_a_long_fact_wraps_under_its_value_and_a_long_cause_leaves_the_subject_room() {
        let mut r = rail();
        r.links[2].facts[1].value = Shown::note("when a session ends and the load falls back");
        r.nodes[3].problems[0].why = Shown::note("session ended before it closed the item");
        let t = text(&r, &LineView::default(), 44);
        let at = |s: &str| {
            t.iter()
                .position(|l| l == s)
                .unwrap_or_else(|| panic!("{s:?} not in {t:?}"))
        };
        let clears = at("  Clears             when a session ends and");
        assert_eq!(
            t[clears + 1],
            format!("{}the load falls back", " ".repeat(21))
        );
        let mut v = LineView::default();
        v.key(KeyCode::Char(']'), &r);
        let t = text(&r, &v, 44);
        assert!(
            t.iter()
                .any(|l| l == "  01:16  failed session ended~  ucp-412"),
            "{t:?}"
        );
        assert!(
            t.iter()
                .any(|l| l == "  00:01  refused no project     a line"),
            "{t:?}"
        );
        assert!(t.iter().all(|l| l.chars().count() <= 44), "{t:?}");
    }

    #[test]
    fn a_long_links_line_wraps_under_its_head() {
        let mut r = rail();
        // Wide enough for the states, too narrow for the links on one line.
        r.nodes.truncate(2);
        let t = text(&r, &LineView::default(), 30);
        assert!(t.iter().any(|l| l == "links 24h  intake -"), "{t:?}");
        assert!(t.iter().any(|l| l == "           promote 12"), "{t:?}");
        assert!(t.iter().all(|l| l.chars().count() <= 30), "{t:?}");
    }

    #[test]
    fn negative_control_a_bad_snapshot_says_so_in_the_line_and_never_a_zero() {
        let mut r = rail();
        r.head = None;
        (r.stale, r.as_of) = (true, Some("11-04 12:40".into()));
        assert!(text(&r, &LineView::default(), 80)[0].contains("as of 11-04 12:40 (stale)"));
        (r.stale, r.as_of) = (true, None);
        assert!(text(&r, &LineView::default(), 80)[0].contains("age unknown"));
        r.error = Some(Shown::note("snapshot cannot be read"));
        r.absent = true;
        r.nodes[0].count = None;
        r.nodes[1].count = None;
        let t = text(&r, &LineView::default(), 80);
        assert_eq!(t[1], "inbox: snapshot cannot be read");
        assert_eq!(t[2], "inbox: no snapshot");
        assert!(t[4].starts_with("-        -  "), "{t:?}");
        r.stages_error = Some(Shown::note("holds: denied"));
        assert_eq!(
            text(&r, &LineView::default(), 80)[3],
            "stages: holds: denied"
        );
    }
}
