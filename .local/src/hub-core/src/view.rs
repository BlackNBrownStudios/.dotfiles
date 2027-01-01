//! A page described once: sections of lines, tiles, switches, tables, charts and folds. Each hub
//! draws a description with its one drawer (hub-tui `pagedraw.rs`, agent-web `page.js`, and
//! `markdown` for a file such as the briefing's), so a figure, a word or a column is written here
//! and nowhere else. Costs is the first page built on it (`costs::page`).

use chrono::{Local, TimeZone};
use serde::Serialize;

use crate::display::Shown;
use crate::table::Summary;

pub mod markdown;

/// One section of a page: its layout id (`layout.rs`), its head, and what is under it.
#[derive(Serialize, Debug, Default)]
pub struct Section {
    pub id: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<Head>,
    pub parts: Vec<Part>,
}

/// A section's heading: its name, the row count its table holds, its verdict's colour, the one
/// line that says how it stands (beside the name in the terminal, first under it on the web), and
/// its fold when it has one.
#[derive(Serialize, Debug)]
pub struct Head {
    pub name: Shown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<String>,
    pub tone: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<Shown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold: Option<Fold>,
}

impl Head {
    /// A head with its name, tone and line (an empty line is none), uncounted and with no fold.
    pub fn new(name: &str, tone: Tone, says: Option<&str>) -> Head {
        Head {
            name: Shown::title(name),
            count: None,
            tone,
            says: says.filter(|s| !s.is_empty()).map(Shown::note_kept),
            fold: None,
        }
    }
}

/// A fold's key (the web keeps its state under it), the terminal key that opens or shuts it (a
/// fold with none draws open there), and whether a phone starts it shut.
#[derive(Serialize, Debug, Clone, Copy, Default)]
pub struct Fold {
    pub key: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<char>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub phone_shut: bool,
}

impl Fold {
    pub fn web(key: &'static str) -> Fold {
        Fold {
            key,
            ..Fold::default()
        }
    }

    pub fn keyed(key: &'static str, hotkey: char) -> Fold {
        Fold {
            key,
            hotkey: Some(hotkey),
            phone_shut: false,
        }
    }
}

/// The chart hues, by slot; a row past them, or an Other row, takes `OTHER`.
pub const SLOTS: [&str; 4] = ["c1", "c2", "c3", "c4"];
pub const OTHER: &str = "c-other";

/// A colour by what it means: plain, muted, a label, or a verdict.
#[derive(Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Plain,
    Dim,
    Head,
    Ok,
    Warn,
    Bad,
}

impl Tone {
    /// A level word as the readers write it (`ok`, `warn`, `bad`; anything else is plain).
    pub fn of(level: &str) -> Tone {
        match level {
            "bad" => Tone::Bad,
            "warn" => Tone::Warn,
            "ok" => Tone::Ok,
            _ => Tone::Plain,
        }
    }

    /// A reader's level as the terminal hues it: ok is plain, neutral muted.
    pub fn level(l: crate::vocab::Level) -> Tone {
        match l {
            crate::vocab::Level::Bad => Tone::Bad,
            crate::vocab::Level::Warn => Tone::Warn,
            crate::vocab::Level::Neutral => Tone::Dim,
            crate::vocab::Level::Ok => Tone::Plain,
        }
    }

    /// A verdict's tone: ok is green, where a plain figure's ok (`level`) is not.
    pub fn verdict(l: crate::vocab::Level) -> Tone {
        match l {
            crate::vocab::Level::Ok => Tone::Ok,
            l => Tone::level(l),
        }
    }

    /// Warn when `on`, else `or`.
    pub fn warn_if(on: bool, or: Tone) -> Tone {
        if on {
            Tone::Warn
        } else {
            or
        }
    }
}

/// One piece of a section.
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Part {
    /// One line of runs, a space apart.
    Line {
        runs: Vec<Run>,
    },
    Tiles {
        tiles: Vec<Tile>,
    },
    Switch(Switch),
    Table(Box<Table>),
    Chart(Chart),
    /// A fold inside a section.
    Fold {
        fold: Fold,
        name: Shown,
        parts: Vec<Part>,
    },
    /// A label and its words: the terminal wraps the words under a column of labels, the web
    /// draws a label-value line.
    Field {
        label: &'static str,
        runs: Vec<Run>,
    },
    /// The terminal's keys for the section; the web clicks instead.
    Keys {
        keys: &'static str,
    },
    /// A control the web tab wires itself; the terminal has keys and draws none.
    Ctl(Ctl),
    /// What each mark of a swimlane means: the terminal draws its character, the web its hue.
    Legend {
        marks: &'static [Mark],
    },
    Lanes(Box<Lanes>),
    /// A dialog the page's head opens: fields posting one action-table row. The web draws it;
    /// the terminal has keys and draws none.
    Form(Box<Form>),
    /// Text kept as its author wrote it, line breaks and spacing too (a runner's prompt files):
    /// the web draws it preformatted, the terminal wraps each line to the pane.
    Pre {
        text: String,
    },
}

