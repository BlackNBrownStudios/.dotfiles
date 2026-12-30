//! The ask a spent red gets (ar-6929) and the files that keep it, once lib/spent-asks.sh. A spent cause gets one
//! ask: the one the last pass recorded (TRIAGE_SPENT_FILE), else the one it had when it left the spent set
//! (TRIAGE_HELD_FILE) while that still holds it (`held`), else one posted now when its final item named a
//! human-only action or it is a loop. The post names `--blocker fleet-bench/triage:<family>` (red_family), so
//! the reds of one family share one ask. Both files are this machine's; that a family's question was answered
//! is in the ask store every machine reads (agent-ask README, "One ask per blocker").

use super::family::{self, field};
use crate::bench::native::{self, conf};
use crate::bench::routes;
use crate::call::say;
use crate::json::Value;
use crate::shepherd::sys::slurp;
use crate::sms::read::last_line;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The reason triage drops an ask with, so a later pass knows the cancel was its own.
pub(super) const CANCEL_WHY: &str =
    "the red cleared or agents are trying it again (fleet-bench triage)";

/// What every ask step reads: the clock, the commands and the files.
pub(super) struct Set {
    pub now: i64,
    pub ask: Vec<String>,
    pub board: String,
    pub spent: PathBuf,
    pub held: PathBuf,
    pub reds: PathBuf,
    pub fix_days: i64,
    /// TRIAGE_FIX_DAYS in seconds.
    pub window: i64,
    pub model: String,
    pub hold_sec: i64,
    pub watch_state: String,
    pub routes: routes::Ctx,
}

/// The command a triage setting names, split into words. Its default is the fleet-bench entry's
/// exported line, not a crate default: the crate names no crate tool as a program (tests/lint-layers.py).
pub(super) fn cmd(key: &str) -> Result<Vec<String>, String> {
    let words = native::words(&conf::get(key));
    if words.is_empty() {
        return Err(format!("{key} is unset: the fleet-bench entry exports it"));
    }
    Ok(words)
}

impl Set {
    pub fn read() -> Result<Set, String> {
        let watches = agent_core::store::dir("watches")
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let fix_days = conf::whole("TRIAGE_FIX_DAYS")?;
        Ok(Set {
            now: native::now(),
            ask: cmd("TRIAGE_ASK_CMD")?,
            board: conf::get("KPI_BOARD"),
            spent: conf::get("TRIAGE_SPENT_FILE").into(),
            held: conf::get("TRIAGE_HELD_FILE").into(),
            reds: conf::get("TRIAGE_REDS_FILE").into(),
            fix_days,
            window: fix_days * 86400,
            model: conf::get("TRIAGE_ESCALATE_MODEL"),
            hold_sec: conf::whole("TRIAGE_ASK_HOLD_SEC")?,
            watch_state: crate::triage_files::setting(
                "TRIAGE_WATCH_STATE",
                &crate::triage_files::process_env,
            )?,
            routes: routes::Ctx::from_env(&routes::process_env, &watches)?,
        })
    }

    /// agent-ask's answer to `args` when it succeeded, its stderr dropped.
    pub fn ask_ok(&self, args: &[&str]) -> Option<String> {
        let argv: Vec<&str> = self
            .ask
            .iter()
            .map(String::as_str)
            .chain(args.iter().copied())
            .collect();
        native::command_ok(&argv)
    }

    /// `agent-ask show <id>` when it succeeded.
    pub fn show(&self, id: &str) -> Option<String> {
        self.ask_ok(&["show", id])
    }
}

/// triage_human_key: the first of `keys` (space-separated) that capabilities.md's human-only table lists, as
/// `agent-ask capability-keys` reads it; None when none does or the table cannot be read.
pub(super) fn human_key(s: &Set, keys: &str) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let known = s.ask_ok(&["capability-keys"]).filter(|k| !k.is_empty())?;
    keys.split_whitespace()
        .find(|k| known.lines().any(|l| l == *k))
        .map(str::to_string)
}

/// red_family: what one ask stands for across a cause's siblings: a firing alert's name, a watch's name and
/// the fault its manifest reads off its evidence (fleet-liveness:dream), else the cause itself.
pub(super) fn red_family(s: &Set, key: &str, cause: &str) -> String {
    if let Some(n) = family::alert_name(key) {
        return n.to_string();
    }
    match s.routes.key_watch(key) {
        Some(w) => match s.routes.watch_fault(&w) {
            f if f.is_empty() => w,
            f => format!("{w}:{f}"),
        },
        None => cause.to_string(),
    }
}

