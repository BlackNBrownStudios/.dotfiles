//! The shepherd's own records: its log (`log.md`, kept as `agent_core::seglog` segments, and the
//! rundowns), the lease and the pane that shows it, and the settled page.

use super::sys::{self, cmd, now};
use super::Ctx;
use crate::acct::park::sys::tmux_servers;
use crate::env_set;
use crate::hosts::this_host;
use agent_core::seglog::{cap_bytes, Log};
use fleet_base::clock::utc_iso;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The bash `die`: the message on stderr, exit 2.
pub fn die(msg: &str) -> i32 {
    crate::die("fleet-shepherd", 2, msg)
}

/// `HH:MM UTC MM-DD`, a log line's stamp.
fn line_stamp(t: i64) -> String {
    let iso = utc_iso(t);
    format!("{} UTC {}", &iso[11..16], &iso[5..10])
}

/// `YYYY-MM-DD HH:MM UTC`, a heading's and a rundown's stamp.
fn day_stamp(t: i64) -> String {
    let iso = utc_iso(t);
    format!("{} {} UTC", &iso[..10], &iso[11..16])
}

pub(super) fn mkdir_ledger(ctx: &Ctx) -> Result<(), String> {
    std::fs::create_dir_all(&ctx.ledger)
        .map_err(|_| format!("cannot create {}", ctx.ledger.display()))
}

/// The ledger's log.md, each machine's lines in its own segments.
pub(super) fn log_md(ledger: &Path) -> Log {
    Log::at(&ledger.join("log.md")).expect("log.md is a <name>.<ext> path")
}

/// The file this machine's next log.md line lands in: what a page points at and a pass's proof watches.
pub(super) fn live_log(ledger: &Path) -> PathBuf {
    log_md(ledger)
        .live(&this_host())
        .expect("this machine's name is a file name")
}

/// Every machine's log.md lines; empty when there is no log.
pub(super) fn log_text(ledger: &Path) -> String {
    log_md(ledger).read().unwrap_or_default()
}

/// Add `text` to log.md. The one writer of it.
fn add(ctx: &Ctx, text: String) -> Result<(), String> {
    mkdir_ledger(ctx)?;
    log_md(&ctx.ledger)
        .append(&this_host(), text, cap_bytes())
        .map_err(|e| format!("cannot write {}/log.md: {e}", ctx.ledger.display()))
}

/// One line in log.md, stamped now: the rundown's only writer of times. A model that types the
/// time guesses it: on 2026-10-28 entries stamped 00:55 and 01:00 UTC 10-29 were written at 23:44.
pub fn log(ctx: &Ctx, text: &str) -> Result<(), String> {
    add(ctx, format!("- {}: {text}\n", line_stamp(now())))
}

/// A sample's log line, which never stops the sample.
pub fn note(ctx: &Ctx, text: &str) {
    let _ = log(ctx, text);
}

/// `log [--heading] <text>`, `log -` (a line per stdin line), `log --rundown <title> < body`,
/// `log --answer <title> < body`.
pub fn log_op(ctx: &Ctx, words: &[String]) -> i32 {
    let mut words = words;
    if words.first().is_some_and(|w| w == "--rundown") {
        return record(ctx, Kind::Rundown, &words[1..].join(" "));
    }
    if words.first().is_some_and(|w| w == "--answer") {
        return record(ctx, Kind::Answer, &words[1..].join(" "));
    }
    let heading = words.first().is_some_and(|w| w == "--heading");
    if heading {
        words = &words[1..];
    }
    let text = words.join(" ");
    if text == "-" {
        let mut all = String::new();
        let _ = std::io::stdin().read_to_string(&mut all);
        for line in all.lines().filter(|l| !l.is_empty()) {
            if let Err(e) = log(ctx, line) {
                return die(&e);
            }
        }
        return 0;
    }
    if text.is_empty() {
        return die("usage: fleet-shepherd log [--heading] <text>");
    }
    let r = if heading {
        add(ctx, format!("\n## {} {text}\n", day_stamp(now())))
    } else {
        log(ctx, &text)
    };
    match r {
        Ok(()) => 0,
        Err(e) => die(&e),
    }
}