/// A dialog and the action-table row (`action`) its fields are the params of, so the row checks
/// what the form takes. Its fields sit in `rows`, a row of them a line, each drawn only while the
/// field it `shows` on holds that value; `notes` are the words under them.
#[derive(Serialize, Debug)]
pub struct Form {
    pub id: &'static str,
    pub name: &'static str,
    pub submit: &'static str,
    /// What the line under the head starts with once it queued: `Queued`.
    pub done: &'static str,
    pub action: &'static str,
    pub rows: Vec<Vec<Input>>,
    pub notes: Vec<Note>,
}

/// One field: its param's key, its label and what it takes. `focus` marks the one the dialog
/// opens on when it shows.
#[derive(Serialize, Debug)]
pub struct Input {
    pub key: &'static str,
    pub label: &'static str,
    pub entry: Entry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows: Option<Shows>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub focus: bool,
}

/// What a field takes: one of a list (the first is the start), a line (with the values it offers),
/// a time of day, or any of a list, sent as its picks a space apart.
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    Pick { opts: Vec<Choice> },
    Text { ph: &'static str, list: Vec<String> },
    Time,
    Checks { opts: Vec<&'static str> },
}

#[derive(Serialize, Debug)]
pub struct Choice {
    pub value: &'static str,
    pub name: &'static str,
}

impl Choice {
    pub fn new(value: &'static str, name: &'static str) -> Choice {
        Choice { value, name }
    }
}

/// A field (or note) drawn only while the form's field `key` holds `is`.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shows {
    pub key: &'static str,
    pub is: &'static str,
}

impl Shows {
    pub fn new(key: &'static str, is: &'static str) -> Shows {
        Shows { key, is }
    }
}

/// A line of words under a form's fields.
#[derive(Serialize, Debug)]
pub struct Note {
    pub text: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows: Option<Shows>,
}

impl Note {
    pub fn always(text: &'static str) -> Note {
        Note { text, shows: None }
    }

    pub fn when(shows: Shows, text: &'static str) -> Note {
        Note {
            text,
            shows: Some(shows),
        }
    }
}

/// A key a swimlane segment carries, as each hub draws it: its words in a legend, its web hue,
/// and its terminal character and tone.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub key: &'static str,
    pub name: &'static str,
    pub hue: &'static str,
    pub ch: char,
    pub tone: Tone,
}

/// Swimlanes over `[t0, t1]` (unix seconds) under their name and lane count, each segment in its
/// key's mark; the terminal words the axis's ends `from` and `to` (the web ticks it itself), and
/// `empty` says why there is no lane.
#[derive(Serialize, Debug)]
pub struct Lanes {
    pub name: Shown,
    pub t0: i64,
    pub t1: i64,
    pub from: String,
    pub to: String,
    pub marks: &'static [Mark],
    pub lanes: Vec<crate::lanes::Lane>,
    pub empty: Shown,
}

/// Where a tab's own button or form goes: its kind (the web tab's `VIEW_CTL` entry) and what it
/// acts on.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Ctl {
    pub ctl: &'static str,
    pub target: String,
    /// The PR a form is filled with (a watch's Resolve).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// How many things the control acts on (Resend now's waiting pages).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// A watch's pause and quarantine, which pick its buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<WatchHold>,
    /// The board row a backlog row's verbs write (Start, Sooner, Later, Priority, Drop).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board: Option<BoardAt>,
    /// Drawn before the cell's value: a row's tick box, so the boxes line up.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lead: bool,
    /// The inbox line's triage verbs, worded and enabled by its shared description.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub intake: Vec<IntakeVerb>,
    /// A flag's switch: the value a click commits, and whether it asks first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip: Option<Flip>,
    /// A pick's choices, worded, the one in force `on` (a project's focus).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opts: Vec<Opt>,
    /// The web draws it in place of the cell's value: a setting's editor, which shows the value.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sole: bool,
}

