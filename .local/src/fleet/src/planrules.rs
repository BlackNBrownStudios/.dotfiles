//! The rules of planning.md a plan is held to before the human sees it (Chain, Epic, Phases,
//! Owners, Removes, Rejected), each read off the plan's text with the patterns the bash hook ran
//! (fleet_base::ere, the libc engine grep runs). The hook that reads the files and tools around them is
//! queue/planstandard.rs; the phases come from crate::plans, the one checklist parser.

use crate::store::text::cut;
use crate::text::records;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::collections::BTreeSet;

/// `grep -oE` (`-oiE` with an icase `re`): each line's matches, left to right.
fn grep_o(re: &Ere, text: &str) -> Vec<String> {
    records(text).flat_map(|l| re.each(l)).collect()
}

/// The lines outside code fences, the fence lines dropped.
fn unfenced_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut f = false;
    records(text).filter(move |l| {
        if l.starts_with("```") {
            f = !f;
            return false;
        }
        !f
    })
}

/// The plan outside its code fences, so an example in a fence is no phase and no rule's line.
pub fn unfenced(text: &str) -> String {
    unfenced_lines(text).collect::<Vec<_>>().join("\n")
}

/// `^## <h>[ \t]*$`.
fn heads(l: &str, h: &str) -> bool {
    l.strip_prefix("## ")
        .and_then(|r| r.strip_prefix(h))
        .is_some_and(|r| r.chars().all(|c| c == ' ' || c == '\t'))
}

/// A `## Phases` heading outside code fences.
pub fn phased(text: &str) -> bool {
    unfenced_lines(text).any(|l| heads(l, "Phases"))
}

/// The lines of the `## <h>` section, outside code fences.
pub fn section(text: &str, h: &str) -> String {
    let mut on = false;
    let mut out = Vec::new();
    for l in unfenced_lines(text) {
        if l.starts_with("## ") {
            on = l.trim_end() == format!("## {h}");
        } else if on {
            out.push(l);
        }
    }
    out.join("\n")
}

/// The values of each `<label>:` line of a section: the label opens a line or a bullet, or follows a
/// sentence; one in backticks is prose about the rule. A bare label takes the bullet on the next
/// line as its value; one with none is an empty value, so it still counts as a line.
pub fn labelled(section: &str, label: &str) -> Vec<String> {
    let tick = Ere::new("`[^`]*`");
    let at = Ere::new(&format!(
        "(^[[:space:]]*([-*+][[:space:]]+)?|[.;][[:space:]]+)[*_]*{label}[*_]*:"
    ));
    let bullet = Ere::new("^[[:space:]]*[-*+][[:space:]]+");
    let (mut out, mut pend) = (Vec::new(), false);
    for l in records(section) {
        let l = tick.replace(l, "x", true);
        if pend && l.trim().is_empty() {
            continue;
        }
        if pend {
            pend = false;
            if let Some(g) = bullet.captures(&l) {
                out.push(l[g[0].map_or(0, |s| s.1)..].to_string());
                continue;
            }
            out.push(String::new());
        }
        if let Some((_, e)) = at.captures(&l).and_then(|g| g[0]) {
            let v = l[e..].trim_start_matches(['*', '_']).trim();
            if v.is_empty() {
                pend = true;
            } else {
                out.push(v.to_string());
            }
        }
    }
    if pend {
        out.push(String::new());
    }
    out
}

/// A value that says nothing goes: `none`, `nothing`, `n/a` or dashes.
fn says_none(v: &str) -> bool {
    Ere::icase("^(none|nothing|n/a|-+)([^[:alnum:]]|$)").is_match(v)
}

/// How many words may stand between Land or Merge and the PR a phase lands ("Merge the green waybar PR #7").
const LANDS_WITHIN: usize = 5; // mechanism: past it the number is an aside, not what the verb takes

