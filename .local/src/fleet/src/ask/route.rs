//! Where a judged ask goes with no human decision: refused (a credential we hold, an action with no
//! human-only capability key), routed to the human's sheet as an action (a row and a hold),
//! answered by a standing order, or joined to an older ask that asks the same.

use super::judge::{ask_text, joinable};
use super::reply::oneline;
use super::sys::{self, fm_set, Env, Opt};
use super::{delay, learn, set};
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
    if !sys::run(&unlocked, &Opt::quiet()).ok() {
        return (2, String::new());
    }
    let mut list = vec!["timeout", GIVE_UP];
    list.extend(sys::with(rbw, &["list"]));
    let listed = sys::run(&list, &Opt::quiet());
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

fn keys_of(env: &Env) -> String {
    sys::ok(
        "capability_keys \"$1\"",
        &[env.ctx.s("AGENT_ASK_CAPABILITIES_DOC")],
    )
    .unwrap_or_default()
}

/// The ask is an action the human must do that no check refuses: a physical one, or a credential
/// both checks looked at and found unheld, named by a human-only capability key.
fn action_routable(env: &Env, ask: &Ask) -> bool {
    match ask.get("judge_type") {
        "human_physical_action" => {}
        "credential_or_account" if held_credential(env, ask.get("question"), false).0 == 1 => {}
        _ => return false,
    }
    let keys = keys_of(env);
    let keys: Vec<&str> = keys.lines().collect();
    capability_unkeyed(env, ask, &keys, false).is_none()
}

/// An action is no decision, so the pending ask becomes a `run(` row at `#high` on the project's
/// human sheet and a resource hold `human-<id>` the waiting work checks, and is cancelled "routed at
/// <when>", its `routed_hold:` naming the hold. An ask with a resume or a blocker has work to start
/// on the answer, so its hold carries it. The sheet is `ask_board`'s (dotfiles -> agent-runtime).
/// Fails, filing no hold, when the sheet row cannot be added, and the ask stays the human's. The
/// same action already routed to the same sheet, its hold still standing, is joined instead
/// (`open_action_hold`): the ask is cancelled naming that hold and no second hold or row is filed.
/// An ask with a resume or a blocker never joins, as the open hold cannot carry a second ask. A row
/// already open on the sheet with the ask's own words (`notes ptask add` exit 3) is joined by its hold
/// too (`twin_hold`), left as it stands.
pub fn route_physical(env: &Env, file: &Path, when: &str) -> bool {
    let ask = env.ask(file);
    let id = ask.get("id");
    let board = board_of(&ask);
    let q = sys::ok("board_text \"$1\"", &[ask.get("question")]).unwrap_or_default();
    let carried = !ask.get("resume").is_empty() || !ask.get("blocker").is_empty();
    if !carried {
        if let Some(open) = open_action_hold(env, &q, &board) {
            return join_hold(env, file, when, &board, &open);
        }
    }
    let hold = format!("human-{id}");
    // The hold first: work waits on it, and a row the human could not tie to a hold would be a
    // second copy of the ask. A row that fails takes the hold back.
    if !set_hold(env, &ask, &board, &hold, &q, carried) {
        eprintln!("agent-ask {when}: an action, but hold {hold} could not be set; the ask stays with the human");
        return false;
    }
    let row = add_sheet_row(&ask, &board, &hold, &q);
    // An open row of the sheet already names the action: the ask joins its hold (ar-8393).
    if let (SheetRow::Twin(err), false) = (&row, carried) {
        if let Some(open) = twin_hold(err, &q, &hold) {
            release_hold(env, &hold);
            return join_hold(env, file, when, &board, &open);
        }
    }
    let SheetRow::Filed(rid) = row else {
        release_hold(env, &hold);
        eprintln!("agent-ask {when}: an action, but no row could be added to the {board} sheet; the ask stays with the human");
        return false;
    };
    // routed_hold first: it is inert on a pending ask, and an ask cancelled without it would be one
    // no release answers.
    if !fm_set(file, &[("routed_hold", &hold)])
        || !env.closed(
            "cancelled",
            id,
            &format!("routed at {when}: an action, not a decision: sheet row {rid}, hold {hold}"),
        )
    {
        release_hold(env, &hold);
        eprintln!("agent-ask {when}: sheet row {rid} filed, but the ask could not be closed; it stays with the human");
        return false;
    }
    let then = if carried {
        format!(" Its release answers ask {id} done, which runs its resume and tells each session on it.")
    } else {
        String::new()
    };
    eprintln!("agent-ask {when}: no ask filed: this is an action for the human to do, not a decision. Filed sheet row {rid} and hold {hold}; work that needs it waits on 'agent-hold check {hold}', released when the human has done it.{then}");
    true
}

