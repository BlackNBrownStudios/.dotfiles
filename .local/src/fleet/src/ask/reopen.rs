//! Getting back to an ask's session: `target` (where the live asking session runs, for a board
//! that jumps to it), `reopen-on-answer` (a closing session has the answer reopen it), and `reopen`
//! (that resume: the ended conversation starts again with the answer, on a queue item that records
//! the work). fleet-dispatch opens the session (`Resume` here builds its `fleet-dispatch start`); the session readers are session.rs's,
//! and agent-core's `is_linked_checkout` says whether the directory is a linked worktree.

use super::deliver::{answer_row, answer_said, live_row};
use super::due::{project_codes, row_named};
use super::named::board_of_row;
use super::route::{add_reopen, reopen_sessions};
use super::sys::{self, Env};
use super::{session, EX_BAD_CALL, EX_MISSING};
use crate::child::{self, Opt};
use crate::store::set;
use agent_core::asks::Ask;
use agent_core::tmux;
use std::path::Path;

/// The last line a failed child printed, stderr first: the one that says why.
fn last_line(r: &child::Ran) -> String {
    let all = format!("{}\n{}", r.out, r.err);
    all.lines()
        .rev()
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

/// The session to resume and where.
struct Resume<'a> {
    project: &'a str,
    /// The tmux server, session and window it opens in.
    server: &'a str,
    session: &'a str,
    window: &'a str,
    cwd: &'a str,
    sid: &'a str,
    /// What it is told first; empty for nothing.
    prompt: &'a str,
    /// The queue item the run is on; empty re-attaches the session's live one.
    item: &'a str,
    /// Who asked, as the item records it (`START_ORIGIN`), so a run an agent started never reads as
    /// the human's own resume. Read only with an item.
    origin: &'a str,
}

impl Resume<'_> {
    fn words(&self) -> Vec<&str> {
        let mut w = vec![
            crate::dispatch_constants::TOOL,
            "start",
            "--project",
            self.project,
        ];
        w.extend(["--server", self.server, "--session", self.session]);
        w.extend(["--window", self.window, "--cwd", self.cwd]);
        w.extend(["--resume", self.sid]);
        for (flag, v) in [("--prompt", self.prompt), ("--item", self.item)] {
            if !v.is_empty() {
                w.extend([flag, v]);
            }
        }
        w
    }

    /// Open it. Err is the start's last line, the one that says why.
    fn start(&self) -> Result<(), String> {
        let origin = [("START_ORIGIN", self.origin)];
        let o = Opt {
            capture_err: true,
            env: if self.item.is_empty() { &[] } else { &origin },
            ..Opt::default()
        };
        let r = child::run(&self.words(), &o);
        if r.ok() {
            Ok(())
        } else {
            Err(last_line(&r))
        }
    }
}

/// `target [--reopen] <id>`: the live asking session's `<server>/<session>:<window>`, for a board
/// that jumps to it (the questions panel's g). When there is none it fails and says why; --reopen
/// starts an ended session again (reopen_session) and prints where it now runs.
pub fn target(env: &Env, words: &[String]) -> (String, i32) {
    let reopen = words.first().is_some_and(|w| w == "--reopen");
    let id = words.get(usize::from(reopen)).map_or("", String::as_str);
    if id.is_empty() {
        eprintln!("usage: agent-ask target [--reopen] <id>");
        return (String::new(), EX_BAD_CALL);
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), EX_MISSING);
    };
    let ask = env.ask(&f);
    let sid = ask.get("claude_session");
    if sid.is_empty() {
        eprintln!("no session is waiting on this ask; answer it here");
        return (String::new(), EX_MISSING);
    }
    let Ok(row) = live_row(sid) else {
        eprintln!(
            "agent-panel could not be read, so session {sid} is unseen, not ended; try again"
        );
        return (String::new(), EX_MISSING);
    };
    let Some(row) = row else {
        if !session::resumable(sid) {
            eprintln!("no Claude conversation {sid} to reopen; answer it here");
            return (String::new(), EX_MISSING);
        }
        if !reopen {
            eprintln!("session ended; target --reopen starts it again (claude --resume {sid})");
            return (String::new(), EX_MISSING);
        }
        // A running process outside tmux has no pane to go to, and a second resume would fork it.
        if let Some((why, _)) = held(sid) {
            eprintln!("{why}");
            return (String::new(), EX_MISSING);
        }
        return match reopen_session(&ask, sid, "", "") {
            Ok(to) => (format!("{to}\n"), 0),
            Err(why) => {
                eprintln!("{why}");
                (String::new(), EX_MISSING)
            }
        };
    };
    let to = row.row.at("target").text();
    // A worker's session is live there: no pane here to jump to, and a reopen here would fork it.
    if !row.host().is_empty() {
        eprintln!("session runs on {} at {to}; go to it there", row.host());
        return (String::new(), EX_MISSING);
    }
    (format!("{to}\n"), 0)
}

