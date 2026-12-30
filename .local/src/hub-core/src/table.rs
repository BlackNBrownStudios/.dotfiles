//! The one filter and sort model behind every data table on both surfaces (docs/dashboards.md
//! rule 7). A table's row type says what its columns and state chips are ([`Row`]); a [`View`]
//! holds what the human asked for: the query, the state chip, the sort column and its
//! direction. agent-web applies it on the server and sends the [`Summary`], so the page only
//! draws; the hub TUI applies it in place. Neither surface decides what a query means.
//!
//! The query: whitespace-separated terms, all of which must hold. `key:value` matches that
//! column, and the same key repeated means any of them (`source:unity source:k8s`). `-key:value`
//! excludes, `-word` excludes text. A bare word matches the row's text. Values match without
//! case, `key:value` by prefix (`key:=value` the whole value, for one record by its id) and a
//! word anywhere in the text; `key:"two words"` quotes. `key:*` is any value in that column (so
//! `-key:*` is none), the way a count line links to "every run tied to a release". A key
//! that is not one of the table's columns is read as a bare word, so `http://x` still searches.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::links::Link;
use crate::release_lists;

/// A row's value in one column: what `key:value` matches and what the sort orders.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Text(String),
    Num(f64),
    /// No value; such a row sorts last in either direction.
    None,
}

/// A reading that may be missing: a missing one sorts last (`Val::None`).
impl From<Option<f64>> for Val {
    fn from(v: Option<f64>) -> Self {
        v.map_or(Val::None, Val::Num)
    }
}

impl Val {
    /// A word as a cell where `-` is no value too: a column that draws `-` for nothing.
    pub fn dash(s: &str) -> Val {
        if s == "-" {
            Val::None
        } else {
            Val::word(s)
        }
    }

    /// A count or an epoch as a cell; none is no value.
    pub fn int(v: Option<i64>) -> Val {
        v.map_or(Val::None, |v| Val::Num(v as f64))
    }

    /// A word as a cell: a blank one is no value, so it sorts last and draws as `-`.
    pub fn word(s: &str) -> Val {
        if s.is_empty() {
            Val::None
        } else {
            Val::Text(s.to_string())
        }
    }

    /// A figure worded for show (`$1,234`, `~$80`, `+43%`) as the number it sorts by; `-` or
    /// any cell with no figure is no value.
    pub fn figure(s: &str) -> Val {
        let t = s.trim().trim_start_matches(['~', '$']);
        let (neg, t) = match t.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, t.strip_prefix('+').unwrap_or(t)),
        };
        let n: String = t
            .trim_start_matches('$')
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
            .filter(|c| *c != ',')
            .collect();
        n.parse::<f64>()
            .map_or(Val::None, |v| Val::Num(if neg { -v } else { v }))
    }

    /// The cell as a surface draws it: text as written, a whole number without its `.0`.
    pub fn shown(&self) -> Option<String> {
        match self {
            Val::Text(t) => Some(t.clone()),
            Val::Num(n) if n.fract() == 0.0 => Some(format!("{n:.0}")),
            Val::Num(n) => Some(n.to_string()),
            Val::None => None,
        }
    }

    /// The lower-case text a `key:value` term matches by prefix.
    fn text(&self) -> Option<String> {
        match self {
            Val::Text(t) => Some(t.to_lowercase()),
            Val::Num(n) => Some(n.to_string()),
            Val::None => None,
        }
    }

    /// `apply` lower-cases a text sort key once, so two texts compare as they are.
    fn cmp(&self, o: &Val) -> Ordering {
        match (self, o) {
            (Val::Num(a), Val::Num(b)) => a.total_cmp(b),
            (Val::Text(a), Val::Text(b)) => a.cmp(b),
            _ => self.text().cmp(&o.text()),
        }
    }
}

/// A row of a table this module filters and sorts.
pub trait Row {
    /// The column keys in display order. Each is what the query, the sort and the URL name.
    const COLUMNS: &'static [&'static str];
    /// The state chips; the first is the view a table opens on, and keeps the rows `in_default` does.
    const STATES: &'static [&'static str];
    /// The columns whose values the web offers as dropdowns, each value a `key:value` term.
    const FACETS: &'static [&'static str];
    /// A chip no row is under is left out, unless it is the one in force: for a table with
    /// more kinds than usually have a row.
    const HIDE_EMPTY: bool = false;
    /// The column whose exact term (`id:=ar-1`) names one record. The first chip keeps a row such
    /// a term names even when `in_default` leaves it out, so a link to any record finds it there.
    /// Empty pins nothing.
    const PIN: &'static str = "";
    /// The column a phone row leads with, full width and wrapping. Empty keeps the plain table.
    const LEAD: &'static str = "";
    /// The few columns a phone card shows under its title; the rest wait for a tap.
    const GLANCE: &'static [&'static str] = &[];
    /// The `GLANCE` column that says the row's state: a phone card draws it top right on every
    /// table, so the eye finds it in one place. Empty for a table whose rows have no state.
    const STATUS: &'static str = "";
    /// What a state word the rows show means, one `(word, meaning)` per state (`hub_core::vocab`):
    /// a line under the TUI chips, a tile's hover on the web (`Chip::means`). Empty draws none.
    const LEGEND: &'static [(&'static str, &'static str)] = &[];
    /// A state word whose hue on this table differs from `vocab::tone`'s, one `(word, level)` each,
    /// for a table whose rows carry no `tone` of their own.
    const TONES: &'static [(&'static str, crate::vocab::Level)] = &[];
    /// A chip that opens in a `rank` key's order, ascending, instead of the table's own: one
    /// `(chip, key)` each (Board's `tree`); the key need not be a column. A sort the human picks
    /// still wins.
    const CHIP_ORDER: &'static [(&'static str, &'static str)] = &[];

    fn val(&self, col: &str) -> Val;
    /// Whether the row is under the chip `state`, one of `STATES` past the first.
    fn in_state(&self, state: &str) -> bool;
    /// Whether `chip` can be counted over `rows`, the table's rows before any query: a chip whose
    /// source was not read is left out, never drawn as 0.
    fn counted(_rows: &[&Self], _chip: &str) -> bool
    where
        Self: Sized,
    {
        true
    }
    /// Whether the first chip, the view the table opens on, keeps the row: every row, unless the
    /// table opens on less (Queue's `active` leaves done out, one chip away).
    fn in_default(&self) -> bool {
        true
    }
    /// The row's state hue and the chip that names its state (`held`, `needs you`): that chip
    /// reads its rows' hue (`View::states`), and a chip that groups rows (all, a lane) its word's.
    /// None leaves every chip to `TONES` and `vocab::tone`.
    fn tone(&self) -> Option<(&str, crate::vocab::Level)> {
        None
    }
    /// What a bare word searches: every text column unless the table says otherwise.
    fn text(&self) -> String {
        Self::COLUMNS
            .iter()
            .filter_map(|c| match self.val(c) {
                Val::Text(t) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase()
    }
    /// What a `col:value` term tries, any of which will do: a column with many values at once
    /// (a row's tags) lists them here.
    fn vals(&self, col: &str) -> Vec<Val> {
        vec![self.val(col)]
    }
    /// What the sort orders `col` by, when that is not what it shows (`urgent` above `high`).
    fn rank(&self, col: &str) -> Val {
        self.val(col)
    }
    /// The record `col` names, which both surfaces open from that cell (`hub_core::links`).
    fn link(&self, _col: &str) -> Option<Link> {
        None
    }
    /// Links beside the columns', by their own name, for a row that points somewhere a cell does
    /// not (a collapsed job's `history`): served with `link`'s, so the surface builds no address.
    fn extra_links(&self) -> Vec<(&'static str, Link)> {
        Vec::new()
    }
}

/// A table over rows borrowed from a longer list: a surface narrows to its scope first (one
/// project's rows) and hands the references to the view.
impl<T: Row> Row for &T {
    const COLUMNS: &'static [&'static str] = T::COLUMNS;
    const STATES: &'static [&'static str] = T::STATES;
    const FACETS: &'static [&'static str] = T::FACETS;
    const HIDE_EMPTY: bool = T::HIDE_EMPTY;
    const PIN: &'static str = T::PIN;
    const LEAD: &'static str = T::LEAD;
    const GLANCE: &'static [&'static str] = T::GLANCE;
    const STATUS: &'static str = T::STATUS;
    const LEGEND: &'static [(&'static str, &'static str)] = T::LEGEND;
    const TONES: &'static [(&'static str, crate::vocab::Level)] = T::TONES;
    const CHIP_ORDER: &'static [(&'static str, &'static str)] = T::CHIP_ORDER;

    fn val(&self, col: &str) -> Val {
        (*self).val(col)
    }
    fn in_state(&self, state: &str) -> bool {
        (*self).in_state(state)
    }
    fn counted(rows: &[&Self], chip: &str) -> bool {
        T::counted(&rows.iter().map(|r| **r).collect::<Vec<_>>(), chip)
    }
    fn in_default(&self) -> bool {
        (*self).in_default()
    }
    fn tone(&self) -> Option<(&str, crate::vocab::Level)> {
        (*self).tone()
    }
    fn text(&self) -> String {
        (*self).text()
    }
    fn vals(&self, col: &str) -> Vec<Val> {
        (*self).vals(col)
    }
    fn rank(&self, col: &str) -> Val {
        (*self).rank(col)
    }
    fn link(&self, col: &str) -> Option<Link> {
        (*self).link(col)
    }
    fn extra_links(&self) -> Vec<(&'static str, Link)> {
        (*self).extra_links()
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    /// Biggest or newest first, what a header's first click gives.
    #[default]
    Desc,
    Asc,
}