/// A triage control; the hubs supply its form and action-table execution.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct IntakeVerb {
    pub key: &'static str,
    pub label: &'static str,
    /// Why it cannot run now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off: Option<Shown>,
}

/// A flag switch's value to commit (`to`), and whether the flag guards auth or compliance, so the
/// click asks to be confirmed (`app_flags::Item::confirm`).
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flip {
    pub to: bool,
    pub confirm: bool,
}

/// A board row as a board write finds it (profile, project, owner and its line), with the id a
/// pending button is keyed by, its priority, and whether its `#at/` gate holds it from Start.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct BoardAt {
    pub profile: String,
    pub project: String,
    pub owner: String,
    pub raw: String,
    pub id: String,
    pub priority: String,
    pub held: bool,
}

/// What a watch holds now: paused, quarantined, and whether it may be quarantined.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchHold {
    #[serde(skip_serializing_if = "is_default")]
    pub paused: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub held: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub can: bool,
}

impl Ctl {
    pub fn new(ctl: &'static str, target: &str) -> Ctl {
        Ctl {
            ctl,
            target: target.to_string(),
            pr: None,
            count: None,
            hold: None,
            board: None,
            lead: false,
            intake: vec![],
            flip: None,
            opts: vec![],
            sole: false,
        }
    }
}

impl Part {
    /// A table part (boxed: a table is far larger than the other parts).
    pub fn table(t: Table) -> Part {
        Part::Table(Box::new(t))
    }

    /// A line of one run.
    pub fn line(text: &str, tone: Tone) -> Part {
        Part::Line {
            runs: vec![Run::new(text, tone)],
        }
    }

    /// A label and its words: `label` muted, `text` in `tone`.
    pub fn labelled(label: &str, text: &str, tone: Tone) -> Part {
        Part::Line {
            runs: vec![Run::new(label, Tone::Dim), Run::new(text, tone)],
        }
    }

    /// Each text as a line of its own, all in one tone.
    pub fn lines<'a>(texts: impl IntoIterator<Item = &'a str>, tone: Tone) -> Vec<Part> {
        texts
            .into_iter()
            .filter(|t| !t.is_empty())
            .map(|t| Part::line(t, tone))
            .collect()
    }
}

/// Words in one tone, a link when `href` is set; a drawer puts a space between two runs.
#[derive(Serialize, Debug)]
pub struct Run {
    pub text: Shown,
    pub tone: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

impl Run {
    pub fn new(text: &str, tone: Tone) -> Run {
        Run {
            text: Shown::note_kept(text),
            tone,
            href: None,
        }
    }

    pub fn link(text: &str, href: String) -> Run {
        Run {
            href: Some(href),
            ..Run::new(text, Tone::Plain)
        }
    }
}

/// A KPI tile: its label, its figure, its hue (`c1`..`c4`, `c-other`) and the runs under it. A
/// verdict `tone` (ok, warn, bad) hues the figure in place of `hue`; `href` is the page that
/// explains it, which the web's tile opens.
#[derive(Serialize, Debug, Default)]
pub struct Tile {
    pub label: Shown,
    pub value: Shown,
    pub hue: &'static str,
    #[serde(skip_serializing_if = "Tile::unjudged")]
    pub tone: Tone,
    pub sub: Vec<Run>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

impl Tile {
    /// A system's state: its name, its state word in its hue, why under it (none when empty), and
    /// the page that explains it. No data is grey, never green.
    pub fn state(name: &str, l: crate::home::Level, why: &str, href: Option<String>) -> Tile {
        Tile {
            label: Shown::name(name),
            value: Shown::name(&l.word().to_lowercase()),
            hue: "c-other",
            tone: Tone::verdict(l.into()),
            sub: (!why.is_empty())
                .then(|| Run::new(why, Tone::Dim))
                .into_iter()
                .collect(),
            href,
        }
    }

    /// A figure: its name, its value in the verdict's tone, and a plain note under it.
    pub fn figure(label: &str, value: &str, tone: Tone) -> Tile {
        Tile {
            label: Shown::name(label),
            value: Shown::note_kept(value),
            hue: "c-other",
            tone,
            ..Tile::default()
        }
    }

    /// The same, with a note under the value.
    pub fn noted(self, note: &str) -> Tile {
        Tile {
            sub: vec![Run::new(note, Tone::Dim)],
            ..self
        }
    }

