//! Where a judged ask goes with no human decision: refused (a credential we hold, an action with no
//! human-only capability key), routed to the human's sheet as an action (a row),
//! answered by a standing order, or joined to an older ask that asks the same.

use super::judge::{ask_text, joinable};
use super::sys::{self, fm_set, Env};
use super::{delay, floor, learn, session};
use crate::child::{self, Opt};
use crate::store::set;
use agent_core::asks::Ask;
use std::io::Write;
use std::path::Path;

/// `grep -iwF needle`: `needle` is in `text` between two non-word characters or its ends, in any
/// case.
pub fn has_word(text: &str, needle: &str) -> bool {
    let (t, n) = (text.to_lowercase(), needle.to_lowercase());
    if n.is_empty() {
        return false;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    t.match_indices(&n).any(|(i, m)| {
        let before = t[..i].chars().next_back().is_none_or(|c| !word(c));
        let after = t[i + m.len()..].chars().next().is_none_or(|c| !word(c));
        before && after
    })
}

/// The `(service word, admin path)` rows of the credentials doc's first table: the Service cell's
/// first word (backticks off, up to a space, `:` or `(`) and the Admin cell, 200 characters at most.
pub fn services(doc: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in doc.lines() {
        if line.starts_with("## ") {
            break;
        }
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.split('|').collect();
        let cell = |i: usize| cells.get(i).copied().unwrap_or("");
        let head = cell(1);
        let is_header = head.trim_start_matches([' ', '-']).trim_end_matches(' ') == "Service";
        let rule = !head.is_empty() && head.chars().all(|c| c == '-' || c == ' ');
        if is_header || rule {
            continue;
        }
        let svc = head.replace('`', "");
        let svc = svc.trim_start_matches(' ');
        let first = svc.split([' ', ':', '(']).next().unwrap_or("");
        let admin: String = cell(2)
            .replace('`', "")
            .trim_matches(' ')
            .chars()
            .take(200)
            .collect();
        out.push((first.to_string(), admin));
    }
    out
}

/// When `text` names a credential we hold, what to do instead, and exit 0. A service we run is a
/// row of home-config's credentials table, and the mint is its Admin path cell. An rbw item is named
/// whole, and only a specific name (one with a `-`, `.`, `/`, `_` or digit) counts, so a bare vendor
/// word never stands for one. rbw is asked whether it is unlocked first, so post never opens an
/// unlock prompt. 1 when both checks looked and found none, 2 when one could not look (the doc
/// unreadable, the vault locked or absent, or `rbw list` failed): an unseen credential is neither held
/// nor free, so a caller that routes it to the human acts on 1 alone.
pub fn held_credential(env: &Env, text: &str, note: bool) -> (i32, String) {
    let doc = env.ctx.s("AGENT_ASK_CREDENTIALS_DOC");
    let read = std::fs::read_to_string(doc);
    let unseen = i32::from(read.is_err());
    if let Ok(doc_text) = &read {
        for (svc, admin) in services(doc_text) {
            if !svc.is_empty() && has_word(text, &svc) {
                return (
                    0,
                    format!("a credential for {svc}, a service we run: mint a scoped one through its admin path ({admin}), see home-config docs/credentials.md"),
                );
            }
        }
    } else if note {
        eprintln!("agent-ask post: {doc} unreadable; no service we run is checked, and a credential ask is not routed to a row (HOME_CONFIG)");
    }
    const GIVE_UP: &str = "5"; // mechanism: rbw must answer fast; post never waits on a vault
    let rbw = env.ctx.s("AGENT_ASK_RBW_CMD");
    let mut unlocked = vec!["timeout", GIVE_UP];
    unlocked.extend(sys::with(rbw, &["unlocked"]));
    if !child::run(&unlocked, &Opt::quiet()).ok() {
        return (2, String::new());
    }
    let mut list = vec!["timeout", GIVE_UP];
    list.extend(sys::with(rbw, &["list"]));
    let listed = child::run(&list, &Opt::quiet());
    if !listed.ok() {
        return (2, String::new());
    }
    for name in listed.out.lines() {
        let specific = name.chars().count() >= 4
            && name
                .chars()
                .any(|c| "-./_".contains(c) || c.is_ascii_digit());
        if specific && has_word(text, name) {
            return (0, format!("a credential we hold in rbw: rbw get {name}"));
        }
    }
    (1 + unseen, String::new())
}

/// The capability keys a context names, `capability: <key>` tokens in order.
pub fn named_capabilities(context: &str) -> Vec<String> {
    const TAG: &str = "capability:";
    let key = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = context[from..].find(TAG) {
        let start = from + at;
        let alone = context[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
        let rest = context[start + TAG.len()..].trim_start_matches(' ');
        let name: String = rest.chars().take_while(|c| key(*c)).collect();
        from = start + TAG.len();
        if alone && !name.is_empty() {
            out.push(name);
        }
    }
    out
}

/// Why the ask's context names none of the human-only `keys`, when it does not: the `capability:`
/// line it lacks. None when a named key is one of them, or when no keys were read (the doc unreadable
/// or moved: no refusal, so a moved doc cannot keep a human-only ask from the human).
pub fn capability_unkeyed(env: &Env, ask: &Ask, keys: &[&str], note: bool) -> Option<String> {
    if keys.is_empty() {
        if note {
            eprintln!(
                "agent-ask post: no human-only keys read from {}; no action ask is checked",
                env.ctx.s("AGENT_ASK_CAPABILITIES_DOC")
            );
        }
        return None;
    }
    let named = named_capabilities(ask.get("context"));
    let Some(first) = named.first() else {
        return Some("an action ask with no capability: line".into());
    };
    if named.iter().any(|n| keys.contains(&n.as_str())) {
        return None;
    }
    Some(format!(
        "capability {first} is no key of the human-only table"
    ))
}

/// The human-only table's keys (agent_core::capabilities), none when the doc cannot be read.
pub(super) fn keys_of(env: &Env) -> Vec<String> {
    agent_core::capabilities::keys(std::path::Path::new(
        env.ctx.s("AGENT_ASK_CAPABILITIES_DOC"),
    ))
}

/// A judged question held for the human under `knowledge` only because the option it recommends
/// is a person's act (`person_led`; `person_hold`, or the model's own call on an option the human
/// runs): an
/// action, whatever type the model named, so it is routed or refused as one, never asked
/// (ar-12408: 8SimKG and YpKBkG, "you run the merge command now"; hW9gIb, "I ran both commands").
/// An ask that carries `set:` is no action: the human's answer applies its setting.
fn person_action(ask: &Ask) -> bool {
    ask.get("judge") == "human"
        && ask.get("judge_rule") == "knowledge"
        && ask.get("set").replace('|', "").is_empty()
        && super::judge::person_led(ask, ask.get("recommend"))
}

/// The ask is an action the human must do that no check refuses: a physical one, a credential
/// both checks looked at and found unheld, or a `person_action`, named by a human-only capability
/// key.
fn action_routable(env: &Env, ask: &Ask) -> bool {
    match ask.get("judge_type") {
        "human_physical_action" => {}
        "credential_or_account" if held_credential(env, ask.get("question"), false).0 == 1 => {}
        "credential_or_account" => return false,
        _ if person_action(ask) => {}
        _ => return false,
    }
    let keys = keys_of(env);
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    capability_unkeyed(env, ask, &keys, false).is_none()
}

/// An action is no decision, so the pending ask becomes a `run(` row at `#high` on the project's
/// human sheet and is cancelled "routed at <when>", its `routed_row:` naming the ask whose id the
/// row carries. No hold is set: the ask stands for the act while that row is open (`routed_stands`),
/// work that needs the act waits on the ask as its blocker, and the row's close answers the ask
/// `done`, which runs its resume (`answer::row_closed`). The sheet is `ask_board`'s (dotfiles ->
/// agent-runtime). Fails, filing nothing more, when the sheet row cannot be added, and the ask stays
/// the human's. The same action already routed (an open row of the project's sheets with the ask's
/// own words) is joined instead (`join_row`): the ask is cancelled naming that row's ask and no
/// second row is filed. A row `notes ptask add` refuses as an open twin (exit 3) is joined too.
pub fn route_physical(env: &Env, file: &Path, when: &str) -> bool {
    route_physical_as(env, file, when, routed_capability(env, &env.ask(file)))
}

/// `route_physical` with the capability key the row carries given, for a route that knows its own.
fn route_physical_as(env: &Env, file: &Path, when: &str, capability: Option<String>) -> bool {
    let ask = env.ask(file);
    let id = ask.get("id");
    let board = board_of(&ask);
    let q = super::deliver::board_text(ask.get("question"));
    let lead = format!("run({}): {q} (agent-ask ", ask.get("project"));
    let notes = agent_core::sheet_rows::notes_dir();
    if let Some(open) = agent_core::sheet_rows::open_row_ask(&notes, &lead).filter(|o| o != id) {
        return join_row(env, file, when, &board, &open);
    }
    let row = add_sheet_row(&ask, &board, &q, capability.as_deref());
    // An open row of the sheet already names the action: the ask joins its ask. The row an earlier
    // pass of this ask filed is no other's: the ask is closed on it.
    let row = match row {
        SheetRow::Twin(err) => {
            let twin = err
                .lines()
                .find_map(|l| agent_core::sheet_rows::ask_named(l, &format!("{q} (agent-ask ")));
            match twin {
                Some(open) if open != id => return join_row(env, file, when, &board, &open),
                Some(_) => SheetRow::Filed(format!("on {board}")),
                None => SheetRow::Failed,
            }
        }
        other => other,
    };
    let SheetRow::Filed(rid) = row else {
        eprintln!("agent-ask {when}: an action, but no row could be added to the {board} sheet; the ask stays with the human");
        return false;
    };
    // routed_row first: it is inert on a pending ask, and an ask cancelled without it would be one
    // no close of the row answers.
    if !fm_set(file, &[("routed_row", id)])
        || !env.closed(
            "cancelled",
            id,
            &format!("routed at {when}: an action, not a decision: sheet row {rid}"),
        )
    {
        eprintln!("agent-ask {when}: sheet row {rid} filed, but the ask could not be closed; it stays with the human");
        return false;
    }
    eprintln!(
        "agent-ask {when}: no ask filed: this is an action for the human to do, not a decision. Filed sheet row {rid}. {}",
        stands_for(id)
    );
    true
}

/// The capability key the `run(` row's detail line names, so doctor's `uncapable_finding` reads the
/// row as the human's: the first key the context names that is in the human-only table
/// (`action_routable` routes only an ask that names one). With no table read, the first key named.
fn routed_capability(env: &Env, ask: &Ask) -> Option<String> {
    let keys = keys_of(env);
    routed_key(
        ask.get("context"),
        &keys.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}

/// `routed_capability` over a context and the human-only `keys` read.
fn routed_key(context: &str, keys: &[&str]) -> Option<String> {
    let named = named_capabilities(context);
    if keys.is_empty() {
        return named.into_iter().next();
    }
    named.into_iter().find(|n| keys.contains(&n.as_str()))
}

/// What a routed post tells its session: which ask stands for the act. fleet-dispatch's repose_ask
/// reads the id from "ask <id> stands for it" (pinned in agent_ask_post.bats). Nothing waits on it.
fn stands_for(id: &str) -> String {
    format!("Ask {id} stands for it while the row is open; the human closing the row answers it done and runs its resume. Nothing waits on it and the work goes on.")
}

/// Cancel the pending ask naming the ask `open` whose row of the same action is already on the
/// `board` sheet, so no second row is filed. True once the ask is closed; false leaves it with the
/// human.
fn join_row(env: &Env, file: &Path, when: &str, board: &str, open: &str) -> bool {
    let id = env.ask(file).get("id").to_string();
    if !fm_set(file, &[("routed_row", open)])
        || !env.closed(
            "cancelled",
            &id,
            &format!("routed at {when}: an action, not a decision, already on the {board} sheet: joined the row of ask {open}"),
        )
    {
        eprintln!("agent-ask {when}: an action already on the {board} sheet as ask {open}, but the ask could not be closed; it stays with the human");
        return false;
    }
    eprintln!(
        "agent-ask {when}: no ask filed: this action is already on the {board} sheet for the human, so no second row was filed. {}",
        stands_for(open)
    );
    true
}

/// What `notes ptask add` did with the `run(` row: filed it (named), refused it as an open twin
/// (exit 3, the twin on stderr), or failed.
enum SheetRow {
    Filed(String),
    Twin(String),
    Failed,
}

/// The `run(` row on the project's human sheet, at `#high` with `--why blocks-work`: the ask stands
/// on this row, and a row with no reason is one inbox-triage may demote to improvements.md, leaving
/// the ask on no open row (ar-8850). The reason also ranks the row with the fault rows and passes the
/// intake evidence gate, which is wanted: keep it a `blocks-work` reason. Exit 4 is a row waiting in the outbox for inbox-triage: the ask
/// is routed all the same.
fn add_sheet_row(ask: &Ask, board: &str, q: &str, capability: Option<&str>) -> SheetRow {
    let (id, project) = (ask.get("id"), ask.get("project"));
    let row_text = format!("run({project}): {q} (agent-ask {id}; close this row when done) #high");
    let detail = capability.map(|k| format!("capability: {k}"));
    let ptask = sheet_row_words(ask.get("profile"), board, detail.as_deref(), &row_text);
    let row = child::run(
        &ptask,
        &Opt {
            quiet: true,
            capture_err: true,
            ..Opt::default()
        },
    );
    match row.code {
        3 => return SheetRow::Twin(row.err),
        0 | 4 => {}
        _ => return SheetRow::Failed,
    }
    if row.code == 4 {
        return SheetRow::Filed(format!("(in the outbox for the {board} sheet)"));
    }
    SheetRow::Filed(filed_name(&row.out, board))
}

/// What names the row an add printed: its id, else the board it is on.
fn filed_name(out: &str, board: &str) -> String {
    agent_core::sheet_rows::printed_id(out).unwrap_or_else(|| format!("on {board}"))
}

/// The `notes ptask` words that file the `run(` row: the reason is `blocks-work`, and the
/// `capability: <key>` detail line when there is one, before the row text.
fn sheet_row_words<'a>(
    profile: &'a str,
    board: &'a str,
    detail: Option<&'a str>,
    row_text: &'a str,
) -> Vec<&'a str> {
    let mut ptask = vec!["notes", "ptask"];
    if !profile.is_empty() {
        ptask.extend(["--profile", profile]);
    }
    ptask.extend([board, "add", "--why", "blocks-work"]);
    if let Some(d) = detail {
        ptask.extend(["--detail", d]);
    }
    ptask.push(row_text);
    ptask
}

/// The notes board an ask's rows go on: project-map `board`'s (dotfiles -> agent-runtime), else
/// the project's own name when the map names none.
pub fn board_of(ask: &Ask) -> String {
    let project = ask.get("project");
    project_map::cached()
        .and_then(|r| r.board(project))
        .unwrap_or_else(|| project.to_string())
}

/// Route a judged knowledge ask away from the human. 2 (the ask cancelled, what was filed or
/// minted on stderr) for a credential we hold, an action ask that names no human-only capability key,
/// or an action (a physical one, a credential both checks found unheld, or a `person_action`: a
/// sheet row); 1 when the ask is not routed. Only a question is routed: a gate or approval is the asker's own stop, and an
/// audit reviews an answer. `extra` is non-empty for a blocker ask shared by the sessions it stops or
/// a resume run on the answer: such an action routes too, but is never refused, since a blocker or
/// resume names work the refusal would strand.
pub fn route_knowledge(env: &Env, file: &Path, kind: &str, extra: &str) -> i32 {
    let ask = env.ask(file);
    if kind != "question" || !ask.get("audit_of").is_empty() {
        return 1;
    }
    if !extra.is_empty() {
        return if action_routable(env, &ask) && route_physical(env, file, "post") {
            2
        } else {
            1
        };
    }
    let ty = ask.get("judge_type");
    let mut held_rc = 0;
    if ty == "credential_or_account" {
        // The question only: the context of an ask for an outside account often names a service we
        // run, and a refusal there would keep the real ask from the human.
        let (rc, held) = held_credential(env, ask.get("question"), true);
        held_rc = rc;
        if rc == 0 {
            // A held credential is never a human row: when the close fails the ask stays as it is.
            if !env.closed(
                "cancelled",
                ask.get("id"),
                &format!("refused at post: {held}"),
            ) {
                return 1;
            }
            eprintln!("agent-ask post: no ask filed: this asks for {held}. If the credential you need is another service's, name only that one in the ask.");
            return 2;
        }
    }
    let typed = matches!(ty, "credential_or_account" | "human_physical_action");
    let person = !typed && person_action(&ask);
    if (ty == "human_physical_action" || person) && refused_asleep(env, &ask) {
        return 2;
    }
    if (typed || person) && refused_unkeyed(env, &ask) {
        return 2;
    }
    let routed = match ty {
        "human_physical_action" => route_physical(env, file, "post"),
        // A credential no check could see is not known unheld, so only one both checks cleared is routed.
        "credential_or_account" => held_rc == 1 && route_physical(env, file, "post"),
        _ => person && route_physical(env, file, "post"),
    };
    if routed {
        2
    } else {
        1
    }
}

/// A hold the human set (`agent-hold`, one `key: value` file per resource): the resource, when it
/// was set, the human's words, and whether a name already has a GO.
#[derive(Debug, PartialEq)]
pub struct Hold {
    pub resource: String,
    pub since: String,
    pub said: String,
    pub granted: bool,
    /// Past its `until:`: an until no date reads has passed, as `agent-hold check` reads it.
    pub over: bool,
}

/// The holds under `dir` a human set as a `kind: resource` hold, `by: human`, and not past its
/// `until:`. A load hold is the fleet pacing itself and an agent's carries its own `until`, so neither
/// is the human's stop. Dot files are `agent-hold`'s temp files mid-rename.
pub fn human_holds(dir: &Path, now: i64) -> Vec<Hold> {
    let mut out: Vec<Hold> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let a = Ask::read(&e.path())?;
            let until = a.get("until");
            let over = !until.is_empty()
                && fleet_base::clock::stamp_epoch(until)
                    .or_else(|| fleet_base::clock::epoch_of(until))
                    .is_none_or(|u| now >= u);
            (a.get("by") == "human" && a.get("kind") == "resource" && !over).then(|| Hold {
                resource: e.file_name().to_string_lossy().into_owned(),
                since: a.get("since").to_string(),
                said: [a.get("quote"), a.get("reason")]
                    .into_iter()
                    .find(|w| !w.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                granted: !a.get("granted").is_empty(),
                over,
            })
        })
        .collect();
    out.sort_by(|a, b| a.resource.cmp(&b.resource));
    out
}