/// What the human asked of one table. Blank `state` and `sort` are the first chip and the
/// table's own order. Built with [`View::new`], which drops a chip or column the table does
/// not have, so a stale link shows everything rather than nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub q: String,
    pub state: String,
    pub sort: String,
    pub dir: Dir,
}

/// The value a `key:` term takes to match any value of that column.
pub const ANY: &str = "*";

/// One term of a query, as typed (`raw`) and as read.
#[derive(Debug, Clone, PartialEq)]
struct Term {
    raw: String,
    neg: bool,
    /// A column of the table, or None for a bare word.
    key: Option<&'static str>,
    /// `key:=value`: the whole value, not a prefix of it.
    exact: bool,
    value: String,
}

/// The query split into terms; whitespace inside double quotes does not split.
fn tokens(q: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in q.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn terms<R: Row>(q: &str) -> Vec<Term> {
    tokens(q)
        .into_iter()
        .filter_map(|raw| {
            let body = raw.strip_prefix('-').filter(|b| !b.is_empty());
            let neg = body.is_some();
            let body = body.unwrap_or(&raw);
            let (key, value) = match body.split_once(':') {
                Some((k, v)) => match R::COLUMNS.iter().find(|c| c.eq_ignore_ascii_case(k)) {
                    Some(c) => (Some(*c), v),
                    None => (None, body),
                },
                None => (None, body),
            };
            let (exact, value) = match value.strip_prefix('=').filter(|_| key.is_some()) {
                Some(v) => (true, v),
                None => (false, value),
            };
            let value = value.trim_matches('"').to_lowercase();
            (!value.is_empty() && value != "-").then(|| Term {
                raw: raw.clone(),
                neg,
                key,
                exact,
                value,
            })
        })
        .collect()
}

/// `rest` (a query with no term on `key`) and `key` set to `value`.
fn joined(rest: &str, key: &str, value: &str) -> String {
    let t = term(key, value);
    if rest.is_empty() {
        t
    } else {
        format!("{rest} {t}")
    }
}

/// A term with this value for `key`, quoted when it holds whitespace.
fn term(key: &str, value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("{key}:\"{value}\"")
    } else {
        format!("{key}:{value}")
    }
}

impl Term {
    fn hits<R: Row>(&self, r: &R, text: &mut Option<String>) -> bool {
        match self.key {
            Some(k) => r.vals(k).iter().any(|v| {
                v.text().is_some_and(|t| {
                    if self.exact {
                        t == self.value
                    } else {
                        self.value == ANY || t.starts_with(&self.value)
                    }
                })
            }),
            None => text.get_or_insert_with(|| r.text()).contains(&self.value),
        }
    }
}

/// Whether the terms keep `r`: every bare word and exclusion holds, and each key has a value
/// that matches.
fn keeps<R: Row>(ts: &[Term], r: &R) -> bool {
    let mut text = None;
    ts.iter().all(|t| match t.key {
        Some(k) if !t.neg => ts
            .iter()
            .any(|u| !u.neg && u.key == Some(k) && u.hits(r, &mut text)),
        _ => t.hits(r, &mut text) != t.neg,
    })
}

/// Whether the chip `state` (empty for the first) lists `r`. The first also lists a row a positive
/// exact term on `R::PIN` names, so a link to one record finds it whatever chip it lives on.
fn on_chip<R: Row>(ts: &[Term], r: &R, state: &str) -> bool {
    if !state.is_empty() {
        return r.in_state(state);
    }
    r.in_default()
        || (!R::PIN.is_empty()
            && ts
                .iter()
                .any(|t| !t.neg && t.exact && t.key == Some(R::PIN) && t.hits(r, &mut None)))
}

