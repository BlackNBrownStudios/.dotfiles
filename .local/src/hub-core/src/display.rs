//! UI text as typed fields: what a section says is built from a role (title, sub, chip, next,
//! note), a count or a time, never a free sentence, so every surface draws it as sent and a cap
//! is one number. A [`Shown`] has private fields and no `Deserialize`, so the only way to a
//! `Shown` is a role constructor, which cleans the words ([`text::clean`]) and fits them to the
//! role's caps. The caps and the forbidden patterns live in `[channel.ui]` of
//! `.config/comms-lint/channels.toml`, the file comms-lint grades `hub ui-text --json` by; no cap
//! is restated here. When a text is cut, `full` keeps the uncut words for the opened row
//! (ui.md rule 9). A [`Block`] is a section: its head, and a [`Body`] of facts, steps or rows,
//! with no variant that holds a sentence list. The guard is the tests below
//! (`no_prose_field_is_a_string`, its data `prose-fields.txt`), `tests/agent-web/text.test.mjs` for the web side.

use crate::{plans, text};

use agent_core::fmt;
use agent_core::lines::one_line;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The channel file the roles' caps are read from, the one comms-lint grades by.
const CHANNELS: &str = include_str!("../../../../.config/comms-lint/channels.toml");

/// What a [`Shown`] is for. The caps of each are `roles` in `[channel.ui]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// The few words that name a record: a link over its muted second line.
    Title,
    /// The muted second line: where, which, whose.
    Sub,
    /// A state in one or two words.
    Chip,
    /// What happens or is needed next.
    Next,
    /// One short remark the opened row adds.
    Note,
}

impl Role {
    pub const ALL: [Role; 5] = [Role::Title, Role::Sub, Role::Chip, Role::Next, Role::Note];

    /// The role's key in `roles`, and its name in the JSON.
    pub fn key(self) -> &'static str {
        match self {
            Role::Title => "title",
            Role::Sub => "sub",
            Role::Chip => "chip",
            Role::Next => "next",
            Role::Note => "note",
        }
    }

    pub fn of_key(key: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.key() == key)
    }

    /// The role's caps from `[channel.ui]`.
    pub fn caps(self) -> Caps {
        static CAPS: OnceLock<HashMap<Role, Caps>> = OnceLock::new();
        CAPS.get_or_init(read_caps)[&self]
    }
}

/// The longest text a role holds, 0 for no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub chars: usize,
    pub words: usize,
}

fn read_caps() -> HashMap<Role, Caps> {
    let doc: toml::Value = CHANNELS.parse().expect("channels.toml is TOML");
    let roles = &doc["channel"]["ui"]["roles"];
    Role::ALL
        .into_iter()
        .map(|r| {
            let n = |i: usize| {
                roles[r.key()][i]
                    .as_integer()
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or_else(|| {
                        panic!("[channel.ui] roles.{} needs [chars, words]", r.key())
                    })
            };
            (
                r,
                Caps {
                    chars: n(0),
                    words: n(1),
                },
            )
        })
        .collect()
}

/// Text as one role holds it. Built only by [`Shown::title`] and its siblings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shown {
    role: Role,
    text: String,
    /// The uncut words, when `text` is a cut of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    full: Option<String>,
}

impl Shown {
    /// A record's name. A board row in the `<plan> P4: <words>` shape is its words; the
    /// slash command, `type(area):` and ids a title does not need go ([`text::title`]).
    pub fn title(raw: &str) -> Shown {
        let raw = plans::words(raw);
        let t = text::title(raw);
        let whole = text::clean(raw).shown();
        Shown::fit(Role::Title, t.head(), &one_line(&whole))
    }

    /// A name its author wrote to be read whole (a report's title): cleaned as any text is (ids,
    /// tags and a `type(area):` head go), cut only at the role's caps. A board row's
    /// [`Shown::title`] also cuts at the first clause break and reads the legacy `<plan> P4:`
    /// shape; neither applies to free text an author titled.
    pub fn name(raw: &str) -> Shown {
        Shown::plain(Role::Title, raw)
    }

    pub fn sub(raw: &str) -> Shown {
        Shown::plain(Role::Sub, raw)
    }

    pub fn chip(raw: &str) -> Shown {
        Shown::plain(Role::Chip, raw)
    }

    pub fn next(raw: &str) -> Shown {
        Shown::plain(Role::Next, raw)
    }

    pub fn note(raw: &str) -> Shown {
        Shown::plain(Role::Note, raw)
    }

    /// [`Shown::note`] over each line of a list (a page's `errors`).
    pub fn notes<S: AsRef<str>>(raw: impl IntoIterator<Item = S>) -> Vec<Shown> {
        raw.into_iter().map(|s| Shown::note(s.as_ref())).collect()
    }

    /// The whole words of each, joined by `sep` (a card's one error line).
    pub fn joined(v: &[Shown], sep: &str) -> String {
        v.iter().map(Shown::full).collect::<Vec<_>>().join(sep)
    }

    fn plain(role: Role, raw: &str) -> Shown {
        let whole = one_line(&text::clean(raw).shown());
        Shown::fit(role, &whole, &whole)
    }

    /// A note led by `lead` as written (a project name, which the cleaning would take for a
    /// `docs:` head and drop), then `words` a constructor already cleaned (a title's
    /// [`Shown::full`]): neither is cleaned here, since a second clean takes the slash word a
    /// first one can leave in front (`/book passes the gate` -> `passes the gate`).
    pub fn note_led(lead: &str, words: &str) -> Shown {
        let words = one_line(words);
        let whole = [lead.trim(), words.as_str()]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(": ");
        Shown::fit(Role::Note, &whole, &whole)
    }

    /// A note kept as written, past [`one_line`] and the caps: a list of reasons whose `#high`
    /// is a word the reader ranks by, which the cleaning would take for a tag and drop.
    pub fn note_kept(raw: &str) -> Shown {
        Shown::note_led("", raw)
    }

