//! The verbs that place a hold or widen who passes it: set, claim and grant.

use super::human::{human_answer, human_word, pause_ask};
use super::release::release;
use super::{
    audit, callers, default_by, die, expired, field, hold_kind, need_resource, notify, oneline,
    owns_claim, text, Ctx, Run, HOLD_UNTIL_MAX_SECS,
};
use crate::clock;
use std::fs;
use std::io::Write;
use std::path::Path;

/// The hold file's optional lines, one `key: value` for each value set.
fn set_lines(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}: {v}\n"))
        .collect()
}

fn mkdir(ctx: &Ctx) -> Result<(), i32> {
    // gate: none
    fs::create_dir_all(&ctx.root).map_err(|_| {
        die(
            1,
            format!("agent-hold: cannot mkdir {}", ctx.root.display()),
        )
    })
}

/// The flags of `set`, read in order as the bash read them (a bad --scope stops the read).
#[derive(Default)]
struct SetArgs {
    roster: String,
    by: String,
    kind: String,
    until: String,
    quote: String,
    quoted: bool,
    ask: String,
    scope: String,
    reason: String,
}

fn set_args(args: &[String]) -> Result<SetArgs, i32> {
    let mut a = SetArgs::default();
    let mut i = 0;
    // gate: none
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--roster" | "--by" | "--kind" | "--until" | "--quote" | "--scope" | "--pause-ask" => {
                let Some(v) = args.get(i + 1) else {
                    return Err(die(2, format!("agent-hold set: {flag} needs a value")));
                };
                match flag {
                    "--roster" => a.roster = v.clone(),
                    "--by" => a.by = v.clone(),
                    "--kind" => a.kind = v.clone(),
                    "--until" => a.until = v.clone(),
                    "--pause-ask" => a.ask = v.clone(),
                    // gate: none
                    "--scope" => a.scope = text::scope_norm(v).map_err(|e| die(2, e))?,
                    _ => (a.quote, a.quoted) = (oneline(v), true),
                }
                i += 2;
            }
            "--" => {
                a.reason = args[i + 1..].join(" ");
                break;
            }
            f if f.starts_with('-') => {
                // gate: none
                return Err(die(2, format!("agent-hold set: unknown flag {f}")));
            }
            _ => {
                a.reason = args[i..].join(" ");
                break;
            }
        }
    }
    Ok(a)
}

/// A resource hold an agent session sets ends on its own: nothing lifts it by load, and a setter
/// that dies leaves it standing with only `aged` to page the human (ar-8003-landings, 2026-12-08,
/// ar-8461). A load hold is the shepherd's to lift, a claim is released by its holder, and the
/// human's own hold has its rule in `set`; --by agent-ask is no exemption, since agent-ask sets no
/// hold (ar-8575) and a hold set in its name aged into hold-age (ar-4665).
fn need_until_in_session(
    in_agent: bool,
    kind: &str,
    until: Option<i64>,
    by: &str,
) -> Result<(), i32> {
    if !in_agent || kind != "resource" || until.is_some() || by == "human" {
        return Ok(());
    }
    // gate: none
    Err(die(2, "agent-hold set: a resource hold set from a Claude session needs --until <time>, at most 24h ahead ('released' is refused too: a hold nobody lifts outlives its session); set it again to extend it, which drops its grants, so repeat --scope and --roster"))
}

/// set's checks on its flags alone: a kind, a reason and a default --by.
fn set_checks(resource: &str, a: &mut SetArgs) -> Result<(), i32> {
    if a.kind.is_empty() {
        a.kind = text::default_kind(resource).into();
    }
    if !matches!(a.kind.as_str(), "load" | "resource") {
        // gate: none
        return Err(die(
            2,
            format!(
                "agent-hold set: --kind is load or resource, not '{}'",
                a.kind
            ),
        ));
    }
    if a.reason.is_empty() {
        // gate: none
        return Err(die(
            2,
            "agent-hold set: say why (the reason is what every reader sees)",
        ));
    }
    if a.by.is_empty() {
        a.by = default_by();
    }
    Ok(())
}