/// A state chip and how many rows the query leaves under it, with its hue while it holds any
/// row (the worst `Row::tone` of the rows whose state it names, else `vocab::tone` of its word;
/// a chip at zero is plain) and what its word means when the table's legend defines it
/// (`Row::LEGEND`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Chip {
    /// The state word, the `state` a click on the chip sends back.
    #[serde(rename = "name")]
    pub state: Cow<'static, str>,
    pub n: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<crate::vocab::Level>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::note_kept_opt"
    )]
    pub means: Option<crate::display::Shown>,
}

/// The worst hue of the rows whose state `chip` names; None when no row names it.
fn rows_tone<R: Row>(rows: &[&&R], chip: &str) -> Option<crate::vocab::Level> {
    rows.iter()
        .filter_map(|r| r.tone())
        .filter(|(s, _)| s.eq_ignore_ascii_case(chip))
        .map(|(_, l)| l)
        .min()
}

/// A column header: whether it is the sort, and the sort a click on it gives.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Column {
    pub key: Cow<'static, str>,
    pub sort: Option<Dir>,
    pub next_sort: String,
    pub next_dir: Dir,
    /// How a phone card draws it: `lead`, `status`, `glance`, or empty for a column that waits for a tap.
    pub role: Cow<'static, str>,
}

/// One table's phone layout: what the render harness draws its fixtures with.
#[derive(Serialize, Debug)]
pub struct PhoneTable {
    pub columns: &'static [&'static str],
    pub lead: &'static str,
    pub glance: &'static [&'static str],
    pub status: &'static str,
}

impl Summary {
    /// The table a page draws from only some of its rows' columns: those columns, with that page's own phone roles.
    pub fn drawn_as(&mut self, t: &PhoneTable) {
        self.columns.retain(|c| t.columns.contains(&&*c.key));
        for c in &mut self.columns {
            c.role = Cow::Borrowed(role_of(&c.key, t.lead, t.status, t.glance));
        }
    }
}

/// How a phone card draws the column `key` of a table with this lead, state column and glance.
pub fn role_of(key: &str, lead: &str, status: &str, glance: &[&str]) -> &'static str {
    if key == lead {
        "lead"
    } else if key == status {
        "status"
    } else if glance.contains(&key) {
        "glance"
    } else {
        ""
    }
}

pub(crate) fn phone_table<R: Row>() -> PhoneTable {
    PhoneTable {
        columns: R::COLUMNS,
        lead: R::LEAD,
        glance: R::GLANCE,
        status: R::STATUS,
    }
}

/// The Costs tab's tables: its section tables, then each cut of the main one, whose first column leads.
fn cost_tables() -> impl Iterator<Item = PhoneTable> {
    let sections = [
        phone_table::<crate::burn::Account>(),
        phone_table::<crate::budget::Bill>(),
        phone_table::<crate::spend_history::Period>(),
        phone_table::<crate::spend_history::Tot>(),
        phone_table::<crate::tokens::Share>(),
        phone_table::<crate::tokens::LfTool>(),
    ];
    let cuts = crate::costs::CUTS.iter().map(|cut| {
        let columns = crate::costs::columns(cut);
        PhoneTable {
            columns,
            lead: columns[0],
            glance: crate::costs::CUT_GLANCE,
            status: "",
        }
    });
    sections.into_iter().chain(cuts)
}

/// Every table that names a phone layout, each Costs cut being one of its own.
pub fn phone_tables() -> Vec<PhoneTable> {
    row_tables()
        .into_iter()
        .chain(fleet_tables())
        .chain(release_lists::phone_tables())
        .chain(crate::project_lists::phone_tables())
        .chain(cost_tables())
        .collect()
}

/// The fleet's tables: Runners, a runner page's lists (an intake runner's intake steps included) and the judges' verdicts.
fn fleet_tables() -> [PhoneTable; 9] {
    use crate::fleet::{runner::Watch, who::Who, AskVerdict, Call, Cell, Outcome, Score, Verdict};
    [
        phone_table::<Watch>(),
        phone_table::<Who>(),
        phone_table::<AskVerdict>(),
        phone_table::<Verdict>(),
        phone_table::<Outcome>(),
        phone_table::<Call>(),
        phone_table::<Score>(),
        phone_table::<Cell>(),
        phone_table::<crate::outbox::Step>(),
    ]
}

/// The phone layout of every `Row` table.
fn row_tables() -> Vec<PhoneTable> {
    let mut all = vec![
        phone_table::<crate::home::Need>(),
        phone_table::<crate::proposals::Proposal>(),
        phone_table::<crate::proposals::StreamRow>(),
        phone_table::<crate::boards::Ask>(),
        phone_table::<crate::queue::QueueRow<'static>>(),
        phone_table::<crate::tasks::Row>(),
        crate::tasks::WORK,
        phone_table::<crate::tasks::SprintRow>(),
        phone_table::<crate::project_sprints::Past>(),
        phone_table::<crate::project_sprints::LastScore>(),
        phone_table::<crate::sprint_page::AreaLine>(),
        phone_table::<crate::sprint_page::AcrossLine>(),
        phone_table::<crate::projects::Card>(),
        phone_table::<crate::deliverables::Deliverable>(),
        phone_table::<crate::stages::Project>(),
        phone_table::<crate::stages::Requirement>(),
        phone_table::<crate::departments::Product>(),
        phone_table::<crate::session_table::SessionRow>(),
        phone_table::<crate::agent_lanes::Lane>(),
        phone_table::<crate::jobs::Job>(),
        phone_table::<crate::actions::Action>(),
        phone_table::<crate::alerts::Alert>(),
        phone_table::<crate::alerts::Pending>(),
        phone_table::<crate::reds::Red>(),
        phone_table::<crate::sites::DirHost>(),
        phone_table::<crate::schedules::Schedule>(),
        phone_table::<crate::flow::lanes::LaneRow>(),
        phone_table::<crate::flow::StageRow>(),
        phone_table::<crate::releases::App>(),
        phone_table::<crate::builds::Run>(),
        phone_table::<crate::pipelines::Pipeline>(),
        phone_table::<crate::pipelines::DetailRun>(),
        phone_table::<crate::run_detail::JobRow>(),
        phone_table::<crate::junit::Suite>(),
        phone_table::<crate::junit::Case>(),
        phone_table::<crate::quarantine::Entry>(),
        phone_table::<crate::flake_read::Entry>(),
        phone_table::<crate::sections::Section>(),
        phone_table::<crate::spend_history::SessRow>(),
        phone_table::<crate::worklog::Work>(),
        phone_table::<crate::log_bench::BenchSession>(),
        phone_table::<crate::reports::Row>(),
        phone_table::<crate::intake_trace::Line>(),
        phone_table::<crate::intake_dropped::Line>(),
        phone_table::<crate::machines::Machine>(),
        phone_table::<crate::machines::Pool>(),
        phone_table::<crate::ci::Slot>(),
        phone_table::<crate::ci::Queued>(),
        phone_table::<crate::providers::Provider>(),
    ];
    all.extend(settings_tables());
    all
}