    /// A text kept as its author wrote it, spacing and line breaks too (a setting's conf comment
    /// block, a page part's `path  branch`): `text` is its one-line cut, `full` the text as is.
    pub fn note_lines(raw: &str) -> Shown {
        let raw = raw.trim();
        Shown::fit(Role::Note, &one_line(raw), raw)
    }

    /// This note with a headed block of lines under it, kept line by line (a card's `counted`).
    pub fn with_lines(&self, head: &str, lines: &[&str]) -> Shown {
        Shown::note_lines(&format!("{}\n{head}\n{}", self.full(), lines.join("\n")))
    }

    /// [`Shown::note`] ending in `tail` (a count it must keep): the words before it are cut to
    /// leave the tail room under the caps, so a long text never cuts the count off.
    pub fn note_ending(raw: &str, tail: &str) -> Shown {
        let head = one_line(&text::clean(raw).shown());
        if tail.is_empty() {
            return Shown::fit(Role::Note, &head, &head);
        }
        let room = |cap: usize, used: usize| {
            if cap == 0 {
                0
            } else {
                cap.saturating_sub(used).max(1)
            }
        };
        let caps = Role::Note.caps();
        let caps = Caps {
            chars: room(caps.chars, tail.chars().count() + 1),
            words: room(caps.words, tail.split_whitespace().count()),
        };
        let cut = Shown::fit_in(Role::Note, caps, &head, &head);
        let text = format!("{} {tail}", cut.text).trim().to_string();
        let whole = format!("{head} {tail}").trim().to_string();
        Shown {
            role: Role::Note,
            full: (text != whole).then_some(whole),
            text,
        }
    }

    /// `text` cut to the role's caps; `whole` is what it was cut from.
    fn fit(role: Role, text: &str, whole: &str) -> Shown {
        Shown::fit_in(role, role.caps(), text, whole)
    }

    /// `text` cut to `caps`; `whole` is what it was cut from.
    fn fit_in(role: Role, caps: Caps, text: &str, whole: &str) -> Shown {
        // No words is one value under every role, the default: a field a record leaves out reads
        // as that, so it writes and reads back the same (agent-web's kept reads).
        if text.is_empty() && whole.is_empty() {
            return Shown::default();
        }
        let mut out = text.to_string();
        let words: Vec<&str> = out.split_whitespace().collect();
        let too_many = caps.words > 0 && words.len() > caps.words;
        if too_many {
            out = words[..caps.words].join(" ");
        }
        // A chip is a state, so it is cut with no "..." after it.
        if too_many && role != Role::Chip {
            out = format!("{}...", out.trim_end_matches([',', ';', ':', '.']));
        }
        if caps.chars > 0 && out.chars().count() > caps.chars {
            out = if role == Role::Chip {
                out.chars().take(caps.chars).collect()
            } else {
                text::cap(&out, caps.chars)
            };
        }
        let full = (out != whole).then(|| whole.to_string());
        Shown {
            role,
            text: out,
            full,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn role(&self) -> Role {
        self.role
    }

    /// The uncut words: `text` when nothing was cut.
    pub fn full(&self) -> &str {
        self.full.as_deref().unwrap_or(&self.text)
    }

    /// No words: a part with nothing to say sends this, and a surface draws nothing for it.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// No words, as a note. A struct that derives `Default` holds this until its builder sets the
/// field through a role constructor, which sets the role.
impl Default for Shown {
    fn default() -> Shown {
        Shown {
            role: Role::Note,
            text: String::new(),
            full: None,
        }
    }
}

impl std::fmt::Display for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq<str> for Shown {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for Shown {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<String> for Shown {
    fn eq(&self, other: &String) -> bool {
        self.text == *other
    }
}

/// A [`Shown`] sent as its whole text, a plain string (`#[serde(serialize_with =
/// "display::as_text")]`), for a reader outside the hub whose schema holds a string and that has
/// no second field to open: the Tilecast widget document, the bar the waybar and Home Assistant
/// read off MQTT.
pub fn as_text<S: serde::Serializer>(s: &Shown, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_str(s.full())
}

/// [`as_text`] for an optional one: its whole text, or `null` (the bar's `drain`).
pub fn as_text_opt<S: serde::Serializer>(s: &Option<Shown>, ser: S) -> Result<S::Ok, S::Error> {
    match s {
        Some(s) => ser.serialize_some(s.full()),
        None => ser.serialize_none(),
    }
}

/// A page's `errors`: `note` pushes one line as a [`Shown::note`].
pub trait Notes {
    fn note(&mut self, raw: impl AsRef<str>);
}

impl Notes for Vec<Shown> {
    fn note(&mut self, raw: impl AsRef<str>) {
        self.push(Shown::note(raw.as_ref()));
    }
}

/// [`as_text`] for a list: each [`Shown`] sent as its whole text (the bar's `errors`, which
/// waybar's chain.sh reads as strings).
pub fn as_texts<S: serde::Serializer>(v: &[Shown], ser: S) -> Result<S::Ok, S::Error> {
    ser.collect_seq(v.iter().map(Shown::full))
}

/// A string a record is read from, made a [`Shown`] by its role constructor as it is read
/// (`#[serde(deserialize_with = "display::read::title")]`), so a record parsed from another
/// tool's JSON never holds a prose `String`.
pub mod read {
    use super::{Role, Shown};
    use serde::{Deserialize, Deserializer};

    /// The words a field holds: another tool's plain string, cleaned and cut by the role's
    /// constructor, or the `{role, text, full}` a [`Shown`] serializes as, so a record the hub
    /// wrote reads back. A written one was cleaned when it was built, so it is only cut again
    /// under the reader's role, never cleaned twice: a clean that took a `type(area):` head off
    /// can leave a slash word in front (`/book passes ...`) that a second clean would take too,
    /// and agent-web dropped every kept builds read holding one (2026-12-07). A field is written
    /// and read under one role, so the serialized `role` is not consulted. Why it reads both:
    /// `boards::state` writes the asks to JSON and `home::ask_need` reads them back; a
    /// string-only reader failed every ask, which dropped its judge level, and every levelled
    /// question went back on Needs you (2026-11-30).
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Plain(String),
        Written { text: String, full: Option<String> },
    }

    impl Raw {
        /// As `role` holds it: a plain string through `make`, the role's constructor, and a
        /// written value cut again under `role` with no second clean.
        fn shown(self, role: Role, make: fn(&str) -> Shown) -> Shown {
            match self {
                Raw::Plain(s) => make(&s),
                Raw::Written { text, full } => {
                    let whole = full.as_deref().unwrap_or(&text);
                    Shown::fit(role, &text, whole)
                }
            }
        }
    }

    fn with<'de, D: Deserializer<'de>>(
        d: D,
        role: Role,
        make: fn(&str) -> Shown,
    ) -> Result<Shown, D::Error> {
        Ok(Raw::deserialize(d)?.shown(role, make))
    }

    pub fn title<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Title, Shown::title)
    }

    pub fn name<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Title, Shown::name)
    }