/// --until read as a time no later than 24h ahead: whether it says released, the epoch, and now.
fn set_until(a: &SetArgs) -> Result<(bool, Option<i64>, i64), i32> {
    let released = a.until == "released";
    let mut u = None;
    if !released && !a.until.is_empty() {
        u = Some(clock::epoch_of(&a.until).ok_or_else(|| {
            // gate: none
            die(
                2,
                format!(
                    "agent-hold set: --until '{}' does not read as a time",
                    a.until
                ),
            )
        })?);
    }
    // now is read after u, so a relative until of exactly 24h never reads one second over it.
    let now = clock::now();
    if let Some(u) = u {
        if u <= now {
            // gate: none
            return Err(die(
                2,
                format!("agent-hold set: --until {} has already passed", a.until),
            ));
        }
        if u > now + HOLD_UNTIL_MAX_SECS {
            // gate: none
            return Err(die(
                2,
                "agent-hold set: --until is at most 24h ahead; set it again when it ends",
            ));
        }
    }
    Ok((released, u, now))
}

/// The `under:` value of the hold about to replace `f`. A group set covers another holder's hold, a
/// claim aside (it may end first, and that stage would start alone): the covered one is kept whole,
/// and the release that ends the cover puts it back (release's end_hold). A re-set of a cover in force
/// carries it on; a cover past its until hands nothing on, or the next set of that resource would
/// bring back a hold its release should end.
fn cover(ctx: &Ctx, f: &Path) -> String {
    if expired(f) {
        return String::new();
    }
    let under = field(f, "under");
    if !under.is_empty()
        || ctx.group.is_empty()
        || !f.is_file()
        || field(f, "by") == "human"
        || hold_kind(f) == "claim"
    {
        return under;
    }
    let kept: String = fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with("lowered: "))
        .map(|l| format!("{l}\n"))
        .collect();
    eprintln!(
        "covered: {}, held by {}: {}; it stands again on release",
        super::name_of(f),
        field(f, "by"),
        field(f, "reason")
    );
    crate::base64::encode(kept.as_bytes())
}

/// The new hold file.
fn set_body(ctx: &Ctx, f: &Path, resource: &str, a: &SetArgs, by: &str, u: Option<i64>) -> String {
    // A re-set keeps what `lower` changed, so the release that ends it still restores it, and its
    // since, while it stays the same kind of hold: it has stood since it was first set, which is
    // what hold-age ages. A new kind is a new hold (a load hold re-set as a human's lockdown, a set
    // over a claim, a hold past its until), and a since no date reads is repaired, not carried.
    let lowered = field(f, "lowered");
    let mut since = String::new();
    if f.is_file() && hold_kind(f) == a.kind && !expired(f) {
        since = field(f, "since");
        if since.is_empty() || clock::epoch_of(&since).is_none() {
            since.clear();
        }
    }
    if since.is_empty() {
        since = clock::local_iso(clock::now());
    }
    format!(
        "resource: {resource}\nkind: {}\nsince: {since}\nby: {by}\nroster: {}\ngranted: \n{}reason: {}\n",
        a.kind,
        oneline(&a.roster),
        set_lines(&[
            ("scope", a.scope.clone()),
            ("lowered", lowered),
            ("until", u.map(clock::local_iso).unwrap_or_default()),
            ("quote", crate::store::text::cut(&a.quote, 300)),
            ("pause_ask", oneline(&a.ask)),
            ("under", cover(ctx, f)),
        ]),
        oneline(&a.reason)
    )
}

/// Page and audit a placed hold.
fn placed(resource: &str, by: &str, a: &SetArgs) {
    // Low on set and on release: fleet-pace sets and lifts holds itself, so a hold is the fleet
    // pacing itself, not something the human acts on. At high it was 10 of the phone's 270 pages
    // in 48h (2026-10-28). -i hold:<resource>: one card per hold, so a re-set replaces it.
    let reason = oneline(&a.reason);
    notify(&[
        "-p",
        "low",
        "-i",
        &format!("hold:{resource}"),
        "-t",
        &format!("hold: {resource}"),
        &format!("{reason} (by {by})"),
    ]);
    audit(by, "hold.placed", resource, &reason);
}