/// Whether a phase lands a PR that is already open: Land or Merge, and a PR's number close behind it.
fn lands_pr(phase: &str) -> bool {
    let low = phase.to_lowercase();
    let words: Vec<&str> = low.split_whitespace().collect();
    let bare = |w: &str| {
        let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        matches!(w, "land" | "merge")
    };
    let pr = |w: &&str| {
        w.split_once('#')
            .is_some_and(|(_, n)| n.starts_with(|c: char| c.is_ascii_digit()))
    };
    words
        .iter()
        .enumerate()
        .any(|(i, w)| bare(w) && words[i + 1..].iter().take(LANDS_WITHIN).any(pr))
}

/// The Merges: rule: a plan that lands an open PR names it on a `merges:` line, which its approval makes the merge
/// yes for, and the line names each PR in full, or the yes reaches none.
pub fn merges_gap(unfenced: &str, open: &[String]) -> Option<String> {
    match crate::plans::merges(unfenced) {
        Some(m) if !m.odd.is_empty() => Some(format!(
            "merges: line says \"{}\": name each PR as <owner>/<repo>#<N> and nothing else, or write merges: none",
            cut(&m.odd.join(" "), 80)
        )),
        Some(_) => None,
        None => open.iter().find(|ph| lands_pr(ph)).map(|ph| {
            format!("phase \"{}\" lands an open PR but the plan has no merges: line: write merges: <owner>/<repo>#<N> for each PR this plan's approval is the merge yes for, or merges: none", cut(ph, 80))
        }),
    }
}

/// The Removes: rule, Subtract First at plan time: `## Changes` names what the plan deletes, or
/// `none: <why>` in a few words.
pub fn removes_gap(changes: &str) -> Option<String> {
    let removes = labelled(changes, "Removes");
    let Some(first) = removes.first() else {
        return Some("## Changes has no Removes: line: name what this plan deletes (the files, functions or paths it replaces), or write Removes: none: <why nothing goes>".into());
    };
    let why = Ere::new("^(none|nothing|n/a)[[:space:]]*[:,-][[:space:]]*");
    for r in removes.iter().filter(|r| !r.is_empty()) {
        let low = r.to_lowercase();
        let reason = match why.captures(&low).and_then(|g| g[0]) {
            Some((_, e)) => &low[e..],
            None => "",
        };
        if !says_none(r) || reason.split_whitespace().count() >= 3 {
            return None;
        }
    }
    Some(if first.is_empty() {
        "Removes: line is empty: name what this plan deletes, or give the reason nothing goes as Removes: none: <why>, a few words".into()
    } else {
        format!("Removes: line says \"{}\": name what this plan deletes, or give the reason nothing goes as Removes: none: <why>, a few words", cut(first, 80))
    })
}

/// The script-tree paths `## Changes` names (`.local/bin`, `lib` or `src`), its docs excepted.
pub fn touched(changes: &str) -> Vec<String> {
    let re = Ere::new(
        "(^|[^[:alnum:]_.-])\\.local/(bin|lib|src)(/[^[:space:]`,;:)]*)?([^[:alnum:]_/-]|$)",
    );
    let tail = Ere::new("[^[:alnum:]_/]*$");
    let docs = Ere::new("^\\.local/src/docs(/|$)");
    grep_o(&re, changes)
        .into_iter()
        .map(|m| {
            let m = tail.replace(&m, "", false);
            m.find('.').map_or(String::new(), |i| m[i..].to_string())
        })
        .filter(|m| !docs.is_match(m))
        .collect()
}

const CODE_EXT: &str =
    "sh|bash|zsh|fish|bats|ps1|py|rs|tsx?|jsx?|[cm]js|[cm]ts|vue|svelte|cs|c|cc|cpp|h|hpp|java|kt|swift|go|rb|php|gd|lua|sql";

