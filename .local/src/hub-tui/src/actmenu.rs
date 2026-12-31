//! The hub's one action menu (dashboards.md rule 8): the controls agent-web draws on a record, as
//! a list the keys walk. A page builds its entries from the registry that names them (the Flow
//! tab from the pipeline's `actions` for a row's state, `queuetab::acts`), each entry runs through
//! action-table rows, including the board writes supplied by each record,
//! and the menu asks for what the record does not supply, then for the row's confirm, before it
//! hands the run back. It runs nothing itself.
//!
//! Keys: j/k or the arrows pick, Enter takes the entry, Esc closes. A field takes typed keys and
//! Enter goes on to the next; a field with choices (agent-web's `opts.pick`, a move's accounts)
//! steps through them with Left/Right instead; Esc goes back to the list. The confirm takes y or Enter, and a row
//! that asks twice asks `Sure?` once more; n or Esc goes back to the list.

use hub_core::action_table::{Args, Confirm, Def};
use hub_core::tasks::{Verb, Write};
use ratatui::crossterm::event::KeyCode;
use ratatui::text::{Line, Span};

use crate::fit::clip_line;
use crate::fmt::Palette;

/// The menu's keys, for the hint line while it is open.
pub const HINT: &str = "j/k pick  Enter takes  y yes  n no  Esc back or close";

/// What an entry runs, through the write path agent-web's button uses.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// An action-table row by name (`hub_core::action_table::run`), with the params its record
    /// supplies; the typed fields are added to them.
    Table { name: &'static str, args: Args },
    /// A board-write row, filled from its typed write. A typed `why` is a
    /// drop's reason and a typed `level` sets the row's priority.
    Board(Write),
}

/// One value the record does not supply, typed before the confirm.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The param it fills (`why`, `level`, `project`).
    pub name: &'static str,
    /// What the prompt asks.
    pub ask: String,
    pub required: bool,
    /// What it holds: what it starts with, then what was typed or picked.
    pub value: String,
    /// The values it may hold, stepped through in place of typing; empty for a typed field.
    pub choices: Vec<String>,
}

impl Field {
    pub fn new(name: &'static str, ask: impl Into<String>, required: bool) -> Field {
        Field {
            name,
            ask: ask.into(),
            required,
            value: String::new(),
            choices: vec![],
        }
    }