/// Which record `log --rundown` or `log --answer` keeps: its directory under the ledger, the verb
/// that names it in log.md and in the usage error, and whether it carries the human's requests.
#[derive(Clone, Copy)]
enum Kind {
    Rundown,
    Answer,
}

impl Kind {
    fn dir(self) -> &'static str {
        match self {
            Kind::Rundown => "rundowns",
            Kind::Answer => "answers",
        }
    }
    fn verb(self) -> &'static str {
        match self {
            Kind::Rundown => "rundown",
            Kind::Answer => "answer",
        }
    }
}

/// One record per rundown or per chat answer, in its own directory: `requests::last_rundown` and the
/// rundown channel's lint read `rundowns/` only, so an answer there would reset the requests window
/// and fail the Done, Next and Needs you check (ar-12978). The body is read before anything is
/// written, so an empty one leaves no file and no log line. A rundown carries the human's requests:
/// the 22:50Z rundown of 2026-11-04 was a narrow answer that left out the CI cleanup they had just
/// asked for. They are read before the new file exists, because requests.rs counts finished ones
/// from the last rundown. An answer carries none: it is not a rundown, and it must not move that
/// window.
fn record(ctx: &Ctx, kind: Kind, title: &str) -> i32 {
    let verb = kind.verb();
    if title.is_empty() {
        return die(&format!(
            "usage: fleet-shepherd log --{verb} <title> < body"
        ));
    }
    let mut body = String::new();
    let _ = std::io::stdin().read_to_string(&mut body);
    let body = body.trim_end_matches('\n');
    if body.chars().all(char::is_whitespace) {
        return die(&format!(
            "log --{verb}: the body comes on stdin and was empty"
        ));
    }
    let requests = match kind {
        Kind::Rundown => Some(super::requests::text(ctx, now()).map_or_else(
            |e| format!("## Your requests\n\nUnreadable, so this record does not say what the human is waiting on: {e}"),
            |t| t.trim_end_matches('\n').to_string(),
        )),
        Kind::Answer => None,
    };
    match write_record(ctx, kind, title, body, requests.as_deref(), now()) {
        Ok(f) => {
            println!("{}", f.display());
            0
        }
        Err(e) => die(&e),
    }
}

/// Write the record file for time `t` under the kind's directory, then point at it from log.md.
/// `requests` is the block a rundown opens with; an answer passes none.
fn write_record(
    ctx: &Ctx,
    kind: Kind,
    title: &str,
    body: &str,
    requests: Option<&str>,
    t: i64,
) -> Result<std::path::PathBuf, String> {
    let stamp = day_stamp(t);
    let iso = utc_iso(t);
    let name = format!("{}T{}{}Z", &iso[..10], &iso[11..13], &iso[14..16]);
    let dir = ctx.ledger.join(kind.dir());
    std::fs::create_dir_all(&dir).map_err(|_| format!("cannot create {}", dir.display()))?;
    let mut f = dir.join(format!("{name}.md"));
    let mut n = 1;
    while f.exists() {
        n += 1;
        f = dir.join(format!("{name}-{n}.md"));
    }
    let text = match requests {
        Some(r) => format!("# {title}\n\n{stamp}\n\n{r}\n\n{body}\n"),
        None => format!("# {title}\n\n{stamp}\n\n{body}\n"),
    };
    sys::replace(&f, &text).map_err(|_| format!("cannot write {}", f.display()))?;
    let file = f
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    sys::report_write(
        &live_log(&ctx.ledger),
        log_md(&ctx.ledger).append(
            &this_host(),
            format!(
                "- {}: {}: {title} ({}/{file})\n",
                line_stamp(t),
                kind.verb(),
                kind.dir()
            ),
            cap_bytes(),
        ),
    );
    Ok(f)
}