/// The code `## Changes` names, so the Rejected: rule applies: a script-tree path that is no docs
/// or data file, else a file with a code extension, else a script under a scripts or .githooks
/// directory.
pub fn code_named(changes: &str, touched: &[String]) -> Option<String> {
    let data = Ere::new("/docs(/|$)|\\.(md|txt|json|jsonl|toml|conf|ya?ml|lock|list|svg)$");
    if let Some(t) = touched.iter().find(|t| !data.is_match(t)) {
        return Some(t.clone());
    }
    let re = Ere::new(&format!("[[:alnum:]_./~*-]+\\.({CODE_EXT})([^[:alnum:]_]|$)|(^|[^[:alnum:]_-])(\\.githooks|scripts)/[[:alnum:]_/-]*[[:alnum:]_]([^[:alnum:]_./-]|\\.[[:space:]]|\\.?$)"));
    let m = grep_o(&re, changes).into_iter().next()?;
    let m = Ere::new("[^[:alnum:]_]+$").replace(&m, "", false);
    Some(Ere::new("^[^[:alnum:]_.~*/-]+").replace(&m, "", false))
}

/// The Rejected: rule: `## Approach` names the option it turned down in a few words, never `none`.
pub fn rejected_named(plan: &str) -> bool {
    labelled(&section(plan, "Approach"), "Rejected")
        .iter()
        .any(|r| !says_none(r) && r.split_whitespace().count() >= 3)
}

/// The Chain: rule: a sentence that runs, does or takes the work in one session, read outside quotes
/// and backticks and never a negated one; the words that say it.
pub fn one_session(unfenced: &str) -> Option<String> {
    const RE: &str = "(^|[^[:alpha:]])(run|runs|running|do|does|doing|take|takes|taking)[^[:alpha:]][^.]*[^[:alpha:]](in|within) (this|one|a single|the same) session([^[:alpha:]]|$)";
    let (quoted, ticked) = (Ere::new("\"[^\"]*\""), Ere::new("`[^`]*`"));
    let bare: Vec<String> = records(unfenced)
        .map(|l| ticked.replace(&quoted.replace(l, "", true), "", true))
        .collect();
    let neg = Ere::icase("(^|[^[:alpha:]])(never|not|no|don't|nothing)[^[:alpha:]]");
    let first = grep_o(&Ere::icase(&format!("[^.]*{RE}")), &bare.join("\n"))
        .into_iter()
        .find(|f| !neg.is_match(f))?;
    let one = Ere::icase(RE).each(&first).into_iter().next()?;
    let lead = Ere::new("^[^[:alpha:]]").replace(&one, "", false);
    Some(Ere::new("[^[:alpha:]]$").replace(&lead, "", false))
}

/// The project a phase names first (`P1 (independent) binks: ...`), lowercased: the Epic: rule's
/// one board per plan.
pub fn phase_project(ph: &str) -> Option<String> {
    let re =
        Ere::new("^(P[0-9]+[a-z]?[[:space:]]+)?(\\([^)]*\\)[[:space:]]+)?([[:alnum:]._-]+):.*");
    Some(re.group(ph, 3).to_lowercase()).filter(|w| !w.is_empty())
}

/// A phase's `P<n>` label.
fn label(ph: &str) -> String {
    Ere::new("^(P[0-9]+[a-z]?)[[:space:]]").group(ph, 1)
}