/// triage_watch_now: the first words of what the red's watch printed on its last run, one line, else
/// `(no watch output)`. A spent ask carries it so a `wait` answer rests on the watch's own output (ar-9015).
pub(super) fn watch_now(s: &Set, key: &str) -> String {
    let none = || "(no watch output)".to_string();
    let Some(w) = s.routes.key_watch(key) else {
        return none();
    };
    let Ok(f) = std::fs::File::open(Path::new(&s.watch_state).join(format!("{w}.out"))) else {
        return none();
    };
    let mut head = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(f, 700), &mut head).is_err() {
        return none();
    }
    let text = String::from_utf8_lossy(&head).replace('\u{FFFD}', "");
    let mut out = String::with_capacity(text.len());
    for ch in text.chars().map(|c| {
        if matches!(c, '\n' | '\t' | '\r') {
            ' '
        } else {
            c
        }
    }) {
        if !(ch == ' ' && out.ends_with(' ')) {
            out.push(ch);
        }
    }
    if out.trim_matches(' ').is_empty() {
        none()
    } else {
        out
    }
}

/// triage_ask_held: a returning cause's last ask still holds it off the human: pending, or cancelled by anyone
/// but triage under TRIAGE_ASK_HOLD_SEC ago, or while a queue item or an ask its reason names is still open. An
/// answered ask holds nothing: once the row its answer filed closed, a red back once more is a new question.
pub(super) fn held(s: &Set, show: &str, items: &Value) -> bool {
    match field(show, "status") {
        Some("pending") => return true,
        Some("cancelled") => {}
        _ => return false,
    }
    let why = field(show, "closed_reason").unwrap_or("");
    if why == CANCEL_WHY {
        return false;
    }
    // a cancel with no stamp gets only the hold of its reason
    if let Some(at) = field(show, "closed_at")
        .filter(|a| !a.is_empty())
        .and_then(crate::clock::epoch_of)
    {
        if s.now - at < s.hold_sec {
            return true;
        }
    }
    // A word with a hyphen (hc-1133) is a slug in `items`; a six-character one with a capital or a digit
    // (mHHGUX) is asked of agent-ask, so a plain word costs no call.
    let words = family::words(why);
    let open = |slug: &str| {
        items
            .items()
            .iter()
            .any(|i| i.str_at("slug") == slug && i.str_at("state") != "done")
    };
    if words.iter().any(|w| w.contains('-') && open(w)) {
        return true;
    }
    words.iter().filter(|w| family::ask_like(w)).any(|w| {
        s.show(w)
            .is_some_and(|a| a.lines().any(|l| l == "status: pending"))
    })
}

/// triage_ask_stands: the ask the cause's newest try that recorded one names, while it is pending or was
/// answered under TRIAGE_FIX_DAYS ago, whatever the answer; None otherwise or when agent-ask cannot show it.
/// An alert route's item exists to put the human's decision to them, so a later trip that finds it made
/// only repeats it (ar-4538).
pub(super) fn stands(s: &Set, tried: &[&Value]) -> Option<String> {
    let id = tried
        .iter()
        .rev()
        .map(|i| i.str_at("ask"))
        .find(|a| !a.is_empty())?;
    if !family::ask_id(id) {
        return None;
    }
    let show = s.show(id)?;
    match field(&show, "status") {
        Some("pending") => {}
        Some("answered") => {
            let at = field(&show, "answered_at")
                .filter(|a| !a.is_empty())
                .and_then(crate::clock::epoch_of)?;
            if at + s.window <= s.now {
                return None;
            }
        }
        _ => return None,
    }
    Some(id.to_string())
}

/// A spent cause's ask: what the post says of it.
pub(super) struct Spent<'a> {
    pub cause: &'a str,
    pub key: &'a str,
    pub slugs: &'a str,
    pub items: &'a Value,
    /// The human-only step its final item named, "" for none.
    pub capability: &'a str,
    pub last: &'a str,
    pub found: &'a str,
    /// How many closes a loop came back after, "" for no loop.
    pub closes: &'a str,
    pub route: &'a str,
}