/// The words that ask to undo a stop.
const RESUME_WORDS: [&str; 10] = [
    "lift",
    "resume",
    "release",
    "restart",
    "unpause",
    "re-enable",
    "enable",
    "continue",
    "go on",
    "turn back on",
];

/// The words that say the work was stopped, so a resume word alone (a release, a continue option)
/// is no ask to lift a stop.
const STOP_WORDS: [&str; 7] = [
    "hold", "holds", "held", "stop", "stopped", "paused", "pause",
];

/// The human hold a resume ask runs against: `text` asks to lift or go on a stop it names, and names
/// the hold's resource as a word. A hold already granted a GO is left to the judge.
pub fn resume_against<'a>(holds: &'a [Hold], text: &str) -> Option<&'a Hold> {
    let any = |words: &[&str]| words.iter().any(|w| has_word(text, w));
    (any(&RESUME_WORDS) && any(&STOP_WORDS))
        .then(|| {
            holds
                .iter()
                .find(|h| !h.granted && has_word(text, &h.resource))
        })
        .flatten()
}

/// The words that mark a question as about legal text a page publishes.
const LEGAL_WORDS: [&str; 5] = [
    "legal text",
    "legal pages",
    "legal page",
    "privacy policy",
    "terms of service",
];

/// The words that make legal text an act of the human's: it is merged, published or shipped.
const PUBLISH_WORDS: [&str; 7] = [
    "merge", "publish", "ship", "release", "approve", "live", "pr",
];

