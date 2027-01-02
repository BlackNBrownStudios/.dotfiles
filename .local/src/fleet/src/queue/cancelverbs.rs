//! agent-queue `drop` and `drop-evidence`, native. drop closes an item undelivered: on its evidence
//! (--dup-of a live twin, --done-by a merged PR), which is the proof, or on its --why alone, behind the guards a
//! session or script must pass for the human's work (--ask, --quote). A drop's close and the cause an item is
//! already dead of are called in process here and by a return (returnchain.rs), as are the guards and stamps of
//! P161 (close.rs: cancel_refusal, cancel_why, close-stamp, the row refusal), and settle-after (settleafter.rs)
//! reads the dead root of an item's hold here. The stored status stays `cancelled`, with cancelled_by:,
//! cancel_why: and cancel_as:, which reap and `dropped` read. Each refusal says `agent-queue: <why>` on stderr,
//! exit 1; a lock that stays busy exits 75. A verb takes the exclusive queue lock for its writes (drop-evidence
//! the shared one, for its item reads only). drop's --done-by check and `agent-ask said` run before the lock;
//! the open-PR guard reads the forge under it. `cancel` folded into drop in P9 (ar-10821).

use super::add::Setting;
use super::addops::die;
use super::backs::backs_with;
use super::board::NOTES;
use super::cancel::{cancel_answer, cancel_not, cancel_word, names, offers_cancel};
use super::cli::options_of;
use super::close::{cancel_refusal, cancel_why, row_refusal};
use super::hold::{self, Eval, World, ROW_DROPPED};
use super::itemevent::{self, chain_event, Event};
use super::moveverbs::{fatal, op_call, owned, stamp_outcome, world, Ends, EX_MOVED_ON};
use super::owners::{self, Ask};
use super::ownstamps::stamp_own_run;
use super::setverbs::{caller, env, exclusive, find, guarded, set_header, transition, who};
use super::{reads, store};
use crate::hosts::this_host;
use crate::store::text::oneline;
use fleet_base::clock;
use fleet_base::ere::{self, Ere};
use fleet_base::json::{self, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// How far back `agent-ask said` looks for the human's words a --quote cites: agent-hold's HUMAN_QUOTE_SECS.
const QUOTE_SECS: i64 = 3600; // mechanism: the guard's window matches agent-hold's, the same hour, no operator choice.
const DROP_USAGE: &str = "usage: agent-queue drop <slug> [--why <text>] [--as done|duplicate|moot] [--ask <id> | --quote <words>] [--if <state>], or drop <slug> (--dup-of <live item slug> | --done-by <owner/repo#N>) --why <what is the same, or what the PR did>";
/// A word of an ask's text that may be another item's slug: a dash or digit in it.
const SLUG_WORD: &str = "[A-Za-z0-9][A-Za-z0-9_.+-]*[-0-9][A-Za-z0-9_.+-]*";
const PR_REF: &str = "[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+";
pub(crate) const PR_URL: &str = "://[^/ ]+/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/pull/[0-9]+";

/// A flag's value, `${2:?<need>}`: refused when it is missing or empty.
pub(super) fn value<'a>(args: &'a [String], i: usize, need: &str) -> Result<&'a str, i32> {
    match args.get(i + 1) {
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(die(need)),
    }
}

/// drop's flags: --why, --as, --ask and --quote (one line) for a drop on the caller's word, or --dup-of or
/// --done-by for one on evidence.
#[derive(Default)]
struct DropArgs {
    why: String,
    ask: String,
    quote: String,
    as_: String,
    /// --if: the one state the item may be in.
    expect: String,
    twin: String,
    pr: String,
}

impl DropArgs {
    fn evidence(&self) -> bool {
        !self.twin.is_empty() || !self.pr.is_empty()
    }
}

/// drop's flags, each refused when unknown, and the pairs that cannot go together: --ask with --quote,
/// --dup-of with --done-by, and evidence with --as, --ask, --quote or --if (the evidence is the proof and sets
/// the as). A drop on evidence needs a one-line --why.
fn drop_args(args: &[String]) -> Result<DropArgs, i32> {
    let mut a = DropArgs::default();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--why" => a.why = value(args, i, "--why needs a reason")?.to_string(),
            "--ask" => a.ask = value(args, i, "--ask needs an ask id")?.to_string(),
            "--as" => {
                a.as_ = value(args, i, "--as needs done, duplicate or moot")?.to_string();
                if !matches!(a.as_.as_str(), "done" | "duplicate" | "moot") {
                    return Err(die(format!(
                        "--as is done, duplicate or moot, not {}",
                        a.as_
                    )));
                }
            }
            "--if" => a.expect = value(args, i, "--if needs a state")?.to_string(),
            "--quote" => a.quote = oneline(value(args, i, "--quote needs words the human typed")?),
            "--dup-of" => {
                a.twin = value(args, i, "--dup-of needs the live item it duplicates")?.to_string()
            }
            "--done-by" => {
                a.pr = drop_pr(value(args, i, "--done-by needs the merged PR")?).map_err(die)?
            }
            _ => return Err(die(DROP_USAGE)),
        }
        i += 2;
    }
    if !a.ask.is_empty() && !a.quote.is_empty() {
        return Err(die("drop takes --ask or --quote, not both"));
    }
    if !a.twin.is_empty() && !a.pr.is_empty() {
        return Err(die("drop takes --dup-of or --done-by, not both"));
    }
    if !a.evidence() {
        return Ok(a);
    }
    if [&a.as_, &a.ask, &a.quote, &a.expect]
        .iter()
        .any(|v| !v.is_empty())
    {
        return Err(die("--dup-of and --done-by are their own proof and set the --as: not with --as, --ask, --quote or --if"));
    }
    if a.why.is_empty() {
        return Err(die("drop needs --why: the evidence shows the twin is live or the PR merged, so say what is the same work or what the PR did"));
    }
    if a.why.contains('\n') {
        return Err(die("--why is one line"));
    }
    Ok(a)
}

/// drop <slug> [--why <text>] [--as done|duplicate|moot] [--ask <id> | --quote <words>] [--if <state>]: close an active item
/// undelivered on the caller's word. A session or script drops work the human asked for only with an answered
/// ask or the human's quoted words (guard); an item whose file is gone is closed in the chain record alone
/// (record_only). --if <state> drops it only while it is in that state, compared under the lock as move --if
/// does: an item that moved on, or is gone, is left and the exit is 3.
///
/// drop <slug> (--dup-of <twin> | --done-by <PR>) --why <text>: close an item whose evidence says it needs no
/// run: <twin> is another live item (queued, running or in review) of the same project, or <PR> (owner/repo#N or
/// a GitHub pull URL) is merged. The check is the proof, so work the human asked for closes with no ask and no
/// --quote: 14 of 43 approvals in 7 days asked only whether to drop such an item (ar-8459). --why names what is
/// the same or what the PR did: the evidence proves the twin is live or the PR merged, never that it is this
/// work, so the claim is the caller's and stays on the item as cancel_why:. It closes with cancel_as: duplicate
/// or done, so fleet-dispatch reap drops the board row with it (drop_cancelled). agent-ask post refuses an approval
/// for an item drop-evidence finds evidence for.
pub fn drop(args: &[String]) -> i32 {
    transition(args, |s| drop_in(s, args).err().unwrap_or(0))
}

