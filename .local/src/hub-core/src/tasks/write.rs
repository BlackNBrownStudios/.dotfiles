//! A write to one row: the verbs a board sends and the `notes ptask` argv each becomes, or why it
//! is refused.

use super::OWNERS;

/// What a write does to one row, or the row it adds.
#[derive(Clone, Debug, PartialEq)]
pub enum Verb {
    /// `to` aims it at a later release (`vX.Y.Z`).
    Add {
        text: String,
        priority: String,
        to: Option<String>,
    },
    /// Exactly one of `proof` and `unverified`; `notes` refuses a bare done.
    Done {
        raw: String,
        proof: Option<String>,
        unverified: Option<String>,
    },
    /// Queues the row: `fleet-dispatch promote` starts it and adds its queue item, the same
    /// path a fill takes. An open row only.
    Start { raw: String },
    /// Closes the row undelivered and keeps it: exactly one of `why` and `dup` (the id of the
    /// row it duplicates); `notes` refuses a drop with no reason.
    Drop {
        raw: String,
        why: Option<String>,
        dup: Option<String>,
    },
    /// Onto another project's sheet (aimed at release `to` if given), or with no project aimed
    /// at release `to` on its own sheet. At least one of the two. `children` (with a project
    /// only) is what happens to its open children, which stay behind: `drop` closes them, a row
    /// id moves them under that row; without it `notes` refuses a row that has open children.
    Move {
        raw: String,
        project: Option<String>,
        to: Option<String>,
        children: Option<String>,
    },
    /// One release sooner (clamped at the open version).
    Promote { raw: String },
    /// One release later (the next patch past the last).
    Demote { raw: String },
    /// New text, or words added to its end (not both), and detail lines added under it; at
    /// least one of the three. The checkbox, place and tags stay.
    Edit {
        raw: String,
        text: Option<String>,
        append: Option<String>,
        detail: Vec<String>,
    },
    /// A closed row back to todo, picked by its id (`notes ptask reopen`); `why` says what made
    /// the close false. `notes` refuses an id whose row is not closed, so a stale click writes
    /// nothing.
    Reopen { id: String, why: String },
    /// An open human-owned row handed to the agent, keeping its id (`notes ptask owner <id> agent`):
    /// the AI lane's backlog takes it, and nothing is queued (Start queues it as well). Picked by
    /// its id, as `notes` picks it; a row already on the agent board is refused here.
    Lane { id: String },
    /// Tags added and removed, at least one of either. A row has one size, so adding a
    /// `size/<s>` replaces its old one; a release tag is `Move`'s.
    Tag {
        raw: String,
        add: Vec<String>,
        remove: Vec<String>,
    },
}

impl Verb {
    /// A move with no word on open children: onto `project`, at release `to`, or both.
    pub fn moved(raw: &str, project: Option<String>, to: Option<String>) -> Verb {
        Verb::Move {
            raw: raw.into(),
            project,
            to,
            children: None,
        }
    }

    /// An edit to new text, and nothing else.
    pub fn new_text(raw: &str, text: &str) -> Verb {
        Verb::Edit {
            raw: raw.into(),
            text: Some(text.into()),
            append: None,
            detail: vec![],
        }
    }
}

/// The write that sets a row's one priority: a `Tag` add of the level, which `ptask tag` swaps
/// for the tag the row had. None when `level` is not a priority word.
pub fn set_priority(raw: &str, level: &str) -> Option<Verb> {
    let level = level.trim().trim_start_matches('#');
    agent_core::priority::is_word(level).then(|| Verb::Tag {
        raw: raw.into(),
        add: vec![level.into()],
        remove: vec![],
    })
}

/// The row a tag write left, as `notes board` lists it (`raw`), or None for another write or an
/// answer without it. `ptask tag` prints the rewritten line trimmed (`tagged <row>`, `unchanged
/// <row>`) and keeps its indent, so the sent row's indent goes back on. A row's raw carries its
/// tags, its priority's too: a page that acts on the row again before its re-read lands needs this.
pub fn tagged_row(w: &Write, out: &str) -> Option<String> {
    let Verb::Tag { raw, .. } = &w.verb else {
        return None;
    };
    let row = out.lines().find_map(|l| {
        l.strip_prefix("tagged ")
            .or_else(|| l.strip_prefix("unchanged "))
    })?;
    let indent = &raw[..raw.len() - raw.trim_start().len()];
    Some(format!("{indent}{}", row.trim()))
}

/// What a refused `set_priority` says.
pub const NOT_A_PRIORITY: &str = "priority is urgent, high, normal or low";