    fn unjudged(t: &Tone) -> bool {
        !matches!(t, Tone::Ok | Tone::Warn | Tone::Bad)
    }
}

/// A row of choices, each a value of one view key; `hotkey` steps it in the terminal.
#[derive(Serialize, Debug)]
pub struct Switch {
    pub label: &'static str,
    pub key: &'static str,
    pub opts: Vec<Opt>,
    pub hotkey: &'static str,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Opt {
    pub pick: String,
    pub name: Shown,
    pub on: bool,
}

impl Opt {
    /// A choice: the value it sets, its name, whether it is the one in force.
    pub fn new(pick: &str, name: &str, on: bool) -> Opt {
        Opt {
            pick: pick.into(),
            name: Shown::name(name),
            on,
        }
    }
}

/// A table: its view keys' prefix and element id on the web (`pre` "" is the tab's own table),
/// the search box's hint, its own head when a section holds more than one table (its state chips
/// beside it), the view (sort, search, pager; None is a plain list), its columns and rows, and
/// what shows with no row and under the rows.
#[derive(Serialize, Debug, Default)]
pub struct Table {
    pub pre: &'static str,
    pub id: &'static str,
    pub hint: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<Head>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<Summary>,
    pub cols: Vec<Col>,
    pub rows: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<Shown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<Shown>,
}

/// A column: its key, its header words, a figure (right-aligned), its width cap at 80 columns
/// (0: none) and the cap it grows to by half of each column a wider terminal adds (0: fixed),
/// the least width it keeps when it takes the room the others leave (0: it does not), and when it
/// drops as the terminal narrows (lower stays longer; 0 never drops). The web wraps a column that
/// takes the room left, so it is sent; the widths are the terminal's alone. A named column is
/// worded with its header on a phone card ("failed 2"), where a bare count would not say what it
/// counts.
#[derive(Serialize, Debug, Clone, Copy, Default)]
pub struct Col {
    pub key: &'static str,
    pub name: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub num: bool,
    #[serde(skip)]
    pub cap: usize,
    #[serde(skip)]
    pub grow: usize,
    #[serde(skip_serializing_if = "is_default")]
    pub flex: usize,
    #[serde(skip)]
    pub drop: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    /// A state word: the web draws it as ui.md rule 4's soft pill, the terminal as its toned word.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pill: bool,
    /// A table with no view's title column: the web stamps its rows as phone cards under it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lead: bool,
    /// A wrapping cell the web cuts at two lines, whole on hover; the terminal caps it (`cap`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clamp: bool,
    /// How a phone card draws the column (`lead`, `status`, `glance`; empty waits for a tap), from the table's one
    /// `PhoneTable` (`PhoneTable::roled`), so the web's card renderer reads it as it does a Summary column's `role`.
    #[serde(skip_serializing_if = "is_default")]
    pub role: &'static str,
}

impl Col {
    pub fn new(key: &'static str, name: &'static str, num: bool, drop: u8) -> Col {
        Col {
            key,
            name,
            num,
            drop,
            ..Col::default()
        }
    }

    pub fn capped(self, cap: usize) -> Col {
        Col { cap, ..self }
    }

    /// Capped at `cap` on 80 columns, growing to `grow` on a wider terminal.
    pub fn grows(self, cap: usize, grow: usize) -> Col {
        Col { cap, grow, ..self }
    }

    /// Worded with its header on a phone card.
    pub fn named(self) -> Col {
        Col {
            named: true,
            ..self
        }
    }

    /// A state word, drawn as a pill on the web.
    pub fn pill(self) -> Col {
        Col { pill: true, ..self }
    }

    /// The title of a table with no view (a view's summary names its own).
    pub fn lead(self) -> Col {
        Col { lead: true, ..self }
    }

    /// Clamped to two lines on the web.
    pub fn clamp(self) -> Col {
        Col {
            clamp: true,
            ..self
        }
    }

    /// Takes the room the other columns leave, never under `least`.
    pub fn flex(self, least: usize) -> Col {
        Col {
            flex: least,
            ..self
        }
    }