/// The Settings tab's tables, and Flow's project switch tables served from the same read.
fn settings_tables() -> Vec<PhoneTable> {
    vec![
        phone_table::<crate::settings_rows::SettingRow>(),
        phone_table::<crate::settings_live::HoldRow>(),
        phone_table::<crate::settings_rows::IntakeSwitches>(),
        phone_table::<crate::settings_rows::DispatchSwitches>(),
        phone_table::<crate::settings_page::Event>(),
    ]
}

/// One dropdown value: how many rows it adds, its share of the rows the other filters leave
/// (a whole percent; a row holding two values counts under both), whether it is ticked, and the
/// whole query a tick on it gives (it joins the column's picks, or leaves them).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FacetValue {
    /// The value as the rows hold it, the word a tick on it adds to the query.
    #[serde(rename = "value")]
    pub facet_value: String,
    pub n: usize,
    pub pct: u32,
    pub on: bool,
    pub q: String,
}

/// A dropdown over one column: the values picked (the query's terms on it, which OR), the
/// query with that column's terms taken out, and every value in the rows.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Facet {
    pub key: Cow<'static, str>,
    pub on: Vec<String>,
    /// The query with this column's terms taken out, what its clear button sends.
    #[serde(rename = "clear")]
    pub clear_q: String,
    pub values: Vec<FacetValue>,
}

/// Everything a surface needs to draw a table's controls, sent to the web beside the rows.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Summary {
    pub q: String,
    pub state: String,
    pub sort: String,
    pub dir: Dir,
    pub total: usize,
    pub shown: usize,
    pub states: Vec<Chip>,
    pub columns: Vec<Column>,
    pub facets: Vec<Facet>,
    /// Row i of the rows sent beside it: each column that names a record and that record's href
    /// ([`links`]). Absent when no row links anything. A surface that reshapes the rows after the
    /// view sends `links` of what it reshaped to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<BTreeMap<Cow<'static, str>, String>>,
    /// `Row::LEGEND` as one line ([`legend`]); absent when the table has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::note_kept_opt"
    )]
    pub legend: Option<crate::display::Shown>,
    /// Which page of the view's rows were sent ([`page`]); absent when every row was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pager: Option<Pager>,
}

/// A paged table's place: page `page` (from 1) of `pages`, `per` rows a page. The web draws one
/// pager from it under every paged table (static/table.js `tblPager`); `shown` counts the rows
/// over every page.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Pager {
    pub page: usize,
    pub pages: usize,
    pub per: usize,
}

/// An opened record `d` as JSON with its `rows` table cut to `view`: page `page` of `per` rows
/// under `key`, and the controls that drew them, links included, under `<key>_table`.
pub fn detail_json<D: Serialize, R: Row + Serialize>(
    d: &D,
    rows: &[R],
    key: &str,
    view: &View,
    page_at: usize,
    per: usize,
) -> Result<String, String> {
    let (mut kept, mut t) = view.summary(rows);
    page(&mut kept, &mut t, page_at, per);
    let mut v = serde_json::to_value(d).map_err(|e| e.to_string())?;
    v[key] = serde_json::json!(kept);
    v[format!("{key}_table").as_str()] = serde_json::json!(t);
    serde_json::to_string(&v).map_err(|e| e.to_string())
}

/// Keeps page `page` (from 1; past the last reads the last) of `per` rows of a view and lays the
/// summary's links beside them. A view that fits on one page is left whole and unpaged.
pub fn page<R: Row>(rows: &mut Vec<&R>, table: &mut Summary, page: usize, per: usize) {
    if let Some(p) = page_of(rows, page, per) {
        table.links = links(rows);
        table.pager = Some(p);
    }
}

/// Keeps page `page` of `per` items and answers where it is, None when every item fits on one
/// page: the cut [`page`] and [`paged`] share.
pub fn page_of<T>(items: &mut Vec<T>, page: usize, per: usize) -> Option<Pager> {
    let per = per.max(1);
    let pages = items.len().div_ceil(per);
    if pages <= 1 {
        return None;
    }
    let page = page.clamp(1, pages);
    items.drain(..(page - 1) * per);
    items.truncate(per);
    Some(Pager { page, pages, per })
}

/// A list that is not a shared table (Log's rundown cards) cut to one page: the
/// count before the cut and where the page sits, which is all the web's pager reads (static/table.js `tblPager`).
#[derive(Serialize, Debug, Default, Clone, Copy, PartialEq)]
pub struct Paged {
    pub shown: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pager: Option<Pager>,
}

/// [`page`] for such a list: keeps page `page` of `per` items.
pub fn paged<T>(items: &mut Vec<T>, page: usize, per: usize) -> Paged {
    let shown = items.len();
    Paged {
        shown,
        pager: page_of(items, page, per),
    }
}

/// `ready: starts when ...; cancelled: closed without ...`: the TUI's line under the chips, the web search box's hover.
/// A section's legend as owned pairs, the form a kept read writes and reads back.
pub fn legend_pairs(l: &[(&str, &str)]) -> Vec<(String, String)> {
    l.iter()
        .map(|(w, m)| (w.to_string(), m.to_string()))
        .collect()
}

pub fn legend<R: Row>() -> Option<String> {
    let parts: Vec<String> = R::LEGEND.iter().map(|(w, m)| format!("{w}: {m}")).collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Each row's linked columns with their hrefs, in the rows' order; empty when none links.
pub fn links<R: Row>(rows: &[&R]) -> Vec<BTreeMap<Cow<'static, str>, String>> {
    let out: Vec<BTreeMap<Cow<'static, str>, String>> = rows
        .iter()
        .map(|r| {
            R::COLUMNS
                .iter()
                .filter_map(|c| r.link(c).map(|l| (Cow::Borrowed(*c), l.href())))
                .chain(
                    r.extra_links()
                        .into_iter()
                        .map(|(k, l)| (Cow::Borrowed(k), l.href())),
                )
                .collect()
        })
        .collect();
    if out.iter().all(BTreeMap::is_empty) {
        vec![]
    } else {
        out
    }
}

/// One table's view keys as a request names them (`q`, `s`, `sort`, `dir`, `pg`), for a function that
/// builds a board holding a second table, which a surface reads under its own prefixed keys.
#[derive(Debug, Clone, Copy, Default)]
pub struct Keys<'a> {
    pub q: &'a str,
    pub s: &'a str,
    pub sort: &'a str,
    pub dir: &'a str,
    pub pg: &'a str,
}

