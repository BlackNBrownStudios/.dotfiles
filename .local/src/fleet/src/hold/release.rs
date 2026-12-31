//! release: end a hold, restoring what `lower` slowed. It touches no ask.

use super::human::human_word;
use super::{
    audit, callers, default_by, die, expired, field, need_resource, notify, oneline, owns_claim,
    Ctx, Run,
};
use std::path::Path;
use std::process::{Command, Stdio};

/// The human's hold ends on the human's word, as it was set on it: a session or sweep that read
/// "only the human releases this" in its reason could still run the release (ar-7723). Their own
/// shell and agent-web's Flow switch are no session, so --by human is their word; a session relays
/// it with --quote, checked as set checks it. A hold past its until is over, so anyone ends it.
/// The note for the audit line when the human's word released it.
fn human_release(
    ctx: &Ctx,
    f: &Path,
    resource: &str,
    by: &str,
    quote: Option<&str>,
) -> Result<Option<String>, i32> {
    if quote.is_some() && (by != "human" || quote == Some("") || !ctx.in_session()) {
        // gate: none
        return Err(die(2, "agent-hold release: --quote is the human's words a session relays, with --by human, from inside a session"));
    }
    if !(field(f, "by") == "human" && field(f, "kind") != "claim" && !expired(f)) {
        return Ok(None);
    }
    if by != "human" {
        return Err(die(1, format!("agent-hold release: the human set {resource} ({}), so only the human releases it: from their own shell or the Flow tab with --by human, or a session relaying their words with --by human --quote '<their words>'", field(f, "reason"))));
    }
    let quote = quote.unwrap_or("");
    human_word(ctx, "release", resource, quote, fleet_base::clock::now())?;
    // The note is written before the audit cuts the line at 200 chars: a long reason cut the
    // human's words off, and a session set the hold again (ar-7393).
    Ok(Some(if ctx.in_session() {
        format!(
            " (on the human's words: {})",
            fleet_store::store::text::cut(quote, 200)
        )
    } else {
        " (--by human, outside any session)".to_string()
    }))
}

fn systemctl(args: &[&str]) -> Command {
    let mut c = Command::new("systemctl");
    c.arg("--user").args(args);
    c
}

/// release's flags: --by, --force and --quote.
fn release_args(rest: &[String]) -> Result<(String, bool, Option<String>), i32> {
    let (mut by, mut force, mut quote) = (String::new(), false, None::<String>);
    let mut i = 0;
    while i < rest.len() {
        let value = || oneline(rest.get(i + 1).map_or("", String::as_str));
        match rest[i].as_str() {
            "--by" => {
                by = value();
                if by.is_empty() {
                    // gate: none
                    return Err(die(2, "agent-hold release: --by needs a value"));
                }
                i += 2;
            }
            "--quote" => {
                let q = value();
                if q.is_empty() {
                    // gate: none
                    return Err(die(2, "agent-hold release: --quote needs a value"));
                }
                quote = Some(q);
                i += 2;
            }
            "--force" => {
                force = true;
                i += 1;
            }
            // gate: none
            a => return Err(die(2, format!("agent-hold release: unknown argument {a}"))),
        }
    }
    Ok((by, force, quote))
}

/// The audit note a claim in force adds, or exit 1 when the caller does not hold it. A claim is one
/// session's: another session's release would free a desktop still being driven (2026-11-06, a
/// session released agent-42's mac-desktop claim, ar-751). A claim whose holder is gone is freed
/// with --force by whoever finds it; the audit line names whose claim it freed. A claim past its
/// until is over, as check reads it, so anyone releases it.
fn claim_note(f: &Path, resource: &str, by: &str, force: bool) -> Result<String, i32> {
    if field(f, "kind") != "claim" || expired(f) {
        return Ok(String::new());
    }
    let holder = field(f, "by");
    if force {
        return Ok(format!(" (forced over {holder}'s claim)"));
    }
    let names = if by.is_empty() {
        callers()
    } else {
        vec![by.to_string()]
    };
    if !owns_claim(f, &names) {
        return Err(die(1, format!("agent-hold release: {resource} is claimed by {holder} since {}: {}. Only its holder releases it, from its own session; --force (audited) only when that session is gone.", field(f, "since"), field(f, "reason"))));
    }
    Ok(if by.is_empty() {
        String::new()
    } else {
        format!(" (released as {by})")
    })
}

/// Restore each unit `lower` slowed; the live ones that could not be, joined by commas.
fn restore_units(lowered: &str, say: &dyn Fn(String)) -> String {
    let mut failed: Vec<&str> = Vec::new();
    for unit in lowered.split([',', ' ', '\t']).filter(|u| !u.is_empty()) {
        // An empty CPUWeight= drops the runtime setting. A pane closed since has no scope left.
        let restored = fleet_base::status(&mut systemctl(&[
            "set-property",
            "--runtime",
            unit,
            "CPUWeight=",
        ]))
        .is_ok_and(|s| s.success());
        if restored {
            say(format!("restored: {unit}"));
            continue;
        }
        let state = fleet_base::output(
            systemctl(&["show", "-p", "LoadState", "--value", unit])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string()
        });
        if state.is_ok_and(|s| s == "not-found") {
            say(format!("gone: {unit}"));
        } else {
            failed.push(unit);
        }
    }
    failed.join(",")
}