    /// A session prompt's first line as a name: a log pasted under it is not its name.
    pub fn first_line<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        Ok(
            Raw::deserialize(d)?
                .shown(Role::Title, |s| Shown::name(s.lines().next().unwrap_or(""))),
        )
    }

    pub fn sub<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Sub, Shown::sub)
    }

    pub fn next<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Next, Shown::next)
    }

    pub fn note<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Note, Shown::note)
    }

    pub fn chip<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Chip, Shown::chip)
    }

    fn list<'de, D: Deserializer<'de>>(
        d: D,
        role: Role,
        make: fn(&str) -> Shown,
    ) -> Result<Vec<Shown>, D::Error> {
        Ok(Vec::<Raw>::deserialize(d)?
            .into_iter()
            .map(|r| r.shown(role, make))
            .collect())
    }

    /// [`note`] for a list of them.
    pub fn notes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Shown>, D::Error> {
        list(d, Role::Note, Shown::note)
    }

    /// [`Shown::note_kept`] read from a snapshot.
    pub fn note_kept<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Note, Shown::note_kept)
    }

    /// [`Shown::note_lines`] read from a snapshot.
    pub fn note_lines<'de, D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        with(d, Role::Note, Shown::note_lines)
    }

    /// [`note_kept`] for a list of them.
    pub fn notes_kept<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Shown>, D::Error> {
        list(d, Role::Note, Shown::note_kept)
    }

    /// [`next`] for a list of them.
    pub fn nexts<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Shown>, D::Error> {
        list(d, Role::Next, Shown::next)
    }

    /// [`name`] for a list of them.
    pub fn names<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Shown>, D::Error> {
        list(d, Role::Title, Shown::name)
    }

    fn with_opt<'de, D: Deserializer<'de>>(
        d: D,
        role: Role,
        make: fn(&str) -> Shown,
    ) -> Result<Option<Shown>, D::Error> {
        Ok(Option::<Raw>::deserialize(d)?.map(|r| r.shown(role, make)))
    }

    /// [`note`] for an optional field: null or absent reads None (with `#[serde(default)]`).
    pub fn note_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Note, Shown::note)
    }

    /// [`Shown::note_lines`] for an optional field, read as `note_opt` is.
    pub fn note_lines_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Note, Shown::note_lines)
    }

    /// [`Shown::note_kept`] for an optional field, read as `note_opt` is.
    pub fn note_kept_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Note, Shown::note_kept)
    }

    /// [`name`] for an optional field, read as `note_opt` is.
    pub fn name_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Title, Shown::name)
    }

    /// [`sub`] for an optional field, read as `note_opt` is.
    pub fn sub_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Sub, Shown::sub)
    }

    /// [`chip`] for an optional field, read as `note_opt` is.
    pub fn chip_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Chip, Shown::chip)
    }

    /// [`next`] for an optional field, read as `note_opt` is.
    pub fn next_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Shown>, D::Error> {
        with_opt(d, Role::Next, Shown::next)
    }
}

/// A number with its unit: `3 phases`, `1 phase`, `0/1 phases`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Count {
    n: u64,
    of: Option<u64>,
    unit: &'static str,
}

impl Count {
    pub fn of(n: u64, unit: &'static str) -> Count {
        Count { n, of: None, unit }
    }

    pub fn out_of(n: u64, of: u64, unit: &'static str) -> Count {
        Count {
            n,
            of: Some(of),
            unit,
        }
    }

    /// The count as a cell says it. A unit takes an `s` unless it is one (`1 phase`), or is
    /// out of something (`0/1 phases`).
    pub fn shown(&self) -> String {
        match self.of {
            Some(of) => format!("{}/{of} {}s", self.n, self.unit),
            None => fmt::counted(self.n as usize, self.unit),
        }
    }
}

/// A time, exact: a clock time beside a row (`14:05`), or how long ago (`5m ago`), with the
/// epoch for the ISO time a hover shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct When {
    epoch: i64,
    text: String,
}

impl When {
    /// The local clock time of `epoch`.
    pub fn clock(epoch: i64) -> When {
        When::local(epoch, "%H:%M")
    }

    /// The local weekday and clock time of `epoch` (`Thu 18:00`), for a time up to a week off.
    pub fn day_clock(epoch: i64) -> When {
        When::local(epoch, "%a %H:%M")
    }

    fn local(epoch: i64, format: &str) -> When {
        use chrono::{Local, TimeZone};
        let text = Local
            .timestamp_opt(epoch, 0)
            .single()
            .map_or_else(String::new, |t| t.format(format).to_string());
        When { epoch, text }
    }

    /// How long before `now` it was.
    pub fn ago(epoch: i64, now: i64) -> When {
        When {
            epoch,
            text: format!("{} ago", fmt::age(now - epoch)),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// A fact: a short label and its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Fact {
    #[serde(deserialize_with = "read::chip")]
    pub label: Shown,
    #[serde(deserialize_with = "read::note")]
    pub value: Shown,
}

/// `Age: p90 2.8d, oldest 3.8d, limit 12h00m`, for a surface that draws a fact as one line.
impl std::fmt::Display for Fact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.label.full(), self.value.full())
    }
}

