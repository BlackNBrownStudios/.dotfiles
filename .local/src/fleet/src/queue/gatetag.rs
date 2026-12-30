//! An item's gate tag, in the one spelling the board and the queue share (`ask/<id>/<opt>`,
//! `at/HHMM`, `pr/o/r/N`). Every reader of an item's gates goes through [`Gate::parse`]. The colon
//! spelling (`ask:<id>=<opt>`) is retired: `tags::check` refuses it (ar-12177).
//!
//! One tag to one gate: a row gate that means more than its tag (an `ask/<id>` that names no
//! option, a dated `nightly/`) becomes item tags by `tags::item_gates` first.

use super::glob::matches as glob;

/// One gate tag, each value as a reader wants it (a time as `HH:MM`, a PR as `<owner>/<repo>#<N>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// `HH:MM`.
    Clock(String),
    /// `YYYY-MM-DDTHH:MM`.
    Moment(String),
    /// `<owner>/<repo>#<N>`.
    Pr(String),
    /// `<folder>/<name>`, folder empty for an entry in no folder.
    Rbw(String),
    /// `<id>[=<option>[+<option>]]`, the spec `asks::pending` reads.
    Ask(String),
    /// `<resource>`.
    Hold(String),
    /// `<repo>`.
    Nightly(String),
}

impl Gate {
    /// The gate `tag` is; None for any other tag, or one whose shape is none of the item forms
    /// (`tags::check` names why).
    pub fn parse(tag: &str) -> Option<Gate> {
        board(tag)
    }

    /// The tag, as the board and the queue write it.
    pub fn board(&self) -> String {
        match self {
            Gate::Clock(hm) => format!("at/{}", hm.replace(':', "")),
            Gate::Moment(m) => {
                let (day, hm) = m.split_once('T').unwrap_or((m, ""));
                format!("at/{day}/{}", hm.replace(':', ""))
            }
            Gate::Pr(r) => format!("pr/{}", r.replacen('#', "/", 1)),
            Gate::Rbw(s) => format!("rbw/{s}"),
            Gate::Ask(spec) => match spec.split_once('=') {
                Some((id, opts)) => format!("ask/{id}/{}", opts.replace('+', "/")),
                None => format!("ask/{spec}"),
            },
            Gate::Hold(r) => format!("hold/{r}"),
            Gate::Nightly(r) => format!("nightly/{r}"),
        }
    }
}

/// The ask spec of `tag` when it is an ask gate (`id[=opt+opt]`).
pub fn ask_spec(tag: &str) -> Option<String> {
    match Gate::parse(tag)? {
        Gate::Ask(s) => Some(s),
        _ => None,
    }
}

/// The ask id of `tag` when it is an ask gate.
pub fn ask_id(tag: &str) -> Option<String> {
    ask_spec(tag).map(|s| s.split('=').next().unwrap_or(&s).to_string())
}

/// The resource of `tag` when it is a hold gate.
pub fn hold_res(tag: &str) -> Option<String> {
    match Gate::parse(tag)? {
        Gate::Hold(r) => Some(r),
        _ => None,
    }
}

/// Whether `tag` is a time gate (`at/HHMM` or `at/YYYY-MM-DD/HHMM`).
pub fn is_time(tag: &str) -> bool {
    matches!(Gate::parse(tag), Some(Gate::Clock(_) | Gate::Moment(_)))
}

/// Whether `text` (a hold's reason, which quotes its tag as written) leads with a gate of `kind`
/// (`ask`, `pr`, `hold`, `at`, `rbw`, `nightly`).
pub fn leads_with(text: &str, kind: &str) -> bool {
    text.strip_prefix(kind).is_some_and(|r| r.starts_with('/'))
}

fn board(tag: &str) -> Option<Gate> {
    let (kind, v) = tag.split_once('/')?;
    if v.is_empty() {
        return None;
    }
    Some(match kind {
        "at" if glob("[0-9][0-9][0-9][0-9]", v) => Gate::Clock(format!("{}:{}", &v[..2], &v[2..])),
        "at" if glob(
            "[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]/[0-9][0-9][0-9][0-9]",
            v,
        ) =>
        {
            Gate::Moment(format!("{}T{}:{}", &v[..10], &v[11..13], &v[13..]))
        }
        "pr" => {
            let (repo, n) = v.rsplit_once('/')?;
            if !repo.contains('/') || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Gate::Pr(format!("{repo}#{n}"))
        }
        "rbw" if v.contains('/') => Gate::Rbw(v.to_string()),
        "ask" => {
            let (id, opts) = v.split_once('/').unwrap_or((v, ""));
            if id.is_empty() || v.ends_with('/') {
                return None;
            }
            if opts.is_empty() {
                Gate::Ask(id.to_string())
            } else {
                Gate::Ask(format!("{id}={}", opts.replace('/', "+")))
            }
        }
        "hold" if !v.contains('/') => Gate::Hold(v.to_string()),
        "nightly" if !v.contains('/') => Gate::Nightly(v.to_string()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each gate form, read as one gate and written back as itself.
    const FORMS: [(&str, Gate); 9] = [
        ("at/0930", Gate::Clock(String::new())),
        ("at/2027-01-21/0930", Gate::Moment(String::new())),
        ("pr/o/r/42", Gate::Pr(String::new())),
        ("rbw/infra/gh-token", Gate::Rbw(String::new())),
        ("rbw//loose", Gate::Rbw(String::new())),
        ("ask/A1", Gate::Ask(String::new())),
        ("ask/A1/go/later", Gate::Ask(String::new())),
        ("hold/gpu", Gate::Hold(String::new())),
        ("nightly/dotfiles", Gate::Nightly(String::new())),
    ];

    #[test]
    fn each_form_reads_as_its_gate_and_writes_back_as_itself() {
        for (t, kind) in FORMS {
            let g = Gate::parse(t).unwrap_or_else(|| panic!("{t} unread"));
            assert_eq!(
                std::mem::discriminant(&g),
                std::mem::discriminant(&kind),
                "{t}"
            );
            assert_eq!(g.board(), t);
        }
    }

    #[test]
    fn the_retired_colon_spelling_is_no_gate() {
        for t in [
            "at:09:30",
            "at:2027-01-21T09:30",
            "pr:o/r#42",
            "rbw:infra/gh-token",
            "ask:A1=go",
            "hold:gpu",
            "nightly:dotfiles",
        ] {
            assert_eq!(Gate::parse(t), None, "{t}");
        }
    }

    #[test]
    fn board_shapes_no_item_reads_are_no_gate() {
        for t in [
            "at/2027-01-21",
            "at/9",
            "pr/o/42",
            "pr/o/r/x",
            "ask/",
            "ask/A1/",
            "nightly/dotfiles/2027-01-21",
            "after/ar-1",
            "hold/a/b",
            "rbw/flat",
            "size/m",
        ] {
            assert_eq!(Gate::parse(t), None, "{t}");
        }
    }

    #[test]
    fn readers_take_the_id_spec_and_resource() {
        assert_eq!(ask_id("ask/A1/go").as_deref(), Some("A1"));
        assert_eq!(ask_spec("ask/A1/go/later").as_deref(), Some("A1=go+later"));
        assert_eq!(hold_res("hold/gpu").as_deref(), Some("gpu"));
        assert!(leads_with("ask/A1 (pending)", "ask"));
        assert!(!leads_with("ask:A1 (pending)", "ask"));
        assert!(!leads_with("asked (pending)", "ask"));
    }
}