fn drop_in(s: &Setting, args: &[String]) -> Result<(), i32> {
    let slug = args
        .first()
        .filter(|a| !a.is_empty() && !a.starts_with("--"))
        .ok_or_else(|| die(DROP_USAGE))?;
    let a = drop_args(args)?;
    if a.evidence() {
        evidence_in(s, slug, &a)
    } else {
        word_in(s, slug, &a)
    }
}

/// Why a drop --if leaves the item: it is not in state `expect`, or has no active file. None for no --if.
fn moved_on(dir: &Path, slug: &str, file: Option<&Path>, expect: &str) -> Option<String> {
    let state = file.map_or_else(
        || "not active".to_string(),
        |f| store::state_of(dir, &f.to_string_lossy()),
    );
    (!expect.is_empty() && state != expect)
        .then(|| format!("{slug} is {state}, not {expect}: left as it is"))
}

/// A drop on the caller's word: its guards, then the close.
fn word_in(s: &Setting, slug: &str, a: &DropArgs) -> Result<(), i32> {
    let by = who();
    if let Some(e) = cancel_refusal(&a.why, &a.as_, &by) {
        return Err(die(e));
    }
    let w = world(s)?;
    // Before the lock: said scans the session transcript, which must not hold every other writer.
    if !a.quote.is_empty() {
        quote_check(slug, &a.quote)?;
    }
    let _lock = exclusive(s)?;
    let found = find(s, slug, false)?;
    if let Some(no) = moved_on(&s.dir, slug, found.as_deref(), &a.expect) {
        eprintln!("agent-queue: {no}");
        return Err(EX_MOVED_ON);
    }
    let Some(f) = found else {
        if !a.as_.is_empty() {
            eprintln!("agent-queue: {slug} has no item file, so --as {} is recorded nowhere and reap drops no row: notes ptask <project> drop <row id> --why \"{}\"", a.as_, a.why);
        }
        return record_only(slug, &a.why, &by);
    };
    guard(&w, &f, &a.ask, &a.quote)?;
    let fs = f.to_string_lossy();
    if let Some(e) = row_refusal(&fs, &a.as_, &format!("{}{}", a.ask, a.quote), &by) {
        return Err(die(e));
    }
    let why = cancel_why(&a.why, &a.ask, &a.quote);
    close_as(s, &w, &f, why.trim_end_matches('\n'), &by, &a.as_)
}

/// A drop's cancel_as: and cancel_why:, refused before the lock when the twin is the item itself or the PR is
/// not merged.
fn drop_note(
    w: &World,
    slug: &str,
    twin: &str,
    pr: &str,
    why: &str,
) -> Result<(&'static str, String), i32> {
    if !twin.is_empty() {
        if twin == slug {
            return Err(die(format!("{slug} cannot duplicate itself")));
        }
        return Ok(("duplicate", format!("duplicate of {twin}: {why}")));
    }
    let st = Eval::new(w).pr_state_now(pr);
    if st != "MERGED" {
        let st = if st.is_empty() { "not readable" } else { &st };
        return Err(die(format!(
            "{slug}: --done-by {pr}: that PR is {st} here, not MERGED: drop it once the PR merged"
        )));
    }
    Ok(("done", format!("done by {pr}: {why}")))
}

/// Under the lock, so a twin that closed since the argument was read is not the proof: the twin is live and of
/// the item's project.
fn twin_check(s: &Setting, slug: &str, twin: &str, f: &Path) -> Result<(), i32> {
    let tf = find(s, twin, false)?.ok_or_else(|| die(format!("{slug}: --dup-of {twin}: {twin} is not a live item (queued, running or in review), so it proves nothing: another item's PR that merged is --done-by")))?;
    let (tp, fp) = (store::field(&tf, "project"), store::field(f, "project"));
    if tp != fp {
        return Err(die(format!("{slug}: --dup-of {twin}: {twin} is a {tp} item and {slug} a {fp} one, so it is no duplicate")));
    }
    Ok(())
}

/// A drop on evidence: the evidence checked, then the close.
fn evidence_in(s: &Setting, slug: &str, a: &DropArgs) -> Result<(), i32> {
    let w = world(s)?;
    let (as_, note) = drop_note(&w, slug, &a.twin, &a.pr, &a.why)?;
    let _lock = exclusive(s)?;
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    if !a.twin.is_empty() {
        twin_check(s, slug, &a.twin, &f)?;
    }
    // The evidence proves the item needs no run, never that its own open PR has an owner.
    pr_guard(&w, &f)?;
    close_as(s, &w, &f, &note, &who(), as_)
}

/// owner/repo#N for a PR named as owner/repo#N or a GitHub pull URL. A bare number names no repo, so it is
/// refused.
fn drop_pr(r: &str) -> Result<String, String> {
    let mut out = r.to_string();
    if let Some((_, rest)) = r.split_once("://") {
        if let Some(m) = pull_ref(rest) {
            out = m;
        }
    }
    if Ere::new(&format!("^{PR_REF}$")).is_match(&out) {
        Ok(out)
    } else {
        Err(format!(
            "--done-by takes owner/repo#N or a GitHub pull URL, not {r}"
        ))
    }
}

/// `<host>/<owner>/<repo>/pull/<N>...` (what follows `://`) as owner/repo#N, the digits that open the pull
/// segment; none when the text is no pull URL.
pub(crate) fn pull_ref(rest: &str) -> Option<String> {
    let mut seg = rest.splitn(5, '/');
    let (host, owner, repo, pull, tail) = (
        seg.next()?,
        seg.next()?,
        seg.next()?,
        seg.next()?,
        seg.next()?,
    );
    let n: String = tail.chars().take_while(char::is_ascii_digit).collect();
    if host.is_empty() || owner.is_empty() || repo.is_empty() || pull != "pull" || n.is_empty() {
        return None;
    }
    Some(format!("{owner}/{repo}#{n}"))
}