/// The Phases rule, a phase that replaces something deletes what it replaces: the gap of an open
/// phase that keeps an old path alive (a wrapper, shim, fallback, "for now") without naming the
/// caller that needs it and the open phase that deletes it, `(wrapper for <caller>, deleted in P<n>)`.
/// A delete or a negation in the three words before it, or a passive one after it, passes.
pub fn kept_path_gap(ph: &str, open: &[String]) -> Option<String> {
    const KEEP: &str = "(wrappers?|shims?|compat(ibility)?|fall(s|ing)?[ -]?backs?|keep(s|ing)? the old|for now|depth band|depth[ -]?[0-9]+)";
    const GONE: &str = "(^|[^[:alpha:]])(delete[sd]?|deleting|remove[sd]?|removing|drop(s|ped|ping)?|retire[sd]?|retiring|kill(s|ed|ing)?|cut(s|ting)?|goes|gone|no|without|never|replaces?|replacing)([^[:alpha:]]|$)";
    const AFTER: &str = "[[:space:]]+((is|are|gets?|being)[[:space:]]+)?(deleted|removed|dropped|retired|gone|goes)";
    let rest = Ere::new("\"[^\"]*\"").replace(&Ere::new("`[^`]*`").replace(ph, "", true), "", true);
    let own = label(ph);
    let named =
        Ere::new("\\([^()]*[^[:alpha:]]for [^,()]+,[[:space:]]*deleted in P[0-9]+[a-z]?\\)");
    let labels: Vec<String> = open.iter().map(|p| label(p)).collect();
    let at = Ere::new("deleted in (P[0-9]+[a-z]?)\\)$");
    let bad = named
        .each(&rest)
        .into_iter()
        .map(|m| at.group(&m, 1))
        .find(|n| *n == own || !labels.contains(n));
    if let Some(n) = bad {
        let whose = if n == own {
            "this phase"
        } else {
            "no open phase of this plan"
        };
        return Some(format!("phase \"{}\" says its old path is deleted in {n}, which is {whose}: name the open phase that deletes it (planning.md Phases)", cut(ph, 80)));
    }
    let rest =
        Ere::new("deleted in P[0-9]+[a-z]?").replace(&named.replace(&rest, "", true), "", true);
    let gone = Ere::icase(GONE);
    let kept = Ere::icase(&format!(
        "([[:alnum:]'/-]+[^[:alnum:]]+){{0,3}}{KEEP}({AFTER}|[^[:alpha:]]|$)"
    ))
    .each(&rest)
    .into_iter()
    .find(|m| !gone.is_match(m))?;
    let kept = Ere::new("[^[:alnum:]]+$").replace(&kept, "", false);
    (!kept.is_empty()).then(|| format!("phase \"{}\" keeps an old path alive (\"{kept}\"): a phase that replaces something deletes what it replaces, cut per caller or verb (planning.md Phases); if a caller still needs it, name that caller and the open phase that deletes it as (wrapper for <caller>, deleted in P<n>)", cut(ph, 80)))
}

/// Each line of `## Reviewed` with its label form (indent, bullet and `**` cut); `None` at each
/// `## ` heading, where a label's lines end.
fn reviewed(text: &str) -> Vec<Option<(&str, String)>> {
    let lead = Ere::new("^[[:space:]]*([-*][[:space:]]+)?(\\*\\*)?");
    let mut inr = false;
    let mut out = Vec::new();
    for l in unfenced_lines(text) {
        if let Some(h) = l.strip_prefix("## ") {
            inr = h
                .strip_prefix("Reviewed")
                .is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace));
            out.push(None);
        } else if inr {
            out.push(Some((l, lead.replace(l, "", false))));
        }
    }
    out
}

/// A label line: a capitalized word or words and a colon.
fn opens_label(lab: &str) -> bool {
    Ere::new("^[A-Z][A-Za-z ]*:").is_match(lab)
}

/// The row ids on the `Overlap:` line of `## Reviewed` and the lines under it, up to the next label
/// or heading, sorted: an `epic: new` names every row of its shortlist there.
pub fn overlap_ids(text: &str) -> BTreeSet<String> {
    let id = Ere::new("\\b[a-z][a-z0-9]*-[0-9]+\\b");
    let (mut on, mut ids) = (false, BTreeSet::new());
    for r in reviewed(text) {
        let Some((l, lab)) = r else {
            on = false;
            continue;
        };
        if lab.starts_with("Overlap:") {
            on = true;
        } else if opens_label(&lab) {
            on = false;
        }
        if on {
            ids.extend(id.each(l));
        }
    }
    ids
}