    /// Step the picked choice by one, forward or back, wrapping.
    fn step(&mut self, forward: bool) {
        let n = self.choices.len();
        let at = self.choices.iter().position(|c| *c == self.value);
        let next = match (at, forward) {
            (None, _) => 0,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.value = self.choices[next].clone();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub label: String,
    /// What it does, after "This will".
    pub describe: String,
    pub confirm: Confirm,
    /// The confirm's words in place of the row's "<label>? This will <describe>." (agent-web's
    /// `opts.ask`): a page's own question, as a stopped timer's part words its Reload.
    pub ask: Option<String>,
    pub danger: bool,
    pub fields: Vec<Field>,
    pub run: Run,
    /// Why it cannot run on this record now; it is listed dim and Enter says why.
    pub off: Option<String>,
}

impl Entry {
    /// An action-table row on a record, as agent-web's button draws it: `args` are what the
    /// record supplies, and each other param of the row is a field to type.
    pub fn row(def: &Def, args: Args) -> Entry {
        let fields = def
            .params
            .iter()
            .filter(|p| !args.contains_key(p.name))
            .map(|p| Field::new(p.name, p.name, p.required))
            .collect();
        Entry {
            label: def.label.into(),
            describe: def.describe.into(),
            confirm: def.confirm,
            ask: None,
            danger: def.danger,
            fields,
            run: Run::Table {
                name: def.name,
                args,
            },
            off: None,
        }
    }

    /// The entry with its confirm asked in these words.
    pub fn asking(mut self, words: impl Into<String>) -> Entry {
        self.ask = Some(words.into());
        self
    }

    /// The entry with field `name` picked from `choices`, the first picked to start.
    pub fn pick(mut self, name: &str, choices: Vec<String>) -> Entry {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            f.value = choices.first().cloned().unwrap_or_default();
            f.choices = choices;
        }
        self
    }

    /// The entry with this label.
    pub fn named(mut self, label: impl Into<String>) -> Entry {
        self.label = label.into();
        self
    }

    /// The entry listed dim, saying why it cannot run.
    pub fn off(mut self, why: impl Into<String>) -> Entry {
        self.off = Some(why.into());
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Pick,
    /// Typing the entry's field at this index.
    Type(usize),
    /// The confirm; true once a twice-asked row was said yes to.
    Sure(bool),
}

/// What a key in the menu asks the page to do.
#[derive(Debug, PartialEq)]
pub enum Took {
    /// Handled here: a move, a typed key, a step back.
    Done,
    /// Closed with nothing run.
    Close,
    /// Run this, labelled for the status line.
    Run(String, Run),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// The record it acts on: `item ar-12`, `candidate trader tr-4`.
    pub title: String,
    pub entries: Vec<Entry>,
    sel: usize,
    step: Step,
    /// Why the last Enter did nothing (an off entry, a required field left empty).
    note: Option<String>,
}

impl Menu {
    pub fn new(title: impl Into<String>, entries: Vec<Entry>) -> Menu {
        Menu {
            title: title.into(),
            entries,
            sel: 0,
            step: Step::Pick,
            note: None,
        }
    }

    /// The menu with the entry whose run is the action-table row `name` taken, as Enter on it
    /// would: `c` on a Flow row opens the menu at its Cancel's confirm. None when no entry runs it.
    pub fn armed(mut self, name: &str) -> Option<Menu> {
        self.sel = self
            .entries
            .iter()
            .position(|e| matches!(&e.run, Run::Table { name: n, .. } if *n == name))?;
        match self.take() {
            Took::Done => Some(self),
            _ => None,
        }
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.sel)
    }

    pub fn key(&mut self, code: KeyCode) -> Took {
        self.note = None;
        match self.step {
            Step::Pick => match code {
                KeyCode::Char('j') | KeyCode::Down if self.sel + 1 < self.entries.len() => {
                    self.sel += 1;
                    Took::Done
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.sel = self.sel.saturating_sub(1);
                    Took::Done
                }
                KeyCode::Enter => self.take(),
                KeyCode::Esc | KeyCode::Char('q') => Took::Close,
                _ => Took::Done,
            },
            Step::Type(at) => self.typed(at, code),
            Step::Sure(second) => match code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    let twice = self.selected().is_some_and(|e| e.confirm == Confirm::Twice);
                    if twice && !second {
                        self.step = Step::Sure(true);
                        return Took::Done;
                    }
                    self.finish()
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    self.step = Step::Pick;
                    Took::Done
                }
                _ => Took::Done,
            },
        }
    }

    /// Enter on the selected entry: why it is off, its first field, its confirm, or its run.
    fn take(&mut self) -> Took {
        let Some(e) = self.selected() else {
            return Took::Close;
        };
        if let Some(why) = &e.off {
            self.note = Some(format!("{}: {why}", e.label));
            return Took::Done;
        }
        if !e.fields.is_empty() {
            self.step = Step::Type(0);
            return Took::Done;
        }
        self.ask()
    }

    /// The confirm the entry's row asks for, or its run when it asks none.
    fn ask(&mut self) -> Took {
        if self.selected().is_some_and(|e| e.confirm == Confirm::No) {
            return self.finish();
        }
        self.step = Step::Sure(false);
        Took::Done
    }

    fn typed(&mut self, at: usize, code: KeyCode) -> Took {
        let Some(f) = self
            .entries
            .get_mut(self.sel)
            .and_then(|e| e.fields.get_mut(at))
        else {
            self.step = Step::Pick;
            return Took::Done;
        };
        let picked = !f.choices.is_empty();
        match code {
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') if picked => f.step(true),
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') if picked => f.step(false),
            KeyCode::Char(_) | KeyCode::Backspace if picked => {}
            KeyCode::Char(c) => f.value.push(c),
            KeyCode::Backspace => {
                f.value.pop();
            }
            KeyCode::Esc => self.step = Step::Pick,
            KeyCode::Enter if f.required && f.value.trim().is_empty() => {
                self.note = Some(format!("{} is needed", f.name));
            }
            KeyCode::Enter => {
                let n = self.entries[self.sel].fields.len();
                if at + 1 < n {
                    self.step = Step::Type(at + 1);
                } else {
                    return self.ask();
                }
            }
            _ => {}
        }
        Took::Done
    }

    /// The selected entry's run with its typed fields put in, and the menu back on its list.
    fn finish(&mut self) -> Took {
        self.step = Step::Pick;
        let Some(e) = self.selected() else {
            return Took::Close;
        };
        match filled(e) {
            Ok(run) => Took::Run(label(e), run),
            Err(why) => {
                self.note = Some(why);
                Took::Done
            }
        }
    }

    /// The menu as lines: its head, then each entry, then the field being typed or the confirm,
    /// then why the last Enter did nothing.
    pub fn lines(&self, p: Palette, w: usize) -> Vec<Line<'static>> {
        let hint = self.hint();
        let mut out = vec![clip_line(
            Line::from(vec![
                Span::styled(format!("ACTIONS {}", self.title), p.head()),
                Span::styled(format!("  {hint}"), p.dim()),
            ]),
            w,
        )];
        if self.entries.is_empty() {
            out.push(Line::styled("  nothing to do on it here", p.dim()));
        }
        for (i, e) in self.entries.iter().enumerate() {
            let picked = i == self.sel;
            let mark = if picked { "> " } else { "  " };
            let text = match &e.off {
                Some(why) => format!("{mark}{}  ({why})", e.label),
                None => format!("{mark}{}  {}", e.label, e.describe),
            };
            let style = match (picked, &e.off, e.danger) {
                (true, ..) => p.sel(),
                (_, Some(_), _) => p.dim(),
                (_, None, true) => p.warn(),
                _ => Default::default(),
            };
            out.push(clip_line(Line::styled(text, style), w));
        }
        if let (Some(e), Step::Type(at)) = (self.selected(), self.step) {
            if let Some(f) = e.fields.get(at) {
                out.push(clip_line(Line::styled(f.shown(), p.head()), w));
            }
        }
        if let (Some(e), Step::Sure(second)) = (self.selected(), self.step) {
            let sure = if second { "Sure? " } else { "" };
            out.push(clip_line(
                Line::styled(format!("{sure}{}", e.asked()), p.warn()),
                w,
            ));
        }
        if let Some(n) = &self.note {
            out.push(clip_line(Line::styled(n.clone(), p.bad()), w));
        }
        out
    }
}