/// The directory `sid` started in, put back by `wt revive` when it is gone or is a linked worktree
/// (its git dir is not the common dir): that puts the first back and refuses the second when wt new
/// re-cut the slot for another session (it is on another branch than the conversation last ran on).
fn session_dir(sid: &str) -> Result<String, String> {
    let cwd = session::cwd(sid);
    if cwd.is_empty() {
        return Err(format!(
            "session {sid} records no directory; resume with claude --resume {sid}"
        ));
    }
    if !Path::new(&cwd).is_dir() || agent_core::forge::remote::is_linked_checkout(&cwd) {
        let branch = session::branch(sid);
        let o = Opt {
            capture_err: true,
            ..Opt::default()
        };
        let r = child::run(&["wt", "revive", &cwd, "--branch", &branch], &o);
        if !r.ok() {
            let why = last_line(&r);
            return Err(format!(
                "could not put back {cwd}: {why}; resume with claude --resume {sid}"
            ));
        }
    }
    Ok(cwd)
}

/// The world and world session `cwd` routes to (`tmux-world route`); `here` is the caller's own
/// world, the server this runs on.
fn world_of(cwd: &str) -> Option<(String, String)> {
    let r = child::run(&["tmux-world", "route", cwd], &Opt::default());
    let line = r.out.lines().next().unwrap_or("");
    let (world, sess) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let world = match world {
        "here" => tmux::current_server().unwrap_or_default(),
        w => w.to_string(),
    };
    let sess = sess.trim().to_string();
    (!world.is_empty() && !sess.is_empty()).then_some((world, sess))
}

/// Start the ended conversation `sid` again, with `prompt` as its first message when one is given,
/// working queue item `item` when one is given (answer_item): its jump target, or why it did not
/// start. fleet-dispatch start --resume is the one path that opens sessions (restore uses it too);
/// this picks only where: the directory the conversation started in, which `claude --resume` needs,
/// and the world and session it routes to, as window ask-<id>. An answer's reopen (a prompt) is
/// agent work, so one routed off the agents world (a main checkout's, hub: ar-6754) gets its own
/// session there, <session>-ask-<id>. A live world session gains the window, else one starts.
pub(crate) fn reopen_session(
    ask: &Ask,
    sid: &str,
    prompt: &str,
    item: &str,
) -> Result<String, String> {
    let cwd = session_dir(sid)?;
    let Some((mut world, mut sess)) = world_of(&cwd) else {
        return Err(format!(
            "no world to reopen {cwd} in; resume with claude --resume {sid}"
        ));
    };
    let win = slot(ask, sid);
    if !prompt.is_empty() {
        let agents = child::run(&["tmux-world", "agents"], &Opt::default()).out;
        let agents = agents.trim();
        if !agents.is_empty() && agents != world {
            world = agents.to_string();
            sess = format!("{sess}-{win}");
        }
    }
    // The item's origin is the ask, so the start records agent work, not the human's own resume.
    let to = Resume {
        project: ask.get("project"),
        server: &world,
        session: &sess,
        window: &win,
        cwd: &cwd,
        sid,
        prompt,
        item,
        origin: "ask",
    };
    to.start()
        .map_err(|why| format!("could not reopen: {why}"))?;
    Ok(tmux::qualify(&world, &sess, &win))
}