/// triage_spent_ask: the id of the one ask a spent cause gets; "" when it gets none or the post failed, so the
/// next pass posts it. A recorded ask is kept whatever the key reads now, and one agent-ask cannot show is
/// kept, never posted twice. A post agent-ask routes instead of filing keeps the id "ask <id> stands for it"
/// names, so no pass routes it twice.
pub(super) fn spent_ask(s: &Set, a: &Spent) -> String {
    let mut id = family::recorded(&slurp(&s.spent), a.cause, 2);
    if id.is_empty() {
        id = family::recorded(&slurp(&s.held), a.cause, 1);
        if !id.is_empty() {
            if let Some(show) = s.show(&id).filter(|x| !x.is_empty()) {
                if !held(s, &show, a.items) {
                    id.clear();
                }
            }
        }
    }
    if id.is_empty() && !(a.capability.is_empty() && a.closes.is_empty()) {
        id = post(s, a);
    }
    id
}

/// A spent cause's ask: its context, options, recommendation, why and question, for the family `fam`.
fn words(s: &Set, a: &Spent, fam: &str) -> (String, String, &'static str, String, String) {
    // a red with no family of its own (its cause hash) is named by its key
    let named = a.key.split_once(": ").map_or(a.key, |(_, r)| r);
    let q = if fam == a.cause {
        format!(
            "Red \"{}\" needs",
            named.chars().take(56).collect::<String>()
        )
    } else {
        format!(
            "Reds of \"{}\" need",
            fam.chars().take(50).collect::<String>()
        )
    };
    let red = format!("Red \"{named}\" (a red is a check the fleet reads as failing, and triage in fleet-bench queues agent fix items for each)");
    let now = watch_now(s, a.key);
    let (last, days, model) = (a.last, s.fix_days, &s.model);
    if !a.closes.is_empty() {
        // A loop: every close held a while and the red came back, owner pass included, so what is left is the
        // human's call on the check itself or a cause no fix reaches.
        let found = if a.found.is_empty() {
            "nothing on its note"
        } else {
            a.found
        };
        (
            format!("{red} came back after {} closes in {days} days ({}), then after {last}, its one root-cause item on {model}. Triage queues it no more items: each close is in the queue record (fleet-bench reds), and the owner's note is below.\nWhat {last} found: {found}\nWhat the watch says now: {now}", a.closes, a.slugs),
            format!("fix=the agent row this answer files changes the check itself (its bound, window or what it counts) or the cause {last} named, and says which on the row|wait=leave it red: triage asks no more, and its items start again once its {days}-day window ages out|drop=the agent row this answer files retires the red (its watch or rule): it is not worth fixing"),
            "fix",
            "fixes keep merging and the red keeps returning, so the check or its cause is what is wrong".to_string(),
            format!("{q} a call: it came back after {} fixes and a root-cause pass. Fix the check, wait or drop?", a.closes),
        )
    } else {
        let cap = a.capability;
        let again = if crate::board_keys::owned_route(a.route) {
            "only once it clears and trips again".to_string()
        } else {
            format!("once their {days}-day window ages out")
        };
        (
            format!("{red} outlasted {}, the last, {last}, a root-cause pass on {model}, which found a step only you can take.\ncapability: {cap}\nWhat {last} found: {}\nWhat the watch says now: {now}", a.slugs, a.found),
            format!("do=you take the {cap} step {last} names; the agent row this answer files then checks the red cleared and fixes what is left|wait=leave it red: triage asks no more, and its fix items start again {again}|drop=the agent row this answer files retires the red (its watch or check): it is not worth fixing"),
            "do",
            format!("{last} found the cause, and only you can take its step ({cap})"),
            format!("{q} a step only you can take ({cap}): do it, wait or drop?"),
        )
    }
}