/// A plan's `Owners:` line (planning.md, Owners:).
#[derive(Debug, PartialEq)]
pub enum Owners {
    /// `none: <search>`, as written.
    Unnamed(String),
    /// Each name, backticks stripped, split on commas and spaces.
    Names(Vec<String>),
}

/// The `Owners:` line under `## Reviewed`, its continuation lines joined; None when the plan has none.
pub fn owners_line(text: &str) -> Option<Owners> {
    let head = Ere::new("^Owners:(\\*\\*)?[[:space:]]*");
    let (mut on, mut line) = (false, None::<String>);
    for r in reviewed(text) {
        let Some((l, lab)) = r else {
            on = false;
            continue;
        };
        if lab.starts_with("Owners:") {
            on = true;
            line = Some(head.replace(&lab, "", false));
            continue;
        }
        if opens_label(&lab) {
            on = false;
        }
        if on && l.trim().is_empty() {
            on = false;
        }
        if let (true, Some(t)) = (on, line.as_mut()) {
            t.push(' ');
            t.push_str(l);
        }
    }
    let txt = line?.replace('`', "");
    let txt = txt.trim();
    if txt.starts_with("none:") {
        return Some(Owners::Unnamed(txt.to_string()));
    }
    let txt = txt.strip_suffix('.').unwrap_or(txt);
    Some(Owners::Names(
        txt.split([',', ' '])
            .filter(|w| !w.trim().is_empty())
            .map(String::from)
            .collect(),
    ))
}

/// The Owners: rule's gap: a `none:` names its search, a line names something, and each name is a
/// row key or writer file of owners.json or a store (`known`, fact-owners names). A plan with
/// no line has one gap only when its `## Changes` names script-tree code (`touched`).
pub fn owners_gap(
    owners: Option<Owners>,
    known: &[String],
    touched: Option<&str>,
) -> Option<String> {
    match owners {
        Some(Owners::Unnamed(t)) => (!Ere::new("^none:[[:space:]]+rg[[:space:]]+[^[:space:]]").is_match(&t))
            .then(|| format!("Owners: line says \"{t}\": a none: names the search that found no owner, as \"none: rg <query>\", never free text")),
        Some(Owners::Names(v)) if v.is_empty() => Some("Owners: line is empty: name the Owners rows and the stores this plan reads or writes, or \"none: rg <query>\"".into()),
        Some(Owners::Names(v)) => {
            let unknown: Vec<&str> = v.iter().filter(|n| !known.contains(n)).map(String::as_str).collect();
            (!unknown.is_empty()).then(|| format!("Owners: line names {}, no row key or writer file of owners.json and no store (fact-owners names lists them): fix the name, or say \"none: rg <query>\"", unknown.join(", ")))
        }
        None => touched.map(|t| format!("## Changes names {t} but ## Reviewed has no Owners: line: name the Owners rows (.config/fact-owners/owners.json) and the stores (stores.json) this change reads or writes, or \"none: rg <query>\" for the search that found none")),
    }
}

/// The gaps of an `epic: new` title alone, and its system: it reads `epic(<system>): <outcome>`, is
/// no standing "to standard" epic and carries no priority.
pub fn epic_title_gaps(t: &str) -> (Option<String>, Vec<String>) {
    let sys = Ere::new("^epic\\(([a-z0-9-]+)\\):[[:space:]]*[^[:space:]]").group(t, 1);
    if sys.is_empty() {
        return (
            None,
            vec![format!("epic: new {t} is no epic(<system>): <outcome>")],
        );
    }
    let mut gaps = Vec::new();
    if Ere::icase("^epic\\([^)]*\\):.* to standard([[:space:]]+#[^[:space:]]+)*$").is_match(t) {
        gaps.push(format!("epic: new {t} is a standing \"to standard\" title, which notes and project-stage-check file, never a plan"));
    }
    if agent_core::md::task_priority(t).is_some() {
        gaps.push(format!("epic: new {t} carries a priority, which notes refuses on an epic: it ranks as its most urgent open row, so drop the tag"));
    }
    (Some(sys), gaps)
}

