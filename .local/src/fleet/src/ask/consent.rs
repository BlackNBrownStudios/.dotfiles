//! The human's yes to one change: the ask for it, and what their answer to that ask means. An ask
//! ends in a token of the lines the change itself adds and removes, so a yes covers those lines alone,
//! a merge of the base or of another PR into the same file keeps it, and an edited change is asked
//! again, its old ask dropped. agent-land's protected files (land/protected.rs) ask through it.

use agent_core::asks::{self, Ask, Scope};
use std::collections::HashMap;
use std::path::Path;

use super::post::{HOLDS_ONE, QUESTION_MAX};
use crate::row_tags::human_approves;
use crate::store::text::oneline;
use fleet_base::json::Value;

/// How much of a change the ask shows.
const SHOWN_LINES: usize = 12; // mechanism: an ask is read on a phone
const SHOWN_CHARS: usize = 120; // mechanism: as SHOWN_LINES

/// A change that merges only on the human's yes: WHAT it does (`#7 changes x`), the first protected
/// file's name, the queue item and project the ask is for.
pub struct Change<'a> {
    pub what: &'a str,
    /// The PR it is of, `owner/repo#7`.
    pub of: &'a str,
    /// Reads the PR's title, called only when an ask is posted.
    pub title: &'a dyn Fn() -> Result<String, String>,
    pub name: &'a str,
    pub item: &'a str,
    pub project: &'a str,
    /// What git prints for it with `DIFF`.
    pub diff: &'a str,
    /// The PR's head the gate reads it at, which a posted ask records on the item.
    pub head: &'a str,
}

/// How the question may end: naming the file, or without it when that is too long (the context names it).
fn tails(name: &str) -> [String; 2] {
    [
        format!(", which changes the protected file {name}?"),
        ", which changes a protected file?".to_string(),
    ]
}

/// What the human reads first: the PR by its title, which is cut only when it is too long even with no file name.
fn question(pr: &str, title: &str, name: &str) -> String {
    // In the title these would read as a second PR the ask is about, or as a link to one (prs.rs).
    let plain = ["#", "://", "/pull"]
        .iter()
        .fold(title.to_string(), |t, mark| t.replace(mark, " "));
    let title = visible(&oneline(&plain));
    let tails = tails(name);
    let ask = |title: &str, tail: &str| format!("Merge {pr} ({title}){tail}");
    let long = |q: &str| q.chars().count().saturating_sub(QUESTION_MAX);
    let mut whole = tails.iter().map(|t| ask(&title, t));
    whole.find(|q| long(q) == 0).unwrap_or_else(|| {
        let over = long(&ask(&title, &tails[1])) + "...".len();
        let kept = title.chars().count().saturating_sub(over);
        let cut: String = title.chars().take(kept).collect();
        ask(&format!("{cut}..."), &tails[1])
    })
}

/// Whether ASKED is a question `question` writes for the PR and file, whatever title it shows: a yes is to the
/// lines the context's token names, so a retitled PR keeps it. An ask with no title is one posted before titles.
fn worded(asked: &str, pr: &str, name: &str) -> bool {
    let Some(rest) = asked.strip_prefix(&format!("Merge {pr}")) else {
        return false;
    };
    tails(name)
        .iter()
        .filter_map(|t| rest.strip_suffix(oneline(t).as_str()))
        .any(|t| t.is_empty() || (t.starts_with(" (") && t.ends_with(')')))
}

/// Where the human stands on a change.
#[derive(Debug, PartialEq)]
enum Stand {
    /// Ask id.
    Yes(String),
    /// Ask id, answer.
    No(String, String),
    Waiting(String),
    Unasked,
}

/// The `paths` (as `NAMES` prints them, each ended by a NUL) a name in `list`'s "Protected files" matches. None when the list cannot be
/// read or names nothing: a failed read must not open the door.
pub fn protected<'a>(list: &str, paths: &'a str) -> Option<Vec<&'a str>> {
    let names = crate::judge::floor(list, "Protected files");
    let hit = |p: &&str| names.iter().any(|n| p.contains(n.as_str()));
    (!names.is_empty()).then(|| paths.split_terminator('\0').filter(hit).collect())
}

/// The entries of `list`'s "Protected lines", each a path part and a line start split at `|`: a path
/// that contains the part is protected when its change adds or removes a line with that start.
fn line_rules(list: &str) -> Vec<(String, String)> {
    crate::judge::floor(list, "Protected lines")
        .into_iter()
        .filter_map(|e| {
            let (part, start) = e.split_once('|')?;
            (!part.is_empty() && !start.is_empty()).then(|| (part.to_string(), start.to_string()))
        })
        .collect()
}

/// Whether PATCH (git's `--patch` output) adds or removes a line that starts with one of STARTS once
/// its leading blanks and an `export ` are dropped. Only a hunk's lines count, so a file header never does.
fn changes_line(patch: &str, starts: &[&str]) -> bool {
    let mut in_hunk = false;
    patch.lines().any(|l| {
        if l.starts_with("diff --git ") {
            in_hunk = false;
        } else if l.starts_with("@@") {
            in_hunk = true;
        } else if let Some(body) = l.strip_prefix(['+', '-']).filter(|_| in_hunk) {
            let body = body.trim_start();
            let body = body.strip_prefix("export ").unwrap_or(body).trim_start();
            return starts.iter().any(|s| body.starts_with(s));
        }
        false
    })
}

/// The git words that print every path a change touches, a rename's old one too. `-z` or git quotes
/// a path that is not ASCII, which then names no file; a repo's `ignore = all` hides no submodule.
pub const NAMES: [&str; 6] = [
    "diff",
    "--name-only",
    "-z",
    "--no-renames",
    "--no-relative",
    "--ignore-submodules=none",
];