/// Cancel the pending ask naming the hold `open` of the same action already on the `board` sheet, so
/// no second hold or row is filed. True once the ask is closed; false leaves it with the human.
fn join_hold(env: &Env, file: &Path, when: &str, board: &str, open: &str) -> bool {
    let id = env.ask(file).get("id").to_string();
    if !fm_set(file, &[("routed_hold", open)])
        || !env.closed(
            "cancelled",
            &id,
            &format!("routed at {when}: an action, not a decision, already on the {board} sheet: joined hold {open}"),
        )
    {
        eprintln!("agent-ask {when}: an action already held as {open}, but the ask could not be closed; it stays with the human");
        return false;
    }
    eprintln!("agent-ask {when}: no ask filed: this action is already on the {board} sheet for the human, so no second row or hold was filed. Work that needs it waits on 'agent-hold check {open}', released when the human has done it.");
    true
}

/// The hold of the open twin row `notes ptask add` named on stderr (exit 3): the line holding this
/// ask's own words, `<q> (agent-ask `, names it as `agent-hold release human-<id>)`. None when no
/// line is such a row, or its hold is the new one. A hold already free is left as it is.
fn twin_hold(err: &str, q: &str, new: &str) -> Option<String> {
    let line = err
        .lines()
        .find(|l| l.contains(&format!("{q} (agent-ask ")))?;
    let rest = line.split_once("agent-hold release ")?.1;
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))?;
    let hold = &rest[..end];
    (hold.starts_with("human-") && rest[end..].starts_with(')') && hold != new)
        .then(|| hold.to_string())
}

fn quiet() -> Opt<'static> {
    Opt::silent()
}

/// Set the resource hold the waiting work checks; `carried`: the hold carries the ask's resume.
fn set_hold(env: &Env, ask: &Ask, board: &str, hold: &str, q: &str, carried: bool) -> bool {
    let id = ask.get("id");
    let said = format!(
        "the human must: {q} (agent-ask {id}, a row on the {board} sheet); release when done"
    );
    let mut words = sys::words(env.ctx.s("AGENT_ASK_HOLD_CMD"));
    words.extend(["set", hold, "--kind", "resource", "--by", "agent-ask"]);
    if carried {
        words.extend(["--ask", id]);
    }
    words.push(&said);
    sys::run(&words, &quiet()).ok()
}

fn release_hold(env: &Env, hold: &str) {
    let mut w = sys::words(env.ctx.s("AGENT_ASK_HOLD_CMD"));
    w.extend(["release", hold]);
    sys::run(&w, &quiet());
}

/// What `notes ptask add` did with the `run(` row: filed it (named), refused it as an open twin
/// (exit 3, the twin on stderr), or failed.
enum SheetRow {
    Filed(String),
    Twin(String),
    Failed,
}

/// The `run(` row on the project's human sheet, at `#high`. Exit 4 is a row waiting in the outbox
/// for inbox-triage: the hold stands and the ask is routed all the same.
fn add_sheet_row(ask: &Ask, board: &str, hold: &str, q: &str) -> SheetRow {
    let (id, project) = (ask.get("id"), ask.get("project"));
    let row_text =
        format!("run({project}): {q} (agent-ask {id}; when done: agent-hold release {hold}) #high");
    let mut ptask = vec!["notes", "ptask"];
    if !ask.get("profile").is_empty() {
        ptask.extend(["--profile", ask.get("profile")]);
    }
    ptask.extend([board, "add", &row_text]);
    let row = sys::run(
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
    let rid = row
        .out
        .lines()
        .find_map(|l| {
            let rest = l.split_once("<!-- id:")?.1;
            Some(rest.split_once(" -->")?.0.split(' ').next()?.to_string())
        })
        .unwrap_or_default();
    SheetRow::Filed(if rid.is_empty() {
        format!("on {board}")
    } else {
        rid
    })
}

/// The notes board an ask's rows go on: `ask_board`'s, the project_board map's (dotfiles ->
/// agent-runtime), else the project's own name.
pub fn board_of(ask: &Ask) -> String {
    let project = ask.get("project");
    sys::ok("ask_board \"$1\"", &[project])
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| project.to_string())
}