impl<'a> Keys<'a> {
    /// The keys of the table a page keeps under `pre` in its URL (table.js `pre`: `i` reads `iq`,
    /// `is`, `isort`, `idir` and `ipg`), from the request's query; an absent key is blank.
    pub fn of(query: &'a HashMap<String, String>, pre: &str) -> Keys<'a> {
        let k = |n: &str| query.get(&format!("{pre}{n}")).map_or("", String::as_str);
        Keys {
            q: k("q"),
            s: k("s"),
            sort: k("sort"),
            dir: k("dir"),
            pg: k("pg"),
        }
    }

    /// The page these keys ask for; blank or unreadable is the first.
    pub fn page(&self) -> usize {
        self.pg.parse().unwrap_or(1)
    }

    /// The view of an `R` table these keys ask for ([`View::new`]).
    pub fn view<R: Row>(&self) -> View {
        View::new::<R>(self.q, self.s, self.sort, self.dir)
    }

    /// The page of `rows` these keys ask for, `per` a page, with its summary: the cut a board
    /// holding a second table makes of a list it already has.
    pub fn cut<R: Row + Clone>(&self, rows: &[R], per: usize) -> (Vec<R>, Summary) {
        let (mut kept, mut table) = self.view::<R>().summary(rows);
        page(&mut kept, &mut table, self.page(), per);
        (kept.into_iter().cloned().collect(), table)
    }

    /// The page of `rows` these keys ask for, `per` a page, as a surface answers it: the rows it
    /// keeps and the controls that drew them, `{rows, table}`.
    pub fn page_json<R: Row + Serialize>(&self, rows: &[R], per: usize) -> serde_json::Value {
        let (mut kept, mut table) = self.view::<R>().summary(rows);
        page(&mut kept, &mut table, self.page(), per);
        serde_json::json!({ "rows": kept, "table": table })
    }
}

impl View {
    /// A view of an `R` table; a chip or sort column `R` does not have is dropped, and any
    /// direction but `asc` is descending.
    pub fn new<R: Row>(q: &str, state: &str, sort: &str, dir: &str) -> View {
        let pick = |list: &[&str], v: &str| {
            list.iter()
                .find(|x| x.eq_ignore_ascii_case(v))
                .map_or(String::new(), |x| x.to_string())
        };
        let mut state = pick(R::STATES, state);
        if R::STATES.first().is_some_and(|f| *f == state) {
            state.clear();
        }
        View {
            q: q.trim().to_string(),
            state,
            sort: pick(R::COLUMNS, sort),
            dir: if dir.eq_ignore_ascii_case("asc") {
                Dir::Asc
            } else {
                Dir::Desc
            },
        }
    }

    pub fn is_default(&self) -> bool {
        *self == View::default()
    }

    /// The chip's own order (`Row::CHIP_ORDER`), ascending, when no sort is picked.
    /// A surface that draws a row by that order (the board's tree steps a title in) asks this.
    pub fn chip_order<R: Row>(&self) -> Option<&'static str> {
        if !self.sort.is_empty() {
            return None;
        }
        let own = R::CHIP_ORDER.iter().find(|(chip, _)| *chip == self.state);
        own.map(|(_, col)| *col)
    }

    /// Whether the rows come in a column's order, picked or the chip's own, rather than the
    /// table's: a surface that names runs of the table's order (Board's sections) names each row.
    pub fn sorted<R: Row>(&self) -> bool {
        !self.sort.is_empty() || self.chip_order::<R>().is_some()
    }