/// Touch fleet-dispatch's promote wake (DISPATCH_PROMOTE_WAKE, else the notes state's
/// board.changed), which fleet-promote.path watches, so the board rows a lifted hold readies are
/// promoted now. Best effort, as the wake is.
fn promote_wake() {
    let f = agent_core::paths::state_dir("DISPATCH_PROMOTE_WAKE", "notes/board.changed");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::File::options()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|w| w.set_modified(std::time::SystemTime::now()));
}

/// The hold is gone: wake dispatch, clear its page, post GO and audit it.
fn released(ctx: &Ctx, resource: &str, reason: &str, note: &str) {
    // A lifted hold is what held starts back: wake dispatch rather than wait for the timer, and,
    // when another machine holds the fleet lease, have it pull the release (a kick skips itself
    // off the holder).
    crate::ask::sys::dispatch_wake(&format!("agent-hold release {resource}"));
    promote_wake();
    if fleet_store::store::shared(&ctx.root) {
        crate::ask::sys::dispatch_lib("release-holder", "");
    }
    notify(&["clear", "-i", &format!("hold:{resource}")]);
    notify(&[
        "-p",
        "low",
        "-t",
        &format!("go: {resource}"),
        &format!("released (was: {reason})"),
    ]);
    let to = match note.strip_prefix(' ').unwrap_or(note) {
        "" => format!("was: {reason}"),
        n => format!("{n}; was: {reason}"),
    };
    audit(&default_by(), "hold.released", resource, &to);
}

/// Remove the hold; when it covered one still in force (write's cover), that one stands again in
/// its place, and the line naming it is returned.
fn end_hold(f: &Path, resource: &str, was: &str, note: &str) -> Option<String> {
    let under = crate::base64::decode(&field(f, "under"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|t| super::text::field_of(t, "resource") == resource)
        .filter(|t| {
            let u = super::text::field_of(t, "until");
            !super::text::expired_at(
                &u,
                fleet_base::clock::epoch_of(&u),
                fleet_base::clock::now(),
            )
        });
    if let Some(text) = under {
        if super::write::replace(f, &text).is_ok() {
            let (by, reason) = (field(f, "by"), field(f, "reason"));
            notify(&["clear", "-i", &format!("hold:{resource}")]);
            let note = match note.strip_prefix(' ').unwrap_or(note) {
                "" => String::new(),
                n => format!("{n}; "),
            };
            audit(
                &default_by(),
                "hold.released",
                resource,
                &format!("{note}{by}'s hold stands again; was: {was}"),
            );
            return Some(format!(
                "kept: {resource}, held by {by}: {reason} (kblab hold release {resource})"
            ));
        }
    }
    let _ = fleet_store::store::set::locked(f, false, || match std::fs::remove_file(f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    });
    None
}

/// Exit 1 on a claim in force the caller does not hold, unless --force. `quiet`: print nothing on
/// stdout (a claim's takeover of a hold past its until).
pub(super) fn release(ctx: &Ctx, args: &[String], quiet: bool) -> Run {
    let resource = args.first().map_or("", String::as_str);
    need_resource(resource)?;
    let (by, force, quote) = release_args(args.get(1..).unwrap_or(&[]))?;
    let say = |s: String| {
        if !quiet {
            println!("{s}");
        }
    };
    let f = ctx.file(resource);
    if !f.is_file() {
        // gate: none
        return Err(die(1, format!("agent-hold: {resource} is not held")));
    }
    let (reason, roster) = (field(&f, "reason"), field(&f, "roster"));
    let mut note = claim_note(&f, resource, &by, force)?;
    if let Some(n) = human_release(ctx, &f, resource, &by, quote.as_deref())? {
        note = n;
    }
    // The hold file is the only record of what is still lowered, so it stays until each live
    // unit is restored.
    let failed = restore_units(&field(&f, "lowered"), &say);
    if !failed.is_empty() {
        let _ = super::fm_set(&f, &[("lowered", &failed)]);
        eprintln!("agent-hold release: could not restore {failed}; {resource} stays held, release it again");
        return Ok(1);
    }
    if let Some(kept) = end_hold(&f, resource, &reason, &note) {
        say(kept);
        return Ok(0);
    }
    released(ctx, resource, &reason, &note);
    say(format!("released: {resource}"));
    // Printed so the caller can send GO to exactly the sessions that were told to stop.
    if !roster.is_empty() {
        say(format!("roster: {roster}"));
    }
    Ok(0)
}
