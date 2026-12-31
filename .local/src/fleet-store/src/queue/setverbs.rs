//! The set verbs that run native: `comment`, `bump`, `attribute`, `credit-of` and `grant-names`.
//! Each refusal says what the bash verb said (`agent-queue: <why>` on stderr, exit 1); a lock that
//! stays busy exits 75. A verb that writes an item takes the exclusive queue lock, writes under it
//! and lets it go before notes writes a row, as the bash did (ar-3025), then syncs the store as the
//! entry's store_hook did. `place`, `edit` and `rehome` are rowverbs.rs and `set` and `link` setlink.rs,
//! on these helpers, and so are cancel, drop and drop-evidence (cancelverbs.rs).

use super::add::{self, Setting};
use super::addops::die;
use super::itemevent::{self, Event};
use super::reads::setting;
use super::{cli, gate, hold, setops, story, storyprio, writers};
use crate::store::caller::Caller;
use crate::store::set::{pair, rewrite, write_header};
use crate::store::text::oneline;
use fleet_base::clock;
use fleet_base::stdin;
use project_map::Registry;
use std::fs::File;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(super) fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

/// The exclusive queue lock, as lock took it; `Err` is the exit when it cannot be had.
pub(super) fn exclusive(s: &Setting) -> Result<File, i32> {
    let c = add::call("lock", &add::world_args(s), vec![]).map_err(die)?;
    match cli::take_exclusive(&c, &s.dir) {
        Ok(Ok(f)) => Ok(f),
        Ok(Err(rc)) => Err(rc),
        Err(e) => Err(die(e)),
    }
}

/// find_item: the slug's active item (with `any`, else its latest finished one); a slug in two
/// active files is refused, as store_rc stopped the command.
pub(super) fn find(s: &Setting, slug: &str, any: bool) -> Result<Option<PathBuf>, i32> {
    if any {
        gate::find_any(&s.dir, slug)
    } else {
        gate::find_item(&s.dir, slug)
    }
    .map_err(die)
}

/// item_event item-set: the chain record of a write to the item, with the --why it names.
pub(super) fn item_set(s: &Setting, f: &Path, why: &str) {
    let aq_by = env("AGENT_QUEUE_BY");
    let wake = s.wake_lib();
    itemevent::record(&Event {
        action: "item-set",
        file: &f.to_string_lossy(),
        to: "",
        why,
        by: "",
        aq_by: &aq_by,
        wake_lib: &wake,
    });
}

/// fm_set under the lock: the header lines `kv` written in one rename.
pub(super) fn set_header(f: &Path, kv: &[(&str, &str)]) -> Result<(), i32> {
    let pairs: Vec<_> = kv.iter().map(|(k, v)| pair(k, v)).collect();
    write_header(f, &pairs, &[]).map_err(|e| die(format!("{}: {e}", f.display())))
}

/// A verb's run, then the store synced when it wrote (the entry's store_hook).
pub(super) fn synced(run: impl FnOnce(&Setting) -> i32) -> i32 {
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let rc = run(&s);
    crate::store::sync_after(&s.dir);
    rc
}

/// A transition of the item its first word names, run as `synced` after this clone's copy of that item is
/// brought up to origin: ahead of the verb's parse, as the bash entry's fresh_item was, so even a transition
/// its words refuse reads origin first (ar-3439; store_sync_clone.bats).
pub(super) fn transition(args: &[String], run: impl FnOnce(&Setting) -> i32) -> i32 {
    synced(|s| {
        super::lists::fresh_item(&s.dir, args.first().map_or("", String::as_str));
        run(s)
    })
}

/// The text a verb takes from its words, else from stdin when stdin is no terminal.
fn words_or_stdin(words: &[String]) -> String {
    if !words.is_empty() {
        words.join(" ")
    } else if std::io::stdin().is_terminal() {
        String::new()
    } else {
        stdin()
    }
}

/// The derived caller, read once: it cannot change while a verb runs, and a verb asks several times.
pub(super) fn caller() -> &'static Caller {
    static CALLER: OnceLock<Caller> = OnceLock::new();
    CALLER.get_or_init(Caller::load)
}