/// `ask-<id>`, the window a reopened session gets and the slug of its item. A session a shared
/// blocker attached adds its first 6 characters: several can reopen in one world session.
fn slot(ask: &Ask, sid: &str) -> String {
    let mut win = format!("ask-{}", ask.get("id"));
    if sid != ask.get("claude_session") {
        win.push_str(&format!("-{}", sid.chars().take(6).collect::<String>()));
    }
    win
}

/// `reopen-on-answer <id>`: a session closing over its own pending ask has the answer reopen it, so
/// the answer carries on without the window; the teardown (wind-down fire) and fleet-shepherd's
/// close run it for each of the closing session's pending asks. Refuses an ask that is not pending or
/// has no session. An ask that already resumes some other way is left as it is and succeeds:
/// ask-resume runs any resume headless on the answer, so it carries on without the window too. A
/// `reopen:` line that could not be written fails it, so a closer (fleet-shepherd's close) does not
/// end a session the answer cannot reopen.
pub fn reopen_on_answer(env: &Env, words: &[String]) -> i32 {
    let id = words.first().map_or("", String::as_str);
    if id.is_empty() {
        eprintln!("usage: agent-ask reopen-on-answer <id>");
        return EX_BAD_CALL;
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return EX_MISSING;
    };
    let ask = env.ask(&f);
    let status = ask.get("status");
    if status != "pending" {
        eprintln!("agent-ask: {id} is {status}, not pending");
        return EX_MISSING;
    }
    let (r, reopen) = (ask.get("resume"), env.ctx.s("REOPEN_RESUME"));
    if !r.is_empty() && r != reopen {
        eprintln!("{id} already resumes with: {r}; the answer runs that, not this session");
        return 0;
    }
    let asker = ask.get("claude_session");
    if asker.is_empty() {
        eprintln!("agent-ask: {id} names no session to reopen");
        return EX_MISSING;
    }
    // The closing session is the caller; one not on the ask (a hand run) means the asker.
    let me = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    let sid = if env.sessions(&ask).contains(&me) {
        me.as_str()
    } else {
        asker
    };
    if let Err(e) = set::locked(&f, false, || add_reopen(env, &f, &[sid])) {
        eprintln!("agent-ask: add-reopen: {e}");
        return EX_MISSING;
    }
    if r != reopen || sid != asker {
        eprintln!("{id} reopens its session on the answer");
    }
    0
}

/// The queue item a reopened session carries the answer out under (answer_item).
enum Item {
    /// One this ask filed is queued: the queue starts it.
    Queued(String),
    /// One is active: this ask's (Some), or another live item records the session (None), which
    /// fleet-dispatch start --resume re-attaches.
    Active(Option<String>),
    /// agent-queue filed none.
    Failed,
}