/// set: place or re-set a hold. A re-set writes the kind, scope, roster and reason afresh, drops
/// the grants and keeps since; a hold by: human is re-set only --by human.
pub(super) fn set(ctx: &Ctx, args: &[String]) -> Run {
    let resource = args.first().map_or("", String::as_str);
    need_resource(resource)?;
    let mut a = set_args(args.get(1..).unwrap_or(&[]))?;
    set_checks(resource, &mut a)?;
    let (released, u, now) = set_until(&a)?;
    let by = oneline(&a.by);
    // The human's word is checked the way agent-ask checks a relayed answer: outside an agent
    // session it is the human's own shell; inside one it takes --quote, words the transcript shows
    // the human typed here in the last hour, or --pause-ask, an ask they answered pause. A
    // dispatched session has no human at it, so it sets one only on such an ask.
    let in_agent = ctx.in_session();
    need_until_in_session(in_agent, &a.kind, u, &by)?;
    if a.quoted && (by != "human" || !in_agent || a.quote.is_empty()) {
        // gate: none
        return Err(die(2, "agent-hold set: --quote is the human's words an attended session relays, with --by human, from inside a session"));
    }
    if !a.ask.is_empty() && (by != "human" || a.quoted) {
        // gate: none
        return Err(die(2, "agent-hold set: --pause-ask is the human's answer standing for their word, with --by human and no --quote"));
    }
    if by == "human" {
        if u.is_none() && !released {
            // gate: none
            return Err(die(2, "agent-hold set: a hold by the human says when it ends: give --until <time>, at most 24h ahead, or --until released when they asked to hold it until they say so"));
        }
        if a.ask.is_empty() {
            human_word(ctx, "set", resource, &a.quote, now)?;
        } else {
            pause_ask(&a.ask, resource)?;
        }
    }
    mkdir(ctx)?;
    let f = ctx.file(resource);
    // The human's hold stays theirs while it is in force: a re-set by another name would make its
    // grants need no ask (grant), so it is refused; the hold ends by release or its until.
    if field(&f, "by") == "human" && !expired(&f) && by != "human" {
        return Err(die(1, format!("agent-hold set: the human set {resource}, so a re-set by {by} is refused (its grants would need no ask); ask the human, or release it on their word")));
    }
    let body = set_body(ctx, &f, resource, &a, &by, u);
    // Re-setting an existing hold replaces it (new reason, new roster, no grants, the same since),
    // atomically, so a reader never sees half a file.
    // gate: none
    replace(&f, &body)
        .map_err(|e| die(1, format!("agent-hold: cannot write {}: {e}", f.display())))?;
    placed(resource, &by, &a);
    println!("held: {resource}");
    Ok(0)
}

/// `body` written to a hidden temp beside `f`, mode 0600 as the bash's mktemp made it, renamed over
/// it under the holds' lock.
pub(super) fn replace(f: &Path, body: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = agent_core::files::temp_beside(f);
    let r = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut w| w.write_all(body.as_bytes()))
        .and_then(|()| crate::store::set::locked(f, false, || fs::rename(&tmp, f)));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// claim's flags and its words: --by, --class and the reason, checked.
fn claim_args(rest: &[String]) -> Result<(String, String, String), i32> {
    let (mut by, mut class, mut reason) = (String::new(), String::new(), String::new());
    let mut i = 0;
    while i < rest.len() {
        let flag = rest[i].as_str();
        match flag {
            "--by" | "--class" => {
                let Some(v) = rest.get(i + 1) else {
                    // gate: none
                    return Err(die(2, format!("agent-hold claim: {flag} needs a value")));
                };
                if flag == "--by" {
                    by = v.clone()
                } else {
                    class = v.clone()
                }
                i += 2;
            }
            "--" => {
                reason = rest[i + 1..].join(" ");
                break;
            }
            f if f.starts_with('-') => {
                // gate: none
                return Err(die(2, format!("agent-hold claim: unknown flag {f}")));
            }
            _ => {
                reason = rest[i..].join(" ");
                break;
            }
        }
    }
    if reason.is_empty() {
        // gate: none
        return Err(die(2, "agent-hold claim: say what you are doing with it"));
    }
    if !class.is_empty() && text::class_rank(&class).is_none() {
        // gate: none
        return Err(die(
            2,
            format!("agent-hold claim: unknown class '{class}' (agent-hold classes)"),
        ));
    }
    Ok((by, class, reason))
}