/// who: the calling session's id, else the item it works; nothing at a terminal or in a timer
/// (`Caller::who`). Derived, since a hub's row runner clears both ids from what it runs (ar-11243).
/// With no claude above, every agent CLI's variable counts (`agent_core::caller::who`, ar-11224).
pub(crate) fn who() -> String {
    caller().who(&agent_core::caller::who())
}

/// Whether a cancel guard holds this caller: a session or script, or a caller nothing could derive,
/// which may be one.
pub(super) fn guarded() -> bool {
    caller().unknown() || !who().is_empty()
}

/// An author --by names: one word of letters, digits and `._@/:-`, a letter or digit first, no colon last.
fn author_ok(by: &str) -> bool {
    let mut c = by.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric())
        && c.all(|x| x.is_ascii_alphanumeric() || "._@/:-".contains(x))
        && !by.ends_with(':')
}

/// comment's author: the calling session or item, else --by, else `human` at a terminal only.
fn comment_author(by: &str, tty: bool) -> Result<String, String> {
    let who = who();
    let by = match (who.is_empty(), by.is_empty()) {
        (false, false) => {
            return Err(format!(
                "comment --by is for a caller with no session or item: from a session the author is {who}"
            ))
        }
        (false, true) => who,
        (true, false) => by.to_string(),
        (true, true) if tty => "human".into(),
        (true, true) => return Err("comment from a script or service needs --by <author>".into()),
    };
    if author_ok(&by) {
        Ok(by)
    } else {
        Err(format!(
            "--by is one word of letters, digits and ._@/:- not ending in a colon: {by}"
        ))
    }
}

/// A verb whose first argument is `-h` or `--help`: its usage printed to stdout, so it never reads stdin
/// for a slug that is a flag. True when it printed.
pub(super) fn help_asked(args: &[String], usage: &str) -> bool {
    let asked = matches!(args.first().map(String::as_str), Some("-h" | "--help"));
    if asked {
        println!("{usage}");
    }
    asked
}

const COMMENT_USAGE: &str = "usage: agent-queue comment <slug> [--by <author>] [text...]";

/// comment's call: its slug, --by and the words of its text.
fn comment_args(args: &[String]) -> Result<(String, String, Vec<String>), String> {
    let (slug, mut rest) = match args.split_first() {
        Some((s, r)) if !s.is_empty() => (s.clone(), r),
        _ => return Err(COMMENT_USAGE.into()),
    };
    let mut by = String::new();
    while let Some(a) = rest.first() {
        match a.as_str() {
            "--by" => {
                by = rest
                    .get(1)
                    .filter(|b| !b.is_empty())
                    .ok_or("--by needs an author")?
                    .clone();
                rest = &rest[2..];
            }
            "--" => {
                rest = &rest[1..];
                break;
            }
            x if x.starts_with('-') => return Err(COMMENT_USAGE.into()),
            _ => break,
        }
    }
    Ok((slug, by, rest.to_vec()))
}

/// A comment's text: on one line, control characters dropped.
fn comment_text(raw: &str) -> String {
    oneline(raw)
        .chars()
        .filter(|c| !c.is_ascii_control())
        .collect()
}

/// The item with `line` added to its `## Comments` block: under the block when it has one (hold::split_comments's
/// split), else in a new block; the file's trailing newlines cut first.
fn with_comment(text: &str, line: &str) -> String {
    let base = text.trim_end_matches('\n');
    let has_block = base
        .split_once("\n---\n")
        .or_else(|| base.strip_suffix("\n---").map(|h| (h, "")))
        .is_some_and(|(_, body)| !hold::split_comments(body).1.is_empty());
    let head = if has_block { "" } else { "\n\n## Comments" };
    format!("{base}{head}\n{line}\n")
}