/// awk's `sub(/ \(granted: [^)]*\)$/, "")`: the leftmost marker whose tail holds no `)` before the
/// last character is cut off.
fn strip_granted(rest: &str) -> &str {
    const MARK: &str = " (granted: ";
    if !rest.ends_with(')') {
        return rest;
    }
    rest.match_indices(MARK)
        .find(|(g, _)| !rest[g + MARK.len()..rest.len() - 1].contains(')'))
        .map_or(rest, |(g, _)| &rest[..g])
}

/// The oldest standing hold `route_physical` set for the same question on the same sheet, read from
/// its reason: the question squeezed as agent-hold stores it, then ` (agent-ask <id>, a row on the
/// <board> sheet); release when done` exactly, with a ` (granted: ...)` tail allowed. None when none
/// stands or `agent-hold list` fails. Why: reposts of one action left 40 holds and 20 rows for one
/// keyboard test (2026-12-08).
fn open_action_hold(env: &Env, q: &str, board: &str) -> Option<String> {
    let mut w = sys::words(env.ctx.s("AGENT_ASK_HOLD_CMD"));
    w.extend(["list", "--kind", "resource"]);
    let r = sys::run(&w, &Opt::quiet());
    if !r.ok() {
        return None;
    }
    let pre = format!("the human must: {} (agent-ask ", oneline(q));
    let post = format!(", a row on the {board} sheet); release when done");
    let mut found: Vec<(&str, &str)> = r
        .out
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let (name, at, by, why) = (*c.first()?, *c.get(1)?, *c.get(2)?, *c.get(3)?);
            if !name.starts_with("human-") || by != "agent-ask" {
                return None;
            }
            let mut rest = why.strip_prefix(pre.as_str())?;
            rest = strip_granted(rest);
            let n = rest.find(post.as_str())?;
            let id = &rest[..n];
            let tail_is_post = rest[n..] == post;
            (n > 0
                && tail_is_post
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            .then_some((at, name))
        })
        .collect();
    found.sort();
    found.first().map(|(_, name)| name.to_string())
}

/// Route a judged knowledge ask away from the human. 2 (the ask cancelled, what was filed or
/// minted on stderr) for a credential we hold, an action ask that names no human-only capability key,
/// or an action (a physical one, or a credential both checks found unheld: a sheet row); 1 when the
/// ask is not routed. Only a question is routed: a gate or approval is the asker's own stop, and an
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
    if matches!(ty, "credential_or_account" | "human_physical_action") && refused_unkeyed(env, &ask)
    {
        return 2;
    }
    let routed = match ty {
        "human_physical_action" => route_physical(env, file, "post"),
        // A credential no check could see is not known unheld, so only one both checks cleared is routed.
        "credential_or_account" => held_rc == 1 && route_physical(env, file, "post"),
        _ => false,
    };
    if routed {
        2
    } else {
        1
    }
}

/// Refuse at post an ask for a capability the human-only table does not hold: the ask is closed
/// and the asker told which key to name. Whether it was refused.
fn refused_unkeyed(env: &Env, ask: &Ask) -> bool {
    let keys = keys_of(env);
    let list: Vec<&str> = keys.lines().collect();
    let Some(held) = capability_unkeyed(env, ask, &list, true) else {
        return false;
    };
    let why = format!("refused at post: {held}");
    if !env.closed("cancelled", ask.get("id"), &why) {
        return false;
    }
    eprintln!(
        "agent-ask post: no ask filed: {held}. Any action outside the human-only table of {} is yours: do it by the tool its agent table names. One inside it is asked with a line of its own in --context, after the plain-words first line: capability: <key>, one of: {}.",
        env.ctx.s("AGENT_ASK_CAPABILITIES_DOC"),
        list.join(" ")
    );
    true
}