/// Exit 1 with who holds it. The holder keeps it; a better class is told it starts next, not
/// that it may take over. A class the table no longer has (or a claim from before classes) ranks
/// last.
fn busy(f: &Path, resource: &str, class: &str) -> i32 {
    let held = field(f, "class");
    let hr = text::class_rank(&held).unwrap_or(9);
    let mut msg = format!(
        "busy: {resource} since {} by {}",
        field(f, "since"),
        field(f, "by")
    );
    if !held.is_empty() {
        msg.push_str(&format!(" ({held})"));
    }
    msg.push_str(&format!(": {}", field(f, "reason")));
    if !held.is_empty() && text::class_rank(class).is_some_and(|r| r < hr) {
        msg.push_str(&format!(
            " (you outrank it: requeue with --class {class}, it starts next)"
        ));
    }
    die(1, msg)
}

/// claim: a hold one session takes for its own use, so two sessions never drive the same desktop
/// at once. Unlike `set`, it never replaces someone else's hold: the file is created only when
/// absent, so of two racing claims exactly one wins. Re-claiming your own refreshes it. A claim
/// left by a dead session is released by whoever finds it, with `release --force`.
pub(super) fn claim(ctx: &Ctx, args: &[String]) -> Run {
    let resource = args.first().map_or("", String::as_str);
    need_resource(resource)?;
    let (mut by, mut class, reason) = claim_args(args.get(1..).unwrap_or(&[]))?;
    // A claim taken as this session also records its Claude session id: renumber-windows moves a
    // window's index, and so its target, while the claim is held, and the id keeps it the owner.
    // One made for a name given by --by is that name's alone.
    let f = ctx.file(resource);
    let mut sidline = String::new();
    let own = if !by.is_empty() {
        by = oneline(&by);
        f.is_file() && field(&f, "by") == by
    } else {
        by = oneline(&default_by());
        let sid = crate::var("CLAUDE_CODE_SESSION_ID");
        if !sid.is_empty() {
            sidline = format!("sid: {}\n", oneline(&sid));
        }
        f.is_file() && owns_claim(&f, &callers())
    };
    mkdir(ctx)?;
    // A refresh with no --class keeps the class the claim had.
    if class.is_empty() && own {
        class = field(&f, "class");
    }
    if class.is_empty() {
        class = "other".into();
    }
    let body = format!(
        "resource: {resource}\nkind: claim\nclass: {class}\nsince: {}\nby: {by}\n{sidline}roster: \ngranted: \nreason: {}\n",
        clock::local_iso(clock::now()),
        oneline(&reason)
    );
    if own {
        // gate: none
        fs::write(&f, &body)
            .map_err(|e| die(1, format!("agent-hold: cannot write {}: {e}", f.display())))?;
        println!("claimed: {resource} (refreshed)");
        return Ok(0);
    }
    // A hold past its until is over: its release, which restores what it lowered, makes way.
    if f.is_file() && expired(&f) && release(ctx, &[resource.to_string()], true)? != 0 {
        return Ok(1);
    }
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&f)
        .and_then(|mut w| w.write_all(body.as_bytes()));
    if made.is_ok() {
        println!("claimed: {resource}");
        return Ok(0);
    }
    Err(busy(&f, resource, &class))
}