/// The post of a spent cause's ask, its id or "" (said) when it failed.
fn post(s: &Set, a: &Spent) -> String {
    let fam = red_family(s, a.key, a.cause);
    let (context, options, recommend, why, question) = words(s, a, &fam);
    let blocker = format!("fleet-bench/triage:{fam}");
    let Some((prog, pre)) = s.ask.split_first() else {
        return String::new();
    };
    // No session owns it: a triage run by hand from a session would otherwise tie it to that session.
    let out = crate::output(
        Command::new(prog)
            .args(pre)
            .args([
                "post",
                "--file-answer",
                "--project",
                &s.board,
                "--blocker",
                &blocker,
            ])
            .args([
                "--context",
                &context,
                "--options",
                &options,
                "--recommend",
                recommend,
                "--why",
                &why,
                &question,
            ])
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let (out, err) = match out {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (String::new(), e.to_string()),
    };
    posted(a.key, &out, &err)
}

/// The ask id agent-ask printed, or the one its refusal says stands for it; "" (said) when neither.
fn posted(key: &str, out: &str, err: &str) -> String {
    let id = last_line(out);
    if family::ask_id(id) {
        return id.to_string();
    }
    if let Some(id) = err.lines().find_map(stands_for) {
        return id.to_string();
    }
    say(
        super::WRITER,
        &format!(
            "triage: could not ask about the spent red {key}: {}",
            last_line(err)
        ),
    );
    String::new()
}

/// The id in a line's last `[Aa]sk <id> stands for it`.
fn stands_for(l: &str) -> Option<&str> {
    let mut best = None;
    let mut from = 0;
    while let Some(at) = l[from..].find("sk ").map(|a| a + from) {
        from = at + 1;
        if !l[..at].ends_with(['A', 'a']) {
            continue;
        }
        let rest = &l[at + 3..];
        let n = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        if n > 0 && rest[n..].starts_with(" stands for it") {
            best = Some(&rest[..n]);
        }
    }
    best
}

/// Writes `text` to `path` through a temp file beside it.
fn put(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = PathBuf::from(format!("{}.{}", path.display(), std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

fn parent_made(p: &Path) -> bool {
    p.parent()
        .is_none_or(|d| std::fs::create_dir_all(d).is_ok())
}

/// triage_spent_write: the causes red now whose tries and escalation are spent (`cause TAB key TAB ask`
/// lines), one a cause, as TRIAGE_SPENT_FILE, every key of a cause in `routed` beside it (ar-10761); the ask
/// of a cause that left is dropped while it is still pending, so Needs you never holds a red that needs
/// nobody; TRIAGE_REDS_FILE is each routed row's key and priority (ar-11103). A failed write leaves no temp file.
pub(super) fn spent_write(s: &Set, spent: &str, routed: &str) {
    if !parent_made(&s.spent) {
        return;
    }
    let left = family::left(spent, &slurp(&s.spent));
    let mut done: Vec<&str> = Vec::new();
    for (_, id, kept) in &left {
        if id.is_empty() || *kept || done.contains(&id.as_str()) {
            continue;
        }
        done.push(id);
        if !s
            .show(id)
            .is_some_and(|a| a.lines().any(|l| l.starts_with("status: pending")))
        {
            continue;
        }
        if s.ask_ok(&["drop", id, CANCEL_WHY]).is_none() {
            say(
                super::WRITER,
                &format!("triage: could not drop the ask {id} of a red that left"),
            );
        }
    }
    held_write(s, spent, &left);
    if put(&s.spent, &family::spent_text(spent, routed))
        .and_then(|()| put(&s.reds, &family::reds_text(routed)))
        .is_err()
    {
        say(
            super::WRITER,
            &format!(
                "triage: could not write {} or {}",
                s.spent.display(),
                s.reds.display()
            ),
        );
    }
}

/// triage_held_write: TRIAGE_HELD_FILE keeps the ask of each cause that left the spent set, stamped now, for
/// spent_ask to take again when the cause returns; a cause spent again drops its line, and one older than
/// TRIAGE_FIX_DAYS goes.
fn held_write(s: &Set, spent: &str, left: &[(String, String, bool)]) {
    if !parent_made(&s.held) {
        return;
    }
    let text = family::held_text(spent, left, &slurp(&s.held), s.now, s.now - s.window);
    if put(&s.held, &text).is_err() {
        say(
            super::WRITER,
            &format!("triage: could not write {}", s.held.display()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routed_post_keeps_the_ask_it_stands_for() {
        assert_eq!(
            stands_for("agent-ask: Ask Ab12 stands for it; ask Cd34 stands for it."),
            Some("Cd34")
        );
        assert_eq!(stands_for("mask Ab12 stands for it"), Some("Ab12"));
        assert_eq!(stands_for("ask  stands for it"), None);
    }
}