/// What a section holds. There is no variant for a list of sentences: a record is a row of
/// cells, a status is facts, a plan is steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "items", rename_all = "lowercase")]
pub enum Body {
    Facts(Vec<Fact>),
    Steps(Vec<Shown>),
    Rows(Vec<Vec<Shown>>),
}

impl Body {
    /// `(label, value)` pairs, the label a chip and the value a note.
    pub fn facts(pairs: &[(&str, &str)]) -> Body {
        Body::Facts(
            pairs
                .iter()
                .map(|(l, v)| Fact {
                    label: Shown::chip(l),
                    value: Shown::note(v),
                })
                .collect(),
        )
    }

    pub fn steps(steps: &[&str]) -> Body {
        Body::Steps(steps.iter().map(|s| Shown::next(s)).collect())
    }
}

/// A section: its head and its body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Block {
    head: Shown,
    body: Body,
}

impl Block {
    pub fn new(head: &str, body: Body) -> Block {
        Block {
            head: Shown::title(head),
            body,
        }
    }
}

/// The page fields that carry words a person reads, and the role each fills: the guard walks
/// a page's JSON by these names. A `pub` struct field of one of these names is a [`Shown`], never
/// a `String`, `Option<String>` or `Vec<String>` (`no_prose_field_is_a_string`, which refuses raw text under any name).
pub const FIELD_ROLES: &[(&str, Role)] = &[
    ("title", Role::Title),
    ("summary", Role::Sub),
    ("says", Role::Note),
    ("note", Role::Note),
    ("headline", Role::Note),
    ("holds_line", Role::Note),
    ("what", Role::Note),
    ("next", Role::Next),
    ("needs", Role::Next),
    ("decisions", Role::Next),
    ("landed", Role::Note),
    ("by_project", Role::Note),
    ("builds", Role::Note),
    ("overnight", Role::Note),
    ("money", Role::Note),
    ("details", Role::Note),
    ("errors", Role::Note),
];

/// One text a page sends: where it is, the role it fills and its words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub path: String,
    pub role: Role,
    /// The words as the page sent them, uncut, for the lint to grade: a [`Shown`] would clean and
    /// cut them again, so a raw string over its caps would pass. Only [`walk`] makes one.
    text: String,
}