impl Menu {
    /// The keys the step takes, drawn after the title.
    fn hint(&self) -> &'static str {
        let choosing = |at: usize| {
            let f = self.selected().and_then(|e| e.fields.get(at));
            f.is_some_and(|f| !f.choices.is_empty())
        };
        match self.step {
            Step::Pick => "j/k pick  Enter takes  Esc closes",
            Step::Type(at) if choosing(at) => "Left/Right choose  Enter next  Esc back",
            Step::Type(_) => "Enter next  Esc back",
            Step::Sure(_) => "y/Enter yes  n/Esc no",
        }
    }
}

impl Field {
    /// The field as its line: its ask, then the value typed or the choice between `<` `>`.
    fn shown(&self) -> String {
        let opt = if self.required { "" } else { " (optional)" };
        let v = if self.choices.is_empty() {
            format!("{}_", self.value)
        } else {
            format!("< {} >", self.value)
        };
        format!("  {}{opt}: {v}", self.ask)
    }
}

impl Entry {
    /// The confirm's words: the entry's own, else its label and what it will do.
    fn asked(&self) -> String {
        (self.ask.clone())
            .unwrap_or_else(|| format!("{}? This will {}.", self.label, self.describe))
    }
}

/// The status line's words for a run: the entry and the record it names.
fn label(e: &Entry) -> String {
    let on = match &e.run {
        Run::Table { args, .. } => args.get("target").cloned().unwrap_or_default(),
        Run::Board(w) => format!("{} row", w.project),
    };
    format!("{} {on}", e.label.to_lowercase())
        .trim_end()
        .to_string()
}

