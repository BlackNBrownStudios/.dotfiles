//! Flow's items table (`qt`), described once for both hubs: the task rows of the picked state with
//! that state's columns, each cell's words, tone, link and tip, the row's item, its pick, and
//! whether it moves in the start order. agent-web serves it over a stage's board-joined rows
//! (`tasks::all`) with its search and pager, the hub TUI over its queue read's rows
//! (`tasks::queue_row`); each draws it with its page drawer, and each keeps the opened row's detail
//! and its actions, which act on the row's key; which rows an opened item offers is [`actions`].

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use crate::links::{Kind as LinkKind, Link};
use crate::queue::{Item, QueueRow, State};
use crate::table::{Chip, Row as _, Summary, View};
use crate::tasks::{self, Row};
use crate::view::{Cell, Col, Row as ViewRow, Run, Table, Tone};
use agent_core::fmt::dur_min;

/// The table's id; it is the tab's own table (prefix "").
pub const ID: &str = "qt";
/// The least room the title gets on a narrow terminal: other columns drop until it has this.
const TITLE: usize = 20; // mechanism: the page's shape on every terminal, not a per-host choice

/// The stage that lists what can start now, the one whose order a drag writes.
const READY: &str = "queued";

/// Each column a state may draw: its task-row key, its header, figure or not, and how soon it
/// drops on a narrow terminal (lower stays longer).
fn col(key: &'static str) -> Col {
    match key {
        "order" => Col::new("order", "#", true, 0),
        "title" => Col::new("title", "title", false, 0).flex(TITLE),
        "project" => Col::new("project", "project", false, 2).capped(18),
        "priority" => Col::new("priority", "priority", false, 3),
        "stage" => Col::new("stage", "stage", false, 1),
        "status" => Col::new("status", "closed", false, 1),
        "run" => Col::new("run", "run", true, 2),
        // Room for `after ar-12074`, so an 80-column pane still has the column.
        "hold" => Col::new("hold", "waiting on", false, 4).capped(14),
        // Room for `home-config#875 +2`, an item landed in several repos.
        "pr" => Col::new("pr", "pr", false, 3).capped(20),
        "ci" => Col::new("ci", "ci", false, 5),
        // `lands ~12-31 14:20`.
        "lands" => Col::new("lands", "lands", false, 4).capped(18),
        _ => Col::new(key, key, false, 6),
    }
}