/// The lease: `<holder> <epoch> <session id>`. The runner exports FLEET_SHEPHERD_HOLDER=runner to
/// its pass, so the Shepherd tab tells a pass from a human's loop. The session id is the claude
/// session that holds it (`-` from outside claude): the runner writes the new pass's at launch, and
/// the pass renews it at its step 0. Only that session acts (holds).
pub fn lease(ctx: &Ctx) -> i32 {
    if let Err(e) = mkdir_ledger(ctx) {
        return die(&e);
    }
    let holder = env_set("FLEET_SHEPHERD_HOLDER").unwrap_or_else(|| "interactive".into());
    let sid = env_set("CLAUDE_CODE_SESSION_ID").unwrap_or_else(|| "-".into());
    // A lease that was not written is not advertised: the tag would show a shepherd no lease backs.
    let rc = write_lease(ctx, &holder, &sid);
    if rc != 0 {
        return rc;
    }
    tag_pane(ctx, now() + ctx.lease_min * 60, None)
}

pub fn write_lease(ctx: &Ctx, holder: &str, sid: &str) -> i32 {
    let lease = ctx.ledger.join(".lease");
    match std::fs::write(&lease, format!("{holder} {} {sid}\n", now())) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("fleet-shepherd: cannot write {}: {e}", lease.display());
            1
        }
    }
}

fn tmux(server: Option<&str>, args: &[&str]) -> std::process::Command {
    let mut c = cmd(&["tmux"]);
    if let Some(s) = server {
        c.args(["-L", s]);
    }
    c.args(args).stderr(Stdio::null());
    c
}

/// Exactly one tmux pane carries @shepherd, the one an interactive lease was taken from, and its
/// value is the epoch the lease goes stale. A pane option, because one tmux session holds many
/// agents, and a session option reads as set on every pane in it. Readers show the tag only while
/// that is in the future (.tmux.conf @shepherd_live, agent-panel), so a shepherd that stopped
/// renewing drops its tag with no cleanup. Every server in the socket dir is swept. The pane
/// argument is a pane on the pass server: the runner tags the pass it starts, so the tag is there
/// before the pass's own lease call. A lease taken outside tmux has no pane, so it only clears.
pub fn tag_pane(ctx: &Ctx, expires: i64, pane: Option<&str>) -> i32 {
    for srv in tmux_servers(&ctx.libs()) {
        let listed = sys::run(tmux(
            Some(&srv),
            &["list-panes", "-a", "-F", "#{pane_id} #{@shepherd}"],
        ));
        for line in listed.out.lines() {
            let mut f = line.trim().splitn(2, char::is_whitespace);
            let (pid, val) = (f.next().unwrap_or(""), f.next().unwrap_or("").trim());
            if !val.is_empty() {
                sys::quiet(tmux(
                    Some(&srv),
                    &["set-option", "-p", "-t", pid, "-u", "@shepherd"],
                ));
            }
        }
    }
    let val = expires.to_string();
    if let Some(p) = pane.filter(|p| !p.is_empty()) {
        sys::quiet(tmux(
            Some(&ctx.server),
            &["set-option", "-p", "-t", p, "@shepherd", &val],
        ));
        return 0;
    }
    if env_set("TMUX").is_none() {
        return 0;
    }
    // Bare tmux under $TMUX is the server this pass runs in; $TMUX_PANE names its pane.
    let mut args = vec!["set-option", "-p"];
    let me = env_set("TMUX_PANE");
    if let Some(p) = me.as_deref() {
        args.extend(["-t", p]);
    }
    args.extend(["@shepherd", &val]);
    sys::quiet(tmux(None, &args));
    0
}

/// Exit 0 when the calling session may act for the shepherd: it holds the lease, nothing live holds
/// it, or the caller is no claude session (a shell or a script is not a pass). Otherwise exit 3,
/// naming the pass that holds it. Identity is the claude session id, not the pane: a resume moves a
/// pass to another pane and keeps its id. The pass the runner just started holds it before its
/// claude registers, for a lease window, so the pass it replaced cannot act in those seconds.
pub fn holds(ctx: &Ctx) -> i32 {
    match refusal(ctx) {
        None => 0,
        Some(why) => {
            eprintln!("{why}");
            3
        }
    }
}