    /// Wraps, cut at two lines on the web, never under `least`.
    pub fn clamped(self, least: usize) -> Col {
        self.flex(least).clamp()
    }
}

/// What a row is: a plain row, a total over the rows, a heading of the rows under it, or the one
/// picked.
#[derive(Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Plain,
    Total,
    Sel,
}

#[derive(Serialize, Debug, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    #[serde(skip_serializing_if = "is_default")]
    pub kind: Kind,
    /// What a click on it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub go: Option<Go>,
    /// How deep a part row sits under the row it opens from.
    #[serde(skip_serializing_if = "is_default")]
    pub depth: usize,
    /// Whether it opens rows under it: Some(open) for one that does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opens: Option<bool>,
    /// The record it stands for (a queue item's slug), which the tab's own click and keys act on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// It moves in the table's drag order, between the other rows that do.
    #[serde(skip_serializing_if = "is_default")]
    pub drag: bool,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl Row {
    pub fn of(cells: Vec<Cell>) -> Row {
        Row {
            cells,
            ..Row::default()
        }
    }

    /// Plain cells from printed figures.
    pub fn plain<S: AsRef<str>>(cells: impl IntoIterator<Item = S>) -> Row {
        Row::of(cells.into_iter().map(|c| Cell::new(c.as_ref())).collect())
    }

    pub fn kind(self, kind: Kind) -> Row {
        Row { kind, ..self }
    }
}

/// A click: set the view key `key` to `pick`. `Flip` clears it when it already holds `pick`,
/// `Join` adds `pick` to or takes it from its comma list.
#[derive(Serialize, Debug, Clone)]
pub struct Go {
    pub key: &'static str,
    pub pick: String,
    pub how: How,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum How {
    Set,
    Flip,
    Join,
}

/// One cell: its printed figure, its tone, its words on hover, a meter drawn before it, the page
/// its figure links to, the runs after it, and a control the web wires after those.
#[derive(Serialize, Debug, Default)]
pub struct Cell {
    #[serde(rename = "v")]
    pub value: String,
    #[serde(skip_serializing_if = "is_default")]
    pub tone: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<Shown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter: Option<Meter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Run>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ctl: Option<Ctl>,
}

impl Cell {
    pub fn new(v: &str) -> Cell {
        Cell {
            value: v.to_string(),
            ..Cell::default()
        }
    }

    pub fn tone(v: &str, tone: Tone) -> Cell {
        Cell {
            tone,
            ..Cell::new(v)
        }
    }
}

/// A bar: the share filled, a tick at a second share, and its hue (None: the theme's).
#[derive(Serialize, Debug, Clone, Copy, Default)]
pub struct Meter {
    pub frac: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hue: Option<&'static str>,
}

/// Columns over days, each bar its parts stacked (`segs`): a click on one sets the view key `go`
/// to its key and scrolls to the section `seek`. `sel` is the bar picked, `every` how many bars
/// share one label on the web, `unit` what the axis figure counts, `phone` how many of the newest
/// bars a phone keeps (0 for all). A terminal too narrow for every bar keeps the newest. With
/// `numbers` the terminal prints that grid and draws no bars; the web always draws the bars.
#[derive(Serialize, Debug)]
pub struct Chart {
    pub id: String,
    pub go: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seek: Option<&'static str>,
    pub name: Shown,
    pub height: u16,
    pub sel: String,
    pub every: usize,
    pub bars: Vec<Bar>,
    pub legend: Vec<Swatch>,
    #[serde(skip_serializing_if = "is_default")]
    pub unit: Unit,
    #[serde(skip_serializing_if = "is_default")]
    pub phone: usize,
    #[serde(skip)]
    pub numbers: Option<crate::boards::HourGrid>,
}

/// What a chart's figures count, as its axis prints them; `None` prints no axis figure.
#[derive(Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    #[default]
    Usd,
    Ms,
    Count,
    Hours,
    None,
}

#[derive(Serialize, Debug)]
pub struct Bar {
    pub key: String,
    pub bar_label: String,
    pub tip: Shown,
    /// No figure that day: a gap, never $0.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub none: bool,
    pub segs: Vec<Seg>,
    /// A bar whose colour is a verdict (a day of checks): the terminal draws it in this tone with a
    /// mark that reads without colour (`x` warn or bad, `.` dim), the web in its segs' hue.
    #[serde(skip_serializing_if = "is_default")]
    pub tone: Tone,
}

#[derive(Serialize, Debug, Clone, Copy)]
pub struct Seg {
    pub v: f64,
    pub hue: &'static str,
}

#[derive(Serialize, Debug)]
pub struct Swatch {
    pub name: Shown,
    pub hue: &'static str,
}

/// A unix time as the local clock: HH:MM today, else MM-DD HH:MM.
pub fn clock(ts: i64, now: i64) -> String {
    let (Some(t), Some(n)) = (
        Local.timestamp_opt(ts, 0).single(),
        Local.timestamp_opt(now, 0).single(),
    ) else {
        return "-".into();
    };
    if t.date_naive() == n.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%m-%d %H:%M").to_string()
    }
}

#[cfg(test)]
mod sentence_tests;