/// The same route for a pending action ask that post left with the human (the hold or the row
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
    ) {
        return false;
    }
    // A live asker may be waiting on this ask (post --wait), and a sweep cannot hand it the hold name.
    for sid in env.sessions(&ask) {
        match sys::reads("live_row \"$1\"", &[&sid]) {
            Ok(Some(r)) if !r.is_empty() => return false,
            Ok(_) => {}
            // A dead bridge, or a panel that could not be read (live_row status 2), cannot say the
            // asker is gone: the ask stays until a read works.
            Err(_) => return false,
        }
    }
    let q = env.queue();
    if !q.read || q.waits(ask.get("id")) {
        return false;
    }
    action_routable(env, &ask) && route_physical(env, file, "sweep")
}

/// `agent-hold check --no-caller <hold>`'s exit.
pub(crate) fn hold_exit(env: &Env, hold: &str) -> i32 {
    let mut w = sys::words(env.ctx.s("AGENT_ASK_HOLD_CMD"));
    w.extend(["check", "--no-caller", hold]);
    sys::run(
        &w,
        &Opt {
            quiet: true,
            mute: true,
            ..Opt::default()
        },
    )
    .code
}

/// agent-hold reads the hold held (exit 1); free or unreadable reads as not.
pub fn hold_stands(env: &Env, hold: &str) -> bool {
    hold_exit(env, hold) == 1
}

/// agent-hold reads the hold free (exit 0); held or unreadable reads as not.
pub fn hold_free(env: &Env, hold: &str) -> bool {
    hold_exit(env, hold) == 0
}

/// The ask was routed and its hold is still set, so the human has not done the action yet.
pub fn routed_hold_stands(env: &Env, ask: &Ask) -> bool {
    ask.routed() && hold_stands(env, ask.get("routed_hold"))
}

/// The standing-orders.conf row that settles this ask, `(row key, answer)`. The human accepted each
/// row as a proposal, so it is their word for that shape. It never settles an ask that has a resume of
/// its own (the answer starts work), an audit, one at the human floor, one the judge sent to the human
/// as critical, or one whose answer is not among its options.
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
        || matches!(ask.get("judge_rule"), "external" | "knowledge")
    {
        return None;
    }
    let f = file.to_string_lossy();
    // A floor that is named, or that could not be read, leaves the ask with the human.
    if !matches!(
        sys::probe("human_floor \"$1\"", &[&ask_text(ask)]),
        sys::Probe::No
    ) || !matches!(sys::probe("ask_sets_words \"$1\"", &[&f]), sys::Probe::No)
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
    if !matches!(
        sys::probe("human_cancel \"$1\" \"$2\"", &[&f, &ans]),
        sys::Probe::No
    ) {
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
fn reopen_sessions(ask: &Ask) -> Vec<String> {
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
    if by.is_empty() || !joinable(env, &ask) || env.queue().waits(id) || !env.queue().read {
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

    #[test]
    fn the_granted_tail_is_cut_at_its_leftmost_marker() {
        assert_eq!(strip_granted("a, row (granted: x,y)"), "a, row");
        assert_eq!(strip_granted("a (granted: x (granted: y)"), "a");
        assert_eq!(
            strip_granted("a (granted: x) b (granted: y)"),
            "a (granted: x) b"
        );
        assert_eq!(strip_granted("a (granted: x) b"), "a (granted: x) b");
        assert_eq!(strip_granted("plain"), "plain");
    }

    #[test]
    fn a_twin_row_names_its_hold_only_on_a_line_with_the_asks_own_words() {
        let q = "be at one wall panel";
        let row = "already open on /x: - [ ] run(hc): be at one wall panel (agent-ask old1; when done: agent-hold release human-old1) #high";
        assert_eq!(
            twin_hold(row, q, "human-new").as_deref(),
            Some("human-old1")
        );
        assert_eq!(twin_hold(row, q, "human-old1"), None);
        assert_eq!(twin_hold(row, "be at a wall panel", "human-new"), None);
        assert_eq!(
            twin_hold(
                "run(hc): be at one wall panel (agent-ask old1) #high",
                q,
                "human-new"
            ),
            None
        );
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
}