/// A JSON value as jq's string interpolation writes it: a string bare, anything else as JSON.
pub fn interp(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_json(), String::from)
}

/// One `notes ptask <board> similar --epic --json` hit as a line: `<id> (<owner or kind>, <percent>%)`
/// and its text, whitespace squeezed, cut at 100 characters (`...` after a cut when `dots`).
pub fn hit_line(h: &Value, dots: bool) -> String {
    let owner = h
        .get("owner")
        .filter(|o| o.truthy())
        .unwrap_or(h.at("kind"));
    let pct = h
        .get("percent")
        .filter(|o| o.truthy())
        .map_or("0".into(), interp);
    let raw = h
        .get("text")
        .filter(|t| t.truthy())
        .map_or(String::new(), interp);
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let said = match text.chars().count() {
        0 => String::new(),
        n if dots && n > 100 => format!(": {}...", cut(&text, 100)),
        _ => format!(": {}", cut(&text, 100)),
    };
    format!("{} ({}, {pct}%){said}", interp(h.at("id")), interp(owner))
}

/// The Overlap: gap of an `epic: new`: the rows of its shortlist (`sim`, the CLI's hits) that
/// `## Reviewed` does not name, each inline so writing Overlap: needs no lookup.
pub fn overlap_gap(sim: &[Value], plan: &str, board: &str) -> Option<String> {
    let named = overlap_ids(plan);
    let short: BTreeSet<&str> = sim
        .iter()
        .filter_map(|h| h.at("id").as_str())
        .filter(|i| !i.is_empty())
        .collect();
    let missing: Vec<&str> = short.into_iter().filter(|i| !named.contains(*i)).collect();
    if missing.is_empty() {
        return None;
    }
    let mut seen = BTreeSet::new();
    let rows: Vec<String> = sim
        .iter()
        .filter(|h| {
            h.at("id")
                .as_str()
                .is_some_and(|i| missing.contains(&i) && seen.insert(i.to_string()))
        })
        .map(|h| hit_line(h, true))
        .collect();
    Some(format!("epic: new: Overlap: under ## Reviewed does not name these rows most like it on {board}; give each its id there with why it is other work, or put the one that is this work on the epic: line: {}", rows.join("; ")))
}

/// A `## Phases` box: its place in the checklist, the key it is matched by (its `<!-- row:<id> -->`,
/// else its place), and whether it is ticked.
fn boxes(text: &str) -> Vec<(usize, String, bool)> {
    let mark = Ere::new("<!-- row:[^ ]+ -->");
    let (mut inp, mut out) = (false, Vec::new());
    for l in unfenced_lines(text) {
        if l.starts_with("## ") {
            inp = heads(l, "Phases");
            continue;
        }
        let b = l.as_bytes();
        let item = b.len() >= 6
            && matches!(b[0], b'-' | b'*')
            && &b[1..3] == b" ["
            && matches!(b[3], b' ' | b'x' | b'X' | b'-')
            && &b[4..6] == b"] ";
        if inp && item {
            let n = out.len() + 1;
            let found = mark.each(l).into_iter().next();
            out.push((
                n,
                found.unwrap_or_else(|| format!("n{n}")),
                matches!(b[3], b'x' | b'X'),
            ));
        }
    }
    out
}

/// The boxes ticked in `cur` that `after` leaves open or gone, `P<place>` each: a ticked box is a
/// landed phase, so a write over it would have dispatch read the new phase there as landed.
pub fn reopened(cur: &str, after: &str) -> Vec<String> {
    let done: BTreeSet<String> = boxes(after)
        .into_iter()
        .filter(|b| b.2)
        .map(|b| b.1)
        .collect();
    boxes(cur)
        .into_iter()
        .filter(|b| b.2 && !done.contains(&b.1))
        .map(|b| format!("P{}", b.0))
        .collect()
}

#[cfg(test)]
#[path = "planrules_tests.rs"]
mod tests;