/// `agent-queue comment <slug> [--by <author>] [text...]`: one dated line, `<UTC time> <author>: <text>`,
/// added to an active item's `## Comments` block, which its next run reads (show --json `comments`). A
/// done item is refused: its run is over. A session's --by is refused; with no session or item, --by
/// names the author, and only at a terminal (stderr a tty) is it `human` by default.
pub fn comment(args: &[String]) -> i32 {
    if help_asked(args, COMMENT_USAGE) {
        return 0;
    }
    let (slug, by, words) = match comment_args(args) {
        Ok(a) => a,
        Err(e) => return die(e),
    };
    let by = match comment_author(&by, std::io::stderr().is_terminal()) {
        Ok(b) => b,
        Err(e) => return die(e),
    };
    let text = comment_text(&words_or_stdin(&words));
    if text.is_empty() {
        return die("no comment: pass it as arguments or on stdin");
    }
    let line = format!("{} {by}: {text}", clock::utc_z(clock::now()));
    synced(|s| match comment_write(s, &slug, &line) {
        Ok(f) => {
            item_set(s, &f, &format!("comment by {by}"));
            println!("{slug}: commented");
            0
        }
        Err(rc) => rc,
    })
}

/// Under the lock: the comment written to the slug's active item. Its file.
fn comment_write(s: &Setting, slug: &str, line: &str) -> Result<PathBuf, i32> {
    let _lock = exclusive(s)?;
    let f = find(s, slug, false)?.ok_or_else(|| {
        die(format!(
            "nothing active with slug {slug}: a done item's run is over"
        ))
    })?;
    rewrite(&f, |b| {
        with_comment(&String::from_utf8_lossy(b), line).into_bytes()
    })
    .map_err(|_| die(format!("{slug}: the comment was not written")))?;
    Ok(f)
}

/// What bump says of an urgent item an after: holds (hold_reason's words), else nothing.
fn bump_held(slug: &str, hold: &str) -> Option<String> {
    let rest = hold.strip_prefix("after ")?;
    let tail = if rest.contains(" closed ") {
        String::new()
    } else {
        let what = if rest.contains(' ') {
            "those land"
        } else {
            "that lands"
        };
        format!(": it starts when {what}; agent-queue set {slug} after= runs it now")
    };
    Some(format!("agent-queue: {slug} is held {hold}{tail}"))
}

/// `agent-queue bump <slug> <priority>`: the active item's priority, and its board row's (the row is
/// where the order reads it). Priority never overrides an after: hold, so an urgent item one holds says so.
pub fn bump(args: &[String]) -> i32 {
    const USAGE: &str = "usage: agent-queue bump <slug> <priority>";
    let (slug, prio) = match args {
        [s, p, ..] if !s.is_empty() && !p.is_empty() => (s.as_str(), p.as_str()),
        _ => return die(USAGE),
    };
    if agent_core::priority::rank(prio).is_none() {
        return die(format!("priority is {}, not {prio}", add::prio_list()));
    }
    synced(|s| {
        let f = match bump_write(s, slug, prio) {
            Ok(f) => f,
            Err(rc) => return rc,
        };
        println!("{slug} -> {prio}");
        let file = f.to_string_lossy();
        if let Some(l) = storyprio::row_prio_write(&story::Real, &file, prio) {
            eprintln!("{l}");
        }
        if prio == "urgent" && !hold::head(&file, "after").is_empty() && file.contains("/queued/") {
            bump_warn(s, slug, &file);
        }
        0
    })
}

/// Under the lock: the priority written to the slug's active item, with its event. Its file.
fn bump_write(s: &Setting, slug: &str, prio: &str) -> Result<PathBuf, i32> {
    let _lock = exclusive(s)?;
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    set_header(&f, &[("priority", prio)])?;
    item_set(s, &f, &format!("priority={prio}"));
    Ok(f)
}

fn bump_warn(s: &Setting, slug: &str, file: &str) {
    let w = add::call("hold", &add::world_args(s), vec![]).and_then(|c| cli::hold_world(&c));
    match w {
        Ok(w) => {
            if let Some(l) = bump_held(slug, &writers::hold_reason(&w, file)) {
                eprintln!("{l}");
            }
        }
        Err(e) => eprintln!("agent-queue: {slug}: its hold was not read: {e}"),
    }
}