/// grant's flags: --ask <id> and the names.
fn grant_args(rest: &[String]) -> Result<(String, Vec<String>), i32> {
    let (mut id, mut names) = (String::new(), Vec::new());
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--ask" {
            match rest.get(i + 1).filter(|v| !v.is_empty()) {
                Some(v) => id = v.clone(),
                // gate: none
                None => return Err(die(2, "agent-hold grant: --ask needs an ask id")),
            }
            i += 2;
        } else {
            names.push(rest[i].clone());
            i += 1;
        }
    }
    // gate: none
    let none = || {
        die(
            2,
            "agent-hold grant: name at least one session, row, epic or plan",
        )
    };
    if names.is_empty() {
        return Err(none());
    }
    Ok((id, names))
}

/// The names to grant, each one id, or exit 2.
fn clean_names(names: Vec<String>) -> Result<Vec<String>, i32> {
    let mut clean = Vec::new();
    for n in names {
        let n = oneline(&n);
        if n.is_empty() {
            continue;
        }
        if n.contains([',', ' ', '=']) {
            // gate: none
            return Err(die(2, format!("agent-hold grant: bad name '{n}' (one session, row, epic or plan id, no comma, space or =)")));
        }
        clean.push(n);
    }
    if clean.is_empty() {
        // gate: none
        return Err(die(
            2,
            "agent-hold grant: name at least one session, row, epic or plan",
        ));
    }
    Ok(clean)
}

/// `granted` and `granted_ask` with `clean` added. A name granted again under an ask takes that
/// ask, so every granted name shows whose words let it run.
fn granted_lists(granted: &str, asks: &str, clean: &[String], id: &str) -> (String, String) {
    let (mut granted, mut asks) = (granted.to_string(), asks.to_string());
    for n in clean {
        if !text::in_list(n, &granted) {
            granted = if granted.is_empty() {
                n.clone()
            } else {
                format!("{granted},{n}")
            };
        }
        if id.is_empty() {
            continue;
        }
        let mut kept: Vec<&str> = asks
            .split(',')
            .filter(|a| !a.is_empty() && a.split('=').next() != Some(n.as_str()))
            .collect();
        let new = format!("{n}={id}");
        kept.push(&new);
        asks = kept.join(",");
    }
    (granted, asks)
}

/// grant: GO for those names while the hold stays, keeping since. A grant on a hold the human set
/// (by: human) is the human's word, so it takes --ask <id>: an ask the human answered `grant` after
/// since, naming the resource and each name granted. Without one it is refused: by 2026-11-25 the
/// critical lockdown carried about 60 grants agent sessions had written themselves, and the human
/// had made none (ar-6046). The ask id goes beside each name on `granted_ask:` (name=id).
pub(super) fn grant(ctx: &Ctx, args: &[String]) -> Run {
    let resource = args.first().map_or("", String::as_str);
    need_resource(resource)?;
    let (id, names) = grant_args(args.get(1..).unwrap_or(&[]))?;
    let f = ctx.file(resource);
    if !f.is_file() {
        // gate: none
        return Err(die(
            1,
            format!("agent-hold: {resource} is not held, nothing to grant"),
        ));
    }
    let clean = clean_names(names)?;
    let listed = clean.join(" ");
    if !id.is_empty() {
        human_answer("grant", resource, &id, &f, &clean)?;
    } else if field(&f, "by") == "human" {
        return Err(die(1, format!("agent-hold grant: the human set {resource}, so only the human grants on it (--ask <id>: an ask they answered grant, naming {resource} and {listed}). A session it stops posts no grant ask: it puts its item behind the hold (agent-queue requeue <item> --hold {resource}) and ends, and the release starts it again")));
    }
    let (granted, asks) = granted_lists(
        &field(&f, "granted"),
        &field(&f, "granted_ask"),
        &clean,
        &id,
    );
    super::fm_set(&f, &[("granted", &granted), ("granted_ask", &asks)])?;
    let via = if id.is_empty() {
        String::new()
    } else {
        format!(" (ask {id})")
    };
    notify(&[
        "-p",
        "normal",
        "-t",
        &format!("go: {resource}"),
        &format!("granted {listed}{via}; the rest stay held"),
    ]);
    audit(
        &default_by(),
        "hold.granted",
        resource,
        &format!("{listed}{via}"),
    );
    println!("granted: {resource} for {granted}{via}");
    Ok(0)
}