/// The human-only key a legal-text ask is filed under (capabilities.md).
const LEGAL_KEY: &str = "legal-term";

/// Whether `text` asks to merge or publish legal text. The human's rule is that it needs their yes, so it is no
/// question for a judge to weigh.
pub fn legal_text(text: &str) -> bool {
    let any = |words: &[&str]| words.iter().any(|w| has_word(text, w));
    any(&LEGAL_WORDS) && any(&PUBLISH_WORDS)
}

/// The routes that need no judge, run before it: a resume against a hold the human set is refused
/// with the hold's words (only they lift it), and a question about legal text is the human's
/// action, a sheet row. 2 when the ask was settled, 1 when it goes on to the judge. As in
/// `route_knowledge`, only a question that is no audit, blocker or resume.
pub fn route_unjudged(env: &Env, file: &Path, kind: &str, extra: &str) -> i32 {
    let ask = env.ask(file);
    if kind != "question" || !extra.is_empty() || !ask.get("audit_of").is_empty() {
        return 1;
    }
    let text = format!("{} {}", ask.get("question"), ask.get("options"));
    let holds = human_holds(
        &agent_core::store::env_dir("AGENT_HOLD_DIR", "holds"),
        env.now(),
    );
    if let Some(h) = resume_against(&holds, &text) {
        let why = format!(
            "refused at post: the human's hold on {} (since {}: {}) stands, and only they lift it",
            h.resource, h.since, h.said
        );
        if !env.closed("cancelled", ask.get("id"), &why) {
            return 1;
        }
        eprintln!("agent-ask post: no ask filed: the human set a hold on {} ({}). It stands until they say so: leave that work stopped.", h.resource, h.said);
        return 2;
    }
    if legal_text(&text) && route_physical_as(env, file, "post", Some(LEGAL_KEY.to_string())) {
        return 2;
    }
    1
}