/// The registry at the queue's map, else the refusal `could not read` it.
fn registry(s: &Setting) -> Result<Registry, i32> {
    Registry::from_path(&s.map).ok_or_else(|| die(format!("could not read {}", s.map.display())))
}

/// `agent-queue attribute <slug> < changed-paths`: credit the item to the registry project whose path owns
/// most of its PR's files (setops credit_of), and record every one owning any in `touches:`. No file under a
/// path, or a tie for the most, leaves `project:` as it is. agent-land runs it on a merge. Prints what it
/// recorded, or nothing.
pub fn attribute(args: &[String]) -> i32 {
    const USAGE: &str = "usage: agent-queue attribute <slug> < changed-paths";
    if help_asked(args, USAGE) {
        return 0;
    }
    let [slug] = args else {
        return die(USAGE);
    };
    synced(|s| {
        if !s.map.is_file() {
            return 0;
        }
        let paths = stdin();
        match attribute_write(s, slug, &paths) {
            Ok(Some(said)) => {
                println!("{said}");
                0
            }
            Ok(None) => 0,
            Err(rc) => rc,
        }
    })
}

/// Under the lock: the credit written to the item. What attribute says, none when no path matched.
fn attribute_write(s: &Setting, slug: &str, paths: &str) -> Result<Option<String>, i32> {
    let _lock = exclusive(s)?;
    let f = find(s, slug, true)?.ok_or_else(|| die(format!("no item: {slug}")))?;
    let project = hold::head(&f.to_string_lossy(), "project");
    let Some((win, touches)) = setops::credit_of(&registry(s)?, &project, paths) else {
        return Ok(None);
    };
    if !win.is_empty() && win != project {
        set_header(&f, &[("touches", &touches), ("project", &win)])?;
        return Ok(Some(format!("credited to {win} (touches {touches})")));
    }
    set_header(&f, &[("touches", &touches)])?;
    Ok(Some(format!("touches {touches}")))
}