/// drop-evidence <slug> [--text <words>]: what the words give for the active item, one line each: `dup-of
/// <slug>` (a word that is another live item's slug of the same project) and `done-by <owner/repo#N>` (a merged
/// PR they name, as owner/repo#N or a GitHub pull URL). The words are the ask's, so this is a lead for drop, never
/// the proof it is the same work. Exit 1 when there is none or the item is not active. agent-ask post reads it to
/// refuse an approval that drop already settles.
pub fn drop_evidence(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|a| !a.is_empty()) else {
        return die("usage: agent-queue drop-evidence <slug> [--text <words>]");
    };
    let text = match args.get(1).map(String::as_str) {
        Some("--text") => args.get(2).map_or("", String::as_str),
        _ => "",
    };
    let s = match reads::setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    // The shared lock covers the item reads only: the PR states below ask gh, which the lock is never held
    // across (lock_read).
    let dups = reads::locked(&s, || {
        let f = super::gate::find_item(&s.dir, slug).ok().flatten()?;
        let proj = store::field(&f, "project");
        Some(
            slug_words(text)
                .into_iter()
                .filter(|t| t != slug)
                .filter(|t| {
                    super::gate::find_item(&s.dir, t)
                        .ok()
                        .flatten()
                        .is_some_and(|g| store::field(&g, "project") == proj)
                })
                .collect::<Vec<_>>(),
        )
    });
    let dups = match dups {
        Ok(Some(d)) => d,
        Ok(None) => return 1,
        Err(rc) => return rc,
    };
    let mut out = std::io::stdout().lock();
    let mut found = false;
    for t in dups {
        let _ = writeln!(out, "dup-of {t}");
        found = true;
    }
    let refs = pr_refs(text);
    if !refs.is_empty() {
        let w = match world(&s) {
            Ok(w) => w,
            Err(rc) => return rc,
        };
        let ev = Eval::new(&w);
        for r in refs {
            if ev.pr_state(&r) == "MERGED" {
                let _ = writeln!(out, "done-by {r}");
                found = true;
            }
        }
    }
    i32::from(!found)
}

/// sort -u by the locale's collation, the first `n`.
fn sorted_first(mut v: Vec<String>, n: usize) -> Vec<String> {
    v.sort_by(|a, b| ere::collate(a, b));
    v.dedup();
    v.truncate(n);
    v
}

/// The words of `text` that may be slugs, as drop-evidence reads them: unique, the first 40, one sentence
/// period off each.
fn slug_words(text: &str) -> Vec<String> {
    sorted_first(Ere::new(SLUG_WORD).each(text), 40)
        .into_iter()
        .map(|t| t.strip_suffix('.').map_or(t.clone(), str::to_string))
        .collect()
}

/// The PRs `text` names, as owner/repo#N or a pull URL: unique, the first 10.
fn pr_refs(text: &str) -> Vec<String> {
    let mut v = Ere::new(PR_REF).each(text);
    v.extend(
        Ere::new(PR_URL)
            .each(text)
            .iter()
            .filter_map(|u| u.strip_prefix("://").and_then(pull_ref)),
    );
    sorted_first(v, 10)
}

/// A cancel's close: its why (checked), who cancelled it, the cause it was already dead of, the end of a
/// return and its class (RETURN_CLASSES), its cancel_as:, and the entry's AGENT_QUEUE_BY.
pub(super) struct Close<'a> {
    pub(super) why: &'a str,
    pub(super) by: &'a str,
    pub(super) cause: &'a str,
    pub(super) end: &'a str,
    pub(super) class: &'a str,
    pub(super) as_: &'a str,
    pub(super) aq_by: &'a str,
}

/// The close of a verb's own cancel or drop: the cause it was already dead of, no end, the entry's
/// AGENT_QUEUE_BY.
fn close_as(s: &Setting, w: &World, f: &Path, why: &str, by: &str, as_: &str) -> Result<(), i32> {
    let close_args = Close {
        why,
        by,
        cause: &dead_cause(w, f),
        end: "",
        class: "",
        as_,
        aq_by: &env("AGENT_QUEUE_BY"),
    };
    close(s, f, &close_args)
}