/// The hosts an Ansible inventory marks `offline_by_design`: each is the nearest `name:` line above
/// the mark that is indented less than it.
fn asleep_hosts(inventory: &str) -> Vec<String> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let lines: Vec<&str> = inventory
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with("offline_by_design:"))
        .filter_map(|(at, mark)| {
            let host = lines[..at]
                .iter()
                .rev()
                .find(|l| indent(l) < indent(mark))?;
            Some(host.trim().trim_end_matches(':').to_string())
        })
        .collect()
}

/// The host of `inventory` that is offline by design and that `said` names as a whole word.
fn asleep_named(inventory: &str, said: &str) -> Option<String> {
    asleep_hosts(inventory)
        .into_iter()
        .find(|h| has_word(said, h))
}

/// Refuse an action ask that names a host which is offline by design (a laptop that roams and
/// sleeps): `ansible/play` leaves it out while it sleeps and it takes the change when it is next
/// up, so nothing waits on the human waking it (the human, 2026-12-31: J1jz97, hc-2506).
fn refused_asleep(env: &Env, ask: &Ask) -> bool {
    let inventory = env.ctx.s("AGENT_ASK_INVENTORY");
    let Ok(text) = std::fs::read_to_string(inventory) else {
        eprintln!("agent-ask post: {inventory} unreadable; an ask to wake a host that is offline by design is not refused (HOME_CONFIG)");
        return false;
    };
    let Some(host) = asleep_named(&text, &ask_text(ask)) else {
        return false;
    };
    let held = format!("{host} is offline by design, so nobody is asked to wake it");
    if !env.closed(
        "cancelled",
        ask.get("id"),
        &format!("refused at post: {held}"),
    ) {
        return false;
    }
    eprintln!("agent-ask post: no ask filed: {held}. Leave it out and finish the rest; it takes the change when it is next up. If work needs it awake, `agent-queue return` the item with an at/ gate. Ask for any other machine in an ask that does not name {host}.");
    true
}

/// Refuse at post an ask for a capability the human-only table does not hold: the ask is closed
/// and the asker told which key to name. Whether it was refused.
fn refused_unkeyed(env: &Env, ask: &Ask) -> bool {
    let keys = keys_of(env);
    let list: Vec<&str> = keys.iter().map(String::as_str).collect();
    let Some(held) = capability_unkeyed(env, ask, &list, true) else {
        return false;
    };
    let why = format!("refused at post: {held}");
    if !env.closed("cancelled", ask.get("id"), &why) {
        return false;
    }
    eprintln!(
        "agent-ask post: no ask filed: {held}. Any action outside the human-only table of {} is yours: do it by the tool its agent table names. One inside it is asked with a line of its own in --context, after the plain-words first line: capability: <key>, one of: {}. A setting only the human may change is asked with --set <key>=<value>, so their answer applies it.",
        env.ctx.s("AGENT_ASK_CAPABILITIES_DOC"),
        list.join(" ")
    );
    true
}