    /// The rows the query and chip keep: in the sort, or the chip's own order, or the table's own
    /// order without either.
    pub fn apply<'a, R: Row>(&self, rows: &'a [R]) -> Vec<&'a R> {
        let ts = terms::<R>(&self.q);
        let kept = rows
            .iter()
            .filter(|r| keeps(&ts, *r) && on_chip(&ts, *r, &self.state));
        let (sort, dir) = match self.chip_order::<R>() {
            Some(col) => (col, Dir::Asc),
            None if self.sort.is_empty() => return kept.collect(),
            None => (self.sort.as_str(), self.dir),
        };
        let mut keyed: Vec<(Val, &R)> = kept
            .map(|r| match r.rank(sort) {
                Val::Text(t) => (Val::Text(t.to_lowercase()), r),
                v => (v, r),
            })
            .collect();
        keyed.sort_by(|(a, _), (b, _)| match (a, b) {
            (Val::None, Val::None) => Ordering::Equal,
            (Val::None, _) => Ordering::Greater,
            (_, Val::None) => Ordering::Less,
            _ if dir == Dir::Asc => a.cmp(b),
            _ => b.cmp(a),
        });
        keyed.into_iter().map(|(_, r)| r).collect()
    }

    /// Each state chip's count under the query; the chip in force does not narrow the others.
    pub fn states<R: Row>(&self, rows: &[R]) -> Vec<Chip> {
        let ts = terms::<R>(&self.q);
        let kept: Vec<&R> = rows.iter().filter(|r| keeps(&ts, *r)).collect();
        let all: Vec<&R> = rows.iter().collect();
        R::STATES
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let chip = if i == 0 { "" } else { s };
                let under: Vec<&&R> = kept.iter().filter(|r| on_chip(&ts, *r, chip)).collect();
                let n = under.len();
                Chip {
                    state: Cow::Borrowed(*s),
                    n,
                    tone: if n > 0 {
                        rows_tone(&under, s).or_else(|| crate::vocab::tone(R::TONES, s))
                    } else {
                        None
                    },
                    means: R::LEGEND
                        .iter()
                        .find(|(w, _)| w == s)
                        .map(|(_, m)| crate::display::Shown::note_kept(m)),
                }
            })
            .filter(|c| R::counted(&all, &c.state))
            .enumerate()
            .filter(|(i, c)| !R::HIDE_EMPTY || *i == 0 || c.n > 0 || c.state == self.state)
            .map(|(_, c)| c)
            .collect()
    }

    /// The query without any term on `key`.
    fn without<R: Row>(&self, key: &str) -> String {
        terms::<R>(&self.q)
            .into_iter()
            .filter(|t| t.key != Some(key))
            .map(|t| t.raw)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Each of `R::FACETS` as a multi-pick dropdown. A value's count is what it adds: the rest
    /// of the query and the chip still apply, the column's own terms do not, so the counts hold
    /// still while values are ticked. A value's `q` toggles it among the column's picks, which
    /// OR (a repeated key); the dropdown owns its column's terms, so a tick drops an exclusion
    /// typed on that column.
    pub fn facets<R: Row>(&self, rows: &[R]) -> Vec<Facet> {
        let ts = terms::<R>(&self.q);
        R::FACETS
            .iter()
            .map(|key| {
                let mut on: Vec<String> = vec![];
                for t in ts.iter().filter(|t| t.key == Some(*key) && !t.neg) {
                    if !on.contains(&t.value) {
                        on.push(t.value.clone());
                    }
                }
                let clear = self.without::<R>(key);
                let base = View {
                    q: clear.clone(),
                    ..self.clone()
                };
                let mut counts = std::collections::BTreeMap::<String, usize>::new();
                let pool = base.apply(rows);
                // Each value a row holds counts once, as the filter matches it (`vals`), so a
                // row in two pools counts under both.
                for r in &pool {
                    let mut seen = std::collections::BTreeSet::new();
                    for v in r.vals(key).iter().filter_map(Val::text) {
                        if !v.is_empty() && seen.insert(v.clone()) {
                            *counts.entry(v).or_default() += 1;
                        }
                    }
                }
                // A prefix term (`source:ag`) is its own option, so the dropdown shows what is on.
                let prefixes: Vec<&String> =
                    on.iter().filter(|v| !counts.contains_key(*v)).collect();
                for v in prefixes {
                    let n = counts
                        .iter()
                        .filter(|(k, _)| k.starts_with(v.as_str()))
                        .map(|(_, n)| n)
                        .sum();
                    counts.insert(v.clone(), n);
                }
                let values = counts
                    .into_iter()
                    .map(|(value, n)| {
                        let picked = on.contains(&value);
                        let picks: Vec<&String> = if picked {
                            on.iter().filter(|v| **v != value).collect()
                        } else {
                            on.iter().chain(std::iter::once(&value)).collect()
                        };
                        FacetValue {
                            q: picks.iter().fold(clear.clone(), |q, v| joined(&q, key, v)),
                            on: picked,
                            facet_value: value,
                            pct: crate::projects::share(n as u32, pool.len() as u32).unwrap_or(0),
                            n,
                        }
                    })
                    .collect();
                Facet {
                    key: Cow::Borrowed(key),
                    on,
                    clear_q: clear,
                    values,
                }
            })
            .collect()
    }

    /// The sort a click on `col`'s header gives: descending, then ascending, then the
    /// table's own order.
    pub fn click(&self, col: &str) -> (String, Dir) {
        if self.sort != col {
            (col.to_string(), Dir::Desc)
        } else if self.dir == Dir::Desc {
            (col.to_string(), Dir::Asc)
        } else {
            (String::new(), Dir::Desc)
        }
    }

    /// The TUI's `f`: the next state chip, back to every row after the last. A table that hides
    /// its empty chips steps with `cycle_shown`, which has the rows.
    pub fn cycle_state<R: Row>(&mut self) {
        debug_assert!(
            !R::HIDE_EMPTY,
            "{} hides empty chips: use cycle_shown",
            R::COLUMNS[0]
        );
        self.state = next_of(&R::STATES[1.min(R::STATES.len())..], &self.state);
    }

    /// `f` over the chips `states` draws for these rows, so a hidden empty chip is never stepped on.
    pub fn cycle_shown<R: Row>(&mut self, rows: &[R]) {
        let chips = self.states(rows);
        let shown: Vec<&str> = chips.iter().skip(1).map(|c| &*c.state).collect();
        self.state = next_of(&shown, &self.state);
    }

    /// The TUI's `s`: sort by the next column, descending, back to the table's order after the last.
    pub fn cycle_sort<R: Row>(&mut self) {
        self.sort = next_of(R::COLUMNS, &self.sort);
        self.dir = Dir::Desc;
    }

    /// The TUI's `S`: the other direction (a view with no sort has nothing to flip).
    pub fn flip(&mut self) {
        if !self.sort.is_empty() {
            self.dir = match self.dir {
                Dir::Desc => Dir::Asc,
                Dir::Asc => Dir::Desc,
            };
        }
    }

    /// The rows the view keeps and the controls that drew them.
    pub fn summary<'a, R: Row>(&self, rows: &'a [R]) -> (Vec<&'a R>, Summary) {
        let shown = self.apply(rows);
        let columns = R::COLUMNS
            .iter()
            .map(|key| {
                let (next_sort, next_dir) = self.click(key);
                Column {
                    key: Cow::Borrowed(*key),
                    sort: (self.sort == *key).then_some(self.dir),
                    next_sort,
                    next_dir,
                    role: Cow::Borrowed(role_of(key, R::LEAD, R::STATUS, R::GLANCE)),
                }
            })
            .collect();
        let s = Summary {
            q: self.q.clone(),
            state: self.state.clone(),
            sort: self.sort.clone(),
            dir: self.dir,
            total: rows.len(),
            shown: shown.len(),
            states: self.states(rows),
            columns,
            facets: self.facets(rows),
            links: links(&shown),
            legend: legend::<R>().map(|l| crate::display::Shown::note_kept(&l)),
            pager: None,
        };
        (shown, s)
    }
}