/// Why the calling session may not act for the shepherd ([`holds`]), `None` when it may.
pub(super) fn refusal(ctx: &Ctx) -> Option<String> {
    let me = env_set("CLAUDE_CODE_SESSION_ID")?;
    let lease = std::fs::read_to_string(ctx.ledger.join(".lease")).ok()?;
    let pass = sys::slurp(&ctx.ledger.join(".pass"));
    // A registry that cannot be listed cannot say the holder is gone: its lease stands.
    let alive =
        |id: &str| agent_core::live::rows().map_or(true, |r| agent_core::live::alive(&r, &[id]));
    let id = other_holder(&lease, &pass, &me, now() - ctx.lease_min * 60, alive)?;
    Some(format!(
        "fleet-shepherd: refused: pass {} holds the shepherd lease, not this session ({}), and only the holder acts. The pass running now is in window {} of session {} (Prefix P, its shepherd row); do nothing more here.",
        head8(id),
        head8(&me),
        ctx.window,
        ctx.session
    ))
}

/// The session whose lease (`<holder> <epoch> <session id>`) stands against `me`: another one that
/// is alive, or the last pass while its lease was taken after `stale`.
fn other_holder<'a>(
    lease: &'a str,
    pass: &str,
    me: &str,
    stale: i64,
    alive: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let f: Vec<&str> = lease.lines().next()?.split_whitespace().collect();
    let at: i64 = f.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let id = f.get(2).copied().filter(|i| !matches!(*i, "" | "-"))?;
    if id == me {
        return None;
    }
    let cur = pass
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().next());
    (alive(id) || (cur == Some(id) && at > stale)).then_some(id)
}

fn head8(s: &str) -> &str {
    s.char_indices().nth(8).map_or(s, |(i, _)| &s[..i])
}