/// Close an active item as cancelled: its window or session when it owns one, then status, cancelled_by:,
/// cancel_why:, cancel_as:, cancel_cause: and, for a return, end_reason:, return_class: and, for an item that
/// ran, its back on `backs:` (backs.rs backs_with). The caller holds the lock and has checked the why. A
/// shaped return says `shaped`: a preparation run that worked, whose status stays cancelled so its row still
/// starts (addcheck finished).
pub(super) fn close(s: &Setting, f: &Path, c: &Close) -> Result<(), i32> {
    let fs = f.to_string_lossy().into_owned();
    let slug = store::field(f, "slug");
    let owned = Owned::read(s, f);
    let more = owned_args(&fs, c);
    match super::close::run(&op_call(s, "close-stamp", more)?) {
        Ok(0) => {}
        Ok(rc) => return Err(fatal(rc)),
        Err(e) => return Err(die(e)),
    }
    let backs = if c.class.is_empty() {
        String::new()
    } else {
        backs_with(f, "return", c.class, &clock::utc_z(clock::now())).unwrap_or_default()
    };
    let kv: Vec<(&str, &str)> = [
        ("cancel_cause", c.cause),
        ("end_reason", c.end),
        ("return_class", c.class),
        ("backs", backs.as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .collect();
    if !kv.is_empty() {
        set_header(f, &kv)?;
    }
    stamp_own_run(f)?;
    stamp_outcome(s, &fs, &Ends::read(s)?)?;
    let day = clock::local_day(clock::now());
    let dest = store::move_to(&s.dir, f, "done", &day)
        .map_err(|e| die(format!("could not move {fs}: {e}")))?;
    // A return says so in the chain record too, where the item file is no longer at hand.
    let why = if c.end.is_empty() {
        c.why.to_string()
    } else {
        format!("{}: {}", c.end, c.why)
    };
    itemevent::record(&Event {
        action: "item-cancelled",
        file: &dest.to_string_lossy(),
        to: "done",
        why: &why,
        by: c.by,
        aq_by: c.aq_by,
    });
    // Close what the item owns, after its event is written, so a close that ends the caller cannot lose the
    // record (ar-4902: four cancels that killed their caller left no item-cancelled line).
    owned.close(s, &dest);
    let said = match (c.class, c.end) {
        ("shaped", _) => "shaped",
        (_, "") => "cancelled",
        (_, end) => end,
    };
    println!("{said} {slug} -> {}", dest.display());
    Ok(())
}

/// close-stamp's arguments for a cancel's close.
fn owned_args(fs: &str, c: &Close) -> Vec<String> {
    owned(&[
        fs,
        "--status",
        "cancelled",
        "--why",
        c.why,
        "--as",
        c.as_,
        "--held",
    ])
}

/// What an item owns, read before it moves: `session:` (<server>:<tmux session>; a value with no server names
/// nothing to kill), `window:`, `host:` (the machine the session is closed on: on any other the same name is
/// some other session, and with none nothing is closed), `origin:`, `started:` and the state it was in.
struct Owned {
    server: String,
    session: String,
    window: String,
    host: String,
    origin: String,
    started: String,
    was: String,
}

impl Owned {
    fn read(s: &Setting, f: &Path) -> Owned {
        let field = |k: &str| store::field(f, k);
        let (server, session) = field("session")
            .split_once(':')
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap_or_default();
        Owned {
            server,
            session,
            window: field("window"),
            host: field("host"),
            origin: field("origin"),
            started: field("started"),
            was: store::state_of(&s.dir, &f.to_string_lossy()),
        }
    }

    /// Its window when it recorded one (a hand start), its session only when fleet-dispatch made it (`origin:`),
    /// else nothing. tmux-close spares world sessions. Nothing of a trainee row in review: its run ended when it
    /// left its diff, so the session: it recorded is a past run's name, and the batch review that lands or rejects
    /// the row may be running in it (2026-12-15: dropping ar-9372 killed dotfiles-agent-69, the review, ar-9820).
    /// trainee: outlives a reject, which sets agent=claude (dispatch/trainee_verbs.rs `requeue`), so a claude run on such a row still owns
    /// its session. Nothing another item started in since: dispatch reuses session names, so a later start that
    /// records the same host and server:session runs there now (`later_owner`).
    fn close(&self, s: &Setting, dest: &Path) {
        let Owned {
            server,
            session,
            window,
            host,
            origin,
            was,
            ..
        } = self;
        let trainee_review = was == "review"
            && !store::field(dest, "trainee").is_empty()
            && store::field(dest, "agent") != "claude";
        if session.is_empty() || was == "queued" || trainee_review {
            return;
        }
        // Nothing on an unknown machine: an item with no host: ran wherever its starter did, and here the same
        // name is some other run (2026-12-31: returning two razer-laptop items from cachyos killed ar-12092's and
        // ar-12902's sessions there, ar-13004). Every start records its host (hosts::start_host).
        // Never the caller's own: a session returning or cancelling its own item died mid-command, before what it
        // chained after (2026-11-24 22:45Z: dotfiles-agent-22 died in `return`, its `add --after` never ran, and
        // ar-5199 sat with no item for 2h, ar-5293). It winds itself down.
        if host.is_empty() {
            eprintln!("agent-queue: left {server}:{session} open: the item records no host:, so where it ran is unknown");
        } else if *host == this_host()
            && reads::own_session().as_deref() == Some(&format!("{server}:{session}"))
        {
            eprintln!("agent-queue: left {server}:{session} open: it is the caller's own session, which winds itself down");
        } else if let Some(other) = self.later_owner(&s.dir, dest) {
            // 2026-12-31: returning an item in review whose run had long ended killed lab:dotfiles-agent-13, by then
            // another item's run (ar-12873).
            eprintln!("agent-queue: left {server}:{session} open: {other}, started after this item, records it");
        } else if !window.is_empty() {
            if close_on(s, host, &["-L", server, "window", window], true) {
                println!("closed window {window} of {session}");
            } else {
                eprintln!("agent-queue: window {window} was not open on {server}");
            }
        } else if !origin.is_empty() {
            if close_on(s, host, &["-L", server, "session", session], false) {
                println!("killed session {session}");
            } else {
                eprintln!("agent-queue: session {session} was not closed on {server}");
            }
        } else {
            eprintln!("agent-queue: left {server}:{session} open: a hand-started item that recorded no window owns no session");
        }
    }

    /// The slug of an active item other than this one that started in the same place at or after this item's
    /// start: the same host (an item with none may have run anywhere, so it claims) and server:session, and,
    /// when both name a window, the same window. An item with no `started:` claims nothing; this item with none
    /// started before every other. A tie spares the session: leaving one open costs less than killing another
    /// item's run.
    fn later_owner(&self, dir: &Path, dest: &Path) -> Option<String> {
        let place = format!("{}:{}", self.server, self.session);
        let ours_at = clock::iso_epoch(&self.started).unwrap_or(i64::MIN);
        store::ACTIVE
            .iter()
            .flat_map(|st| store::items_in(&dir.join(st)))
            .filter(|f| f != dest)
            .find(|f| {
                let field = |k: &str| store::field(f, k);
                let (window, host) = (field("window"), field("host"));
                field("session") == place
                    && (host.is_empty() || host == self.host)
                    && clock::iso_epoch(&field("started")).is_some_and(|at| at >= ours_at)
                    && (self.window.is_empty() || window.is_empty() || window == self.window)
            })
            .map(|f| store::field(&f, "slug"))
    }
}

/// tmux-close here when `host` is this machine, else on that fleet worker over ssh (fleet-host-run). The lock
/// file is close-on-exec, so neither tmux nor an ssh ControlPersist master inherits it. `quiet` drops its stderr.
fn close_on(s: &Setting, host: &str, args: &[&str], quiet: bool) -> bool {
    let mut cmd = if host == this_host() {
        let tc = env("TMUX_CLOSE");
        Command::new(if tc.is_empty() {
            s.tool("tmux-close")
        } else {
            tc.into()
        })
    } else {
        let mut c = Command::new(s.tool("fleet-host-run"));
        c.args([host, "tmux-close"]);
        c
    };
    cmd.args(args).stdin(Stdio::null());
    if quiet {
        cmd.stderr(Stdio::null());
    }
    fleet_base::succeeds(&mut cmd)
}

/// `<slug> <status>`: the first slug in the item's after: that closed other than ok, else the first board row in
/// it that was dropped (ROW_DROPPED): an item's end decides more than a row's. None when none did.
pub(super) fn dead_root(ev: &mut Eval, f: &Path) -> Option<(String, String)> {
    let after = store::field(f, "after");
    let read = after
        .split_whitespace()
        .map(|s| (s.to_string(), ev.after_status(s)));
    let mut dead: Vec<_> = read
        .filter(|(_, st)| !st.is_empty() && st != "ok")
        .collect();
    dead.sort_by_key(|(_, st)| st == ROW_DROPPED);
    dead.into_iter().next()
}

/// Why an item about to be cancelled is already dead, from the file alone: the first slug in its after: that
/// closed other than ok, and what that item recorded: its own cancel_cause: when it was itself a cascade, so the
/// root cause is carried down a chain, else who closed it and why. Empty when no after: slug closed dead.
pub(super) fn dead_cause(w: &World, f: &Path) -> String {
    let Some((s, st)) = dead_root(&mut Eval::new(w), f) else {
        return String::new();
    };
    let pf = store::latest_done(&w.dir, &s);
    let field = |k: &str| {
        pf.as_deref()
            .map(|p| store::field(p, k))
            .unwrap_or_default()
    };
    let c = field("cancel_cause");
    if !c.is_empty() {
        return c;
    }
    let (by, why) = (field("cancelled_by"), field("cancel_why"));
    let mut c = format!("after {s} closed {st}");
    if !by.is_empty() {
        c += &format!(" by {by}");
    }
    if !why.is_empty() {
        c += &format!(": {why}");
    }
    c
}

/// Each PR ref in `words` its forge does not read as merged or closed, with the state read (`unreadable` for none:
/// it may be open), one of each ref, case folded. Read now (a MERGED one stays cached), as the retry after closing
/// or landing the PR must see it.
pub(super) fn unlanded(w: &World, words: &str) -> Vec<(String, String)> {
    let shape = Ere::new("^[^/[:space:]]+/[^#[:space:]]+#[0-9]+$");
    let mut refs: Vec<&str> = words
        .split_whitespace()
        .filter(|r| shape.is_match(r))
        .collect();
    // sort -uf: one of each ref, case folded.
    refs.sort_by_key(|r| r.to_ascii_lowercase());
    refs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let ev = Eval::new(w);
    refs.into_iter()
        .map(|r| (r.to_string(), ev.pr_state_now(r)))
        .filter(|(_, st)| st != "MERGED" && st != "CLOSED")
        .map(|(r, st)| match st.as_str() {
            "" => (r, "unreadable".to_string()),
            _ => (r, st),
        })
        .collect()
}

/// The PRs of `words` that `slug` alone holds: each unlanded one no other live item lists, as a PR another lists was
/// handed to it.
pub(super) fn stranded(w: &World, slug: &str, words: &str) -> Result<Vec<(String, String)>, i32> {
    let open = unlanded(w, words);
    if open.is_empty() {
        return Ok(open);
    }
    let items = owners::active_items(&w.dir);
    let mut out = Vec::new();
    for (r, st) in open {
        let ask = Ask {
            kind: "pr",
            value: &r,
            me: slug,
            own_plan: "",
            ..Ask::default()
        };
        let own = owners::owners(&items, &ask).map_err(|_| {
            die(format!(
                "{slug}: could not check the queue for another item owning PR {r}"
            ))
        })?;
        if own.is_empty() {
            out.push((r, st));
        }
    }
    Ok(out)
}

/// Refuse when a session or script cancels an item that lists a PR still open which no other live item owns:
/// nothing reads a closed item's PRs again, so the PR is stranded (ar-9849: private #302 and #453,
/// bnb-game-servers#67 and tilecast#47 sat so). Each open_pr: and pr: ref is read on its forge, whatever merged:
/// says, since a session can write merged: (ar-11262). A validate item lists the PR it reviews and owns none, so it
/// is not held. Under the writer's lock, as every caller holds it. The human at a terminal or the Queue tab is not
/// held, as in guard, and a caller nothing could derive is (`guarded`).
fn pr_guard(w: &World, f: &Path) -> Result<(), i32> {
    if !guarded() {
        return Ok(());
    }
    pr_held(w, f)
}

/// pr_guard's check, whoever calls.
fn pr_held(w: &World, f: &Path) -> Result<(), i32> {
    let field = |k: &str| store::field(f, k);
    if field("tags").split_whitespace().any(|t| t == "validate") {
        return Ok(());
    }
    let slug = field("slug");
    let refs = format!("{} {}", field("open_pr"), field("pr"));
    let Some((r, st)) = stranded(w, &slug, &refs)?.into_iter().next() else {
        return Ok(());
    };
    let (repo, n) = r.split_once('#').unwrap_or((&r, ""));
    // gate: aq-cancel-guard
    Err(die(format!("{slug} lists PR {r}, {st} here, and no other live item owns it, so closing {slug} strands it: land it (agent-land {n} --item {slug}), close it (gh pr close {n} -R {repo}) and drop again, hand it to the live item that takes it over (agent-queue set <that item> open_pr={r}, its PR body naming that item), or move {slug} to review until it merges (fleet-dispatch reap closes it then){}", underived())))
}

/// The AGENT_QUEUE_BY of reap's own moves (settle.sh reap_move), from its timer or run by hand in a session.
const REAP_BY: &str = "fleet-dispatch-reap";

/// Whether the caller is the item's own session: its AGENT_QUEUE_ITEM names the item, or it has no item of its
/// own and `sessions:` records it. A session started for another item does not claim its way past.
fn own_session(f: &Path) -> bool {
    let mine = env("AGENT_QUEUE_ITEM");
    if !mine.is_empty() {
        return mine == store::field(f, "slug");
    }
    let me = who();
    store::field(f, "sessions")
        .split_whitespace()
        .any(|s| s == me)
}

/// A close as failed takes an item off the queue as a cancel does, so another session or script is refused it
/// on the human's work and on an open PR no other live item owns (ar-11254). Held for neither: reap, which closes
/// what an ended session left, and the item's own session, which reports its own run. No --ask opens it: an
/// answered ask cancels (drop --ask).
pub(super) fn failed_guard(w: &World, f: &Path) -> Result<(), i32> {
    if who().is_empty() || env("AGENT_QUEUE_BY") == REAP_BY || own_session(f) {
        return Ok(());
    }
    pr_guard(w, f)?;
    if !hold::human_work(&store::field(f, "from"), &store::field(f, "tags")) {
        return Ok(());
    }
    let slug = store::field(f, "slug");
    // gate: aq-cancel-guard
    Err(die(format!("{slug} is work the human asked for: only its own session or reap closes it failed. Leave it to them, hand it back to its row (agent-queue return {slug} --why <why>), or ask the human and close it on their answer (agent-ask post --options 'drop|keep', then agent-queue drop {slug} --ask <id> --why <why>)")))
}

/// The first `<key>: ` line's value in an ask file (sed's `/^key: /{s///p;q;}`).
fn ask_head(text: &str, key: &str) -> String {
    let lead = format!("{key}:");
    text.lines()
        .find_map(|l| l.strip_prefix(&lead))
        .map(|v| v.trim_start_matches(' ').to_string())
        .unwrap_or_default()
}

/// The answer's first word, one trailing sentence mark off, lower case.
fn answer_word(answer: &str) -> String {
    super::asks::bare(answer.split(' ').next().unwrap_or("")).to_lowercase()
}

/// The --ask check of guard: an ask id that exists, offers cancel or drop, is answered cancel or drop (or a
/// worded answer agent-ask reads as exactly one cancelling option) by the judge or the human, and is about the item:
/// its text names the item, or a gate among the item's own `tags` names it (ar-13568).
fn ask_guard(w: &World, slug: &str, tags: &str, ask: &str) -> Result<(), i32> {
    if !super::asks::is_id(ask) {
        return Err(die(format!("--ask takes an ask id, not {ask}")));
    }
    let af = agent_core::asks::find(&w.asks, ask)
        .ok_or_else(|| die(format!("{slug}: ask {ask}: no such ask")))?;
    // Only an answer of cancel or drop authorizes it, never one the caller names: when any answer did,
    // "keep" cancelled the item (ar-2717). The ask offers one of them, so a free-text ask authorizes nothing.
    if !offers_cancel(&options_of(&w.asks, ask)) {
        return Err(die(format!("{slug}: ask {ask} offers no cancel or drop option: post one with them (agent-ask post --options 'drop|keep')")));
    }
    let pend = Eval::new(w).ask_pending(ask);
    // gate: aq-cancel-guard
    if !pend.is_empty() {
        return Err(die(format!(
            "{slug}: ask {ask} is {pend}: --ask names an ask answered cancel or drop"
        )));
    }
    let text = std::fs::read(&af)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let ans = answer_word(&ask_head(&text, "answer"));
    if !cancel_answer(&ans) {
        // A worded answer counts when agent-ask reads exactly one option in it, and that one cancels.
        let named = super::asks::answer_names(&w.asks, ask);
        if !matches!(&named[..], [one] if cancel_answer(one)) {
            let ans = if ans.is_empty() { "nothing" } else { &ans };
            return Err(die(format!("{slug}: ask {ask} is answered {ans}, not cancel or drop: --ask names an ask answered cancel or drop")));
        }
    }
    // An empty by is legacy (before answered_by), when every answer was the human's. Kept 2026-12-05
    // (ar-7712): 171 answered asks from 2026-10-30 to 11-03 still lack the field; drop '' once agent-ask
    // writes answered_by: human into them.
    let by = ask_head(&text, "answered_by");
    if !matches!(by.as_str(), "" | "human" | "judge") {
        return Err(die(format!("{slug}: ask {ask} is answered by {by}: --ask names an ask the judge or the human answered")));
    }
    // gate: aq-cancel-guard
    let gated = tags
        .split_whitespace()
        .any(|t| super::gatetag::ask_id(t).as_deref() == Some(ask));
    if !gated && !names(&text, slug) {
        return Err(die(format!(
            "{slug}: ask {ask} does not name {slug}, and no gate tag of {slug} names it: --ask names the answer about this item"
        )));
    }
    Ok(())
}

/// Refuse when a session or script cancels work the human asked for (human_work) without an answered ask that
/// names the item, or that the item's own gate names: an answer about other work is not one about this. Any --ask is checked so, since the item
/// records it as the decision. The judge never gives such an ask a cancel or drop: agent-ask reads `human-work
/// --answer` and holds that answer for the human (ar-5962). A judge answer stays accepted (ar-4765), since an ask
/// answered before that is a ruling already given; a session's or shepherd's own answer is no ruling, so only the
/// judge's or the human's counts. The human at a terminal or the Queue tab's button is not held, and a caller
/// nothing could derive is (`guarded`). 2026-11-12: two cleanups cancelled 220 from: human items, one by looping
/// a dead chain.
pub(super) fn guard(w: &World, f: &Path, ask: &str, quote: &str) -> Result<(), i32> {
    pr_guard(w, f)?;
    let slug = store::field(f, "slug");
    if !ask.is_empty() {
        return ask_guard(w, &slug, &store::field(f, "tags"), ask);
    }
    // gate: aq-cancel-guard
    if !guarded() || !hold::human_work(&store::field(f, "from"), &store::field(f, "tags")) {
        return Ok(());
    }
    // --quote, checked by quote_check before the lock: the human's own words are the decision. One quote cancels
    // one item (quote_claim), so a loop cannot spend one "cancel" on every item the human asked for.
    if !quote.is_empty() {
        return quote_claim(&w.dir, &slug, quote);
    }
    Err(die(format!("{slug} is work the human asked for: a session or script drops it only with --ask <id>, an ask naming it that the human or the judge answered cancel or drop (agent-ask post --options 'drop|keep'), --dup-of <live twin> or --done-by <merged PR> --why <what is the same> when it is a duplicate or already done (no ask), --quote '<the human's words>' that say cancel or drop in this session, or the human drops it from a terminal or the Queue tab{}", underived())))
}

/// What a guard's refusal adds for a caller nothing could derive, who may be the human at a terminal.
fn underived() -> &'static str {
    if caller().unknown() && who().is_empty() {
        ". Held because agent-panel caller could not tell who runs this (it reads /proc, so never on macOS): the human drops it from a Linux terminal or the Queue tab"
    } else {
        ""
    }
}

/// Refuse unless the quote is the human's words asking for a cancel: two words or more, a cancel word
/// (cancel_word, misspellings included), no not, don't, never or keep, and agent-ask said finds them typed in
/// this attended session in the last hour. Its proof is the words, not their meaning: which item they are about
/// is the session's reading, as it is for agent-ask answer --quote. 2026-12-05: the human said "cancel it now"
/// three times and each needed an ask posted first that named the full slug (ar-7651).
fn quote_check(slug: &str, quote: &str) -> Result<(), i32> {
    if quote.split_whitespace().count() < 2 {
        return Err(die(format!("{slug}: --quote '{quote}' is one word: quote the human's sentence that asks for the cancel")));
    }
    if !cancel_word(quote) {
        return Err(die(format!("{slug}: --quote '{quote}' does not say cancel or drop: quote the human's words that ask for it")));
    }
    if cancel_not(quote) {
        return Err(die(format!(
            "{slug}: --quote '{quote}' says not, don't, never or keep: that is no ask to cancel"
        )));
    }
    super::asktool::said(clock::now() - QUOTE_SECS, quote).map_err(|said| {
        die(format!(
            "{slug}: --quote is not the human's words in this session in the last hour: {said}"
        ))
    })
}

/// Refuse when this session's quote already cancelled another item; else record it in
/// <dir>/quote-cancels.tsv (session, quote, slug). The caller holds the lock.
fn quote_claim(dir: &Path, slug: &str, quote: &str) -> Result<(), i32> {
    let led = dir.join("quote-cancels.tsv");
    let me = who();
    let text = std::fs::read_to_string(&led).unwrap_or_default();
    let used = text.lines().find_map(|l| {
        let mut c = l.split('\t');
        let (w, q, s) = (c.next()?, c.next()?, c.next()?);
        (w == me && q == quote && s != slug).then_some(s)
    });
    if let Some(used) = used {
        return Err(die(format!("{slug}: --quote '{quote}' already cancelled {used}: one quote cancels one item, so quote the words that name this one")));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&led)
        .and_then(|mut f| writeln!(f, "{me}\t{quote}\t{slug}"))
        .map_err(|e| die(format!("{}: {e}", led.display())))
}

/// `notes <args>`'s stdout, None when it did not run or failed.
fn notes(args: &[&str]) -> Option<String> {
    let o = fleet_base::output(
        Command::new(NOTES)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The JSON values of a text that is one document or one per line (jq -s).
fn values(text: &str) -> Vec<Value> {
    match json::parse(text) {
        Some(Value::Arr(v)) => v,
        Some(v) => vec![v],
        None => text.lines().filter_map(json::parse).collect(),
    }
}

/// Whether the chain replay holds <slug> short of done. A replay that fails (no stage registry) is refused, so a
/// cancel never reads "not active" from an empty read.
fn record_active(slug: &str) -> Result<bool, i32> {
    let steps = notes(&["log", "--steps", "--json"]).ok_or_else(|| {
        die(format!(
            "notes log --steps failed, so the record cannot say whether {slug} is active"
        ))
    })?;
    let doc = json::parse(&steps).unwrap_or(Value::Null);
    let steps = doc.get("steps").map_or(&[][..], Value::items);
    Ok(steps.iter().any(|st| {
        st.get("step").and_then(Value::as_str) != Some("done")
            && st
                .get("items")
                .map_or(&[][..], Value::items)
                .iter()
                .any(|i| i.as_str() == Some(slug))
    }))
}

/// An item whose file was deleted outside agent-queue still sits at its last step in the chain record (notes log
/// --steps), which fleet-bench counts as chain_drift for good. Cancel closes it there, with the project and title
/// of its add; no row is named.
fn record_only(slug: &str, why: &str, by: &str) -> Result<(), i32> {
    if !record_active(slug)? {
        return Err(die(format!("nothing active with slug {slug}")));
    }
    let log = notes(&["log", "--days", "3650", "--item", slug, "--json"]).unwrap_or_default();
    let added = values(&log)
        .into_iter()
        .rev()
        .find(|v| v.get("action").and_then(Value::as_str) == Some("item-added"));
    let pick = |k: &str| {
        added
            .as_ref()
            .and_then(|v| v.get(k))
            .filter(|v| !matches!(v, Value::Null))
            .map(Value::text)
            .unwrap_or_default()
    };
    let mut flags = vec![("--item", slug), ("--to", "done")];
    if !by.is_empty() {
        flags.push(("--by", by));
    }
    if !why.is_empty() {
        flags.push(("--why", why));
    }
    chain_event(
        "queue",
        "item-cancelled",
        &pick("from"),
        &pick("text"),
        &flags,
    );
    // chain_event reports a refused or failed write on stderr and returns, and here the write is the whole cancel.
    if record_active(slug)? {
        return Err(die(format!(
            "{slug} is still active in the record: notes ingest record did not close it"
        )));
    }
    println!("cancelled {slug} in the record: its file was already gone");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::hold::tests::{item, pr_glue, world};
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn an_open_pr_holds_its_item_whatever_merged_says_and_a_landed_or_handed_off_one_does_not() {
        let s = Scratch::new("cancel-pr-held");
        let mut w = world(&s);
        w.glue = pr_glue(&s);
        // One item, rewritten: two that list the same PR would each own the other's.
        let held = |head: &str| pr_held(&w, Path::new(&item(&w, "running", "x", head))).is_err();
        assert!(held("pr: o/r#1\nmerged: deadbeef\n"));
        assert!(held("open_pr: o/r#1\n"));
        assert!(held("pr: o/r#4\nmerged: deadbeef\n"), "unreadable");
        assert!(held("pr: o/r#3 o/r#1\nmerged: abc deadbeef\n"));
        // Negative controls: landed, closed, a validate item, no PR.
        assert!(!held("pr: o/r#3 o/r#2\nmerged: abc\n"));
        assert!(!held("pr: o/r#1\ntags: validate\n"));
        assert!(!held(""));
        // Another live item lists it: it was handed over.
        item(&w, "queued", "taker", "open_pr: O/r#5\n");
        assert!(!held("pr: o/r#5\nmerged: deadbeef\n"));
    }

    /// ar-12999: its ask named only its plan, so the human's drop was refused and a second session started.
    #[test]
    fn an_ask_the_items_own_gate_tag_names_drops_it_and_one_nothing_names_does_not() {
        let s = Scratch::new("cancel-ask-gate");
        let w = world(&s);
        for (id, answer) in [("Dr1", "drop"), ("Mv1", "move")] {
            fleet_base::test_util::write(
                &w.asks.join(format!("game/{id}.md")),
                &format!("id: {id}\nstatus: answered\nanswered_by: human\noptions: drop|move\nanswer: {answer}\nquestion: the plan?\n"),
            );
        }
        let ok = |tags: &str, ask: &str| ask_guard(&w, "ar-1", tags, ask).is_ok();
        assert!(ok("size/m ask/Dr1", "Dr1"));
        assert!(ok("ask/Dr1/drop/move", "Dr1"));
        assert!(ok("ask:Dr1=drop+move", "Dr1"));
        // NEGATIVE CONTROLS: no gate on it, a gate on another ask, and a gate on an ask answered otherwise.
        assert!(!ok("size/m", "Dr1"));
        assert!(!ok("ask/Dr12", "Dr1"));
        assert!(!ok("ask/Mv1", "Mv1"));
    }

    /// ar-13569: triage drops a cleared alert's item only while no run has started it.
    #[test]
    fn a_drop_if_leaves_an_item_that_moved_on_or_is_gone() {
        let s = Scratch::new("cancel-drop-if");
        let w = world(&s);
        let queued = item(&w, "queued", "i1", "");
        let running = item(&w, "running", "i2", "");
        let left = |f: Option<&str>, expect: &str| moved_on(&w.dir, "i", f.map(Path::new), expect);
        assert_eq!(left(Some(&queued), "queued"), None);
        assert_eq!(
            left(Some(&running), "queued").as_deref(),
            Some("i is running, not queued: left as it is")
        );
        assert_eq!(
            left(None, "queued").as_deref(),
            Some("i is not active, not queued: left as it is")
        );
        assert_eq!(left(Some(&running), ""), None);
        // evidence is its own reason, so it takes no state
        let args = ["i2", "--done-by", "o/r#1", "--if", "queued", "--why", "x"].map(String::from);
        assert!(drop_args(&args).is_err());
    }

    /// ar-12873: dispatch reuses session names, and returning an item in review whose run had long ended killed
    /// lab:dotfiles-agent-13, by then another item's run (2026-12-31).
    #[test]
    fn a_session_a_later_started_item_records_is_not_this_items_to_close() {
        let s = Scratch::new("cancel-later-owner");
        let w = world(&s);
        let at = |started: &str, window: &str| Owned {
            server: "lab".into(),
            session: "game-agent-13".into(),
            window: window.into(),
            host: "ws".into(),
            origin: "run".into(),
            started: started.into(),
            was: "review".into(),
        };
        let older = at("2026-12-31T13:31:12Z", "");
        let newer = at("2026-12-31T14:07:07Z", "");
        let head = |started: &str| {
            format!("session: lab:game-agent-13\norigin: run\nhost: ws\nstarted: {started}\n")
        };
        let older_f = item(&w, "review", "older", &head("2026-12-31T13:31:12Z"));
        let newer_f = item(&w, "running", "newer", &head("2026-12-31T14:07:07Z"));
        // Returning the older leaves the session to the newer; returning the newer closes it.
        assert_eq!(
            older.later_owner(&w.dir, Path::new(&older_f)).as_deref(),
            Some("newer")
        );
        assert_eq!(newer.later_owner(&w.dir, Path::new(&newer_f)), None);
        // A window of its own in a shared session stays this item's to close; one item file, rewritten.
        let windowed = at("2026-12-31T13:31:12Z", "@3");
        item(
            &w,
            "running",
            "newer",
            &format!("{}window: @4\n", head("2026-12-31T14:07:07Z")),
        );
        assert_eq!(windowed.later_owner(&w.dir, Path::new(&older_f)), None);
        // Negative controls: another host, another server, or no start claims nothing.
        for h in [
            "session: lab:game-agent-13\nhost: razer\nstarted: 2026-12-31T14:07:07Z\n",
            "session: hub:game-agent-13\nhost: ws\nstarted: 2026-12-31T14:07:07Z\n",
            "session: lab:game-agent-13\nhost: ws\n",
        ] {
            item(&w, "running", "newer", h);
            assert_eq!(older.later_owner(&w.dir, Path::new(&older_f)), None, "{h}");
        }
    }

    /// ar-13004: returning P13 and P14 of plan harmonic-moth, which ran on razer-laptop and recorded no host:,
    /// from cachyos killed that machine's lab:dotfiles-agent-20 and -22, by then other items' runs (2026-12-31).
    #[test]
    fn an_item_with_no_host_closes_nothing_here_and_one_on_this_machine_closes_its_session() {
        let s = Scratch::new("cancel-no-host");
        let (bin, log) = (s.0.join("bin"), s.0.join("calls.log"));
        for tool in ["tmux-close", "fleet-host-run"] {
            agent_core::exec_stub::write_exec(
                &bin.join(tool),
                &format!("#!/bin/sh\necho \"${{0##*/}} $*\" >> '{}'\n", log.display()),
            );
        }
        let set = Setting::with_tools(s.0.join("q"), bin);
        let w = world(&s);
        let on = |host: &str| Owned {
            server: "lab".into(),
            session: "dotfiles-agent-20".into(),
            window: String::new(),
            host: host.into(),
            origin: "run".into(),
            started: "2026-12-31T20:29:56Z".into(),
            was: "running".into(),
        };
        let dest = item(
            &w,
            "done",
            "p13",
            "session: lab:dotfiles-agent-20\norigin: run\n",
        );
        let calls = || std::fs::read_to_string(&log).unwrap_or_default();
        on("").close(&set, Path::new(&dest));
        assert_eq!(calls(), "", "an item with no host: closed a session here");
        // Negative controls: this machine closes it with tmux-close here, a worker over fleet-host-run.
        on(&this_host()).close(&set, Path::new(&dest));
        assert_eq!(calls(), "tmux-close -L lab session dotfiles-agent-20\n");
        on("razer-laptop").close(&set, Path::new(&dest));
        assert!(calls().ends_with(
            "fleet-host-run razer-laptop tmux-close -L lab session dotfiles-agent-20\n"
        ));
    }

    #[test]
    fn drop_pr_reads_a_ref_or_a_pull_url_and_refuses_a_bare_number() {
        assert_eq!(drop_pr("o/r#12").unwrap(), "o/r#12");
        assert_eq!(
            drop_pr("https://github.com/o/r.x/pull/7/files").unwrap(),
            "o/r.x#7"
        );
        assert!(drop_pr("#12").is_err());
        assert!(drop_pr("12").is_err());
        assert_eq!(
            drop_pr("https://github.com/o/r/issues/7").unwrap_err(),
            "--done-by takes owner/repo#N or a GitHub pull URL, not https://github.com/o/r/issues/7"
        );
    }

    #[test]
    fn slug_words_are_unique_capped_and_lose_a_sentence_period() {
        let w = slug_words("drop ar-12. it dups ar-12 and fix-menu-2, not plain words");
        assert_eq!(w, vec!["ar-12", "ar-12", "fix-menu-2"]);
        let many: String = (0..60).map(|i| format!("ar-{i} ")).collect();
        assert_eq!(slug_words(&many).len(), 40);
    }

    #[test]
    fn pr_refs_read_both_forms_once() {
        let r = pr_refs("landed in o/r#5, see https://github.com/o/r/pull/5 and x/y#9");
        assert_eq!(r, vec!["o/r#5", "x/y#9"]);
    }

    #[test]
    fn the_answer_word_and_the_ask_head_read_as_sed_did() {
        let t = "id: a1\nanswer: Cancel. it now\nanswered_by:  judge\n";
        assert_eq!(answer_word(&ask_head(t, "answer")), "cancel");
        assert_eq!(ask_head(t, "answered_by"), "judge");
        assert_eq!(ask_head(t, "missing"), "");
    }

    #[test]
    fn values_read_one_document_or_one_per_line() {
        assert_eq!(values("[{\"a\":1},{\"a\":2}]").len(), 2);
        assert_eq!(values("{\"a\":1}\n{\"a\":2}\n").len(), 2);
        assert!(values("").is_empty());
    }

    #[test]
    fn a_drop_takes_one_proof_and_evidence_needs_its_why() {
        let read = |words: &str| {
            let a: Vec<String> = words.split(' ').map(String::from).collect();
            drop_args(&a)
        };
        let a = read("x --why gone --as moot").ok().unwrap();
        assert_eq!((a.why.as_str(), a.as_.as_str()), ("gone", "moot"));
        let a = read("x --dup-of t --why same").ok().unwrap();
        assert_eq!((a.twin.as_str(), a.why.as_str()), ("t", "same"));
        for bad in [
            "x --as gone",
            "x --why",
            "x --bogus y",
            "x --ask a --quote q",
            "x --dup-of t --done-by o/r#1 --why w",
            "x --dup-of t --why w --as moot",
            "x --dup-of t",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_quote_cancels_one_item() {
        let s = Scratch::new("cancel-quote");
        let claim = |slug: &str, quote: &str| quote_claim(&s.0, slug, quote);
        assert_eq!(claim("a", "stop it"), Ok(()));
        assert_eq!(claim("a", "stop it"), Ok(()), "the same item again");
        assert!(claim("b", "stop it").is_err());
        assert_eq!(claim("b", "other words"), Ok(()));
    }

    #[test]
    fn an_item_with_a_window_of_its_own_closes_that_window_and_not_the_session() {
        let s = Scratch::new("cancel-window");
        let (bin, log) = (s.0.join("bin"), s.0.join("calls.log"));
        agent_core::exec_stub::write_exec(
            &bin.join("tmux-close"),
            &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
        );
        let w = world(&s);
        let dest = item(&w, "done", "w1", "");
        let owned = Owned {
            server: "lab".into(),
            session: "shared".into(),
            window: "@3".into(),
            host: this_host(),
            origin: "run".into(),
            started: "2026-12-31T20:29:56Z".into(),
            was: "running".into(),
        };
        owned.close(&Setting::with_tools(s.0.join("q"), bin), Path::new(&dest));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap_or_default(),
            "-L lab window @3\n"
        );
    }

    #[test]
    fn a_dead_holds_cause_is_the_root_items_own_else_who_closed_it_and_why() {
        let s = Scratch::new("cancel-dead-cause");
        let w = world(&s);
        let closed = |slug: &str, more: &str| {
            fleet_base::test_util::write(
                &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
                &format!(
                    "slug: {slug}\nstatus: cancelled\nfinished: 2026-12-01T00:00:00Z\n{more}---\n"
                ),
            );
        };
        closed("c", "cancelled_by: reap\ncancel_why: moot\n");
        closed(
            "d",
            "cancel_cause: the plan was dropped\ncancelled_by: reap\n",
        );
        let cause = |after: &str| {
            let f = item(&w, "queued", "x", &format!("after: {after}\n"));
            dead_cause(&w, Path::new(&f))
        };
        assert_eq!(cause("c"), "after c closed cancelled by reap: moot");
        assert_eq!(cause("d"), "the plan was dropped");
        item(&w, "running", "live", "");
        assert_eq!(cause("live"), "", "nothing it waits on is dead");
    }
}