/// The same route for a pending action ask that post left with the human (the row
/// failed, the judge ran after post, or the type changed on a later judgment): sweep and rejudge call
/// it. A question that is no audit only, as at post, one no queue item waits on (its answer releases
/// that work, so the ask stays) and one no live session asked (it may be waiting on the ask). An
/// unreadable queue leaves the ask as it is. Whether the ask was routed.
pub fn reroute_action(env: &Env, file: &Path) -> bool {
    let ask = env.ask(file);
    if ask.get("status") != "pending" || ask.parked(env.now().max(0) as u64) {
        return false;
    }
    if ask.get("kind") != "question" || !ask.get("audit_of").is_empty() {
        return false;
    }
    if !matches!(
        ask.get("judge_type"),
        "human_physical_action" | "credential_or_account"
    ) && !person_action(&ask)
    {
        return false;
    }
    // A live asker may be waiting on this ask (post --wait), and a sweep cannot hand it the hold name.
    for sid in env.sessions(&ask) {
        match session::live_row(&sid) {
            Ok(Some(_)) => return false,
            Ok(None) => {}
            // A panel that could not be read, or a workers' read that failed, cannot say the asker
            // is gone: the ask stays until a read works.
            Err(_) => return false,
        }
    }
    let q = env.queue();
    if !q.read || q.waits(ask.get("id")) {
        return false;
    }
    action_routable(env, &ask) && route_physical(env, file, "sweep")
}

/// The ask was routed and the human has not done the action yet: the sheet row it names is still
/// open (`routed_row:`). One cancelled after it was routed (`routed_cancelled:`) stands for nothing: the act
/// is off, whatever its row says. A sheet that cannot be read is no proof the row closed, so it stands.
pub fn routed_stands(ask: &Ask) -> bool {
    if !ask.routed() || !ask.get("routed_cancelled").is_empty() {
        return false;
    }
    row_open(ask.get("routed_row"))
}

/// The sheet row of ask `id` is still open, or the sheets cannot be read to say it closed.
pub fn row_open(id: &str) -> bool {
    on_a_sheet(id, agent_core::sheet_rows::ask_row_open)
}

fn on_a_sheet(id: &str, open: fn(&Path, &str) -> bool) -> bool {
    on_sheets_at(&agent_core::sheet_rows::notes_dir(), id, open)
}

/// `open` says the row `id` is open on the sheets under `notes`, or they cannot be read to say it
/// closed.
pub fn on_sheets_at(notes: &Path, id: &str, open: fn(&Path, &str) -> bool) -> bool {
    !agent_core::sheet_rows::sheets_readable(notes) || open(notes, id)
}

/// The answer of a `--file-answer` ask is still being carried out: its delivery has yet to file the
/// board row, or that row is open (unread sheets say open, as in `routed_stands`).
pub fn answer_stands(ask: &Ask) -> bool {
    ask.get("status") == "answered"
        && delay::files_answer(ask)
        && (matches!(ask.get("delivery"), "queued" | "delivering")
            || on_a_sheet(ask.get("id"), agent_core::sheet_rows::answer_row_open))
}

/// The standing-orders.conf row that settles this ask, `(row key, answer)`. The human accepted each
/// row as a proposal, so it is their word for that shape. It never settles an ask that has a resume of
/// its own (the answer starts work), an audit, one at the human floor, one the judge sent to the human
/// as critical, an approval only the human answers (`judge::human_approval`), one with a check (its check answers it), or one whose answer is not among its options.
pub fn standing_order_for(env: &Env, ask: &Ask, file: &Path) -> Option<(String, String)> {
    let orders = learn::standing_orders(env.ctx.s("AGENT_ASK_STANDING_FILE"));
    if orders.is_empty() {
        return None;
    }
    let kind = ask.get("kind");
    if !matches!(kind, "question" | "gate" | "approval")
        || !ask.get("audit_of").is_empty()
        || !ask.get("resume").is_empty()
        || ask.get("judge_level") == "critical"
        || ask.get("judge_human_only") == "true"
        || super::judge::human_approval(ask).is_some()
        || super::consent::asks_for_one(ask)
        || matches!(ask.get("judge_rule"), "external" | "knowledge")
        || delay::has_check(ask)
    {
        return None;
    }
    // A floor that is named leaves the ask with the human.
    if floor::human_floor(env, &ask_text(ask), None, None).is_some()
        || floor::sets_words(ask).is_some()
    {
        return None;
    }
    let key = format!(
        "{}/{kind}/{}",
        ask.get("project"),
        learn::shape(ask.get("question"))
    );
    let row = orders.iter().find(|r| {
        r.rsplit_once('=').is_some_and(|(k, _)| k == key) || (!r.contains('=') && **r == key)
    })?;
    let ans = row.rsplit_once('=').map_or(row.as_str(), |(_, a)| a);
    if ans.is_empty() {
        return None;
    }
    let ans = if ask.get("options").is_empty() {
        ans.to_string()
    } else {
        ask.options()
            .into_iter()
            .find(|o| o.to_lowercase() == ans.to_lowercase())?
            .to_string()
    };
    // An answer that could take the human's work off the queue is theirs, however often they gave it.
    if floor::human_cancel(env, file, Some(&ans)).is_some() {
        return None;
    }
    Some((key, ans))
}

/// Answer a freshly judged ask by its standing order, as a live judge answer is at post: recorded
/// `answered_by: judge` with `standing_order:` naming the row, and told to the asker on stderr.
/// `extra` is non-empty for a blocker or resume ask, which needs the human. What post prints (the
/// answer when it waits, else the id), or None when no order settles it.
pub fn standing_settle(env: &Env, file: &Path, extra: &str, wait: bool) -> Option<String> {
    if !extra.is_empty() {
        return None;
    }
    let ask = env.ask(file);
    let (key, ans) = standing_order_for(env, &ask, file)?;
    let took = super::state::record_answer(
        &env.root,
        file,
        "judge",
        &ans,
        &[("standing_order".to_string(), key.clone())],
        env.now(),
    );
    if !matches!(took, Ok(true)) {
        return None;
    }
    delay::told_at_post(
        env,
        file,
        &format!("Answered by a standing order ({key}): {ans}. The human accepted it after answering the same way every time; they can override in this session."),
    );
    let after = env.ask(file);
    Some(
        if wait {
            after.get("answer")
        } else {
            after.get("id")
        }
        .to_string(),
    )
}