/// A tag as a row carries it, without the `#`: one word that cannot read as a flag.
fn is_tag(t: &str) -> bool {
    let t = t.strip_prefix('#').unwrap_or(t);
    !t.is_empty()
        && !t.starts_with('-')
        && !is_version(t)
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | ':' | '.'))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub profile: String,
    pub project: String,
    /// `human` or `agent`: the owner of the row it writes, or of the row it adds.
    pub owner: String,
    pub verb: Verb,
}

fn one_line(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains(['\n', '\r'])
}

pub(crate) fn is_version(s: &str) -> bool {
    let Some(v) = s.strip_prefix('v') else {
        return false;
    };
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Something a row's own text would not say: a priority other than the default is the row's
/// `#urgent`, `#high` or `#low` tag, and normal is no tag at all, as `ptask add` reads it.
fn with_priority(text: &str, priority: &str) -> String {
    let text = text.trim();
    let tag = format!("#{priority}");
    if priority == agent_core::priority::row_default() || text.split_whitespace().any(|w| w == tag)
    {
        text.to_string()
    } else {
        format!("{text} {tag}")
    }
}

fn is_row(s: &str) -> bool {
    one_line(s) && s.starts_with("- [")
}

/// A row id as `notes` reads one: 2-4 lowercase letters, a hyphen, a number (`ar-142`).
pub fn is_row_id(s: &str) -> bool {
    crate::text::is_id(s)
        && s.split_once('-')
            .is_some_and(|(c, n)| c.len() >= 2 && c.len() <= 4 && !n.contains('-'))
}

/// A value a form left blank is no value.
pub fn given(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// A move's `--exact move` flags: onto a project, at a release, or both, and with a project
/// where its open children go.
fn move_flags(
    project: &Option<String>,
    to: &Option<String>,
    children: &Option<String>,
) -> Result<Vec<String>, String> {
    let (project, to, children) = (given(project), given(to), given(children));
    if project.is_none() && to.is_none() {
        return Err("move to a project, a version (vX.Y.Z), or both".into());
    }
    if children.is_some_and(|c| c != "drop" && !is_row_id(c)) {
        return Err("open children go: drop, or a row id (ar-142) to move under".into());
    }
    if children.is_some() && project.is_none() {
        return Err("open children stay behind only on a move to another project".into());
    }
    let mut a: Vec<String> = vec!["--exact".into(), "move".into()];
    if let Some(p) = project {
        if !crate::projects::safe_name(p) {
            return Err("that is not a project name".into());
        }
        a.extend(["--project".into(), p.into()]);
    }
    if let Some(v) = to {
        if !is_version(v) {
            return Err("a version is vX.Y.Z".into());
        }
        a.extend(["--to".into(), v.into()]);
    }
    if let Some(c) = children {
        a.extend(["--children".into(), c.into()]);
    }
    Ok(a)
}

/// An edit's `--exact edit` flags: new text or words to add (not both), and detail lines.
fn edit_flags(
    text: &Option<String>,
    append: &Option<String>,
    detail: &[String],
) -> Result<Vec<String>, String> {
    let detail: Vec<&String> = detail.iter().filter(|d| !d.trim().is_empty()).collect();
    let mut a: Vec<String> = vec!["--exact".into(), "edit".into()];
    match (given(text), given(append)) {
        (Some(_), Some(_)) => return Err("new text or words to add, not both".into()),
        (None, None) if detail.is_empty() => {
            return Err("type the new text, words to add, or a detail line".into())
        }
        (Some(t), None) if one_line(t) => a.push(format!("--text={t}")),
        (None, Some(w)) if one_line(w) => a.push(format!("--append={w}")),
        (None, None) => {}
        _ => return Err("type the new text, on one line".into()),
    }
    for d in detail {
        if !one_line(d) {
            return Err("a detail line is one line".into());
        }
        a.push(format!("--detail={}", d.trim()));
    }
    Ok(a)
}

/// `a` (the `notes ptask <project>` head) with the reopen of the closed row `id`.
fn reopen_argv(mut a: Vec<String>, id: &str, why: &str) -> Result<Vec<String>, String> {
    let id = id.trim();
    if !is_row_id(id) {
        return Err("reopen needs the row's id (ar-142)".into());
    }
    if !one_line(why) {
        return Err("say what made the close false, on one line".into());
    }
    a.extend([
        "reopen".into(),
        format!("--why={}", why.trim()),
        "--".into(),
        id.into(),
    ]);
    Ok(a)
}

/// The Start of a row: `fleet-dispatch promote`, which moves a human row to the agent lane and
/// queues it, not a `notes ptask` write.
fn start_argv(w: &Write, raw: &str) -> Result<Vec<String>, String> {
    if !is_row(raw) {
        return Err("that is not a row's line".into());
    }
    let mut a: Vec<String> = [
        "fleet-dispatch",
        "promote",
        "--project",
        &w.project,
        "--profile",
        &w.profile,
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if w.owner == OWNERS[1] {
        a.push("--agent".into());
    }
    a.extend(["--raw".into(), raw.into()]);
    Ok(a)
}

/// `a` (the `notes ptask <project>` head) with the hand-over of the open human row `id` to the
/// agent (`ptask owner`, which retags it `#owner/agent` in place). It finds the row by its id
/// whoever owns it, so the head's `--owner agent` would say nothing; a row the page read as the
/// agent's already is refused instead.
fn lane_argv(mut a: Vec<String>, owner: &str, id: &str) -> Result<Vec<String>, String> {
    let id = id.trim();
    if owner != OWNERS[0] {
        return Err("that row is on the AI lane already".into());
    }
    if !is_row_id(id) {
        return Err("sending a row to the AI lane needs its id (ar-142)".into());
    }
    a.extend(["owner".into(), "--".into(), id.into(), "agent".into()]);
    Ok(a)
}

/// The argv for one write, or why it is refused. Every free-text value goes after `--`, so a
/// row's `- [ ]` and a text starting with `-` stay values; Start's is the value of `--raw`.
pub fn argv(w: &Write) -> Result<Vec<String>, String> {
    if !crate::projects::safe_name(&w.profile) || !crate::projects::safe_name(&w.project) {
        return Err("pick a project".into());
    }
    if !OWNERS.contains(&w.owner.as_str()) {
        return Err("the owner is human or agent".into());
    }
    let mut a: Vec<String> = ["notes", "ptask", &w.project, "--profile", &w.profile]
        .into_iter()
        .map(String::from)
        .collect();
    if w.owner == OWNERS[1] {
        a.extend(["--owner".into(), "agent".into()]);
    }
    let tail = match &w.verb {
        Verb::Add { text, priority, to } => {
            if !one_line(text) {
                return Err("type the task, on one line".into());
            }
            if !agent_core::priority::is_word(priority.as_str()) {
                return Err("priority is urgent, high, normal or low".into());
            }
            a.push("add".into());
            if let Some(v) = to.as_deref().filter(|v| !v.is_empty()) {
                if !is_version(v) {
                    return Err("a version is vX.Y.Z".into());
                }
                a.extend(["--to".into(), v.into()]);
            }
            with_priority(text, priority)
        }
        Verb::Done {
            raw,
            proof,
            unverified,
        } => {
            let (proof, why) = (given(proof), given(unverified));
            a.extend(["--exact".into(), "done".into()]);
            match (proof, why) {
                (Some(p), None) if one_line(p) => a.push(format!("--proof={p}")),
                (None, Some(u)) if one_line(u) => a.push(format!("--unverified={u}")),
                _ => return Err("done needs a proof (pr:N, a URL) or why it has none".into()),
            }
            raw.clone()
        }
        Verb::Start { raw } => return start_argv(w, raw),
        Verb::Drop { raw, why, dup } => {
            let (why, dup) = (given(why), given(dup));
            a.extend(["--exact".into(), "drop".into()]);
            match (why, dup) {
                (Some(y), None) if one_line(y) => a.push(format!("--why={y}")),
                (None, Some(d)) if one_line(d) => a.push(format!("--dup={d}")),
                _ => return Err("drop needs why, or the id of the row it duplicates".into()),
            }
            raw.clone()
        }
        Verb::Move {
            raw,
            project,
            to,
            children,
        } => {
            a.extend(move_flags(project, to, children)?);
            raw.clone()
        }
        Verb::Tag { raw, add, remove } => {
            if add.is_empty() && remove.is_empty() {
                return Err("type a tag to add or remove".into());
            }
            if !add.iter().chain(remove).all(|t| is_tag(t)) {
                return Err("a tag is one word (size/s, requested); a release is move".into());
            }
            a.extend(["--exact".into(), "tag".into()]);
            let flag = |f: &str, t: &String| format!("--{f}={}", t.trim_start_matches('#'));
            a.extend(add.iter().map(|t| flag("add", t)));
            a.extend(remove.iter().map(|t| flag("remove", t)));
            raw.clone()
        }
        Verb::Promote { raw } => {
            a.extend(["--exact".into(), "promote".into()]);
            raw.clone()
        }
        Verb::Demote { raw } => {
            a.extend(["--exact".into(), "demote".into()]);
            raw.clone()
        }
        Verb::Edit {
            raw,
            text,
            append,
            detail,
        } => {
            a.extend(edit_flags(text, append, detail)?);
            raw.clone()
        }
        Verb::Reopen { id, why } => return reopen_argv(a, id, why),
        Verb::Lane { id } => return lane_argv(a, &w.owner, id),
    };
    if !matches!(w.verb, Verb::Add { .. }) && !is_row(&tail) {
        return Err("that is not a row's line".into());
    }
    a.extend(["--".into(), tail]);
    Ok(a)
}