/// The picked state's columns: what can start now leads with its start order, held and on a PR
/// say what they wait on, running and on a PR their PR and CI, done how each closed. agent-web
/// names a state by its stage id (`queued`, `review`), the TUI by its chip word (`ready`,
/// `on a PR`); a chip beyond the stages (needs you, stuck, cancelled, all) draws its nearest.
/// A column a state leaves out is in the opened row and still searchable (`source:human`).
pub fn cols(chip: &str) -> Vec<Col> {
    let (keys, waited): (&[&'static str], &'static str) = match chip {
        READY | "ready" => (
            &["order", "title", "project", "priority", "in", "lands"],
            "waited",
        ),
        "held" | "needs you" => (
            &["title", "project", "priority", "hold", "in", "lands"],
            "waited",
        ),
        "running" => (&["title", "project", "run", "pr", "ci", "lands"], ""),
        "review" | "on a PR" => (
            &["title", "project", "hold", "in", "pr", "ci", "lands"],
            "age",
        ),
        "done" | "cancelled" => (&["title", "project", "status", "pr", "run"], ""),
        _ => (
            &[
                "title", "project", "stage", "run", "hold", "in", "pr", "ci", "lands",
            ],
            "in state",
        ),
    };
    keys.iter()
        .map(|&k| match k {
            "in" => Col::new("in", waited, true, 2),
            k => col(k),
        })
        .collect()
}

/// The terminal's state chips over the queue's rows: `active` first, the view the tab opens on
/// (every item not done), then the states in the table's own order, `stuck` (the running and on a
/// PR rows the state cell names stuck: a filter within those two, not a state), done today, and
/// `all`. agent-web picks a stage on its rail instead.
pub const CHIPS: &[&str] = &[
    "active",
    "needs you",
    "running",
    "on a PR",
    "ready",
    "held",
    "stuck",
    "done",
    "cancelled",
    "all",
];

/// What the state cell's words mean, the line `?` opens under the chips.
pub const LEGEND: &[(&str, &str)] = crate::vocab::QUEUE;

/// The terminal's columns, task-row keys all, under every chip: the picked chip's own as [`cols`]
/// has them, what the item needs beside its title, and the rest wherever a wide terminal has room,
/// the plan the first to go. `s` steps through them.
pub const WHOLE: &[&str] = &[
    "order", "title", "project", "priority", "stage", "hold", "source", "in", "run", "pr", "id",
    "type", "size", "account", "plan", "ci", "lands",
];

/// Whether queue row `q` is on the terminal's chip `chip`; blank is `active`.
pub fn on_chip(q: &QueueRow, chip: &str) -> bool {
    let i = q.item;
    match chip {
        "" | "active" => i.state != State::Done,
        "needs you" => q.needs(),
        "running" => i.state == State::Running,
        "on a PR" => i.state == State::Review,
        "ready" => i.state == State::Queued && i.held_by().is_none(),
        "held" => i.held_by().is_some(),
        "stuck" => matches!(i.state, State::Running | State::Review) && q.stuck(),
        "done" => i.state == State::Done && q.today,
        "cancelled" => i.cancelled(),
        "all" => true,
        _ => false,
    }
}

/// The terminal's read of its table: the rows on the picked chip, each with its task row, in the
/// view's order, and each chip's count under the query.
pub struct Kept<'a> {
    pub rows: Vec<(QueueRow<'a>, Row)>,
    pub chips: Vec<Chip>,
}

/// The queue's `rows` as the terminal's table keeps them: `view.state` is the picked chip
/// ([`CHIPS`]), and the query and sort are the task rows' (`tasks::queue_row`), so a search key
/// reads as it does on agent-web (`source:human`, `account:k1`). With no sort the rows keep the
/// queue's own order (`Queue::rows`).
pub fn kept<'a>(rows: &[QueueRow<'a>], view: &View) -> Kept<'a> {
    let task: Vec<Row> = rows.iter().map(tasks::queue_row).collect();
    let by: HashMap<&str, &QueueRow<'a>> = rows.iter().map(|q| (q.item.slug.as_str(), q)).collect();
    let typed = View {
        state: String::new(),
        ..view.clone()
    };
    let under: Vec<(QueueRow<'a>, &Row)> = (typed.apply(&task).into_iter())
        .filter_map(|r| Some((**by.get(r.queue_item.as_deref()?)?, r)))
        .collect();
    let chips = CHIPS
        .iter()
        .map(|&c| {
            let n = under.iter().filter(|(q, _)| on_chip(q, c)).count();
            Chip {
                state: Cow::Borrowed(c),
                n,
                tone: (n > 0).then(|| crate::vocab::tone(&[], c)).flatten(),
                means: LEGEND
                    .iter()
                    .find(|(w, _)| *w == c)
                    .map(|(_, m)| crate::display::Shown::note_kept(m)),
            }
        })
        .collect();
    let rows = (under.into_iter())
        .filter(|(q, _)| on_chip(q, &view.state))
        .map(|(q, r)| (q, r.clone()))
        .collect();
    Kept { rows, chips }
}

/// One of the terminal's columns ([`WHOLE`]): the state, then the picked chip's own as [`cols`]
/// has them, then the rest by how soon each drops.
fn whole_col(key: &'static str, picked: &[Col]) -> Col {
    if key == "stage" {
        return Col::new("stage", "state", false, 0);
    }
    if let Some(c) = picked.iter().find(|c| c.key == key) {
        return *c;
    }
    match key {
        "order" => Col::new("order", "#", true, 0),
        "source" => Col::new("source", "from", false, 8).capped(8),
        "id" => Col::new("id", "row", false, 9).capped(10),
        "type" => Col::new("type", "kind", false, 11).capped(8),
        "size" => Col::new("size", "size", false, 12),
        "account" => Col::new("account", "acct", false, 13).capped(10),
        "plan" => Col::new("plan", "plan", false, 15).capped(20),
        // In another state's columns: it keeps its width and goes before that state's own.
        _ => Col {
            drop: 6,
            ..col(key)
        },
    }
}