/// The sessions the answer reopens: each `reopen:` line, else the asker.
pub(crate) fn reopen_sessions(ask: &Ask) -> Vec<String> {
    let lines = ask.all("reopen");
    if !lines.is_empty() {
        return lines
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    }
    ask.all("claude_session")
        .into_iter()
        .find(|s| !s.is_empty())
        .map(str::to_string)
        .into_iter()
        .collect()
}

/// Lines to append to `file` for `sids` to reopen on its answer, and the `resume` it ends with. The
/// caller holds the ask dir's lock. An ask set to reopen before `reopen:` lines existed reopened its
/// asker; that one is kept.
pub fn add_reopen(env: &Env, file: &Path, sids: &[&str]) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let ask = Ask::parse(&text);
    let reopen = env.ctx.s("REOPEN_RESUME");
    let mut add = String::new();
    let has = |l: &str| text.lines().chain(add.lines()).any(|x| x == l);
    let mut lines: Vec<String> = Vec::new();
    if ask.get("resume") == reopen && !text.lines().any(|l| l.starts_with("reopen: ")) {
        lines.push(format!("reopen: {}", ask.get("claude_session")));
    }
    for sid in sids {
        let line = format!("reopen: {sid}");
        if !has(&line) && !lines.contains(&line) {
            lines.push(line);
        }
    }
    add = lines.iter().map(|l| format!("{l}\n")).collect();
    if !add.is_empty() {
        append(file, &add)?;
    }
    if ask.get("resume") != reopen {
        set::set_fields(file, &[("resume".to_string(), reopen.to_string())], true)?;
    }
    Ok(())
}

fn append(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .append(true)
        .open(file)?
        .write_all(text.as_bytes())
}

/// Every session waiting on `from` waits on `to` as well, with the reopen-on-answer of each that had
/// one, in one locked write. Fails, writing nothing, when `to` was answered or cancelled meanwhile.
pub fn join_ask(env: &Env, from: &Path, to: &Path) -> bool {
    let src = env.ask(from);
    let add: Vec<String> = env.sessions(&src);
    let reopen: Vec<String> = if src.get("resume") == env.ctx.s("REOPEN_RESUME") {
        reopen_sessions(&src)
    } else {
        Vec::new()
    };
    let done = set::locked(to, false, || {
        let dst = env.ask(to);
        if dst.get("status") != "pending" {
            return Err(std::io::Error::other("answered or cancelled meanwhile"));
        }
        let text = std::fs::read_to_string(to)?;
        let mut more = String::new();
        for sid in &add {
            let line = format!("claude_session: {sid}");
            if !text.lines().any(|l| l == line) {
                more.push_str(&format!("{line}\n"));
            }
        }
        if !more.is_empty() {
            append(to, &more)?;
        }
        if !reopen.is_empty() {
            let sids: Vec<&str> = reopen.iter().map(String::as_str).collect();
            add_reopen(env, to, &sids)?;
        }
        Ok(())
    });
    if done.is_err() {
        return false;
    }
    env.changed();
    true
}

