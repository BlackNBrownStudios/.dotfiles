//! A plan phase's label, the number or sub-phase (`1b`) that plan markers, briefs and an item's
//! `phases:` name it by.

use fleet_base::json::Value;

/// A phase's label as markers name it: its number, and a sub-phase's letter (`1b`, ar-11893). The
/// derived order is checklist order by label: 1 < 1b < 1c < 2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Label {
    pub n: u64,
    pub sub: Option<u8>,
}

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.n)?;
        match self.sub {
            Some(c) => write!(f, "{}", c as char),
            None => Ok(()),
        }
    }
}

impl Label {
    /// A whole-number label.
    pub fn num(n: u64) -> Label {
        Label { n, sub: None }
    }

    /// All of `s` as a label, `2` or `1b`: a phase word as `--phase` and a header's `phases:` write it.
    pub fn parse(s: &str) -> Option<Label> {
        label_at(s.as_bytes(), 0)
            .filter(|(e, _)| *e == s.len())
            .map(|(_, l)| l)
            .filter(|l| l.n != u64::MAX)
    }

    /// The bytes of the label `s` starts with, 0 with none.
    pub fn len_at_start(s: &str) -> usize {
        label_at(s.as_bytes(), 0).map_or(0, |(e, _)| e)
    }

    /// The labels of a brief's `2 and 3b`, None when one is no label.
    pub fn joined(s: &str) -> Option<Vec<&str>> {
        s.split(" and ")
            .map(|x| Label::parse(x).map(|_| x))
            .collect()
    }

    /// The label as plan_phase_list writes its `n`: a number, or a sub-phase's string.
    pub(crate) fn to_value(self) -> Value {
        match self.sub {
            None => Value::Num(self.n as f64),
            Some(_) => Value::Str(self.to_string()),
        }
    }
}

/// `[0-9]+([a-z](?![A-Za-z0-9]))?` at `i`: a phase label in a marker, its end and the label. A
/// letter is a sub-phase's only when it ends the word, as plans.rs sub_label reads `P3b`.
pub(crate) fn label_at(b: &[u8], i: usize) -> Option<(usize, Label)> {
    let d = digits_end(b, i);
    (d > i).then_some(())?;
    let n = digits_num(&b[i..d]);
    let sub = b
        .get(d)
        .copied()
        .filter(|c| c.is_ascii_lowercase() && !b.get(d + 1).is_some_and(u8::is_ascii_alphanumeric));
    Some((d + usize::from(sub.is_some()), Label { n, sub }))
}

pub(crate) fn digits_end(b: &[u8], i: usize) -> usize {
    let mut j = i;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    j
}

/// The number ASCII digits write (jq's tonumber), the largest one past u64.
fn digits_num(d: &[u8]) -> u64 {
    std::str::from_utf8(d)
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(u64::MAX)
}
