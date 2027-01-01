//! An item's gate tag in either spelling: the board's (`ask/<id>/<opt>`, `at/HHMM`, `pr/o/r/N`) that
//! the queue writes, and the colon one (`ask:<id>=<opt>`, `at:HH:MM`, `pr:o/r#N`) that items written
//! before it still carry. Every reader of an item's gates goes through [`Gate::parse`], so both read
//! the same; P5 of epic ar-12172 deletes the colon arm once no open item carries it.
//!
//! Spelling only, one tag to one tag: a row gate that means more than its tag (an `ask/<id>` that
//! names no option, a dated `nightly/`) becomes item tags by `tags::queue_tag` first.

use super::glob::matches as glob;

/// One gate tag, each value in the colon form's payload so a reader has one shape to read.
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
    /// `<owner>/<repo>/<workflow file>/<sha>`, in any shape: [`ci_parts`] judges it, so a misshapen one
    /// is a dead gate and never a tag that holds nothing.
    Ci(String),
}

/// The form of a `ci/` gate, as its refusals say it.
pub const CI_FORM: &str =
    "a ci tag is ci/<owner>/<repo>/<workflow file>/<sha>, the file a .yml or .yaml, the sha 7 to 40 hex digits";

/// The `<owner>/<repo>`, workflow file and sha of a ci gate's value; None for any other shape.
pub fn ci_parts(v: &str) -> Option<(&str, &str, &str)> {
    let (rest, sha) = v.rsplit_once('/')?;
    let (repo, wf) = rest.rsplit_once('/')?;
    let (owner, name) = repo.split_once('/')?;
    let word = |s: &str| {
        !matches!(s, "" | "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    let file = wf
        .strip_suffix(".yml")
        .or_else(|| wf.strip_suffix(".yaml"))?;
    let hex = (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit());
    (word(owner) && word(name) && word(file) && hex).then_some((repo, wf, sha))
}

impl Gate {
    /// The gate `tag` is, in either spelling; None for any other tag, or a board one whose shape is
    /// none of the item forms (`tags::check` names why).
    pub fn parse(tag: &str) -> Option<Gate> {
        colon(tag).or_else(|| board(tag))
    }

    /// The board spelling, the one the queue writes.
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
            Gate::Ci(v) => format!("ci/{v}"),
        }
    }

    /// The colon spelling, which `tags::check` judges a gate in.
    pub fn colon(&self) -> String {
        match self {
            Gate::Clock(v) | Gate::Moment(v) => format!("at:{v}"),
            Gate::Pr(v) => format!("pr:{v}"),
            Gate::Rbw(v) => format!("rbw:{v}"),
            Gate::Ask(v) => format!("ask:{v}"),
            Gate::Hold(v) => format!("hold:{v}"),
            Gate::Nightly(v) => format!("nightly:{v}"),
            Gate::Ci(v) => format!("ci:{v}"),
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

/// Whether `tag` is a time gate (`at/HHMM`, `at/YYYY-MM-DD/HHMM`, or the older `at:` forms).
pub fn is_time(tag: &str) -> bool {
    matches!(Gate::parse(tag), Some(Gate::Clock(_) | Gate::Moment(_)))
}

/// Whether `text` (a hold's reason, which quotes its tag as written) leads with a gate of `kind`
/// (`ask`, `pr`, `hold`, `at`, `rbw`, `nightly`, `ci`) in either spelling.
pub fn leads_with(text: &str, kind: &str) -> bool {
    text.strip_prefix(kind)
        .is_some_and(|r| r.starts_with(':') || r.starts_with('/'))
}

/// `tags` as the queue writes them: each gate in the board spelling, every other word as given. A
/// gate whose board spelling does not read back the same (a malformed value) stays as given, so
/// `tags::check` refuses it in the words it was written in.
pub fn item_form(tags: &str) -> String {
    tags.split_whitespace()
        .map(|t| match Gate::parse(t) {
            Some(g) if Gate::parse(&g.board()).as_ref() == Some(&g) => g.board(),
            _ => t.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn colon(tag: &str) -> Option<Gate> {
    let (kind, v) = tag.split_once(':')?;
    if v.is_empty() {
        return None;
    }
    let v = v.to_string();
    Some(match kind {
        "at" if glob("[0-9][0-9]:[0-9][0-9]", &v) => Gate::Clock(v),
        "at" if glob(
            "[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]",
            &v,
        ) =>
        {
            Gate::Moment(v)
        }
        "pr" => Gate::Pr(v),
        "rbw" => Gate::Rbw(v),
        "ask" => Gate::Ask(v),
        "hold" => Gate::Hold(v),
        "nightly" => Gate::Nightly(v),
        "ci" => Gate::Ci(v),
        _ => return None,
    })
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
        "ci" => Gate::Ci(v.to_string()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each gate form in both spellings, read as one gate and written in the board's.
    const PAIRS: [(&str, &str); 10] = [
        ("at:09:30", "at/0930"),
        ("at:2027-01-21T09:30", "at/2027-01-21/0930"),
        ("pr:o/r#42", "pr/o/r/42"),
        ("rbw:infra/gh-token", "rbw/infra/gh-token"),
        ("rbw:/loose", "rbw//loose"),
        ("ask:A1", "ask/A1"),
        ("ask:A1=go+later", "ask/A1/go/later"),
        ("hold:gpu", "hold/gpu"),
        ("nightly:dotfiles", "nightly/dotfiles"),
        ("ci:o/r/tests.yml/0a1b2c3", "ci/o/r/tests.yml/0a1b2c3"),
    ];

    #[test]
    fn both_spellings_read_as_one_gate() {
        for (c, b) in PAIRS {
            let g = Gate::parse(c).unwrap_or_else(|| panic!("{c} unread"));
            assert_eq!(Gate::parse(b).as_ref(), Some(&g), "{b}");
            assert_eq!(g.board(), b);
            assert_eq!(g.colon(), c);
        }
    }

    #[test]
    fn the_queue_writes_the_board_spelling_and_keeps_other_words() {
        assert_eq!(
            item_form("validate ask:A1=go hold:gpu desk:auth needs:cluster at/0930"),
            "validate ask/A1/go hold/gpu desk:auth needs:cluster at/0930"
        );
    }

    #[test]
    fn a_malformed_gate_stays_as_written_for_check_to_refuse() {
        assert_eq!(item_form("at:25 pr:nohash ask:"), "at:25 pr:nohash ask:");
    }

    #[test]
    fn a_ci_value_reads_as_repo_workflow_and_sha_in_that_shape_alone() {
        let sha = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        for s in [sha, &sha[..7]] {
            let v = format!("o/.dotfiles/main-bins.yml/{s}");
            assert_eq!(ci_parts(&v), Some(("o/.dotfiles", "main-bins.yml", s)));
        }
        assert!(ci_parts("o/r/t.yaml/0a1b2c3").is_some());
        for bad in [
            "",
            "o/r/0a1b2c3",
            "o/r/tests/0a1b2c3",
            "o/r/.yml/0a1b2c3",
            "o/r/t.yml/0a1b2c",
            "o/r/t.yml/main",
            "o/r/t.yml/",
            "o/../t.yml/0a1b2c3",
            "o/r/x/t.yml/0a1b2c3",
            "o/r?q/t.yml/0a1b2c3",
            &format!("o/r/t.yml/{sha}0"),
        ] {
            assert_eq!(ci_parts(bad), None, "{bad}");
        }
        // A misshapen one is still a ci gate, for its readers to call dead.
        assert_eq!(Gate::parse("ci/o/r"), Some(Gate::Ci("o/r".into())));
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
    fn readers_take_the_id_spec_and_resource_from_either_spelling() {
        assert_eq!(ask_id("ask/A1/go").as_deref(), Some("A1"));
        assert_eq!(ask_id("ask:A1=go").as_deref(), Some("A1"));
        assert_eq!(ask_spec("ask/A1/go/later").as_deref(), Some("A1=go+later"));
        assert_eq!(hold_res("hold/gpu").as_deref(), Some("gpu"));
        assert_eq!(hold_res("hold:gpu").as_deref(), Some("gpu"));
        assert!(leads_with("ask/A1 (pending)", "ask"));
        assert!(leads_with("ask:A1 (pending)", "ask"));
        assert!(!leads_with("asked (pending)", "ask"));
    }
}