/// Close the ask on what the judge said already settles it (policy, "Settled already"), each premise
/// checked again here, since the model only reads text. `ask:<id>`: an older joinable ask asks the
/// same, so this ask's sessions wait on that one and this one is cancelled; the result is `joined
/// <id>`. None, changing nothing, on any other verdict or a premise gone: never an approval, an audit,
/// an ask a queue item waits on (a join cancels it, which leaves the item held), or one with a resume
/// command of its own.
pub fn settle_by_verdict(env: &Env, file: &Path) -> Option<String> {
    let ask = env.ask(file);
    let by = ask.get("judge_settled_by");
    let id = ask.get("id");
    // An ask with a check is never joined: the join cancels it, and its check with it (ar-9091).
    if by.is_empty()
        || !joinable(env, &ask)
        || delay::has_check(&ask)
        || env.queue().waits(id)
        || !env.queue().read
    {
        return None;
    }
    let to_id = by.strip_prefix("ask:").filter(|s| !s.is_empty())?;
    // Only an ask with sessions to move and no blocker key of its own (a later post on that key looks
    // for this file) joins another.
    if env.sessions(&ask).is_empty() || !ask.get("blocker").is_empty() {
        return None;
    }
    let to = env.find(to_id)?;
    let target = env.ask(&to);
    if target.get("created") >= ask.get("created") || !joinable(env, &target) {
        return None;
    }
    if !join_ask(env, file, &to) {
        return None;
    }
    env.closed(
        "cancelled",
        id,
        &format!("joined {}: the same question", target.get("id")),
    );
    Some(format!("joined {}", target.get("id")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn hold(resource: &str, granted: bool) -> Hold {
        Hold {
            resource: resource.into(),
            since: "2026-12-23".into(),
            said: "until you confirm".into(),
            granted,
            over: false,
        }
    }

    #[test]
    fn a_resume_names_the_human_hold_it_runs_against() {
        let holds = [
            hold("dispatch", false),
            hold("runners", false),
            hold("ci", false),
        ];
        // eTDGym
        let e = "Your holds on dispatch, promote and runners are still on. Lift them to use it?";
        assert_eq!(
            resume_against(&holds, e).map(|h| h.resource.as_str()),
            Some("dispatch")
        );
        // xOnC6c
        let x = "Should I go on with the CI cleanup work you stopped?";
        // A resume word beside a hold name is no ask to lift it.
        assert!(resume_against(
            &holds,
            "Continue with the release notes, or fix the ci config first?"
        )
        .is_none());
        assert_eq!(
            resume_against(&holds, x).map(|h| h.resource.as_str()),
            Some("ci")
        );
        // No resume word, no hold named, or a hold already granted a GO: the judge's.
        assert!(resume_against(&holds, "Is dispatch healthy?").is_none());
        assert!(resume_against(&holds, "Lift the cache limit?").is_none());
        assert!(resume_against(&[hold("ci", true)], x).is_none());
    }

    #[test]
    fn only_a_human_resource_hold_stands_against_a_resume() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("human-holds");
        let put = |name: &str, kind: &str, by: &str, extra: &str| {
            write(
                &s.0.join(name),
                &format!("kind: {kind}\nsince: 2026-12-30\nby: {by}\nquote: stay off\n{extra}"),
            )
        };
        put("inbox", "resource", "human", "");
        put("cpu", "load", "human", "");
        put("runners", "resource", "claude", "");
        put("ci", "resource", "human", "granted: abc\n");
        put(
            "old",
            "resource",
            "human",
            "until: 2026-12-01T00:00:00-0800\n",
        );
        put(
            "soon",
            "resource",
            "human",
            "until: 2999-01-01T00:00:00+0000\n",
        );
        put(".inbox.tmp1", "resource", "human", "");
        let got = human_holds(&s.0, 1_798_000_000);
        assert_eq!(
            got.iter()
                .map(|h| (h.resource.as_str(), h.granted))
                .collect::<Vec<_>>(),
            [("ci", true), ("inbox", false), ("soon", false)]
        );
        assert_eq!(got[1].said, "stay off");
        assert!(human_holds(&s.0.join("none"), 0).is_empty());
    }

    #[test]
    fn legal_text_is_named_by_its_words() {
        // wLoit5
        assert!(legal_text(
            "Merge PR #1985, which names the company on the legal pages?"
        ));
        assert!(legal_text("Publish the new Privacy Policy?"));
        assert!(!legal_text(
            "Does the vendor's terms of service permit scraping?"
        ));
        assert!(!legal_text("Merge the legally-minded refactor?"));
        assert!(!legal_text("Rename the legal_entity field?"));
    }

    #[test]
    fn a_word_match_is_whole_and_blind_to_case() {
        assert!(has_word("Mint a GitHub token", "github"));
        assert!(!has_word("the github-app key", "githubapp"));
        assert!(has_word("a key for gh-pat today", "gh-pat"));
        assert!(!has_word("xgithub", "github"));
        assert!(has_word("first github, then", "GITHUB"));
        assert!(!has_word("anything", ""));
    }

    #[test]
    fn the_credentials_table_gives_each_services_first_word_and_admin_path() {
        let doc = "# Creds\n\n| Service | Admin path |\n|---|---|\n| `Forgejo` (forge) | `forgejo admin` |\n| GitHub: pat | gh api |\n\n## Other\n| Nope | x |\n";
        assert_eq!(
            services(doc),
            [
                ("Forgejo".to_string(), "forgejo admin".to_string()),
                ("GitHub".to_string(), "gh api".to_string())
            ]
        );
    }

    #[test]
    fn a_host_offline_by_design_is_the_one_its_mark_sits_under() {
        let inventory = "all:\n  hosts:\n    desk:\n      ansible_host: 10.0.0.1\n    # roams\n    roamer:\n      host_power: {start: manual}\n      extra:\n        - dest: x\n\n      offline_by_design: it sleeps\n    pi:\n      ansible_host: 10.0.0.2\n";
        assert_eq!(asleep_hosts(inventory), ["roamer"]);
        // J1jz97: the question says "the laptop" and only the context names the host
        let said = "Can you wake the laptop?\nboth missed the apply: pi and roamer";
        assert_eq!(asleep_named(inventory, said).as_deref(), Some("roamer"));
        // negative controls: a host with no mark, and a longer word that holds the name
        assert_eq!(asleep_named(inventory, "Can you power on the pi?"), None);
        assert_eq!(asleep_named(inventory, "is roamers down?"), None);
        // negative control: no mark, or one in a comment, names no host
        assert!(
            asleep_hosts("hosts:\n  desk:\n    # offline_by_design: no\n    a: b\n").is_empty()
        );
    }

    #[test]
    fn a_capability_named_in_a_context_is_a_token_after_a_non_word() {
        assert_eq!(
            named_capabilities("why. capability: deploy-key, more capability:  ssh-login"),
            ["deploy-key", "ssh-login"]
        );
        assert!(named_capabilities("xcapability: a").is_empty());
        assert!(named_capabilities("capability: ").is_empty());
        assert_eq!(named_capabilities("capability: a"), ["a"]);
    }

    #[test]
    fn an_actions_sheet_row_is_filed_with_the_blocks_work_reason() {
        let row = "run(p): plug in the drive? (agent-ask a1; close this row when done) #high";
        assert_eq!(
            sheet_row_words("", "demo", None, row),
            ["notes", "ptask", "demo", "add", "--why", "blocks-work", row]
        );
        assert_eq!(
            sheet_row_words("bnb", "demo", None, row),
            [
                "notes",
                "ptask",
                "--profile",
                "bnb",
                "demo",
                "add",
                "--why",
                "blocks-work",
                row
            ]
        );
    }

    #[test]
    fn a_filed_row_is_named_by_its_whole_id_else_its_board() {
        let of = |m: &str| filed_name(&format!("- [ ] run(p): x <!-- {m} -->\n"), "demo");
        assert_eq!(of("id:sh-9 filed:1"), "sh-9");
        assert_eq!(of("by:me id:sh-9"), "sh-9");
        // NEGATIVE CONTROL: a token that only opens like a row id
        assert_eq!(of("id:sh-9z"), "on demo");
    }

    #[test]
    fn a_routed_row_carries_its_capability_line_before_the_row_text() {
        let row = "run(p): plug in the drive? (agent-ask a1; close this row when done) #high";
        let ask = Ask::parse("context: capability: deploy-key, the drive capability: physical\n");
        let key = routed_key(ask.get("context"), &["physical", "credential"]);
        assert_eq!(key.as_deref(), Some("physical"));
        assert_eq!(
            routed_key(ask.get("context"), &[]).as_deref(),
            Some("deploy-key")
        );
        assert_eq!(routed_key("no key here", &["physical"]), None);
        let detail = key.map(|k| format!("capability: {k}"));
        assert_eq!(
            sheet_row_words("", "demo", detail.as_deref(), row),
            [
                "notes",
                "ptask",
                "demo",
                "add",
                "--why",
                "blocks-work",
                "--detail",
                "capability: physical",
                row
            ]
        );
    }

    #[test]
    fn a_knowledge_hold_on_a_recommended_person_act_is_an_action_whatever_its_type() {
        let held = "judge: human\njudge_rule: knowledge\njudge_type: ship_deploy\n";
        let ask = |rest: &str| Ask::parse(&format!("{held}{rest}"));
        // 8SimKG (ar-12408): a force-merge the human runs
        let unjam = "options: run|wait\noption_notes: you run the merge command now|leave them in the queue\n";
        assert!(person_action(&ask(&format!("{unjam}recommend: run\n"))));
        // hW9gIb: an option in the human's voice
        assert!(person_action(&ask(
            "options: a|b\noption_notes: I ran both commands|leave the caps\nrecommend: a\n"
        )));
        // negative controls: the recommendation needs nobody, though another option does
        assert!(!person_action(&ask(&format!("{unjam}recommend: wait\n"))));
        assert!(!person_action(&ask(unjam)));
        // rwtAzu: the person word sits in a when-clause
        assert!(!person_action(&ask("options: leave|clear\noption_notes: they stay running until you resume the fleet|they go back to queued\nrecommend: leave\n")));
        // a set: is applied by the human's answer, so it is no act
        assert!(!person_action(&ask(&format!(
            "{unjam}recommend: run\nset: pace.PACE_SLACK_PCT=0|\n"
        ))));
        // a decision whose pick only names the human stays one
        assert!(!person_action(&ask(
            "options: a|b\noption_notes: 60s, so you can see fresh data|300s\nrecommend: a\n"
        )));
        // another rule, or a call that is not the human's, is no knowledge hold
        let other = "judge: human\njudge_rule: external\n";
        assert!(!person_action(&Ask::parse(&format!(
            "{other}{unjam}recommend: run\n"
        ))));
        let answered = "judge: take-recommend\njudge_rule: knowledge\n";
        assert!(!person_action(&Ask::parse(&format!(
            "{answered}{unjam}recommend: run\n"
        ))));
    }

    #[test]
    fn the_reopened_sessions_are_the_reopen_lines_else_the_asker() {
        assert_eq!(
            reopen_sessions(&Ask::parse("claude_session: a\nclaude_session: b\n")),
            ["a"]
        );
        assert_eq!(
            reopen_sessions(&Ask::parse("claude_session: a\nreopen: x\nreopen: y\n")),
            ["x", "y"]
        );
        assert!(reopen_sessions(&Ask::parse("id: z\n")).is_empty());
    }

    #[test]
    fn a_capability_tag_inside_a_longer_word_is_no_tag() {
        assert_eq!(
            named_capabilities("needs capability: gh-login, not x-capability: a or my_capability: b or 1capability: c"),
            ["gh-login"]
        );
    }

    /// The ask `id` of `s`'s demo project; its file.
    fn store(s: &fleet_base::test_util::Scratch, id: &str, body: &str) -> PathBuf {
        let f = s.0.join(format!("asks/demo/{id}.md"));
        fleet_base::test_util::write(&f, &format!("id: {id}\nproject: demo\n{body}"));
        f
    }

    #[test]
    fn an_action_stays_with_the_human_when_its_sheet_row_cannot_be_added() {
        use fleet_base::test_util::{calls::Script, Scratch};
        let s = Scratch::new("route-physical");
        let f = store(
            &s,
            "zzP1",
            "status: pending\nquestion: plug in the zzq box\n",
        );
        let env = Env::for_test(s.0.join("asks"), &[]);
        let sh = Script::new();
        sh.on("notes", 1, "", "no such sheet");
        assert!(!route_physical(&env, &f, "post"));
        assert_eq!(env.ask(&f).get("status"), "pending");
        assert_eq!(sh.count("notes"), 1);
    }

    #[test]
    fn a_standing_order_answers_its_own_shape_and_no_other() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("standing-order");
        let q = "Which name fits the demo?";
        let f = store(
            &s,
            "S1",
            &format!("status: pending\nkind: question\noptions: Blue|Red\nquestion: {q}\n"),
        );
        let orders = s.0.join("orders.conf");
        let orders_path = orders.to_string_lossy().into_owned();
        let env = Env::for_test(
            s.0.join("asks"),
            &[
                ("AGENT_ASK_STANDING_FILE", &orders_path),
                ("AGENT_ASK_QUEUE_CMD", "aq"),
            ],
        );
        let sh = Script::new();
        sh.ok("aq human-work", "");
        let key = format!("demo/question/{}", learn::shape(q));
        let order = |rows: &str| {
            write(&orders, rows);
            standing_order_for(&env, &env.ask(&f), &f)
        };
        assert_eq!(
            order(&format!("other/question/x=red\n{key}=blue\n")),
            Some((key.clone(), "Blue".to_string()))
        );
        assert_eq!(order("other/question/x=blue\n"), None);
        assert_eq!(order(&format!("{key}=green\n")), None, "not an option");
    }

    #[test]
    fn a_joined_ask_wakes_the_sessions_of_both_and_an_answered_one_takes_none() {
        use fleet_base::test_util::Scratch;
        let s = Scratch::new("join-ask");
        let env = Env::for_test(s.0.join("asks"), &[("REOPEN_RESUME", "run: again")]);
        let plain = store(&s, "A1", "status: pending\nclaude_session: s1234567\n");
        let ended = store(
            &s,
            "A2",
            "status: pending\nclaude_session: t9876543\nresume: run: again\n",
        );
        let to = store(&s, "B1", "status: pending\n");
        let shut = store(&s, "B2", "status: answered\nanswer: yes\n");
        assert!(join_ask(&env, &plain, &to));
        assert_eq!(env.ask(&to).all("claude_session"), ["s1234567"]);
        assert!(env.ask(&to).all("reopen").is_empty());
        assert!(join_ask(&env, &ended, &to));
        assert_eq!(env.ask(&to).all("claude_session"), ["s1234567", "t9876543"]);
        assert_eq!(env.ask(&to).all("reopen"), ["t9876543"]);
        assert!(!join_ask(&env, &plain, &shut));
        assert!(env.ask(&shut).all("claude_session").is_empty());
    }
}