/// Field `key` of queue item `slug` (`show --json`), empty when it has none.
fn item_field(env: &Env, slug: &str, key: &str) -> String {
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let r = child::run(&sys::with(q, &["show", slug, "--json"]), &Opt::quiet());
    fleet_base::json::parse(&r.out)
        .and_then(|v| v.at(key).as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The board row the answer's item takes, as `<board>:<id>`: a returned asking item's (`row:`, else its
/// `from: board:`), or the task itself when it is a row id with no item. None for an asker still active
/// (it works the row, so the owner check already sees it), one that closed ok (its row is closed), one
/// with no row, and an ask with no task.
fn asker_row(env: &Env, ask: &Ask) -> Option<String> {
    let task = ask.get("task");
    if task.is_empty() {
        return None;
    }
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let r = child::run(&sys::with(q, &["show", task, "--json"]), &Opt::quiet());
    let Some(v) = fleet_base::json::parse(&r.out).filter(|_| r.ok()) else {
        let is_row = row_named(&project_codes(), task).as_deref() == Some(task);
        return is_row.then(|| format!("{}:{task}", board_of_row(ask, task)));
    };
    let f = |k: &str| v.at(k).as_str().unwrap_or_default().to_string();
    if f("state") != "done" || f("status") == "ok" {
        return None;
    }
    let row = match f("row") {
        r if !r.is_empty() => r,
        _ => f("from").strip_prefix("board:")?.to_string(),
    };
    row.contains(':').then_some(row)
}

/// The filed item takes its asker's row (`agent-queue link --free`, as agent-land does for a Task: line),
/// so the queue's owner check sees that row worked while the answer is carried out. Unlinked, a fill
/// promoted the row as a second item beside it: ar-10968 next to ask-kd2j9y tripped queue-held
/// (ar-12478). A row another active item works is left alone, and the item gets its own story row.
fn link_row(env: &Env, ask: &Ask, slug: &str) {
    let Some(row) = asker_row(env, ask) else {
        return;
    };
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let r = child::run(
        &sys::with(q, &["link", slug, row.as_str(), "--free"]),
        &Opt::quiet(),
    );
    if !r.ok() {
        eprintln!(
            "{}: {slug} is not linked to row {row} ({}): agent-queue link {slug} {row} --free",
            ask.get("id"),
            last_line(&r)
        );
    }
}

/// The queue item session `sid` carries the answer out under: a running item from ask:<id> with
/// origin ask and its asker's row (link_row), else its own story row (agent-queue file_story), its
/// task the decision, claimed by the session. One this ask already filed (a re-answer's second
/// reopen) is reused, or, when queued, left to the queue. The item is the record of the work the answer decides: the session lands it, or
/// closes it ok when the answer needs no change, and one that ends with it still running is settled
/// failed by reap, whose settle_row un-starts the row for a fresh session. Why (ar-4670): KERild
/// (judge: split) reopened its shepherd session with no item, the session closed without building
/// the split, and nothing recorded it.
fn answer_item(env: &Env, ask: &Ask, sid: &str) -> Item {
    let id = ask.get("id");
    let slug = slot(ask, sid);
    match item_field(env, &slug, "state").as_str() {
        "queued" => return Item::Queued(slug),
        "running" | "review" => return Item::Active(Some(slug)),
        _ => {}
    }
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    if child::run(
        &sys::with(q, &["mine", "--sid", sid, "--newest"]),
        &Opt::silent(),
    )
    .ok()
    {
        return Item::Active(None);
    }
    match file_item(env, ask, &slug) {
        Some(slug) => {
            link_row(env, ask, &slug);
            claim_item(env, id, &slug, sid);
            Item::Active(Some(slug))
        }
        None => Item::Failed,
    }
}

/// File the running item `slug` for the answer to `ask`: the slug agent-queue gave it.
fn file_item(env: &Env, ask: &Ask, slug: &str) -> Option<String> {
    let id = ask.get("id");
    let mut said = ask.get("answer").to_string();
    match ask.get("answered_by") {
        "" | "human" => {}
        by => said.push_str(&format!(" (answered by {by}, not the human)")),
    }
    let from = format!("ask:{id}");
    let title = format!("chore(asks): carry out the answer to ask {id}");
    let body = format!(
        "Carry out the answer to ask {id}: {}. Build, validate and land what it needs under this item (agent-land --item). When it needs no change, close it with agent-queue move $AGENT_QUEUE_ITEM done --status ok --why \"<why it needs no change>\". The whole ask: agent-ask card {id}.",
        ask.decision_line(&said)
    );
    let more = [
        "add",
        "--running",
        "--repeat",
        "--project",
        ask.get("project"),
        "--from",
        &from,
    ];
    let mut w = sys::with(env.ctx.s("AGENT_ASK_QUEUE_CMD"), &more);
    w.extend(["--slug", slug, "--title", &title, &body]);
    // The caller's session, item and pane are not the reopened session's (ask-resume's add does the same).
    let bare = [
        ("CLAUDE_CODE_SESSION_ID", ""),
        ("AGENT_QUEUE_ITEM", ""),
        ("TMUX", ""),
    ];
    let r = child::run(
        &w,
        &Opt {
            env: &bare,
            ..Opt::default()
        },
    );
    r.out.lines().find_map(|l| {
        let rest = l.strip_prefix("running ")?;
        let (slug, tail) = rest.split_once(' ')?;
        tail.starts_with("-> ").then(|| slug.to_string())
    })
}

/// Give the filed item its origin, and claim it for `sid` now, so it is never a running one with
/// no session before the start records it.
fn claim_item(env: &Env, id: &str, slug: &str, sid: &str) {
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let o = Opt {
        mute: true,
        ..Opt::default()
    };
    if !child::run(&sys::with(q, &["set", slug, "origin=ask"]), &o).ok() {
        eprintln!("{id}: {slug} has no origin: agent-queue set {slug} origin=ask");
    }
    if !child::run(&sys::with(q, &["claim", slug, "--sid", sid]), &o).ok() {
        eprintln!("{id}: {slug} records no session: agent-queue claim {slug} --sid {sid}");
    }
}

/// The sessions the queue items holding ask `id` record: Err when one records none (a board row, a
/// next phase), the asker's continuation, which the queue restarts. One that records sessions (a
/// run that stopped on the ask, queued on it by fleet-dispatch queue_on_ask) covers only those.
fn covered(env: &Env, id: &str) -> Result<Vec<String>, ()> {
    let mut covered = Vec::new();
    for (slug, _, _) in env.queue().holds.iter().filter(|(_, a, _)| a == id) {
        let hs = item_field(env, slug, "sessions");
        if hs.is_empty() {
            return Err(());
        }
        covered.extend(hs.split_whitespace().map(str::to_string));
    }
    Ok(covered)
}

/// `reopen <id>`: the reopen-on-answer resume. A live session already had the answer typed in
/// (deliver_to_session), and a queue item tagged with the ask is restarted by the queue, so both are
/// left alone; otherwise each ended conversation starts again with the answer as its first message,
/// on the queue item answer_item gives it, and its target is printed. One whose reopen fails puts
/// that item in the queue, which starts a fresh session on it; one with no item gets the board row
/// an answer nobody acts on gets, one row naming every conversation left to resume.
pub fn reopen(env: &Env, words: &[String]) -> (String, i32) {
    let id = words.first().map_or("", String::as_str);
    if id.is_empty() {
        eprintln!("usage: agent-ask reopen <id>");
        return (String::new(), EX_BAD_CALL);
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), EX_MISSING);
    };
    let ask = env.ask(&f);
    if ask.get("status") != "answered" {
        eprintln!("agent-ask: {id} is not answered");
        return (String::new(), EX_MISSING);
    }
    let Ok(covered) = covered(env, id) else {
        eprintln!("{id}: a queue item holds it; the queue restarts that");
        return (String::new(), 0);
    };
    let (mut out, mut failed, mut unseen) = (String::new(), Vec::new(), Vec::new());
    for sid in reopen_sessions(&ask) {
        if covered.contains(&sid) {
            eprintln!("{id}: session {sid}'s queue item holds it; the queue restarts that");
            continue;
        }
        match reopen_one(env, &ask, &sid) {
            Ok(Some(to)) => out.push_str(&format!("{to}\n")),
            Ok(None) => {}
            Err(Missed::Ended) => failed.push(sid),
            Err(Missed::Unseen) => unseen.push(sid),
        }
    }
    if failed.is_empty() && unseen.is_empty() {
        return (out, 0);
    }
    // The resume that ran this is spent, so an unseen session's answer is carried by the row too.
    let mut why = Vec::new();
    if !failed.is_empty() {
        let word = match failed.len() {
            1 => "its session ended".to_string(),
            n => format!("{n} of its sessions ended"),
        };
        let resumes: Vec<String> = failed
            .iter()
            .map(|s| format!("claude --resume {s}"))
            .collect();
        why.push(format!("{word} and did not reopen: {}", resumes.join(", ")));
    }
    if !unseen.is_empty() {
        why.push(format!("the live sessions could not be read, so {} went unseen and did not reopen: agent-ask reopen {id} once it reads", unseen.join(" ")));
    }
    let note = why.join("; ");
    if let Err(why) = answer_row(&ask, ask.get("answer"), ask.get("answered_by"), &note) {
        eprintln!("{why}");
    }
    (out, EX_MISSING)
}

/// Why `reopen_one` left a session to the answer's board row.
enum Missed {
    /// It ended and is left to resume by hand.
    Ended,
    /// The panel (live_row) or the session registry (session::alive) could not be read, so it is
    /// not reopened as a second copy.
    Unseen,
}

/// Why session `sid`, with no pane, is not resumed: a process still holds it, or the session
/// registry could not be read, so it is unseen, not ended. None when it can be.
fn held(sid: &str) -> Option<(String, Missed)> {
    match session::alive(sid) {
        Ok(false) => None,
        Ok(true) => Some((
            format!("session {sid} still runs outside tmux; nothing to go to"),
            Missed::Ended,
        )),
        Err(e) => Some((
            format!("session {sid} is unseen (the running sessions could not be read: {e}), so not reopened as a second copy"),
            Missed::Unseen,
        )),
    }
}

/// Reopen session `sid` on the answer: its target when it started, None when nothing was left to
/// start (live, or the queue has it), Err when it is left to the board row.
fn reopen_one(env: &Env, ask: &Ask, sid: &str) -> Result<Option<String>, Missed> {
    let id = ask.get("id");
    match live_row(sid) {
        Err(_) => {
            eprintln!("{id}: session {sid} is unseen (agent-panel list failed), so not reopened as a second copy");
            return Err(Missed::Unseen);
        }
        Ok(Some(_)) => {
            eprintln!("{id}: session {sid} is live; the answer went to it");
            return Ok(None);
        }
        Ok(None) => {}
    }
    if !session::resumable(sid) {
        return Err(Missed::Ended);
    }
    // A process still holding it outside tmux cannot be reopened, and an item queued for it would
    // start a second worker.
    if let Some((why, missed)) = held(sid) {
        eprintln!("{id}: {why}");
        return Err(missed);
    }
    let item = match answer_item(env, ask, sid) {
        Item::Queued(item) => {
            eprintln!("{id}: its queue item {item} is queued; the queue starts it");
            return Ok(None);
        }
        Item::Failed => {
            eprintln!("{id}: agent-queue filed no item for session {sid}'s answer");
            return Err(Missed::Ended);
        }
        Item::Active(item) => item.unwrap_or_default(),
    };
    let said = answer_said(ask, ask.get("answer"), ask.get("answered_by"));
    let mut prompt = format!("Answer to ask {id}: {said}");
    if !item.is_empty() {
        prompt.push_str(&format!(". Queue item {item} holds the work this answer decides: land what it needs under it, or close it with agent-queue move {item} done --status ok --why \"<why it needs no change>\" when it needs no change"));
    }
    match reopen_session(ask, sid, &prompt, &item) {
        Ok(to) => return Ok(Some(to)),
        Err(why) => eprintln!("{why}"),
    }
    if item.is_empty() {
        return Err(Missed::Ended);
    }
    queue_for_fresh(env, id, sid, &item)
}

/// A session that did not reopen: its item queued again, classed `blocked`, for a fresh session to take.
fn queue_for_fresh(env: &Env, id: &str, sid: &str, item: &str) -> Result<Option<String>, Missed> {
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let o = Opt {
        mute: true,
        ..Opt::default()
    };
    if child::run(
        &sys::with(q, &["move", item, "queued", "--cause", "blocked"]),
        &o,
    )
    .ok()
    {
        eprintln!("{id}: session {sid} did not reopen; its queue item {item} is queued for a fresh session");
        return Ok(None);
    }
    eprintln!("{id}: session {sid} did not reopen, and its queue item {item} could not be queued: agent-queue move {item} queued");
    Err(Missed::Ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_asker_gets_the_bare_slot_and_an_attached_session_its_own() {
        let a = Ask::parse("id: A1\nclaude_session: s1234567\nclaude_session: t9876543\n");
        assert_eq!(slot(&a, "s1234567"), "ask-A1");
        assert_eq!(slot(&a, "t9876543"), "ask-A1-t98765");
    }

    /// ar-12478: ask-kd2j9y carried ask KD2j9Y's answer with no row:, so the owner check saw row ar-10968
    /// free and a fill promoted it as a second item beside it, which tripped queue-held.
    #[test]
    fn the_answers_item_takes_its_askers_row_and_a_closed_or_rowless_asker_gives_none() {
        use fleet_base::test_util::{logging_stub, stub_last_call, Scratch};
        let last = |task: &str, shown: &str| {
            let s = Scratch::new("askrow");
            let queue = logging_stub(&s.0, 0, shown);
            let env = Env::for_test(s.0.join("asks"), &[("AGENT_ASK_QUEUE_CMD", &queue)]);
            link_row(
                &env,
                &Ask::parse(&format!("id: A1\ntask: {task}\n")),
                "ask-A1",
            );
            stub_last_call(&s.0)
        };
        let returned = r#"{"state":"done","status":"cancelled","from":"board:demo:ar-77"}"#;
        assert_eq!(last("ar-77", returned), "link ask-A1 demo:ar-77 --free");
        let moved =
            r#"{"state":"done","status":"failed","row":"demo:ar-78","from":"board:demo:ar-77"}"#;
        assert_eq!(last("ar-77", moved), "link ask-A1 demo:ar-78 --free");
        // NEGATIVE CONTROLS: an asker still active works the row itself, one that closed ok has a closed
        // row, one came from no board row, an ask with no task item links nothing
        let review = r#"{"state":"review","row":"demo:ar-78"}"#;
        assert_eq!(last("ar-77", review), "show ar-77 --json");
        let ok = r#"{"state":"done","status":"ok","from":"board:demo:ar-77"}"#;
        assert_eq!(last("ar-77", ok), "show ar-77 --json");
        assert_eq!(
            last("ar-77", r#"{"state":"running","from":"hand"}"#),
            "show ar-77 --json"
        );
        assert_eq!(last("", returned), "");
    }

    #[test]
    fn a_failed_child_says_why_on_its_last_line_stderr_first() {
        let r = |out: &str, err: &str| child::Ran {
            code: 1,
            out: out.into(),
            err: err.into(),
        };
        assert_eq!(last_line(&r("one\ntwo\n", "")), "two");
        assert_eq!(last_line(&r("out\n", "first\nwhy\n\n")), "why");
        assert_eq!(last_line(&r("", "")), "");
    }

    #[test]
    fn a_live_session_is_gone_to_here_and_named_on_its_own_machine() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("reopen-target");
        write(
            &s.0.join("asks/demo/A1.md"),
            "id: A1\nproject: demo\nstatus: pending\nclaude_session: s1234567\n",
        );
        let env = Env::for_test(s.0.join("asks"), &[]);
        let at = |host: &str| {
            let sh = Script::new();
            sh.ok(
                "agent-panel list --json",
                &format!(r#"{{"session_id":"s1234567","target":"lab:3","host":"{host}"}}"#),
            );
            target(&env, &["A1".to_string()])
        };
        assert_eq!(at(""), ("lab:3\n".to_string(), 0));
        assert_eq!(at("razer"), (String::new(), EX_MISSING));
    }

    #[test]
    fn an_answer_the_queue_holds_is_left_to_the_queue() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("reopen-held");
        write(
            &s.0.join("asks/demo/A1.md"),
            "id: A1\nproject: demo\nstatus: answered\nanswer: go\nclaude_session: s1234567\n",
        );
        let env = Env::for_test(s.0.join("asks"), &[("AGENT_ASK_QUEUE_CMD", "aq")]);
        let sh = Script::new();
        sh.ok("aq ask-holds", "it\tA1\tgo\n");
        sh.ok("aq show it", "{}");
        assert_eq!(reopen(&env, &["A1".to_string()]), (String::new(), 0));
        assert_eq!(sh.count("agent-panel"), 0);
    }

    #[test]
    fn a_resume_names_a_prompt_and_an_item_only_when_there_is_one() {
        let bare = Resume {
            project: "demo",
            server: "lab",
            session: "demo",
            window: "ask-1",
            cwd: "/w",
            sid: "sid-8",
            prompt: "",
            item: "",
            origin: "ask",
        };
        let words = "fleet-dispatch start --project demo --server lab --session demo --window ask-1 --cwd /w --resume sid-8";
        assert_eq!(bare.words().join(" "), words);
        let full = Resume {
            prompt: "go on",
            item: "ask-1",
            ..bare
        };
        assert_eq!(full.words()[14..], ["--prompt", "go on", "--item", "ask-1"]);
    }
}