/// The terminal's table: `rows` ([`kept`]) with every column of [`WHOLE`], drawn from each task
/// row, `view` naming the sorted one. The cells the picked state `chip` draws on agent-web are
/// [`table`]'s.
pub fn whole(rows: &[(QueueRow, Row)], chip: &str, view: &View) -> Table {
    let picked = cols(chip);
    let cells = |(q, r): &(QueueRow, Row)| {
        let one = |k: &&'static str| match *k {
            "stage" => state(q, r),
            k @ ("source" | "id" | "type" | "size" | "account" | "plan") => {
                or_dash(r.val(k).shown().as_deref())
            }
            k => cell(k, r),
        };
        ViewRow::of(WHOLE.iter().map(one).collect())
    };
    let typed = View {
        state: String::new(),
        ..view.clone()
    };
    Table {
        view: Some(typed.summary(&[] as &[Row]).1),
        cols: WHOLE.iter().map(|k| whole_col(k, &picked)).collect(),
        rows: rows.iter().map(cells).collect(),
        ..table(&[], chip, None, "")
    }
}

/// What the item needs, or how it finished: the queue's own state word (`QueueRow::state_word`).
fn state(q: &QueueRow, r: &Row) -> Cell {
    match q.item.state {
        State::Done => status(r),
        State::Running | State::Review if q.stuck() => Cell::tone(q.state_word(), Tone::Warn),
        State::Queued if q.needs() => Cell::tone("needs you", Tone::Warn),
        State::Running => Cell::tone("running", Tone::Ok),
        _ => Cell::new(q.state_word()),
    }
}

/// Whether a drop writes the start order: what can start now, on its first page in its own order
/// (no search, no sort, no filter), where a row's neighbours are the items it starts between.
/// With no view (the terminal) nothing drags.
fn drags(chip: &str, view: Option<&Summary>, only: &str) -> bool {
    view.is_some_and(|v| {
        chip == READY
            && only.is_empty()
            && v.q.trim().is_empty()
            && v.sort.is_empty()
            && v.pager.as_ref().is_none_or(|p| p.page <= 1)
    })
}

/// The table of `rows` under the picked state `chip`; `view` is the search and pager over them
/// (none in the terminal, whose own table keys carry them) and `only` the filter on (`stuck`).
/// Each hub marks its own pick and says what an empty table means, so it has neither.
pub fn table(rows: &[&Row], chip: &str, view: Option<Summary>, only: &str) -> Table {
    let cols = cols(chip);
    let drag = drags(chip, view.as_ref(), only);
    let rows = rows
        .iter()
        .map(|r| ViewRow {
            cells: cols.iter().map(|c| cell(c.key, r)).collect(),
            drag: drag && r.stage == "queued" && r.order.is_some(),
            key: r.queue_item.clone().or_else(|| r.wire.id.clone()),
            ..ViewRow::default()
        })
        .collect();
    Table {
        pre: "",
        id: ID,
        hint: "search, or project:dotfiles kind:fix -acct:k1",
        head: None,
        view,
        cols,
        rows,
        empty: None,
        more: None,
    }
}

/// A dash in the muted tone, for a fact the row lacks.
fn dash() -> Cell {
    Cell::tone("-", Tone::Dim)
}

fn or_dash(v: Option<&str>) -> Cell {
    v.map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(dash, Cell::new)
}