/// The value after `cur` in `list`, then blank.
fn next_of(list: &[&str], cur: &str) -> String {
    let after = list.iter().position(|v| *v == cur).map_or(0, |i| i + 1);
    list.get(after).map_or(String::new(), |v| v.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn phone_roles_name_real_columns() {
        for t in super::phone_tables() {
            assert!(t.columns.contains(&t.lead), "lead {}", t.lead);
            assert!(t.glance.len() <= 3, "{} glances at too much", t.lead);
            for g in t.glance {
                assert!(t.columns.contains(g) && *g != t.lead, "glance {g}");
            }
            assert!(
                t.status.is_empty() || t.glance.contains(&t.status),
                "{}: status {} is not a glance column",
                t.lead,
                t.status
            );
            // A state shown as one more fact sits in a different place on each table.
            assert!(
                !t.status.is_empty() || !t.glance.iter().any(|g| ["state", "status"].contains(g)),
                "{}: names a state column and no STATUS",
                t.lead
            );
        }
    }

    use super::*;

    struct T {
        name: &'static str,
        project: &'static str,
        kind: &'static str,
        n: Option<f64>,
        live: bool,
    }

    impl Row for T {
        const COLUMNS: &'static [&'static str] = &["name", "project", "kind", "n"];
        const STATES: &'static [&'static str] = &["all", "live", "off"];
        const FACETS: &'static [&'static str] = &["project", "kind"];
        fn val(&self, col: &str) -> Val {
            match col {
                "name" => Val::Text(self.name.into()),
                "project" => Val::Text(self.project.into()),
                "kind" => Val::Text(self.kind.into()),
                "n" => self.n.map_or(Val::None, Val::Num),
                _ => Val::None,
            }
        }
        fn in_state(&self, s: &str) -> bool {
            (s == "live") == self.live
        }
    }

    #[test]
    fn keys_read_one_tables_prefix_and_a_blank_page_is_the_first() {
        let q: HashMap<String, String> = [
            ("iq", "a:b"),
            ("isort", "since"),
            ("ipg", "3"),
            ("q", "other"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let k = Keys::of(&q, "i");
        assert_eq!(
            (k.q, k.s, k.sort, k.dir, k.page()),
            ("a:b", "", "since", "", 3)
        );
        assert_eq!(
            Keys::of(&q, "").q,
            "other",
            "no prefix reads the plain keys"
        );
        assert_eq!(Keys::of(&q, "x").page(), 1);
    }

    #[test]
    fn a_figure_sorts_by_its_number_and_a_dash_is_none() {
        assert_eq!(Val::figure("$1,234"), Val::Num(1234.0));
        assert_eq!(Val::figure("~$80.50"), Val::Num(80.5));
        assert_eq!(Val::figure("+43%"), Val::Num(43.0));
        assert_eq!(Val::figure("-12%"), Val::Num(-12.0));
        assert_eq!(Val::figure("-"), Val::None);
        assert_eq!(Val::figure("none"), Val::None);
    }

    #[test]
    fn a_table_that_links_nothing_sends_no_links() {
        let (_, t) = View::default().summary(&rows());
        assert!(t.links.is_empty());
        assert!(serde_json::to_value(&t).unwrap().get("links").is_none());
    }

    #[test]
    fn a_page_keeps_its_rows_clamps_past_the_last_and_leaves_one_page_unpaged() {
        let all = rows();
        let names = |s: &[&T]| s.iter().map(|r| r.name).collect::<Vec<_>>();
        let (mut shown, mut t) = View::default().summary(&all);
        let order = names(&shown);
        page(&mut shown, &mut t, 2, 3);
        assert_eq!(
            names(&shown),
            order[3..],
            "page 2, at 3 a page, starts on the fourth row"
        );
        assert_eq!(
            t.pager,
            Some(Pager {
                page: 2,
                pages: 2,
                per: 3
            })
        );
        assert_eq!(
            (t.total, t.shown),
            (4, 4),
            "the summary still counts every row"
        );

        let (mut shown, mut t) = View::default().summary(&all);
        page(&mut shown, &mut t, 9, 3);
        assert_eq!(
            t.pager.map(|p| p.page),
            Some(2),
            "past the last reads the last"
        );
        assert_eq!(shown.len(), 1);

        let (mut shown, mut t) = View::default().summary(&all);
        page(&mut shown, &mut t, 0, 3);
        assert_eq!(names(&shown), order[..3], "page 0 reads the first");

        let (mut shown, mut t) = View::default().summary(&all);
        page(&mut shown, &mut t, 2, 4);
        assert_eq!((shown.len(), t.pager), (4, None), "one page is sent whole");
        assert!(serde_json::to_value(&t).unwrap().get("pager").is_none());

        let none: Vec<T> = vec![];
        let (mut shown, mut t) = View::default().summary(&none);
        page(&mut shown, &mut t, 1, 3);
        assert_eq!(
            (shown.len(), t.pager),
            (0, None),
            "an empty table is not paged"
        );
    }

    #[test]
    fn a_plain_list_pages_the_same_way() {
        let mut cards: Vec<u32> = (1..=7).collect();
        let p = page_of(&mut cards, 3, 3);
        assert_eq!(
            (cards, p.map(|p| (p.page, p.pages))),
            (vec![7], Some((3, 3)))
        );
        let mut few = vec![1, 2];
        assert_eq!((page_of(&mut few, 2, 3), few.len()), (None, 2));
        let mut more: Vec<u32> = (1..=7).collect();
        let p = paged(&mut more, 2, 3);
        assert_eq!(
            (p.shown, p.pager.map(|p| p.page), more),
            (7, Some(2), vec![4, 5, 6])
        );
    }

    fn rows() -> Vec<T> {
        let t = |name, project, kind, n, live| T {
            name,
            project,
            kind,
            n,
            live,
        };
        vec![
            t("nightly fix", "playground", "fix", Some(3.0), true),
            t("queue table", "dotfiles", "feat", Some(10.0), false),
            t("hub sort", "dotfiles", "fix", None, true),
            t("ci cost", "platform", "chore", Some(1.5), false),
        ]
    }

    fn names(v: &View) -> Vec<&'static str> {
        v.apply(&rows()).iter().map(|r| r.name).collect()
    }

    fn q(s: &str) -> View {
        View::new::<T>(s, "", "", "")
    }

    #[test]
    fn terms_and_and_a_repeated_key_ors() {
        assert_eq!(names(&q("project:dotfiles kind:fix")), ["hub sort"]);
        assert_eq!(
            names(&q("project:playground project:platform")),
            ["nightly fix", "ci cost"]
        );
        assert_eq!(
            names(&q("project:playground project:dotfiles kind:fix")),
            ["nightly fix", "hub sort"]
        );
    }

    #[test]
    fn a_minus_excludes_and_a_bare_word_searches_the_text() {
        assert_eq!(names(&q("-project:dotfiles")), ["nightly fix", "ci cost"]);
        assert_eq!(names(&q("TABLE")), ["queue table"], "case does not matter");
        assert_eq!(names(&q("-fix")), ["queue table", "ci cost"]);
        assert_eq!(names(&q("dotfiles -sort")), ["queue table"]);
    }

    #[test]
    fn values_match_by_prefix_and_numbers_as_written() {
        assert_eq!(names(&q("project:dot")), ["queue table", "hub sort"]);
        assert_eq!(
            names(&q("project:otfiles")).len(),
            0,
            "a prefix, not anywhere"
        );
        assert_eq!(names(&q("n:10")), ["queue table"]);
        assert_eq!(names(&q("n:1.5")), ["ci cost"]);
        assert_eq!(names(&q("n:1")).len(), 2, "1 is a prefix of 10");
        assert_eq!(names(&q("n:=1")).len(), 0, "= is the whole value");
        assert_eq!(names(&q("n:=10")), ["queue table"]);
        assert_eq!(names(&q("-n:=10")).len(), 3);
    }

    #[test]
    fn an_unknown_key_is_a_word_and_quotes_hold_spaces() {
        assert_eq!(names(&q("owner:x")).len(), 0, "not a column, so the text");
        assert_eq!(names(&q("name:\"nightly fix\"")), ["nightly fix"]);
        assert_eq!(
            names(&q("Project:PLAY")),
            ["nightly fix"],
            "keys ignore case"
        );
        assert_eq!(names(&q("   ")).len(), 4);
        assert_eq!(names(&q("project: -")).len(), 4, "empty terms are dropped");
    }

    #[test]
    fn a_star_value_is_any_value_in_the_column_and_its_negation_is_none() {
        assert_eq!(names(&q("n:*")), ["nightly fix", "queue table", "ci cost"]);
        assert_eq!(names(&q("-n:*")), ["hub sort"], "the row with no n");
        assert_eq!(
            names(&q("project:play")),
            ["nightly fix"],
            "a prefix still narrows"
        );
    }

    #[test]
    fn the_chip_narrows_and_counts_follow_the_query_but_not_the_chip() {
        let v = View::new::<T>("project:dotfiles", "off", "", "");
        assert_eq!(names(&v), ["queue table"]);
        let chips = v.states(&rows());
        let n: Vec<(&str, usize)> = chips.iter().map(|c| (&*c.state, c.n)).collect();
        assert_eq!(n, [("all", 2), ("live", 1), ("off", 1)]);
    }

    #[test]
    fn a_sort_goes_both_ways_and_a_row_with_no_value_stays_last() {
        let by = |col: &str, dir: &str| names(&View::new::<T>("", "", col, dir));
        assert_eq!(
            by("n", ""),
            ["queue table", "nightly fix", "ci cost", "hub sort"]
        );
        assert_eq!(
            by("n", "asc"),
            ["ci cost", "nightly fix", "queue table", "hub sort"]
        );
        assert_eq!(
            by("name", "asc"),
            ["ci cost", "hub sort", "nightly fix", "queue table"]
        );
        assert_eq!(
            by("nonsense", "asc"),
            ["nightly fix", "queue table", "hub sort", "ci cost"],
            "an unknown column keeps the table's order"
        );
    }

    #[test]
    fn a_stale_link_shows_everything_rather_than_nothing() {
        let v = View::new::<T>("", "gone", "gone", "sideways");
        assert!(v.is_default());
        assert!(View::new::<T>("", "all", "", "").is_default());
    }

    #[test]
    fn a_header_click_goes_desc_asc_then_default() {
        let mut v = View::default();
        for want in [("n", Dir::Desc), ("n", Dir::Asc), ("", Dir::Desc)] {
            let (s, d) = v.click("n");
            assert_eq!((s.as_str(), d), want);
            v.sort = s;
            v.dir = d;
        }
        v.sort = "name".into();
        assert_eq!(
            v.click("n"),
            ("n".into(), Dir::Desc),
            "another column starts over"
        );
    }

    #[test]
    fn the_tui_keys_cycle_and_come_back_to_the_start() {
        let mut v = View::default();
        v.cycle_state::<T>();
        assert_eq!(v.state, "live");
        v.cycle_state::<T>();
        v.cycle_state::<T>();
        assert!(v.state.is_empty());
        v.flip();
        assert!(v.is_default(), "no sort, nothing to flip");
        for c in T::COLUMNS {
            v.cycle_sort::<T>();
            assert_eq!(v.sort, *c);
        }
        v.flip();
        assert_eq!(v.dir, Dir::Asc);
        v.cycle_sort::<T>();
        assert!(v.is_default());
    }

    #[test]
    fn a_facet_lists_the_values_and_the_query_each_one_picks() {
        let v = q("kind:fix nightly");
        let fs = v.facets(&rows());
        let kind = &fs[1];
        assert_eq!(kind.on, ["fix"]);
        assert_eq!(kind.clear_q, "nightly");
        let vals: Vec<(&str, usize, bool, &str)> = kind
            .values
            .iter()
            .map(|f| (f.facet_value.as_str(), f.n, f.on, f.q.as_str()))
            .collect();
        assert_eq!(
            vals,
            [("fix", 1, true, "nightly")],
            "a tick on a pick takes it off"
        );
        let project = &fs[0];
        assert!(project.on.is_empty());
        assert_eq!(project.values[0].q, "kind:fix nightly project:playground");
        assert_eq!(joined("", "name", "hub sort"), "name:\"hub sort\"");
    }

    #[test]
    fn a_facet_value_says_its_share_of_the_rows_the_other_filters_leave() {
        let shares = |v: &View| -> Vec<(String, usize, u32)> {
            let fs = v.facets(&rows());
            let f = fs.iter().find(|f| f.key == "kind").unwrap();
            f.values
                .iter()
                .map(|x| (x.facet_value.clone(), x.n, x.pct))
                .collect()
        };
        let s = |v: &str, n, p| (v.to_string(), n, p);
        assert_eq!(
            shares(&q("")),
            [s("chore", 1, 25), s("feat", 1, 25), s("fix", 2, 50)]
        );
        assert_eq!(
            shares(&q("project:dotfiles")),
            [s("feat", 1, 50), s("fix", 1, 50)],
            "a project picked: that project's mix"
        );
        assert_eq!(
            shares(&q("kind:fix")),
            [s("chore", 1, 25), s("feat", 1, 25), s("fix", 2, 50)],
            "its own pick does not move the shares"
        );
    }

    #[test]
    fn a_facet_ticks_several_values_that_or_and_counts_hold_still() {
        let qs = |v: &View, key: &str| -> Vec<(String, usize, bool, String)> {
            let fs = v.facets(&rows());
            let f = fs.iter().find(|f| f.key == key).unwrap();
            f.values
                .iter()
                .map(|x| (x.facet_value.clone(), x.n, x.on, x.q.clone()))
                .collect()
        };
        let one = q("kind:fix");
        let kinds = qs(&one, "kind");
        let s = |a: &str, n, on, q: &str| (a.to_string(), n, on, q.to_string());
        assert_eq!(
            kinds,
            [
                s("chore", 1, false, "kind:fix kind:chore"),
                s("feat", 1, false, "kind:fix kind:feat"),
                s("fix", 2, true, ""),
            ],
            "a tick adds a value beside the pick; counts are the column's own, not narrowed by it"
        );
        let two = q("kind:fix kind:feat");
        assert_eq!(names(&two), ["nightly fix", "queue table", "hub sort"]);
        let fs = two.facets(&rows());
        assert_eq!(fs[1].on, ["fix", "feat"]);
        assert_eq!(qs(&two, "kind")[1], s("feat", 1, true, "kind:fix"));
        assert_eq!(qs(&two, "kind")[0].1, 1, "counts hold still while ticking");
        assert_eq!(
            qs(&two, "project")[0],
            s("dotfiles", 2, false, "kind:fix kind:feat project:dotfiles"),
            "another column ANDs with this one's picks"
        );
        let pre = q("project:dot project:play");
        let fs = pre.facets(&rows());
        assert_eq!(fs[0].on, ["dot", "play"]);
        let dot = fs[0]
            .values
            .iter()
            .find(|x| x.facet_value == "dot")
            .unwrap();
        assert_eq!((dot.n, dot.on, dot.q.as_str()), (2, true, "project:play"));
    }

    #[test]
    fn the_summary_marks_the_sort_and_the_next_click() {
        let v = View::new::<T>("", "live", "n", "asc");
        let rs = rows();
        let (shown, s) = v.summary(&rs);
        assert_eq!(s.total, 4);
        assert_eq!(s.shown, shown.len());
        assert_eq!(shown.len(), 2);
        let n = s.columns.iter().find(|c| c.key == "n").unwrap();
        assert_eq!(n.sort, Some(Dir::Asc));
        assert_eq!((n.next_sort.as_str(), n.next_dir), ("", Dir::Desc));
        let name = s.columns.iter().find(|c| c.key == "name").unwrap();
        assert_eq!((name.sort, name.next_sort.as_str()), (None, "name"));
    }
}