/// `git <args>`: its stdout, or the call and the last line of its error.
fn git(args: &[&str]) -> Result<String, String> {
    agent_core::forge::remote::git_via(fleet_base::output, "", args)
        .map_err(|e| format!("git {}: {}", args.join(" "), e.lines().last().unwrap_or("")))
}

/// The range HEAD's change on BASE is read over, and the protected paths in it. When a history has
/// several merge bases `BASE...HEAD` reads from one of them and can miss a change, so a protected path
/// seen from any of them is refused until the base is merged in.
pub fn touched(list: &str, base: &str) -> Result<(String, Vec<String>), String> {
    let range = format!("{base}...HEAD");
    let rules = line_rules(list);
    let hits = |of: &[&str]| -> Result<Vec<String>, String> {
        let paths = git(&[&NAMES[..], of].concat())?;
        let found = protected(list, &paths)
            .ok_or_else(|| format!("{list} cannot be read or names no file"))?;
        let mut out: Vec<String> = found.iter().map(|p| p.to_string()).collect();
        for p in paths.split_terminator('\0').filter(|p| !found.contains(p)) {
            let starts: Vec<&str> = rules
                .iter()
                .filter(|(part, _)| p.contains(part.as_str()))
                .map(|(_, start)| start.as_str())
                .collect();
            if starts.is_empty() {
                continue;
            }
            let file = format!(":(top,literal){p}");
            let patch = git(&[&DIFF[..], of, &["--", file.as_str()][..]].concat())?;
            if changes_line(&patch, &starts) {
                out.push(p.to_string());
            }
        }
        Ok(out)
    };
    let bases = git(&["merge-base", "--all", base, "HEAD"])?;
    if bases.lines().count() > 1 {
        for b in bases.lines() {
            if let Some(p) = hits(&[b, "HEAD"])?.first() {
                return Err(format!("this branch and {base} have several merge bases, and from {b} it changes the protected file {p}: merge {base} into the branch, then run this landing again"));
            }
        }
    }
    let found = hits(&[&range])?;
    Ok((range, found))
}

/// What git prints with `DIFF` for the protected PATHS over RANGE, a `:` line for each of them.
pub fn change(range: &str, paths: &[String]) -> Result<String, String> {
    let files: Vec<String> = paths.iter().map(|p| format!(":(top,literal){p}")).collect();
    let mut args = DIFF.to_vec();
    args.extend([range, "--"]);
    args.extend(files.iter().map(String::as_str));
    let diff = git(&args)?;
    if diff.lines().filter(|l| l.starts_with(':')).count() == paths.len() {
        Ok(diff)
    } else {
        Err("git did not print a change for each of those files, so the human would not see all of it (a file name that is not UTF-8 does this: rename it)".to_string())
    }
}

/// The git words that print a change for a `Change`: a `:` line per file with its modes, blobs and
/// status, then its lines. No attribute, textconv, rename read or git config can hide a line or
/// change the token.
pub(crate) const DIFF: [&str; 18] = [
    "-c",
    "core.quotePath=false",
    "diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--raw",
    "--patch",
    "--unified=0",
    "--no-abbrev",
    "--no-renames",
    "--text",
    "--no-textconv",
    "--no-ext-diff",
    "--no-color",
    "--no-relative",
    "--ignore-submodules=none",
    "--submodule=short",
    "--diff-algorithm=myers",
];

/// The end of every token of the PR `of`.
fn mark(of: &str) -> String {
    format!(" of {of})")
}

/// The token of a change to the PR `of`: each file's path, modes and status, and the lines it adds
/// and removes. Not the blobs or a hunk's place: those move when the base or another PR changes other
/// lines of the same file, and the human's yes was to these lines.
pub(crate) fn token(diff: &str, of: &str) -> String {
    let mut said: Vec<String> = diff
        .lines()
        .filter_map(|l| l.strip_prefix(':'))
        .map(|raw| {
            let (meta, path) = raw.split_once('\t').unwrap_or((raw, ""));
            let f: Vec<&str> = meta.split(' ').collect();
            let kept = [0, 1, 4].map(|i| f.get(i).copied().unwrap_or_default());
            format!(":{} {path}", kept.join(" "))
        })
        .collect();
    said.extend(parts(diff).into_iter().map(|p| match p {
        Part::File(name) => format!("diff {name}"),
        Part::Mode(l) | Part::Line(l) | Part::Note(l) => l.to_string(),
    }));
    let hex = fleet_base::sha256::hex(said.join("\n").as_bytes());
    format!("(change {}{}", &hex[..12], mark(of))
}

/// Whether an ask is one `post` made. No standing order answers it or is proposed from it: a yes
/// covers one change, and the order would answer as the judge.
pub fn asks_for_one(a: &Ask) -> bool {
    pr_of(a).is_some()
}

/// The PR (`owner/repo#7`) an ask `post` made is for, read from its token's tail; None for any
/// other ask.
pub fn pr_of(a: &Ask) -> Option<&str> {
    let (_, t) = a.get("context").rsplit_once("(change ")?;
    let of = t.strip_suffix(')')?.get(12..)?.strip_prefix(" of ")?;
    (a.get("kind") == "approval").then_some(of)
}

/// The pending asks `post` made under `root`, by the PR each is for (lowercased) to its id: each
/// such PR merges only once the human answers (fleet-sessions reads it NEEDS, not stalled).
pub fn waiting(root: &Path) -> HashMap<String, String> {
    asks::files(root, Scope::All)
        .iter()
        .filter_map(|f| {
            let a = Ask::read(f).filter(|a| a.get("status") == "pending")?;
            let of = pr_of(&a)?.to_ascii_lowercase();
            Some((of, a.id_or(f).to_string()))
        })
        .collect()
}