impl Text {
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Every text in `page`: a [`Shown`] by its own role, else a string in a [`FIELD_ROLES`] field
/// (or an array of strings in one) by that field's role. `path` is the page's name.
pub fn walk(path: &str, page: &Value) -> Vec<Text> {
    let mut out = Vec::new();
    visit(path, page, None, &mut out);
    out
}

fn visit(path: &str, v: &Value, role: Option<Role>, out: &mut Vec<Text>) {
    match v {
        Value::Object(m) => {
            let shown = m
                .get("role")
                .and_then(Value::as_str)
                .and_then(Role::of_key)
                .zip(m.get("text").and_then(Value::as_str));
            if let Some((role, text)) = shown {
                if !text.trim().is_empty() {
                    out.push(Text {
                        path: path.to_string(),
                        role,
                        text: text.to_string(),
                    });
                }
                return;
            }
            for (k, v) in m {
                let role = FIELD_ROLES.iter().find(|(f, _)| f == k).map(|(_, r)| *r);
                visit(&format!("{path}.{k}"), v, role, out);
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                visit(&format!("{path}[{i}]"), v, role, out);
            }
        }
        Value::String(s) => {
            let words = heading_words(s).unwrap_or(s);
            if let Some(role) = role.filter(|_| !words.trim().is_empty()) {
                out.push(Text {
                    path: path.to_string(),
                    role,
                    text: words.to_string(),
                });
            }
        }
        _ => {}
    }
}

/// The words of a `### Infra` heading line, the layout a briefing's details group by: the marker
/// is no text a person reads, the words after it are, so they are graded without it.
fn heading_words(s: &str) -> Option<&str> {
    s.trim_start().strip_prefix("### ").map(str::trim)
}

/// The records `hub ui-text --json` prints, one JSON object per text, stamped `ts` for
/// comms-lint's command source.
pub fn records(pages: &[(&str, Value)], ts: &str) -> Vec<Value> {
    pages
        .iter()
        .flat_map(|(name, page)| walk(name, page))
        .map(
            |t| serde_json::json!({"ts": ts, "path": t.path, "role": t.role.key(), "text": t.text}),
        )
        .collect()
}

/// comms-lint as the tests run it: the one grader of `[channel.ui]` and the briefing channels.
#[cfg(test)]
pub(crate) mod grader {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// comms-lint's finding codes for `text` under `args` (`--channel ui --role next`). It panics
    /// when python3 or comms-lint cannot run, so a missing grader fails the test, never passes it.
    pub(crate) fn grade(args: &[&str], text: &str) -> Vec<String> {
        let mut p = Command::new("python3")
            .arg(repo().join(".local/bin/comms-lint"))
            .args(args)
            .arg("-")
            .env(
                "COMMS_CHANNELS",
                repo().join(".config/comms-lint/channels.toml"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("python3 must run comms-lint");
        p.stdin
            .take()
            .expect("piped stdin")
            .write_all(text.as_bytes())
            .expect("write to comms-lint");
        let out = p.wait_with_output().expect("comms-lint exits");
        assert!(
            matches!(out.status.code(), Some(0 | 1)),
            "comms-lint failed on {text:?}"
        );
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().split(':').next().map(String::from))
            .filter(|c| !c.is_empty() && !c.contains(' '))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;
    use std::path::{Path, PathBuf};

    /// The findings for `text` in `role` of the `ui` channel.
    fn lint(role: Role, text: &str) -> Vec<String> {
        grader::grade(&["--channel", "ui", "--role", role.key()], text)
    }

    /// The pre-fix strings the human's screenshots showed.
    const SESSION_PROMPT: &str = "/one-shot ucp-2697: PerfRun.SwapTo waits for launcher.Current.id == 'apociseum' while the run is still starting up and the scene is not yet loaded";
    const PHASE_ROW: &str =
        "pasted-content-id-6b1b-l-wondrous-moon P4: Lab status writer for the private repo";
    const RUN_ON: &str = "Done: P1 and P2 merged. Doing: P3 type and guard in review. Next: P4 briefing. Needs you: the role caps";

    /// A field read through `read::title`, for the test below.
    #[derive(Deserialize)]
    struct Titled {
        #[serde(deserialize_with = "read::title")]
        t: Shown,
    }

    #[test]
    fn a_shown_the_hub_wrote_reads_back_from_its_json() {
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen";
        let cut = Shown::title(long);
        assert_ne!(cut.text(), cut.full(), "the fixture must be a cut title");
        // The writer's own shape, with a `full`: read back whole, as the writer held it.
        let back: Titled =
            serde_json::from_value(json!({ "t": serde_json::to_value(&cut).unwrap() })).unwrap();
        assert_eq!(back.t, cut);
        // The same words with no `full`, and another tool's plain string.
        let text_only: Titled =
            serde_json::from_value(json!({ "t": { "role": "title", "text": "Short one" } }))
                .unwrap();
        assert_eq!(text_only.t, Shown::title("Short one"));
        let plain: Titled = serde_json::from_value(json!({ "t": long })).unwrap();
        assert_eq!(plain.t, cut);
        // Neither shape: an error, not an empty title.
        assert!(serde_json::from_value::<Titled>(json!({ "t": null })).is_err());
    }

    /// A setting's `why` is its conf's comment block, drawn with its line breaks
    /// (`.sdet .why { white-space: pre-line }`): its whole words keep their lines, ticks and ids.
    #[test]
    fn a_registry_text_keeps_its_lines_whole() {
        let why = "2026-11-02: cut to 3 (`pace.conf`, ar-1234)\n2026-11-09: back to 4";
        let s = Shown::note_lines(why);
        assert_eq!(s.full(), why);
        assert!(!s.text().contains('\n'), "{}", s.text());
        let one = Shown::note_lines("a short `line`");
        assert_eq!(
            (one.text(), one.full()),
            ("a short `line`", "a short `line`")
        );
    }

    /// A name cleaned of its `type(area):` head can lead with a slash word (`/book passes ...`,
    /// a page, not a command). Read back, it is not cleaned again, so agent-web's kept builds read
    /// writes back the same (razer dropped builds.json for these runs, 2026-12-07).
    #[test]
    fn a_written_value_reads_back_without_a_second_clean() {
        type Read = fn(serde_json::Value) -> Result<Shown, serde_json::Error>;
        type Make = fn(&str) -> Shown;
        let reads: [(Make, Read); 6] = [
            (Shown::name, |v| read::name(v)),
            (Shown::title, |v| read::title(v)),
            (Shown::sub, |v| read::sub(v)),
            (Shown::chip, |v| read::chip(v)),
            (Shown::next, |v| read::next(v)),
            (Shown::note, |v| read::note(v)),
        ];
        for (make, read) in reads {
            for raw in [
                "feat(data): /book passes mu, basket sigma and record years into book.budget (tr-504)",
                "feat(ui): /accounts Venues table fits 1280; checks one cut line each, \u{2026}",
                "fix(review): /code-review high findings on the P7 dedupe",
                // Over every role's word and char caps, so the read-back cuts a cut text.
                "feat(web): /desk page with lot size notes, best dry run per day and weather bets, \
                 each with its own table of fills, fees, slippage and the venue it ran on today",
            ] {
                let s = make(raw);
                let back = read(serde_json::to_value(&s).unwrap()).unwrap();
                assert_eq!(back, s, "{raw}");
            }
        }
    }

    #[test]
    fn no_words_is_the_default_under_every_role_so_an_absent_field_reads_back() {
        for empty in [
            Shown::title(""),
            Shown::name(" "),
            Shown::next(""),
            Shown::chip(""),
        ] {
            assert_eq!(empty, Shown::default());
        }
        // The default a record that leaves the field out holds reads back as itself.
        let wrote = json!({ "t": serde_json::to_value(Shown::default()).unwrap() });
        assert_eq!(
            serde_json::from_value::<Titled>(wrote).unwrap().t,
            Shown::default()
        );
        // negative control: words keep their role
        assert_eq!(Shown::next("prod").role(), Role::Next);
    }

    #[test]
    fn the_roles_read_their_caps_from_channels_toml() {
        assert_eq!(
            Role::Title.caps(),
            Caps {
                chars: 80,
                words: 10
            }
        );
        assert_eq!(Role::Chip.caps().words, 2);
        for r in Role::ALL {
            assert!(r.caps().chars > 0, "{} has no char cap", r.key());
        }
    }

    #[test]
    fn a_title_cut_by_the_word_cap_still_fits_the_char_cap_with_its_dots() {
        // Ten words of 7 or 8 chars come to about 79 chars, and the cut adds "...".
        let raw = "alphabe bravois charlie deltaon echofox foxtrot golfbal hotelie india99 julie9 extraword";
        let t = Shown::title(raw);
        assert!(t.text().chars().count() <= 80, "{}", t.text());
        assert!(t.text().split_whitespace().count() <= 10, "{}", t.text());
        assert!(t.text().ends_with("..."), "{}", t.text());
        assert_eq!(t.full(), raw);
    }

    #[test]
    fn a_session_prompt_is_cut_to_a_title_and_keeps_its_words_in_full() {
        let t = Shown::title(SESSION_PROMPT);
        assert!(!t.text().starts_with('/'), "{}", t.text());
        assert!(t.text().chars().count() <= 80 && t.text().split_whitespace().count() <= 10);
        assert!(t.text().ends_with("..."), "{}", t.text());
        assert!(t.full().starts_with("PerfRun.SwapTo waits"));
        assert!(t.full().contains("scene is not yet loaded"));
    }

    #[test]
    fn a_phase_row_is_its_words_not_its_plan_slug() {
        let t = Shown::title(PHASE_ROW);
        assert_eq!(t.text(), "Lab status writer for the private repo");
        assert_eq!(t.full(), t.text());
    }

    #[test]
    fn a_chip_is_two_words_and_is_never_cut_with_dots() {
        let c = Shown::chip("waiting on the human to answer");
        assert_eq!(c.text(), "waiting on");
        assert_eq!(c.full(), "waiting on the human to answer");
        assert_eq!(Shown::chip("running").full(), "running");
    }

    #[test]
    fn nothing_cut_leaves_no_full() {
        let v = serde_json::to_value(Shown::sub("Lab status")).unwrap();
        assert_eq!(v, json!({"role": "sub", "text": "Lab status"}));
    }

    #[test]
    fn a_led_note_keeps_its_lead_and_cleans_nothing_twice() {
        let n = Shown::note_led("ci", Shown::title("fix(hub): Do d (ar-1)").full());
        assert_eq!(n.text(), "ci: Do d");
        let cleaned = Shown::title("fix(book): /book passes the gate");
        assert_eq!(cleaned.full(), "/book passes the gate");
        assert_eq!(
            Shown::note_led("book", cleaned.full()).text(),
            "book: /book passes the gate"
        );
        assert_eq!(Shown::note_led("docs", "").text(), "docs");
        assert_eq!(Shown::note_led("", "Do d"), Shown::note("Do d"));
    }

    #[test]
    fn a_note_ending_keeps_its_tail_under_the_cap() {
        let tail = "(2 failed 24h)";
        let short = Shown::note_ending("ran ok", tail);
        assert_eq!(
            (short.text(), short.full()),
            ("ran ok (2 failed 24h)", "ran ok (2 failed 24h)")
        );
        let long = Shown::note_ending(&"word ".repeat(80), tail);
        assert!(long.text().ends_with("... (2 failed 24h)"), "{long:?}");
        assert!(long.text().chars().count() <= Role::Note.caps().chars);
        assert!(long.full().ends_with("word (2 failed 24h)"));
        assert_eq!(Shown::note_ending("", tail).text(), tail);
        assert_eq!(Shown::note_ending("ran ok", ""), Shown::note("ran ok"));
    }

    #[test]
    fn a_count_carries_its_unit_and_a_time_is_exact() {
        assert_eq!(Count::of(1, "phase").shown(), "1 phase");
        assert_eq!(Count::of(3, "phase").shown(), "3 phases");
        assert_eq!(Count::out_of(0, 1, "phase").shown(), "0/1 phases");
        assert_eq!(When::ago(1000, 1300).text(), "5m ago");
        assert_eq!(When::clock(0).text().len(), 5);
    }

    #[test]
    fn a_body_has_no_sentence_list() {
        let b = Block::new(
            "fix(x): Lab status",
            Body::facts(&[("Done", "P1 and P2 merged"), ("Next", "P4 briefing")]),
        );
        let v = serde_json::to_value(&b).unwrap();
        assert_eq!(v["head"]["text"], "Lab status");
        assert_eq!(v["body"]["kind"], "facts");
        assert_eq!(v["body"]["items"][0]["label"]["role"], "chip");
        assert_eq!(v["body"]["items"][1]["value"]["text"], "P4 briefing");
    }

    #[test]
    fn walk_reads_shown_objects_and_the_prose_fields_of_a_page() {
        let page = json!({
            "needs": [{"title": "Answer the ask", "id": "ar-1", "text": "ignored"}],
            "running": [{"title": Shown::title("Fix it"), "slug": "x", "summary": Shown::default()}],
            "headline": "Two things need you.",
            "money": ["Spent $3"],
            "count": 4,
        });
        let got: Vec<(String, Role, String)> = walk("home", &page)
            .into_iter()
            .map(|t| (t.path, t.role, t.text))
            .collect();
        assert!(got.contains(&(
            "home.needs[0].title".into(),
            Role::Title,
            "Answer the ask".into()
        )));
        assert!(got.contains(&("home.running[0].title".into(), Role::Title, "Fix it".into())));
        assert!(got.contains(&(
            "home.headline".into(),
            Role::Note,
            "Two things need you.".into()
        )));
        assert!(got.contains(&("home.money[0]".into(), Role::Note, "Spent $3".into())));
        assert_eq!(got.len(), 4, "{got:?}");
    }

    #[test]
    fn walk_reads_a_heading_without_its_marker() {
        let page = json!({"details": ["### Infra", "", "  ### Also", "###", "- chain-lag tripped at 14:01", "#1 is a tag"]});
        let got: Vec<String> = walk("briefing", &page)
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(
            got,
            [
                "Infra",
                "Also",
                "###",
                "- chain-lag tripped at 14:01",
                "#1 is a tag"
            ]
        );
    }

    /// Fakes of the pages agent-web and the TUI draw, built the way the builders build them.
    fn fake_pages() -> Vec<(&'static str, Value)> {
        let briefing = crate::briefing::Briefing {
            headline: Shown::note("Two things need you."),
            needs: vec![Shown::next("Answer the ask in the dotfiles session")],
            decisions: vec![Shown::next("Take yes on: ship it? (dotfiles, 2h, ask a1)")],
            landed: vec![Shown::note("Merged 4 changes")],
            ..Default::default()
        };
        let row = crate::tasks::Row {
            title: Shown::title(SESSION_PROMPT),
            summary: Shown::sub("Plan P3"),
            ..Default::default()
        };
        let home = crate::home::Home {
            proposals: vec![crate::proposals::Proposal {
                title: Shown::title(PHASE_ROW),
                ..Default::default()
            }],
            errors: vec![Shown::note(
                "Could not read the queue. Reload, or check agent-web's log.",
            )],
            ..Default::default()
        };
        vec![
            ("home", serde_json::to_value(home).unwrap()),
            (
                "board",
                json!({"rows": [serde_json::to_value(row).unwrap()]}),
            ),
            ("briefing", serde_json::to_value(briefing).unwrap()),
        ]
    }

    #[test]
    fn every_text_the_fake_pages_send_passes_its_roles_lint() {
        let texts: Vec<Text> = fake_pages().iter().flat_map(|(n, p)| walk(n, p)).collect();
        assert!(texts.len() >= 7, "{texts:?}");
        for t in &texts {
            let f = lint(t.role, &t.text);
            assert!(f.is_empty(), "{}: {:?} -> {f:?}", t.path, t.text);
        }
    }

    #[test]
    fn negative_control_the_pre_fix_strings_fail_the_lint() {
        let fails = |role, text: &str, code: &str| {
            let f = lint(role, text);
            assert!(f.iter().any(|c| c == code), "{text:?}: {f:?}");
        };
        fails(Role::Title, SESSION_PROMPT, "forbid");
        fails(Role::Title, SESSION_PROMPT, "too-long");
        fails(Role::Title, PHASE_ROW, "forbid");
        fails(Role::Note, RUN_ON, "run-on");
        // What the constructors make of the same strings is clean.
        for (role, raw) in [(Role::Title, SESSION_PROMPT), (Role::Title, PHASE_ROW)] {
            let s = Shown::title(raw);
            assert_eq!(s.role(), role);
            let f = lint(role, s.text());
            assert!(f.is_empty(), "{:?}: {f:?}", s.text());
        }
    }

    /// The `pub <name>: <type>,` fields of `code` (a source file above its tests) that are raw
    /// text: a `String`, `Cow<'static, str>`, or an `Option` or `Vec` of one. A `pub(crate)` or
    /// `pub(super)` field counts, and a trailing `//` comment is ignored.
    fn raw_text_fields(code: &str) -> Vec<(&str, &str)> {
        const RAW: [&str; 7] = [
            "String",
            "Option<String>",
            "Vec<String>",
            "Option<Vec<String>>",
            "Cow<'static, str>",
            "Option<Cow<'static, str>>",
            "Vec<Cow<'static, str>>",
        ];
        code.lines()
            .filter_map(|l| {
                let rest = l.split("//").next()?.trim().strip_prefix("pub")?;
                let rest = match rest.strip_prefix('(') {
                    Some(r) => r.split_once(')')?.1,
                    None => rest,
                };
                let (name, ty) = rest.strip_prefix(' ')?.split_once(": ")?;
                let ident = name
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '#');
                let ty = ty.trim().strip_suffix(',')?;
                (ident && RAW.contains(&ty)).then_some((name, ty))
            })
            .collect()
    }

    /// `src` above its tests module: the first `#[cfg(test)]` line that is followed by `mod tests`.
    fn code_above_tests(src: &str) -> String {
        let mut out = String::new();
        let mut cfg_test = false;
        for l in src.lines() {
            let t = l.trim();
            if cfg_test && t.starts_with("mod tests") {
                break;
            }
            out.push_str(l);
            out.push('\n');
            cfg_test = t == "#[cfg(test)]";
        }
        out
    }

    /// The guard's data: the names that are keys, and the raw fields still open per file.
    struct ProseList {
        keys: Vec<String>,
        open: HashMap<(String, String), usize>,
    }

    fn parse_prose_list(list: &str) -> ProseList {
        let mut out = ProseList {
            keys: Vec::new(),
            open: HashMap::new(),
        };
        for l in list
            .lines()
            .map(|l| {
                if l.trim().starts_with('#') {
                    ""
                } else {
                    l.split(" #").next().unwrap_or("").trim()
                }
            })
            .filter(|l| !l.is_empty())
        {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w.as_slice() {
                ["key", name] => out.keys.push((*name).to_string()),
                ["open", file, name, n] => {
                    let n = n
                        .parse()
                        .unwrap_or_else(|_| panic!("prose-fields.txt: bad count in {l:?}"));
                    let dup = out
                        .open
                        .insert(((*file).to_string(), (*name).to_string()), n);
                    assert!(
                        dup.is_none(),
                        "prose-fields.txt: {file} {name} is listed twice"
                    );
                }
                _ => panic!("prose-fields.txt: unreadable line {l:?}"),
            }
        }
        out
    }

    /// What is wrong with the raw text fields of the files in `files` (relative path, code above
    /// its tests) against `list`: a field that is neither a key name nor listed open, and a
    /// listed entry that counts more fields than the file holds, so the list only shrinks.
    fn prose_field_problems(files: &[(String, String)], list: &ProseList) -> Vec<String> {
        let mut found: HashMap<(String, String), usize> = HashMap::new();
        for (rel, code) in files {
            for (name, _) in raw_text_fields(code) {
                if !list.keys.iter().any(|k| k == name) {
                    *found.entry((rel.clone(), name.to_string())).or_default() += 1;
                }
            }
        }
        let mut out = Vec::new();
        for ((rel, name), n) in &found {
            let open = list
                .open
                .get(&(rel.clone(), name.clone()))
                .copied()
                .unwrap_or(0);
            if *n > open {
                out.push(format!(
                    "{rel}: `{name}` is raw text ({n} found, {open} listed): send a display::Shown, or a Count, When or Block; \
                     a field that holds an id, path, key or time is a `key` name in prose-fields.txt"
                ));
            }
        }
        for ((rel, name), open) in &list.open {
            let n = found
                .get(&(rel.clone(), name.clone()))
                .copied()
                .unwrap_or(0);
            if n < *open {
                out.push(format!("{rel}: `{name}` lists {open} raw fields but holds {n}: lower or remove the entry in prose-fields.txt"));
            }
        }
        out.sort();
        out
    }

    /// Every hub-core source file under `src`, as (path under `src`, its code above the tests).
    fn source_files() -> Vec<(String, String)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files: Vec<PathBuf> = Vec::new();
        let mut todo = vec![dir.clone()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        files
            .iter()
            .map(|p| {
                let src = std::fs::read_to_string(p).unwrap();
                let code = code_above_tests(&src);
                (
                    p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned(),
                    code,
                )
            })
            .collect()
    }

    fn prose_list() -> ProseList {
        parse_prose_list(
            &std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("prose-fields.txt"),
            )
            .unwrap(),
        )
    }