/// The entry's run with each typed field put where its run takes it; an empty optional field is
/// left out, as an absent param.
fn filled(e: &Entry) -> Result<Run, String> {
    let typed = e
        .fields
        .iter()
        .map(|f| (f.name, f.value.trim()))
        .filter(|(_, v)| !v.is_empty());
    let mut run = e.run.clone();
    for (name, v) in typed {
        match &mut run {
            Run::Table { args, .. } => {
                args.insert(name.to_string(), v.to_string());
            }
            Run::Board(w) => match (&mut w.verb, name) {
                (Verb::Drop { why, .. }, "why") => *why = Some(v.to_string()),
                (Verb::Tag { raw, .. }, "level") => {
                    w.verb = hub_core::tasks::set_priority(raw, v)
                        .ok_or_else(|| hub_core::tasks::NOT_A_PRIORITY.to_string())?;
                }
                _ => return Err(format!("{}: takes no {name}", e.label)),
            },
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &'static str, confirm: Confirm, fields: Vec<Field>) -> Entry {
        Entry {
            label: name.into(),
            describe: format!("do {name}"),
            confirm,
            ask: None,
            danger: confirm == Confirm::Twice,
            fields,
            run: Run::Table {
                name,
                args: Args::from([("target".to_string(), "ar-1".to_string())]),
            },
            off: None,
        }
    }

    fn keys(m: &mut Menu, codes: &[KeyCode]) -> Took {
        let mut last = Took::Done;
        for c in codes {
            last = m.key(*c);
        }
        last
    }

    fn text(m: &Menu) -> Vec<String> {
        m.lines(Palette { no_color: true }, 120)
            .iter()
            .map(crate::fit::plain)
            .collect()
    }

    #[test]
    fn a_once_row_asks_then_runs_with_its_record() {
        let mut m = Menu::new(
            "item ar-1",
            vec![table("item-requeue", Confirm::Once, vec![])],
        );
        assert_eq!(m.key(KeyCode::Enter), Took::Done, "Enter arms the confirm");
        assert!(text(&m)
            .iter()
            .any(|l| l == "item-requeue? This will do item-requeue."));
        let Took::Run(label, Run::Table { name, args }) = m.key(KeyCode::Char('y')) else {
            panic!("y runs it");
        };
        assert_eq!(
            (label.as_str(), name),
            ("item-requeue ar-1", "item-requeue")
        );
        assert_eq!(args["target"], "ar-1");
    }

    #[test]
    fn a_twice_row_asks_sure_before_it_runs_and_n_goes_back() {
        let mut m = Menu::new(
            "item ar-1",
            vec![table("item-cancel", Confirm::Twice, vec![])],
        );
        assert_eq!(
            keys(&mut m, &[KeyCode::Enter, KeyCode::Char('y')]),
            Took::Done
        );
        assert!(text(&m).iter().any(|l| l.starts_with("Sure? item-cancel?")));
        assert_eq!(m.key(KeyCode::Char('n')), Took::Done);
        assert_eq!(m.step, Step::Pick, "n goes back to the list, nothing run");
        let ran = keys(&mut m, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
        assert!(matches!(
            ran,
            Took::Run(
                _,
                Run::Table {
                    name: "item-cancel",
                    ..
                }
            )
        ));
    }

    #[test]
    fn a_required_field_is_typed_before_the_confirm_and_goes_in_the_args() {
        let why = Field::new("why", "why", true);
        let mut m = Menu::new(
            "item ar-1",
            vec![table("item-return", Confirm::Once, vec![why])],
        );
        m.key(KeyCode::Enter);
        m.key(KeyCode::Enter);
        assert!(
            text(&m).iter().any(|l| l == "why is needed"),
            "an empty required field stays"
        );
        let typed: Vec<KeyCode> = "stale".chars().map(KeyCode::Char).collect();
        keys(&mut m, &typed);
        assert_eq!(
            m.key(KeyCode::Enter),
            Took::Done,
            "Enter after the field asks the confirm"
        );
        let Took::Run(_, Run::Table { args, .. }) = m.key(KeyCode::Char('y')) else {
            panic!("y runs it");
        };
        assert_eq!(args["why"], "stale");
    }

    #[test]
    fn an_off_entry_says_why_and_runs_nothing() {
        let mut e = table("hold-repo", Confirm::Once, vec![]);
        e.off = Some("no PR names a repo".into());
        let mut m = Menu::new("item ar-1", vec![e]);
        assert_eq!(m.key(KeyCode::Enter), Took::Done);
        assert_eq!(m.step, Step::Pick);
        assert!(text(&m)
            .iter()
            .any(|l| l == "hold-repo: no PR names a repo"));
        assert_eq!(m.key(KeyCode::Esc), Took::Close);
    }

    #[test]
    fn a_typed_level_sets_a_board_rows_priority_and_a_bad_one_is_refused() {
        let w = Write {
            profile: "home".into(),
            project: "lab".into(),
            owner: "agent".into(),
            verb: Verb::Tag {
                raw: "- [ ] x".into(),
                add: vec![],
                remove: vec![],
            },
        };
        let entry = |v: &str| Entry {
            label: "Priority".into(),
            describe: "set it".into(),
            confirm: Confirm::No,
            ask: None,
            danger: false,
            fields: vec![Field {
                value: v.into(),
                ..Field::new("level", "level", true)
            }],
            run: Run::Board(w.clone()),
            off: None,
        };
        let Ok(Run::Board(set)) = filled(&entry("high")) else {
            panic!("high is a priority");
        };
        assert_eq!(
            set.verb,
            hub_core::tasks::set_priority("- [ ] x", "high").unwrap()
        );
        assert_eq!(
            filled(&entry("soon")),
            Err(hub_core::tasks::NOT_A_PRIORITY.into())
        );
    }

    #[test]
    fn armed_opens_at_the_named_rows_confirm_and_none_without_it() {
        let m = Menu::new(
            "item ar-1",
            vec![
                table(
                    "item-return",
                    Confirm::Once,
                    vec![Field::new("why", "why", true)],
                ),
                table("item-cancel", Confirm::Twice, vec![]),
            ],
        );
        let armed = m
            .clone()
            .armed("item-cancel")
            .expect("the menu has a cancel");
        assert_eq!((armed.sel, armed.step), (1, Step::Sure(false)));
        assert!(m.armed("item-reopen").is_none());
    }
}