/// A changed line's text with what a reader would not see spelled out: blanks at an end, tabs and runs
/// of blanks (an ask is stored with them squeezed), control characters and any that is not ASCII.
fn visible(l: &str) -> String {
    let mut out = String::new();
    let mut rest = l;
    while let Some(c) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(c).len();
        let edge = out.is_empty() || run == rest.len();
        match c {
            ' ' if edge || run > 1 => out += &format!("[{run} spaces]"),
            '\t' => out += &format!("[{run} tabs]"),
            ' '..='~' => out += &rest[..run],
            _ => out += &c.escape_default().to_string().repeat(run / c.len_utf8()),
        }
        rest = &rest[run..];
    }
    out
}

/// A changed line as the ask shows it: cut, it says how much is missing.
fn line(l: &str) -> String {
    let l = &format!("{}{}", &l[..1], visible(&l[1..]));
    match l.char_indices().nth(SHOWN_CHARS) {
        Some((at, _)) => format!(
            "{} [CUT, {} more characters, read them in the PR]",
            &l[..at],
            l[at..].chars().count()
        ),
        None => l.to_string(),
    }
}

/// What a reader of a change is told, in its order.
#[derive(Debug, PartialEq)]
enum Part<'a> {
    /// A file's path.
    File(&'a str),
    /// A mode line before its hunks.
    Mode(&'a str),
    /// A line added (`+`) or removed (`-`).
    Line(&'a str),
    /// A `\` note on the line before it.
    Note(&'a str),
}

/// The parts of a change, as git prints it with `DIFF`.
fn parts(diff: &str) -> Vec<Part<'_>> {
    let (mut out, mut hunk) = (Vec::new(), false);
    // Not `lines()`, which would drop the carriage return a change adds or removes.
    for l in diff.split('\n') {
        if let Some(names) = l.strip_prefix("diff --git ") {
            hunk = false;
            // `a/x b/x`: the same path twice, whatever it holds.
            let name = names.get(names.len() / 2 + 1..).unwrap_or(names);
            out.push(Part::File(name.strip_prefix("b/").unwrap_or(name)));
        } else if l.starts_with("@@") {
            hunk = true;
        } else if hunk && l.starts_with(['+', '-']) {
            out.push(Part::Line(l));
        } else if hunk && l.starts_with('\\') {
            out.push(Part::Note(l));
        } else if !hunk && l.contains(" mode ") {
            out.push(Part::Mode(l));
        }
    }
    out
}

/// The first changed lines of a change under their files, and how many more there are.
fn shown(diff: &str) -> String {
    let (mut out, mut lines) = (Vec::new(), 0);
    for p in parts(diff) {
        match p {
            Part::File(name) => out.push(format!("[{}]", visible(name))),
            Part::Line(l) => {
                lines += 1;
                if lines <= SHOWN_LINES {
                    out.push(line(l));
                }
            }
            Part::Note(l) if lines <= SHOWN_LINES => out.push(l.to_string()),
            Part::Mode(l) => out.push(l.to_string()),
            Part::Note(_) => {}
        }
    }
    if lines == 0 {
        out.push("no line, only the file's name or mode".to_string());
    }
    if lines > SHOWN_LINES {
        out.push(format!(
            "and {} MORE LINES, read them in the PR",
            lines - SHOWN_LINES
        ));
    }
    out.join(" ; ")
}

/// Whether an answer is a yes: approve and nothing else but case and closing punctuation, as
/// fleet-dispatch's merge_approved reads one ("do not approve" names the word too).
fn is_yes(answer: &str) -> bool {
    let a = answer.trim().to_lowercase();
    let a = a.trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    a == "approve" || a == "approved"
}

/// Why no word of an ask `post` made is changed: the gate takes the human's answer only to the ask as
/// it posted it, so a reworded one would void their yes or no.
pub fn fixed(ask: &Ask) -> Option<String> {
    asks_for_one(ask).then(|| {
        let id = ask.get("id");
        format!("ask {id} is for one protected change, and its words stay as they were posted")
    })
}

/// The human's stand on a change among the asks whose question ASKS_IT accepts and whose context is
/// CONTEXT. A no outranks a yes; a judge's or an agent's answer, and an ask closed with none, is no
/// stand. The whole ask must be what `post` writes: one that words the change another way is no yes to it.
fn stand_in(asks: &[Ask], asks_it: impl Fn(&str) -> bool, context: &str) -> Stand {
    let ours = |a: &Ask| {
        asks_it(a.get("question"))
            && a.get("context") == context
            && a.get("option_notes") == format!("{APPROVE}|{HOLD}")
            && ["recommend", "recommend_why", "previews"]
                .iter()
                .all(|k| a.get(k).is_empty())
    };
    let mut at = Stand::Unasked;
    for a in asks {
        if !ours(a) {
            continue;
        }
        let id = a.get("id").to_string();
        match (a.get("status"), a.get("answered_by"), a.get("answer")) {
            ("answered", "human", said) if is_yes(said) => at = Stand::Yes(id),
            ("answered", "human", said) => return Stand::No(id, said.to_string()),
            ("pending", _, _) if at == Stand::Unasked => at = Stand::Waiting(id),
            _ => {}
        }
    }
    at
}

/// Every ask on file.
fn all() -> Vec<Ask> {
    let files = asks::files(&asks::root(), Scope::All);
    files.iter().filter_map(|f| Ask::read(f)).collect()
}

/// The PR `of` changes no protected file now: an ask an earlier content of it left is dropped, and
/// its hold comes off the item.
pub fn settled(of: &str, item: &str) {
    let held = all();
    if held.iter().any(|a| a.get("context").ends_with(&mark(of))) {
        drop_older(&held, of);
        lift(item, of);
    }
}

/// Why a change does not go ahead: it is the human's turn, or the gate itself could not run.
#[derive(Debug)]
pub enum Refused {
    /// They have not answered yet, or said no.
    Human(String),
    Broken(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused::Broken(why)
    }
}

/// The ask the human said yes to C in, else why nothing goes ahead: their no, the ask still open,
/// or the one this call posted.
pub fn approved(c: &Change) -> Result<String, Refused> {
    let held = all();
    const THEN: &str = "Nothing merged; re-run once they answer";
    let needs = format!("{}, which only the human may approve", c.what);
    match stand_in(&held, |q| worded(q, c.of, c.name), &context(c)) {
        Stand::Yes(id) => {
            lift(c.item, c.of);
            Ok(id)
        }
        Stand::No(id, said) => {
            let no = format!("{needs}: they answered ask {id} with \"{said}\", so it does not merge unless they change that answer (agent-ask answer {id} approve) and this landing is run again");
            // Still the human's no when the hold cannot be written: the gate refuses all the same.
            let why = match hold(c.item, c.of) {
                Ok(()) => no,
                Err(fault) => format!("{no}. The hold could not be recorded on {}, so dispatch may start a lander that this gate refuses again: {fault}", c.item),
            };
            Err(Refused::Human(why))
        }
        Stand::Waiting(id) => Err(Refused::Human(format!(
            "{needs}: ask {id} is waiting on them. {THEN}{}",
            // at this head: a push that left the protected change alone keeps the ask, and their yes comes after it
            record(c, &id)
        ))),
        Stand::Unasked => {
            let title = (c.title)().map_err(|why| {
                format!("{needs}, and the PR's title could not be read for the ask: {why}")
            })?;
            // A no covered the older content, so it holds this one no more.
            drop_older(&held, c.of);
            lift(c.item, c.of);
            Err(match post(c, &question(c.of, &title, c.name)) {
                Ok(id) => Refused::Human(format!(
                    "{needs}: posted ask {id}. {THEN}{}",
                    record(c, &id)
                )),
                Err(why) => {
                    Refused::Broken(format!("{needs}, and the ask could not be posted: {why}"))
                }
            })
        }
    }
}

/// Record ask ID, still open, on the item as its merge ask at the head the gate reads now (`merge_ask: <id> <head>`, the field
/// dispatch's merge_approved reads): once the human answers approve, dispatch lands that head with no session and a
/// push since needs a new yes (ar-12395). Empty when it recorded, else the sentence saying it did not: the ask stands
/// either way, and a lander session re-runs this gate, which reads the answer from the ask itself.
fn record(c: &Change, id: &str) -> String {
    if c.item.is_empty() || c.head.is_empty() {
        return String::new();
    }
    let at = format!("merge_ask={id} {}", c.head);
    match queue_said(crate::queue::TOOL.call(&["set", c.item, &at]).run(), "set") {
        Ok(_) => String::new(),
        Err(fault) => format!(" It is not recorded on {} ({fault}), so its yes starts a session instead of landing it.", c.item),
    }
}

/// The queue item, Null when it cannot be read.
fn shown_item(item: &str) -> Value {
    let shown = crate::queue::TOOL.call(&["show", item, "--json"]).run();
    fleet_base::json::parse(&shown.out).unwrap_or(Value::Null)
}

/// The PRs an item's `held_prs:` names: those the human said no to.
fn held_prs(item: &Value) -> Vec<&str> {
    let prs = item.at("held_prs").as_str().unwrap_or_default();
    prs.split_whitespace().collect()
}

/// What agent-queue printed, else the line saying why it failed.
fn queue_said(r: crate::kept::Ran, verb: &str) -> Result<String, String> {
    if r.rc == 0 {
        Ok(r.out)
    } else {
        Err(format!(
            "agent-queue {verb} failed ({}): {}",
            r.rc,
            r.err.lines().last().unwrap_or("")
        ))
    }
}

/// The `set` that holds the PR `of` on an item shown as SHOWN: an item that could not be read or
/// parsed is an error, so a failed read never writes over the holds already on it.
fn held(shown: Result<String, String>, of: &str) -> Result<String, String> {
    let it = fleet_base::json::parse(&shown?)
        .ok_or_else(|| "agent-queue show printed no item".to_string())?;
    let mut prs = held_prs(&it);
    if !prs.contains(&of) {
        prs.push(of);
    }
    Ok(format!("held_prs={}", prs.join(" ")))
}

/// The human said no to the PR `of`: it is theirs to merge, so dispatch starts no lander on the item
/// (human_merges_pr reads held_prs, which a fix-ci restamp of pr_owner leaves).
fn hold(item: &str, of: &str) -> Result<(), String> {
    if item.is_empty() {
        return Ok(());
    }
    let show = crate::queue::TOOL.call(&["show", item, "--json"]).run();
    let prs = held(queue_said(show, "show"), of)?;
    let set = crate::queue::TOOL
        .call(&["set", item, "pr_owner=human", &prs])
        .run();
    queue_said(set, "set").map(|_| ())
}

/// What `lift` sets on the item, nothing when no hold of `of` is on it. The stamp goes with the last
/// hold, but an item tagged legal-pr or auth-pr carries its own.
fn lifted(item: &Value, of: &str) -> Vec<String> {
    let text = |k: &str| item.at(k).as_str().unwrap_or_default();
    let mut prs = held_prs(item);
    if !prs.contains(&of) {
        return Vec::new();
    }
    prs.retain(|p| *p != of);
    let mut set = vec![format!("held_prs={}", prs.join(" "))];
    if prs.is_empty() && text("pr_owner") == "human" && !human_approves(text("tags")) {
        set.push("pr_owner=".to_string());
    }
    set
}

/// Take the hold of the PR `of` off the item, so dispatch lands it again.
fn lift(item: &str, of: &str) {
    let set = lifted(&shown_item(item), of);
    if !set.is_empty() {
        let mut words = vec!["set", item];
        words.extend(set.iter().map(String::as_str));
        let _ = crate::queue::TOOL.call(&words).run();
    }
}

/// Drop the PR's open asks for content it no longer has: a yes to one would approve nothing, and a
/// session holds one open ask, so it would refuse the new one.
fn drop_older(held: &[Ask], of: &str) {
    drop_pending(held, of, "superseded: the PR changed");
}

/// Drop each pending ask in HELD that `post` made for the PR `of`, with WHY.
fn drop_pending(held: &[Ask], of: &str, why: &str) {
    for a in held {
        if a.get("status") == "pending" && pr_of(a) == Some(of) {
            let _ = super::TOOL.call(&["drop", a.get("id"), why]).run();
        }
    }
}

/// Why an ask for a PR no longer stands, from the PR's `agent-core pr-ci line` (`<state> <merge oid> <head oid>
/// <ci> <mergeable> ...`): it merged or closed, conflicts with its base, or its checks are red. None while it is
/// open, mergeable and not red: a runner fault (INFRA) or checks still running are no red.
pub fn premise_gone(line: &str) -> Option<&'static str> {
    let w: Vec<&str> = line.split_whitespace().collect();
    match (*w.first()?, w.get(3).copied(), w.get(4).copied()) {
        ("MERGED", ..) => Some("it merged"),
        ("CLOSED", ..) => Some("it was closed"),
        (_, _, Some("CONFLICTING")) => Some("it conflicts with its base"),
        (_, Some("FAIL"), _) => Some("its checks are red"),
        _ => None,
    }
}

/// The words a withdrawn ask is dropped with: the human is asked only about a PR that can merge as it stands.
fn withdrawn_why(of: &str, why: &str) -> String {
    format!("premise gone: {of} {why}, so it cannot merge as asked; agent-land asks again once its checks are green and it merges clean")
}

/// Drop the pending asks for the PR `of`, whose premise is gone for WHY (`premise_gone`'s words).
pub fn withdraw(of: &str, why: &str) {
    drop_pending(&all(), of, &withdrawn_why(of, why));
}

/// Each pending ask in ASKS whose PR READ says (by `premise_gone`) no longer stands: its id and the words it is
/// dropped with. READ takes the PR and the ask's project and answers the PR's pr-ci line, None when it cannot be
/// read: an unread PR keeps its ask.
fn gone(asks: &[Ask], read: &mut dyn FnMut(&str, &str) -> Option<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for a in asks.iter().filter(|a| a.get("status") == "pending") {
        let Some(of) = pr_of(a) else { continue };
        if let Some(why) = read(of, a.get("project")).as_deref().and_then(premise_gone) {
            out.push((a.get("id").to_string(), withdrawn_why(of, why)));
        }
    }
    out
}

/// Withdraw every pending protected-file ask whose PR turned red, conflicts, merged or closed since it was posted,
/// each read by READ (as `gone` takes it): one line per ask dropped, `<id>\t<why>`.
pub fn withdraw_broken(read: &mut dyn FnMut(&str, &str) -> Option<String>) -> String {
    let mut out = String::new();
    for (id, why) in gone(&all(), read) {
        if super::TOOL
            .call(&["drop", id.as_str(), why.as_str()])
            .run()
            .rc
            == 0
        {
            out += &format!("{id}\t{why}\n");
        }
    }
    out
}

/// What each option of the ask does.
const APPROVE: &str = "this change merges";
const HOLD: &str = "nothing merges and the PR stays open";

/// The ask's context, as it is stored.
fn context(c: &Change) -> String {
    oneline(&format!(
        "A protected file is one an agent may change only with your yes, because a wrong edit stops shared work. Its lines (- old, + new): {}. {}",
        shown(c.diff),
        token(c.diff, c.of)
    ))
}

/// Post the ask for C: its id, or the line saying why there is none.
fn post(c: &Change, question: &str) -> Result<String, String> {
    let (context, options) = (context(c), format!("approve={APPROVE}|hold={HOLD}"));
    let mut args = vec!["post", "--kind", "approval", "--options", &options];
    args.extend(["--task", c.item, "--project", c.project]);
    args.extend(["--context", &context, "--", question]);
    let r = super::TOOL.call(&args).run();
    if r.rc == 0 {
        // The card agent-ask writes on stderr in an attended pane: a landing run by hand shows it.
        eprint!("{}", r.err);
        return Ok(r.out.lines().last().unwrap_or("").to_string());
    }
    // agent-ask's own advice there, one ask that covers both, would leave this change with no token.
    Err(match r.err.lines().find_map(|l| l.strip_prefix(HOLDS_ONE)) {
        Some(other) => format!("this session may hold one open ask, and it holds {other}. Leave that ask as it is and run this landing again once it is answered"),
        None => r.err.lines().last().unwrap_or("").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOTS: &str = ":100644 100644 aaa bbb M\ts\n\ndiff --git a/s b/s\nindex aaa..bbb 100644\n--- a/s\n+++ b/s\n@@ -1 +1 @@\n-slots: 46\n+slots: 19\n";

    /// A pending ask `post` would write for the PR OF, as id ID.
    fn asked(id: &str, status: &str, of: &str) -> Ask {
        Ask::parse(&format!(
            "id: {id}\nstatus: {status}\nkind: approval\nproject: p\ncontext: x. {}\n",
            token(SLOTS, of)
        ))
    }

    #[test]
    fn an_ask_is_withdrawn_once_its_pr_turns_red_or_conflicts_and_kept_while_it_can_merge() {
        // ar-12944: private 869 was asked about 50 minutes after its check went red.
        let asks = [
            asked("RED", "pending", "o/r#1"),
            asked("CONF", "pending", "o/r#2"),
            asked("GREEN", "pending", "o/r#3"),
            asked("INFRA", "pending", "o/r#4"),
            asked("UNREAD", "pending", "o/r#5"),
            asked("DONE", "answered", "o/r#1"),
            Ask::parse("id: OTHER\nstatus: pending\nkind: approval\ncontext: no token\n"),
        ];
        let mut seen = Vec::new();
        let mut read = |of: &str, project: &str| {
            seen.push(format!("{of} {project}"));
            match of {
                "o/r#1" => Some("OPEN - h1 FAIL MERGEABLE 9 99".to_string()),
                "o/r#2" => Some("OPEN - h2 PASS CONFLICTING - -".to_string()),
                "o/r#3" => Some("OPEN - h3 PASS MERGEABLE - -".to_string()),
                "o/r#4" => Some("OPEN - h4 INFRA MERGEABLE 9 99".to_string()),
                _ => None,
            }
        };
        let dropped = gone(&asks, &mut read);
        let ids: Vec<&str> = dropped.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["RED", "CONF"]);
        assert_eq!(
            dropped[0].1,
            "premise gone: o/r#1 its checks are red, so it cannot merge as asked; agent-land asks again once its checks are green and it merges clean"
        );
        assert!(dropped[1].1.contains("o/r#2 it conflicts with its base"));
        // Only a pending protected-file ask costs a read.
        assert_eq!(
            seen,
            ["o/r#1 p", "o/r#2 p", "o/r#3 p", "o/r#4 p", "o/r#5 p"]
        );
    }

    #[test]
    fn a_pr_line_names_the_premise_gone() {
        assert_eq!(premise_gone("MERGED m h PASS - - -"), Some("it merged"));
        assert_eq!(premise_gone("CLOSED - h PASS - - -"), Some("it was closed"));
        assert_eq!(
            premise_gone("OPEN - h PENDING CONFLICTING - -"),
            Some("it conflicts with its base")
        );
        assert_eq!(
            premise_gone("OPEN - h FAIL UNKNOWN 1 2"),
            Some("its checks are red")
        );
        assert_eq!(premise_gone("OPEN - h PENDING UNKNOWN - -"), None);
        assert_eq!(premise_gone(""), None);
        assert_eq!(
            pr_of(&asked("A", "pending", "f.example/o/r#12")),
            Some("f.example/o/r#12")
        );
    }

    #[test]
    fn a_protected_path_is_one_the_list_names_and_an_unread_list_is_none() {
        let d = fleet_base::test_util::Scratch::new("protected");
        let list = d.0.join("protected-files.md");
        std::fs::write(&list, "### Protected files\n- `ci/pool/`\n- `list.md`\n").unwrap();
        let at = |paths| protected(list.to_str().unwrap(), paths);
        assert_eq!(
            at("x/ci/pool/\u{e9}.yaml\0a.sh\0list.md\0"),
            Some(vec!["x/ci/pool/\u{e9}.yaml", "list.md"])
        );
        assert_eq!(at("a.sh\0"), Some(vec![]));
        std::fs::write(&list, "### Protected files\n").unwrap();
        assert_eq!(at("list.md"), None);
        std::fs::remove_file(&list).unwrap();
        assert_eq!(at("list.md"), None);
    }

    #[test]
    fn a_protected_line_is_a_hunk_line_with_a_listed_start_and_a_header_is_none() {
        let d = fleet_base::test_util::Scratch::new("protected-lines");
        let list = d.0.join("protected-files.md");
        std::fs::write(
            &list,
            "### Protected files\n- `list.md`\n### Protected lines\n- `agents/|BUDGET_CALL_USD=`\n- `no-start|`\n",
        )
        .unwrap();
        let rules = line_rules(list.to_str().unwrap());
        assert_eq!(
            rules,
            vec![("agents/".to_string(), "BUDGET_CALL_USD=".to_string())]
        );
        let budget = SLOTS
            .replace("-slots: 46", "-BUDGET_CALL_USD=1")
            .replace("+slots: 19", "+  export BUDGET_CALL_USD=8");
        assert!(changes_line(&budget, &["BUDGET_CALL_USD="]));
        assert!(changes_line(
            &budget.replace("+  export BUDGET_CALL_USD=8\n", ""),
            &["BUDGET_CALL_USD="]
        ));
        assert!(!changes_line(SLOTS, &["BUDGET_CALL_USD="]));
        assert!(!changes_line(
            &budget.replace("BUDGET_CALL_USD", "# BUDGET_CALL_USD"),
            &["BUDGET_CALL_USD="]
        ));
        let header = "diff --git a/s b/s\n--- a/BUDGET_CALL_USD=\n+++ b/BUDGET_CALL_USD=\n@@ -1 +1 @@\n-a\n+b\n";
        assert!(!changes_line(header, &["BUDGET_CALL_USD="]));
    }

    #[test]
    fn a_token_is_the_content_and_the_ask_says_what_it_leaves_out() {
        let at = |diff: &str| token(diff, "o/r#7");
        assert_eq!(at(SLOTS), at(&SLOTS.replace("@@ -1 +1", "@@ -9 +9")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("+slots: 19", "+slots: 18")));
        assert_ne!(at(SLOTS), token(SLOTS, "o/r#70"));
        assert!(at(SLOTS).ends_with(" of o/r#7)"));
        assert_eq!(shown(SLOTS), "[s] ; -slots: 46 ; +slots: 19");
        // A changed line that reads like a header is still a line.
        let odd = SLOTS.replace("-slots: 46", "--- slots: 46");
        assert_eq!(shown(&odd), "[s] ; --- slots: 46 ; +slots: 19");
        let long = format!("{SLOTS}{}", "+x\n".repeat(SHOWN_LINES));
        assert!(shown(&long).ends_with("and 2 MORE LINES, read them in the PR"));
        let wide = SLOTS.replace("+slots: 19", &format!("+{}", "x".repeat(SHOWN_CHARS + 4)));
        assert!(shown(&wide).ends_with("x [CUT, 5 more characters, read them in the PR]"));
        let mode = "diff --git a/s b/s\nold mode 1\nnew mode 2\n";
        assert_eq!(
            shown(mode),
            "[s] ; old mode 1 ; new mode 2 ; no line, only the file's name or mode"
        );
        let gone = SLOTS.replace("+slots: 19\n", "\\ No newline at end of file\n");
        assert_eq!(
            shown(&gone),
            "[s] ; -slots: 46 ; \\ No newline at end of file"
        );
    }

    #[test]
    fn a_change_no_reader_would_see_is_spelled_out() {
        let at = |old: &str, new: &str| {
            shown(&SLOTS.replace("-slots: 46", old).replace("+slots: 19", new))
        };
        assert_eq!(
            at("-  a: 1", "+    a: 1"),
            "[s] ; -[2 spaces]a: 1 ; +[4 spaces]a: 1"
        );
        assert_eq!(at("-a b", "+a  b\t"), "[s] ; -a b ; +a[2 spaces]b[1 tabs]");
        assert_eq!(at("-a", "+a \r"), "[s] ; -a ; +a \\r");
        assert_eq!(at("-a", "+\u{430}"), "[s] ; -a ; +\\u{430}");
        assert_eq!(at("-a", "+a "), "[s] ; -a ; +a[1 spaces]");
    }

    #[test]
    fn a_yes_survives_a_merge_into_the_same_file_and_not_a_new_line() {
        let at = |diff: &str| token(diff, "o/r#7");
        // Main changed other lines of s and was merged in: new blobs, the hunk moved, same lines.
        let merged = SLOTS
            .replace("aaa bbb", "ddd eee")
            .replace("aaa..bbb", "ddd..eee")
            .replace("@@ -1 +1", "@@ -40 +41");
        assert_eq!(at(SLOTS), at(&merged));
        let added = SLOTS.replace("+slots: 19\n", "+slots: 19\n+pool: 3\n");
        assert_ne!(at(SLOTS), at(&added));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("-slots: 46\n", "")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("+slots: 19", "+slots: 20")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace("\ts\n", "\tt\n")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace(" M\t", " A\t")));
        assert_ne!(at(SLOTS), at(&SLOTS.replace(":100644", ":100755")));
        let cr = SLOTS.replace("+slots: 19\n", "+slots: 19\r\n");
        assert_ne!(at(SLOTS), at(&cr));
        let gone = SLOTS.replace("+slots: 19\n", "+slots: 19\n\\ No newline at end of file\n");
        assert_ne!(at(SLOTS), at(&gone));
    }

    #[test]
    fn a_consent_ask_is_told_from_any_other_approval() {
        let ask = |kind: &str, end: &str| {
            asks_for_one(&Ask::parse(&format!("kind: {kind}\ncontext: x. {end}\n")))
        };
        let end = token(SLOTS, "o/r#7");
        assert!(ask("approval", &end));
        assert!(!ask("question", &end));
        assert!(!ask("approval", &format!("{end} and more")));
        assert!(!ask("approval", "it lands (change of plan)"));
    }

    #[test]
    fn a_yes_lifts_its_own_prs_hold_and_the_stamp_goes_with_the_last_one() {
        let at = |s: &str| lifted(&fleet_base::json::parse(s).unwrap(), "o/r#4").join(",");
        let held = |prs: &str, tags: &str| {
            at(&format!(
                r#"{{"pr_owner":"human","held_prs":"{prs}","tags":"{tags}"}}"#
            ))
        };
        assert_eq!(held("o/r#4", "agent"), "held_prs=,pr_owner=");
        assert_eq!(held("o/r#42 o/r#4", "agent"), "held_prs=o/r#42");
        assert_eq!(held("o/r#42", "agent"), "");
        assert_eq!(held("o/r#4", "agent legal-pr"), "held_prs=");
        assert_eq!(at(r#"{"pr_owner":"human"}"#), "");
        assert_eq!(at(r#"{"pr_owner":"fix","held_prs":"o/r#4"}"#), "held_prs=");
    }

    #[test]
    fn a_hold_adds_its_pr_and_a_failed_queue_read_or_set_is_an_error() {
        let ran = |rc: i32, out: &str, err: &str| crate::kept::Ran {
            rc,
            out: out.to_string(),
            err: err.to_string(),
        };
        let shown = |out: &str| queue_said(ran(0, out, ""), "show");
        assert_eq!(
            held(shown(r#"{"held_prs":"o/r#42"}"#), "o/r#4"),
            Ok("held_prs=o/r#42 o/r#4".to_string())
        );
        assert_eq!(
            held(shown(r#"{"held_prs":"o/r#4"}"#), "o/r#4"),
            Ok("held_prs=o/r#4".to_string())
        );
        assert_eq!(held(shown("{}"), "o/r#4"), Ok("held_prs=o/r#4".to_string()));
        // A failed show writes nothing: a set from it would drop o/r#42's hold.
        let failed = queue_said(ran(1, "", "agent-queue: store locked\n"), "show");
        assert_eq!(
            held(failed, "o/r#4"),
            Err("agent-queue show failed (1): agent-queue: store locked".to_string())
        );
        assert!(held(shown(""), "o/r#4").is_err());
        assert_eq!(
            queue_said(ran(2, "", "no item x\n"), "set"),
            Err("agent-queue set failed (2): no item x".to_string())
        );
    }

    #[test]
    fn the_question_carries_the_prs_title_and_drops_the_file_name_before_it_cuts_the_title() {
        let long = "x".repeat(QUESTION_MAX);
        assert_eq!(
            question("o/r#7", "fix(ci): cut the slots", "a.yaml"),
            "Merge o/r#7 (fix(ci): cut the slots), which changes the protected file a.yaml?"
        );
        assert_eq!(
            question("o/r#7", "cut the slots", &long),
            "Merge o/r#7 (cut the slots), which changes a protected file?"
        );
        let cut = question("o/r#7", &long, "a.yaml");
        assert_eq!(cut.chars().count(), QUESTION_MAX);
        assert!(cut.starts_with("Merge o/r#7 (xxx"), "{cut}");
        assert!(
            cut.ends_with("x...), which changes a protected file?"),
            "{cut}"
        );
        // The ask is about one PR, and a character the reader would not see is spelled out.
        assert_eq!(
            question("o/r#7", "undo #6\t\u{202e}now", "a"),
            "Merge o/r#7 (undo 6 \\u{202e}now), which changes the protected file a?"
        );
        assert_eq!(
            question("o/r#7", "undo https://x.y/o/r/pull/5", "a"),
            "Merge o/r#7 (undo https x.y/o/r /5), which changes the protected file a?"
        );
    }

    #[test]
    fn a_retitled_pr_keeps_its_ask_and_another_question_is_not_it() {
        let long = "x".repeat(QUESTION_MAX);
        for title in ["cut the slots", "now called (this)", &long] {
            for name in ["a.yaml", &long] {
                let q = question("o/r#7", title, name);
                assert!(worded(&q, "o/r#7", name), "{q}");
                assert!(!worded(&q, "o/r#70", name), "{q}");
            }
        }
        // Posted before the question carried a title.
        let old = "Merge o/r#7, which changes the protected file a.yaml?";
        assert!(worded(old, "o/r#7", "a.yaml"));
        for other in [
            "Merge o/r#70, which changes the protected file a.yaml?",
            "Merge o/r#7 (x), which changes the protected file b.yaml?",
            "Merge o/r#7 once green, which changes the protected file a.yaml?",
            "Merge o/r#7 (x)?",
            "Fix a typo?",
        ] {
            assert!(!worded(other, "o/r#7", "a.yaml"), "{other}");
        }
    }

    #[test]
    fn only_a_plain_approve_is_a_yes() {
        for a in ["approve", "Approve.", " approved! "] {
            assert!(is_yes(a), "{a}");
        }
        for a in ["do not approve", "approve - but watch CI", "hold", ""] {
            assert!(!is_yes(a), "{a}");
        }
    }

    #[test]
    fn only_the_humans_own_answer_is_a_stand() {
        let ask = |id: &str, status: &str, by: &str, said: &str| {
            Ask::parse(&format!("id: {id}\nstatus: {status}\nquestion: q?\noption_notes: {APPROVE}|{HOLD}\ncontext: x (change abc)\nanswer: {said}\nanswered_by: {by}\n"))
        };
        let asked = |q: &str| q == "q?";
        let at = |asks: &[Ask]| stand_in(asks, asked, "x (change abc)");
        let yes = ask("Y", "answered", "human", "approve");
        assert_eq!(at(std::slice::from_ref(&yes)), Stand::Yes("Y".into()));
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), asked, "x (change abd)"),
            Stand::Unasked
        );
        assert_eq!(
            stand_in(std::slice::from_ref(&yes), |_| false, "x (change abc)"),
            Stand::Unasked
        );
        // An ask with the right token but other words is not the one `post` writes.
        for more in [
            "context: harmless (change abc)",
            "option_notes: a|b",
            "previews: p",
            "recommend: approve",
        ] {
            let said = "status: answered\nquestion: q?\nanswer: approve\nanswered_by: human";
            let rest = [
                "context: x (change abc)".to_string(),
                format!("option_notes: {APPROVE}|{HOLD}"),
            ];
            let key = more.split(':').next().unwrap();
            let kept: Vec<String> = rest.into_iter().filter(|r| !r.starts_with(key)).collect();
            let odd = Ask::parse(&format!("id: Z\n{said}\n{more}\n{}\n", kept.join("\n")));
            assert_eq!(at(&[odd]), Stand::Unasked, "{more}");
        }
        for by in ["judge", "agent", ""] {
            assert_eq!(
                at(&[ask("J", "answered", by, "approve")]),
                Stand::Unasked,
                "{by}"
            );
        }
        assert_eq!(at(&[ask("X", "cancelled", "", "")]), Stand::Unasked);
        assert_eq!(
            at(&[ask("P", "pending", "", "")]),
            Stand::Waiting("P".into())
        );
        let no = ask("N", "answered", "human", "hold");
        assert_eq!(at(&[no, yes]), Stand::No("N".into(), "hold".into()));
    }
}
