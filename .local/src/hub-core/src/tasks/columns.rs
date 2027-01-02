//! How a board row draws as a table row: its columns, chips, sort keys and tones.

use agent_core::board_count::{
    GROUPS, NEXT, OFF_BOARD, PLANNED, SCHEDULED, STARTED, STUCK, UNSORTED,
};

use crate::display::Shown;
use crate::table::{Sum, Val};

use super::needs::ON_YOU;
use super::{Row, OPEN_ROWS, OWNERS, TREE};

/// The rows table on both surfaces: agent-web's Projects rows and the hub's. `profile` and `tag`
/// are query keys, not drawn; `tag:` takes any of a row's tags.
/// Log's Work table: the columns of `Row` a finished task is drawn with, and its phone card. Its outcome is its
/// state (every row's `state` is done), and a list across projects tells its rows apart by project and time.
pub const WORK: crate::table::PhoneTable = crate::table::PhoneTable {
    columns: &[
        "type", "title", "project", "pr", "status", "plan", "cost", "finished",
    ],
    lead: "title",
    glance: &["status", "project", "finished"],
    status: "status",
};

impl crate::table::Row for Row {
    const COLUMNS: &'static [&'static str] = &[
        "section", "type", "area", "title", "epic", "priority", "state", "when", "project",
        "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag", "rows",
        "stage", "source", "worker", "account", "order", "in", "run", "hold", "pr", "ci", "stuck",
        "status", "start", "why", "blocked", "closed", "answer", "plan", "cost", "finished",
        "lands",
    ];
    // The human's open tasks (the view Board opens on); every open agent task, then the groups
    // that add up to it; Home's Needs you list; the epics and each project's tree; what closed.
    const STATES: &'static [&'static str] = &[
        "mine", OPEN_ROWS, NEXT, PLANNED, SCHEDULED, STUCK, UNSORTED, STARTED, ON_YOU, "epics",
        TREE, "done", OFF_BOARD,
    ];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("mine", "your open tasks"),
        (
            OPEN_ROWS,
            "every agent task nobody has started: the following open groups add up to it",
        ),
        (
            NEXT,
            "nothing is in its way: it starts when a machine has room",
        ),
        (
            PLANNED,
            "it is behind other agent work or something you give, and starts when that clears",
        ),
        (SCHEDULED, "it starts by itself on that day"),
        (STUCK, "nothing will move it until an agent repairs it"),
        (UNSORTED, "filed since dispatch last looked"),
        (STARTED, "a session is on it, or its PR is open"),
        (ON_YOU, "what waits on you: Home's Needs you, row for row"),
        ("epics", "the open epics, each with its open and done tasks"),
        (
            TREE,
            "every open task, yours and the agents', under its epic",
        ),
        ("done", "closed tasks, newest first"),
        (
            OFF_BOARD,
            "its project is off or a draft: not on the board, back when the project is on",
        ),
    ];
    const FACETS: &'static [&'static str] = &[
        "section", "type", "area", "epic", "project", "owner", "priority", "state", "stage",
        "source",
    ];
    const KEY: &'static [&'static str] = &["id"];
    const SUMS: &'static [(&'static str, Sum)] = &[("run", Sum::Mins), ("cost", Sum::Usd)];
    const CHIP_ORDER: &'static [(&'static str, &'static str)] = &[(TREE, "tree")];
    // A row link (`links::Kind::Row`, `id:=<id>`) opens the row on the default chip, open epic or not.
    const PIN: &'static str = "id";
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["epic", "priority", "state"];
    const STATUS: &'static str = "state";

    /// A row has an id only when its project has a code: without one it is its line in its sheet.
    fn pick_key(&self) -> String {
        // A need can hold the id of the board row it is about, so its own key tells the two apart.
        if let Some(n) = &self.need {
            return n.key.clone();
        }
        match self.wire.id.as_deref() {
            Some(id) if !id.is_empty() => id.to_string(),
            _ if self.wire.raw.is_empty() => self.queue_item.clone().unwrap_or_default(),
            _ => format!("{}\n{}", self.wire.sheet, self.wire.raw),
        }
    }
    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        let some = |s: Option<&str>| s.map_or(Val::None, text);
        match col {
            "section" => some(self.wire.section.as_deref()),
            "priority" => text(&self.wire.priority),
            "project" => some(self.wire.project.as_deref()),
            "owner" => text(self.who()),
            "state" => text(self.state_word()),
            // An `id:=` link names a task, so a need that stands for one never answers it twice.
            "id" if self.need.is_some() => Val::None,
            "id" => some(self.wire.id.as_deref()),
            "version" => some(self.wire.version.as_deref()),
            "size" => some(self.wire.size.as_deref()),
            "tier" => self.wire.tier.map_or(Val::None, |t| Val::Num(f64::from(t))),
            "since" => some(self.wire.since.as_deref()),
            "when" => Val::word(&self.when()),
            "text" => text(&self.wire.text),
            "title" => text(self.title.full()),
            "type" => some(self.wire.r#type.as_deref()),
            "area" => some(self.wire.area.as_deref()),
            "epic" => some(self.epic.as_deref()),
            "profile" => text(&self.wire.profile),
            "tag" if self.wire.tags.is_empty() => Val::None,
            "tag" => Val::Text(self.wire.tags.join(" ")),
            "rows" => self.children.map_or(Val::None, |c| Val::Text(c.words())),
            "stage" if self.stage.is_empty() => Val::None,
            "stage" => text(&self.stage),
            "source" => some(self.source.as_deref()),
            "worker" => some(self.worker.as_deref()),
            "account" => some(self.account.as_deref()),
            "order" => self.order.map_or(Val::None, |n| Val::Num(n as f64)),
            "in" => self.r#in.map_or(Val::None, |m| Val::Num(m as f64)),
            "run" => self.run.map_or(Val::None, |m| Val::Num(m as f64)),
            "hold" => some(self.hold.as_ref().map(Shown::full)),
            "pr" => some(self.pr.as_deref()),
            "ci" => some(self.ci.as_deref()),
            "stuck" => some(self.stuck.as_deref()),
            "status" => some(self.status.as_deref()),
            "start" => some(self.start.as_ref().map(Shown::full)),
            "why" => some(self.why.as_ref().map(Shown::full)),
            "blocked" if self.blocked.is_empty() => Val::None,
            "blocked" => Val::Text(Shown::joined(&self.blocked, ", ")),
            "closed" => some(self.wire.closed.as_deref()),
            "answer" => some(self.answer.as_ref().map(Shown::full)),
            "plan" => some(self.plan.as_deref()),
            "cost" => self.cost.map_or(Val::None, Val::Num),
            "finished" => some(self.done_at().or_else(|| self.pr_opened())),
            "lands" => some(self.lands.as_deref()),
            _ => Val::None,
        }
    }

    /// `mine`, the view Board opens on: the open tasks the human owns. Every chip but `epics` and
    /// `tree` lists tasks: an epic is a deliverable, listed on its own chip with what hangs under
    /// it. A held row is not work that can start, so it lists on `tree`. An `id:=` term still finds
    /// any row, epic, held or agent's, on this chip (`PIN`).
    fn in_default(&self) -> bool {
        if self.need.is_some() {
            return false;
        }
        // A row `join::all` built is on the Tasks tab, whose default is every task at every stage: only
        // an epic, a deliverable with its own chip, stays off it.
        if !self.stage.is_empty() {
            return !self.is_epic();
        }
        self.who() == OWNERS[0] && self.wire.state != "done" && !self.is_epic() && !self.held()
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            // A need's row is on this chip alone, so no count of tasks can take it in.
            ON_YOU => self.need.is_some(),
            _ if self.need.is_some() => false,
            OPEN_ROWS => self.unstarted(),
            "epics" => self.is_epic(),
            // Every open row, epics and held ones too, in `tree` order: epic, story, subtask.
            TREE => self.wire.state != "done",
            // Every closed row, by day then project (`Feed::board_rows`), with its PR in WHEN.
            "done" => self.wire.state == "done",
            group => self.in_group() == Some(group),
        }
    }

    /// The groups are dispatch's: with its record unread only a row its sheet marks `doing` has one,
    /// and a 0 on the others would say the board is clear. Rows alone cannot say Home was
    /// read, so its `human` chip at 0 is `needs::Listed::chips`'s to add.
    fn counted(rows: &[&Self], chip: &str) -> bool {
        if chip == ON_YOU {
            return rows.iter().any(|r| r.need.is_some());
        }
        // A queue item with no row, or an inbox line, is on no sheet and in no group.
        !GROUPS.contains(&chip)
            || !(rows.iter())
                .any(|r| !r.wire.sheet.is_empty() && r.on_agent_board() && r.wire.group.is_none())
    }

    /// A bare word searches where the row lives, its whole line, so `#tag` still finds it, its
    /// title and tags (a queue item's own, which no line holds), and the slug of the item working
    /// it, so a slug names its item at any stage.
    fn text(&self) -> String {
        let project = self.wire.project.as_deref().unwrap_or_default();
        let line = if self.wire.raw.is_empty() {
            &self.wire.text
        } else {
            &self.wire.raw
        };
        let slug = self.queue_item.as_deref().unwrap_or_default();
        let (title, tags) = (self.title.full(), self.wire.tags.join(" "));
        format!(
            "{}/{project}\n{line}\n{title}\n{tags}\n{slug}",
            self.wire.profile
        )
        .to_lowercase()
    }

    /// The id cell opens the task's page (a need's, where it is answered), the epic cell the epic's; an
    /// epic's rows cell opens the rows under it, and WHEN the ask the row waits on.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        match col {
            "id" if self.need.is_some() => self.need.as_ref().map(|n| n.link.clone()),
            "when" => self.asks().next().map(|id| Link::to(Kind::Ask, id)),
            "id" => self.task_key().map(|k| Link::to(Kind::Row, k)),
            "epic" => self.wire.parent.as_deref().map(|e| Link::to(Kind::Row, e)),
            "rows" => self
                .children
                .and(self.wire.id.as_deref())
                .map(|id| Link::to(Kind::Children, id)),
            _ => None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        if col == "tag" {
            return self.wire.tags.iter().cloned().map(Val::Text).collect();
        }
        vec![self.val(col)]
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            // The sheet's order: the section, then the feed's rank within it.
            "section" => {
                let (section, rank) = self.sheet_key();
                Val::Num(section as f64 * 1e15 + rank as f64)
            }
            "when" => self
                .forecast
                .as_deref()
                .or(self.wire.closed.as_deref())
                .map_or(Val::None, |d| Val::Text(d.to_string())),
            // Ascending sorts low first: the reverse of the priority rank, most urgent first. An
            // epic with no open row (`empty`) ranks as `low`, as the notes feed ranks it.
            "priority" => agent_core::priority::rank(&self.wire.priority)
                .or((self.wire.priority == "empty")
                    .then_some(agent_core::priority::words().len() - 1))
                .map_or(Val::None, |i| {
                    Val::Num((agent_core::priority::words().len() - 1 - i) as f64)
                }),
            // A sized row ranks by the weight the feed gives its size (notes-cli reads the tag),
            // so this keeps no size scale of its own; a row with no size ranks as none.
            "size" => self
                .wire
                .size
                .as_ref()
                .map_or(Val::None, |_| Val::Num(f64::from(self.wire.weight))),
            "version" => self
                .wire
                .version
                .as_deref()
                .map_or(Val::None, |v| Val::Text(release_order(v))),
            // Most open rows first under a descending sort, not the words' alphabet.
            "rows" => self.children.map_or(Val::None, |c| Val::Num(c.open as f64)),
            // The first (descending) click reads what starts next: the lowest place first.
            "order" => self.order.map_or(Val::None, |n| Val::Num(-(n as f64))),
            "tree" => Val::Text(self.tree.clone()),
            _ => self.val(col),
        }
    }

    fn tone(&self, chip: &str) -> Option<crate::vocab::Level> {
        matches!(chip, ON_YOU | STUCK).then_some(crate::vocab::Level::Warn)
    }
}

/// `v0.10.0` as text that sorts after `v0.9.0`; text that is no version stays itself. All text,
/// so the two kinds still compare in one total order.
pub(crate) fn release_order(v: &str) -> String {
    let parts = v.strip_prefix('v').map(|n| {
        n.split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
    });
    match parts {
        Some(Ok(n)) => n
            .iter()
            .map(|x| format!("{x:010}"))
            .collect::<Vec<_>>()
            .join("."),
        _ => v.to_string(),
    }
}