    #[test]
    fn no_prose_field_is_a_string() {
        let bad = prose_field_problems(&source_files(), &prose_list());
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn a_field_role_name_is_never_a_key() {
        let list = prose_list();
        for (name, _) in FIELD_ROLES {
            assert!(
                !list.keys.iter().any(|k| k == name),
                "`{name}` is a FIELD_ROLES name, not a key"
            );
        }
    }

    /// The OPEN list holds no FIELD_ROLES name: every field a role names is a `Shown` in every
    /// file, so a new raw `note` or `errors` fails the guard instead of joining a listed count.
    #[test]
    fn a_field_role_name_is_never_open() {
        let list = prose_list();
        let mut open: Vec<String> = list
            .open
            .keys()
            .filter(|(_, name)| FIELD_ROLES.iter().any(|(r, _)| r == name))
            .map(|(file, name)| format!("{file} {name}"))
            .collect();
        open.sort();
        assert!(
            open.is_empty(),
            "FIELD_ROLES names still open in prose-fields.txt, move each to Shown:\n{}",
            open.join("\n")
        );
    }

    /// The briefing `Area` as it was before its `line` and `details` moved to `Shown`: a `line` and a
    /// `Vec<String>` of details, names the old guard never read as a `Vec` or outside FIELD_ROLES.
    const AREA_BEFORE: &str =
        "pub struct Area {\n    pub name: &'static str,\n    pub level: Level,\n    \
        pub line: String,\n    pub details: Vec<String>,\n    pub link: &'static str,\n}\n";
    const AREA_AFTER: &str =
        "pub struct Area {\n    pub name: &'static str,\n    pub level: Level,\n    \
        pub line: Shown,\n    pub details: Vec<Shown>,\n    pub link: &'static str,\n}\n";

    #[test]
    fn negative_control_the_guard_fails_on_the_briefing_area_before_its_move() {
        let list = parse_prose_list("key id\nkey level\n");
        let before = prose_field_problems(&[("briefing.rs".into(), AREA_BEFORE.into())], &list);
        assert_eq!(before.len(), 2, "{before:?}");
        assert!(
            before[0].contains("`details`") && before[1].contains("`line`"),
            "{before:?}"
        );
        assert!(
            prose_field_problems(&[("briefing.rs".into(), AREA_AFTER.into())], &list).is_empty()
        );
    }

    #[test]
    fn negative_control_every_raw_text_type_fails_under_any_name() {
        let list = parse_prose_list("key id\n");
        for ty in [
            "String",
            "Option<String>",
            "Vec<String>",
            "Option<Vec<String>>",
            "Cow<'static, str>",
            "Option<Cow<'static, str>>",
            "Vec<Cow<'static, str>>",
        ] {
            let code = format!("pub struct S {{\n    pub blurb: {ty},\n    pub id: {ty},\n}}\n");
            let bad = prose_field_problems(&[("s.rs".into(), code)], &list);
            assert_eq!(bad.len(), 1, "{ty}: {bad:?}");
            assert!(bad[0].contains("`blurb`"), "{ty}: {bad:?}");
        }
        // A typed text, a count and a block are not raw text.
        let ok = "pub struct S {\n    pub blurb: Shown,\n    pub rows: Vec<Shown>,\n    pub n: usize,\n    pub at: When,\n}\n";
        assert!(prose_field_problems(&[("s.rs".into(), ok.into())], &list).is_empty());
    }

    #[test]
    fn negative_control_a_restricted_or_commented_field_still_fails() {
        let list = parse_prose_list("key id\n");
        let code = "pub struct S {\n    pub(crate) title: String,\n    pub(super) hint: Vec<String>, // shown on the card\n    \
            pub id: String,\n}\n";
        let bad = prose_field_problems(&[("s.rs".into(), code.into())], &list);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(
            bad[0].contains("`hint`") && bad[1].contains("`title`"),
            "{bad:?}"
        );
        // A fn signature and a field typed by a struct are not raw text.
        let ok = "impl S {\n    pub fn f(a: String) -> String {\n    }\n}\npub struct T {\n    pub v: Vec<Shown>,\n}\n";
        assert!(prose_field_problems(&[("s.rs".into(), ok.into())], &list).is_empty());
    }

    #[test]
    fn the_scan_stops_at_the_tests_module_not_at_a_cfg_test_helper() {
        let src = "#[cfg(test)]\nuse x;\npub struct S {\n    pub blurb: String,\n}\n#[cfg(test)]\nmod tests {\n    pub t: String,\n}\n";
        let code = code_above_tests(src);
        assert_eq!(raw_text_fields(&code), vec![("blurb", "String")]);
    }

    #[test]
    fn a_comment_ends_a_list_line_and_a_duplicate_entry_is_refused() {
        let list = parse_prose_list("# a note\nkey id # why\nopen s.rs r#ref 1\n");
        assert_eq!(list.keys, vec!["id".to_string()]);
        assert_eq!(
            list.open.get(&("s.rs".to_string(), "r#ref".to_string())),
            Some(&1)
        );
        assert!(
            std::panic::catch_unwind(|| parse_prose_list("open s.rs a 1\nopen s.rs a 2\n"))
                .is_err()
        );
    }

    #[test]
    fn the_open_list_only_shrinks() {
        let code = "pub struct S {\n    pub blurb: String,\n}\n";
        let files = [("s.rs".to_string(), code.to_string())];
        // Listed: allowed. Listed for more than the file holds, or for a field that moved: a stale entry.
        assert!(prose_field_problems(&files, &parse_prose_list("open s.rs blurb 1\n")).is_empty());
        let stale = prose_field_problems(&files, &parse_prose_list("open s.rs blurb 2\n"));
        assert!(
            stale.iter().any(|p| p.contains("lower or remove")),
            "{stale:?}"
        );
        let moved = prose_field_problems(
            &[("s.rs".into(), "pub struct S {}\n".into())],
            &parse_prose_list("open s.rs blurb 1\n"),
        );
        assert!(
            moved.iter().any(|p| p.contains("lower or remove")),
            "{moved:?}"
        );
        // A second raw field of the same name is new.
        let two = format!("{code}pub struct T {{\n    pub blurb: String,\n}}\n");
        let grew = prose_field_problems(
            &[("s.rs".into(), two)],
            &parse_prose_list("open s.rs blurb 1\n"),
        );
        assert!(grew.iter().any(|p| p.contains("is raw text")), "{grew:?}");
    }
}