/// `agent-queue credit-of <project> < changed-paths`: what attribute would record, `<winner>\t<touches>`,
/// writing nothing.
pub fn credit_of(args: &[String]) -> i32 {
    let [project] = args else {
        return die("usage: agent-queue credit-of <project> < changed-paths");
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    if !s.map.is_file() {
        return 0;
    }
    let reg = match registry(&s) {
        Ok(r) => r,
        Err(rc) => return rc,
    };
    if let Some((win, touches)) = setops::credit_of(&reg, project, &stdin()) {
        println!("{win}\t{touches}");
    }
    0
}

/// `agent-queue grant-names <slug>`: the names an agent-hold grant can give that item (hold.rs
/// item_grant_names), space-separated: what agent-land asks agent-hold covers --for, so a hold's grant
/// reads the same names for a PR as for its item's start.
pub fn grant_names(args: &[String]) -> i32 {
    let [slug] = args else {
        return die("usage: agent-queue grant-names <slug>");
    };
    match names_of(slug) {
        Ok(names) => {
            println!("{names}");
            0
        }
        Err(rc) => rc,
    }
}

/// The grant names of active item `slug` (hold.rs item_grant_names); the exit status, said, when
/// there is no such item or the store cannot be read.
pub fn names_of(slug: &str) -> Result<String, i32> {
    let s = setting()?;
    match active_unlocked(&s, slug)? {
        Some(f) => Ok(hold::item_grant_names(&f.to_string_lossy())),
        None => Err(die(format!("no item {slug}"))),
    }
}

/// find_item with no lock held, as the bash read: two copies seen are looked at again under the shared
/// lock (a move caught mid-rename), and twins still there are refused.
fn active_unlocked(s: &Setting, slug: &str) -> Result<Option<PathBuf>, i32> {
    let c = add::call("find", &add::world_args(s), vec![]).map_err(die)?;
    let copies = match cli::active_checked(&c, &s.dir, slug) {
        Ok(Ok(v)) => v,
        Ok(Err(rc)) => return Err(rc),
        Err(e) => return Err(die(e)),
    };
    match copies.as_slice() {
        [] => Ok(None),
        [f] => Ok(Some(f.clone())),
        _ => Err(die(cli::twins(slug, &copies))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_reads_a_hand_started_codex_gemini_or_opencode_as_an_agent() {
        // No claude above the caller: the process walk found none, or there is no tree to walk.
        for kind in ["human", "unknown"] {
            let c = Caller::parse(&format!(r#"{{"kind":"{kind}"}}"#));
            assert_eq!(
                c.who(&agent_core::caller::who_in(|_| None)),
                "",
                "a terminal is the human"
            );
            for var in ["CODEX_THREAD_ID", "GEMINI_CLI", "OPENCODE"] {
                let env = agent_core::caller::who_in(|k| (k == var).then(|| "1".into()));
                assert!(
                    !c.who(&env).is_empty(),
                    "{var} under a {kind} caller reads as the human"
                );
            }
        }
    }

    #[test]
    fn a_comment_goes_under_the_block_or_opens_one() {
        let line = "2026-12-19T10:00:00Z human: two";
        let none = "slug: c\n---\nfix the lobby\n\n";
        assert_eq!(
            with_comment(none, line),
            format!("slug: c\n---\nfix the lobby\n\n## Comments\n{line}\n")
        );
        let one = "slug: c\n---\nfix it\n\n## Comments\n2026-12-19T09:00:00Z human: one\n";
        assert_eq!(with_comment(one, line), format!("{one}{line}\n"));
        // A task's own heading with no comment line under it is task text: a new block goes below it.
        let bare = "slug: h\n---\na task\n## Comments\nnone yet\n";
        assert_eq!(
            with_comment(bare, line),
            format!("slug: h\n---\na task\n## Comments\nnone yet\n\n## Comments\n{line}\n")
        );
    }

    #[test]
    fn a_comment_is_one_line_without_control_characters() {
        assert_eq!(comment_text("and the\nnew one\n"), "and the new one");
        assert_eq!(comment_text("  a\tb \u{7} c "), "a b  c");
        assert_eq!(comment_text("  \n "), "");
    }

    #[test]
    fn an_author_is_one_word_with_no_colon_last() {
        assert!(author_ok("human"));
        assert!(author_ok("agent-web@hub/x:1"));
        assert!(!author_ok("the human"));
        assert!(!author_ok("-x"));
        assert!(!author_ok("x:"));
        assert!(!author_ok(""));
    }

    #[test]
    fn comment_args_take_by_and_stop_at_a_double_dash() {
        let a = |v: &[&str]| comment_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            a(&["c", "--by", "human", "keep", "it"]).unwrap(),
            ("c".into(), "human".into(), vec!["keep".into(), "it".into()])
        );
        assert_eq!(
            a(&["r", "--", "--flags stay text"]).unwrap().2,
            vec!["--flags stay text".to_string()]
        );
        assert!(a(&["c", "--nope"]).is_err());
        assert_eq!(a(&["c", "--by"]).unwrap_err(), "--by needs an author");
        assert!(a(&[]).is_err());
    }

    #[test]
    fn comment_help_prints_usage_without_reading_stdin() {
        for flag in ["--help", "-h"] {
            assert_eq!(comment(&[flag.to_string()]), 0);
            assert_eq!(attribute(&[flag.to_string()]), 0);
        }
    }

    #[test]
    fn bump_names_an_after_hold_and_nothing_else() {
        assert_eq!(
            bump_held("s", "after first").unwrap(),
            "agent-queue: s is held after first: it starts when that lands; agent-queue set s after= runs it now"
        );
        assert_eq!(
            bump_held("b", "after a b").unwrap(),
            "agent-queue: b is held after a b: it starts when those land; agent-queue set b after= runs it now"
        );
        assert_eq!(
            bump_held("s", "after first closed failed").unwrap(),
            "agent-queue: s is held after first closed failed"
        );
        assert_eq!(bump_held("s", "pr:Org/game#11 closed unmerged"), None);
        assert_eq!(bump_held("s", ""), None);
    }
}