/// One cell by its column's key.
fn cell(key: &str, r: &Row) -> Cell {
    match key {
        "order" => Cell::new(&r.order.map_or(String::new(), |n| n.to_string())),
        "title" => title(r),
        "project" => match r.wire.project.as_deref().filter(|p| !p.is_empty()) {
            Some(p) => Cell {
                href: Some(Link::to(LinkKind::Project, p).href()),
                ..Cell::new(p)
            },
            None => dash(),
        },
        "priority" if r.wire.priority == "urgent" => Cell::tone(&r.wire.priority, Tone::Warn),
        "priority" => or_dash(Some(&r.wire.priority)),
        "hold" => match &r.hold {
            Some(h) if !h.full().is_empty() => Cell {
                tip: Some(h.clone()),
                ..Cell::new(h.full())
            },
            _ => dash(),
        },
        "stage" if r.stage.is_empty() => dash(),
        "stage" => Cell::new(&crate::flow::step_label(&r.stage)),
        "status" => status(r),
        "in" => Cell::new(&dur_min(r.r#in)),
        "run" => Cell::new(&dur_min(r.run)),
        "pr" => pr(r),
        "ci" => match r.ci.as_deref().filter(|c| !c.is_empty()) {
            Some(c) => match crate::vocab::tone(&[], c) {
                Some(l) => Cell::tone(c, Tone::level(l)),
                None => Cell::new(c),
            },
            None => dash(),
        },
        "lands" => match r.lands.as_deref() {
            Some("late") => Cell::tone("late", Tone::Warn),
            Some(l) if !l.is_empty() && l != "no estimate" => Cell::new(l),
            l => Cell::tone(l.filter(|l| !l.is_empty()).unwrap_or("-"), Tone::Dim),
        },
        _ => Cell::new(""),
    }
}

/// The title, or the item's slug when it has none; a stuck row's is amber and opens with its
/// stuck word, so a terminal that cuts a long title still shows it, with why after; and a running one carries its item for the web's phase count (its panes' join).
fn title(r: &Row) -> Cell {
    let slug = r.queue_item.as_deref().unwrap_or("");
    let text = match r.title.full() {
        "" => slug,
        t => t,
    };
    let Some(stuck) = r.stuck.as_deref() else {
        return Cell {
            ctl: (r.stage == "running" && !slug.is_empty())
                .then(|| crate::view::Ctl::new("qphase", slug)),
            ..Cell::new(text)
        };
    };
    let why = r.stuck_why.clone().map(|text| Run {
        text,
        tone: Tone::Dim,
        href: None,
    });
    Cell {
        more: why.into_iter().collect(),
        ..Cell::tone(&format!("{stuck}: {text}"), Tone::Warn)
    }
}

/// How a done row closed: ok in green, failed in red, another end plain; an open one's state.
fn status(r: &Row) -> Cell {
    match r.status.as_deref() {
        Some(s @ ("ok" | "done")) => Cell::tone(s, Tone::Ok),
        Some(s @ "failed") => Cell::tone(s, Tone::Bad),
        Some(s) if !s.is_empty() => Cell::new(s),
        _ => or_dash(Some(&r.wire.state)),
    }
}

/// The PR: its label linked to its page; an item finished ok with no PR and no report says so.
fn pr(r: &Row) -> Cell {
    match r.pr_ref.as_deref().or(r.pr.as_deref()) {
        Some(label) if !label.is_empty() => Cell {
            href: r.pr_url.clone(),
            ..Cell::new(label)
        },
        _ if r.unproven => Cell::tone("! none", Tone::Warn),
        _ => dash(),
    }
}

/// The rows an opened item offers, for both hubs: the pipeline's `actions` for its state (the
/// rail's `actions`, by state id), less a Reopen on a close that did not fail (agent-queue refuses
/// to reopen an ok close without `--unland`, which is no button's call) and a Wire to task on an
/// item that has a board row (agent-queue link refuses one whose `row:` or `from: board:` names a
/// row, fleet `hold::item_row`).
pub fn actions(by_state: &BTreeMap<String, Vec<String>>, i: &Item) -> Vec<String> {
    let key = serde_json::to_value(i.state)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    let said = |s: &Option<String>| s.as_deref().map(str::trim).unwrap_or_default().to_string();
    let from = said(&i.from);
    let has_row =
        !said(&i.row_id).is_empty() || from.strip_prefix("board:").is_some_and(|r| !r.is_empty());
    let failed = i.status.as_deref() == Some("failed");
    (by_state.get(&key).into_iter().flatten())
        .filter(|n| n.as_str() != "item-reopen" || failed)
        .filter(|n| n.as_str() != "item-link" || !has_row)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Shown;
    use agent_core::board_feed;

    fn row(slug: &str, stage: &str) -> Row {
        Row {
            wire: board_feed::Row {
                project: Some("dotfiles".into()),
                priority: "urgent".into(),
                ..Default::default()
            },
            queue_item: Some(slug.into()),
            title: Shown::name(&format!("task {slug}")),
            stage: stage.into(),
            order: Some(1),
            ..Row::default()
        }
    }

    fn summary() -> Summary {
        crate::table::View::new::<Row>("", "", "", "")
            .summary(&[] as &[Row])
            .1
    }

    /// Every state's columns are task rows' columns, so the web's search and sort keys name them.
    #[test]
    fn each_column_is_a_task_rows_column() {
        for chip in [
            "queued", "ready", "held", "running", "review", "on a PR", "done", "stuck",
        ] {
            for c in cols(chip) {
                assert!(Row::COLUMNS.contains(&c.key), "{chip}: {}", c.key);
            }
        }
    }

    /// Up next leads with its start order, and only its queued rows drag, in the table's own
    /// order on its first page; a search, the terminal (no view) or another state drags none.
    #[test]
    fn only_up_next_in_its_own_order_drags() {
        let (a, b) = (row("a", "queued"), row("b", "running"));
        let t = table(&[&a, &b], "queued", Some(summary()), "");
        assert_eq!(t.cols[0].key, "order");
        assert!(t.rows[0].drag && !t.rows[1].drag);
        assert_eq!(t.rows[0].key.as_deref(), Some("a"));
        let keys = |c: &str| cols(c).iter().map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(
            keys("ready"),
            keys("queued"),
            "the TUI's chip word draws the same"
        );
        assert!(!table(&[&a], "ready", None, "").rows[0].drag);
        assert!(!table(&[&a], "active", Some(summary()), "").rows[0].drag);
        assert!(!table(&[&a], "queued", Some(summary()), "stuck").rows[0].drag);
        let mut searched = summary();
        searched.q = "x".into();
        assert!(!table(&[&a], "queued", Some(searched), "").rows[0].drag);
    }

    /// Each stuck word leaves the title room in the narrowest title column.
    #[test]
    fn a_stuck_word_leaves_room_for_the_title() {
        use crate::queue::Stuck;
        for w in [
            Stuck::Stalled,
            Stuck::NoSession,
            Stuck::PrRed,
            Stuck::PrGreen,
        ] {
            let left = TITLE - format!("{}: ", w.word()).len();
            assert!(left >= 8, "{}: {left}", w.word());
        }
    }

    /// A stuck row's title is amber, its word first and why after; urgent is amber; a missing fact is a dash.
    #[test]
    fn cells_carry_their_tones() {
        let mut r = row("a", "running");
        r.stuck = Some("stuck".into());
        r.stuck_why = Some(Shown::note("STALLED 42m idle: PR #7 CI red"));
        let t = table(&[&r], "running", None, "");
        let title = &t.rows[0].cells[0];
        assert_eq!(title.tone, Tone::Warn);
        assert!(title.value.starts_with("stuck: "), "{}", title.value);
        let more: Vec<_> = title.more.iter().map(|m| (m.text.full(), m.tone)).collect();
        assert_eq!(more, [("STALLED 42m idle: PR #7 CI red", Tone::Dim)]);
        let pr = t.cols.iter().position(|c| c.key == "pr").unwrap();
        assert_eq!(t.rows[0].cells[pr].value, "-");
        let held = table(&[&r], "held", None, "");
        assert_eq!(held.rows[0].cells[2].tone, Tone::Warn, "urgent");
        assert_eq!(held.cols[4].name, "waited");
    }
}