/// Nothing to move and nothing working is the settled fleet: page that once, as the skill's
/// settled rule does, so a quiet fleet still says it is quiet. The Working figure is the Sessions
/// card's (hub_core::cards::sessions), counted in hub-core, not over the state document here. A
/// figure that cannot be read is not a quiet fleet, so it does not settle. Once settled, a pass
/// only watches for work coming back, so it reads the cached figure (a hub read is about 10s); the
/// page itself waits for a fresh one.
pub fn settle(ctx: &Ctx) -> i32 {
    let working = |fresh: bool| -> i64 {
        let mut argv = vec!["hub-figure"];
        if fresh {
            argv.push("--fresh");
        }
        argv.push("sessions_working");
        let r = sys::run(cmd(&argv));
        if r.rc != 0 {
            return 1;
        }
        r.out.trim().parse().unwrap_or(1)
    };
    let settled = ctx.ledger.join(".settled");
    if settled.exists() {
        if working(false) > 0 {
            let _ = std::fs::remove_file(&settled);
        }
        return 0;
    }
    if working(true) > 0 {
        return 0;
    }
    // lossy: a mark not written only sends the settled notice once more
    let _ = std::fs::write(&settled, "");
    // The count is the Needs you card's Only you part (hub_core::home::ONLY_YOU), counted in
    // hub-core, not filtered here. "?" when unread.
    let r = sys::run(cmd(&["hub-figure", "--fresh", "needs_only_you"]));
    let n = if r.rc == 0 { r.out } else { "?".into() };
    let log = live_log(&ctx.ledger);
    let mut c = cmd(&[
        "agent-notify",
        "-p",
        "normal",
        "-t",
        "shepherd",
        "-r",
        &format!("file:{}", log.display()),
        &format!("fleet settled: {n} need you; rundown in {}", log.display()),
    ]);
    let _ = fleet_base::status(&mut c);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_utc_in_the_log_forms() {
        // 2026-12-17 21:30:00 UTC
        let t = 1_797_543_000;
        assert_eq!(utc_iso(t)[..16].to_string(), "2026-12-17T21:30");
        assert_eq!(line_stamp(t), "21:30 UTC 12-17");
        assert_eq!(day_stamp(t), "2026-12-17 21:30 UTC");
    }

    #[test]
    fn a_log_line_lands_in_this_machines_segment_and_reads_with_the_others() {
        let s = fleet_base::test_util::Scratch::new("ledger-log");
        let ctx = crate::shepherd::cli::tests::ctx(&s.0);
        std::fs::create_dir_all(&ctx.ledger).unwrap();
        log_md(&ctx.ledger)
            .append("other-box", "- theirs", cap_bytes())
            .unwrap();
        log(&ctx, "ours").unwrap();
        let mine = std::fs::read_to_string(live_log(&ctx.ledger)).unwrap();
        assert!(
            mine.ends_with(": ours\n") && !mine.contains("theirs"),
            "{mine}"
        );
        let all = log_text(&ctx.ledger);
        assert!(
            all.contains("- theirs\n") && all.contains(": ours\n"),
            "{all}"
        );
        assert!(!ctx.ledger.join("log.md").exists());
    }

    #[test]
    fn an_answer_lands_outside_rundowns_and_leaves_the_requests_window() {
        let s = fleet_base::test_util::Scratch::new("ledger-answer");
        let ctx = crate::shepherd::cli::tests::ctx(&s.0);
        let t = 1_797_543_000;
        let rd = write_record(
            &ctx,
            Kind::Rundown,
            "fleet",
            "3 working.",
            Some("## Your requests"),
            t,
        )
        .unwrap();
        let before = crate::queue::requests::last_rundown(&ctx.ledger);
        assert!(before.is_some());
        let ans = write_record(
            &ctx,
            Kind::Answer,
            "what is agent-48 doing",
            "On it.",
            None,
            t + 60,
        )
        .unwrap();
        assert_eq!(ans, ctx.ledger.join("answers/2026-12-17T2131Z.md"));
        assert_eq!(
            std::fs::read_to_string(&ans).unwrap(),
            "# what is agent-48 doing\n\n2026-12-17 21:31 UTC\n\nOn it.\n"
        );
        assert_eq!(crate::queue::requests::last_rundown(&ctx.ledger), before);
        let in_rundowns: Vec<_> = std::fs::read_dir(ctx.ledger.join("rundowns"))
            .unwrap()
            .collect();
        assert_eq!(in_rundowns.len(), 1);
        assert!(rd.starts_with(ctx.ledger.join("rundowns")));
        let log = log_text(&ctx.ledger);
        assert!(log.contains("answer: what is agent-48 doing (answers/2026-12-17T2131Z.md)"));
        assert!(log.contains("rundown: fleet (rundowns/2026-12-17T2130Z.md)"));
    }

    #[test]
    fn head8_cuts_an_id_to_eight() {
        assert_eq!(head8("0123456789"), "01234567");
        assert_eq!(head8("abc"), "abc");
    }

    #[test]
    fn a_lease_stands_against_another_session_while_its_holder_lives_or_just_started() {
        let held = |lease: &str, pass: &str, alive: bool| {
            other_holder(lease, pass, "me", 100, |_| alive).map(String::from)
        };
        let them = Some("them".to_string());
        assert_eq!(
            held("runner 1 them\n", "", true),
            them,
            "alive, however old"
        );
        assert_eq!(held("runner 1 them\n", "", false), None);
        assert_eq!(held("runner 101 them\n", "them 1 2 %1", false), them);
        assert_eq!(held("runner 100 them\n", "them 1 2 %1", false), None);
        assert_eq!(held("runner 101 them\n", "other 1 2 %1", false), None);
        for free in ["", "runner 101 me", "hand 101 -", "hand 101"] {
            assert_eq!(held(free, "me 1 2 %1", true), None, "{free:?}");
        }
    }

    #[test]
    fn a_lease_names_its_holder_time_and_session() {
        let s = fleet_base::test_util::Scratch::new("ledger-lease");
        let ctx = crate::shepherd::cli::tests::ctx(&s.0);
        assert_eq!(
            write_lease(&ctx, "runner", "sid"),
            1,
            "no ledger to write in"
        );
        std::fs::create_dir_all(&ctx.ledger).unwrap();
        assert_eq!(write_lease(&ctx, "runner", "sid"), 0);
        let text = sys::slurp(&ctx.ledger.join(".lease"));
        let f: Vec<&str> = text.split_whitespace().collect();
        assert_eq!((f[0], f[2]), ("runner", "sid"));
        assert!(now() - f[1].parse::<i64>().unwrap() < 60);
    }
}
