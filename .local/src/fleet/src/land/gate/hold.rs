//! The holds a landing waits behind. The land stage's hold (`agent-hold set land`) refuses every merge it does not
//! grant. A hold whose `--scope` covers a file the PR changes (its repo, or a path in it) refuses that merge,
//! whatever project the item is from, unless the hold grants the item (its row, epic or plan: `agent-queue
//! grant-names`) or this session. Read before the checks and again on the head that would merge, so a hold set during
//! the wait still stops it. A repo no scope names costs no file read; a file list or a hold that cannot be read, or a
//! PR whose repo it cannot name, refuses. Why: home-config #1333, a unity-core-playground row's work, changed
//! apps/ci-runner-governor 40 minutes after the human locked home-config by #hold/ tags on its own rows (2026-11-20,
//! ar-4187).

use std::process::{Command, Stdio};

use super::ctx::{last, piped, run, Ctx};
use super::{die, fail, Gate, Stop};
use crate::land::plumb::lastline;

/// The hold resource set while the private forge cannot be read (`agent-hold set forgejo`).
pub fn pair() -> String {
    crate::var_or("AGENT_LAND_PAIR_HOLD", "forgejo")
}

/// `held: <resource> since ...` without its lead.
fn since(line: &str) -> &str {
    line.strip_prefix("held: ").unwrap_or(line)
}

/// The resource a `held:` line names.
fn resource(line: &str) -> Option<&str> {
    line.strip_prefix("held: ")?.split(' ').next()
}

/// The names a hold's grants know the item by, itself when they cannot be read.
fn grant_names(c: &Ctx) -> Vec<String> {
    if c.item.is_empty() {
        return vec![];
    }
    let r = c.aq(&["grant-names", &c.item]);
    if r.rc != 0 {
        return vec![c.item.clone()];
    }
    r.out.split_whitespace().map(str::to_string).collect()
}

/// `--for <name>...`, nothing for no names.
fn granted(names: &[String]) -> Vec<&str> {
    let lead = (!names.is_empty()).then_some("--for");
    lead.into_iter()
        .chain(names.iter().map(String::as_str))
        .collect()
}

// gate: al-hold-gate
pub fn gate(c: &Ctx) -> Gate {
    let names = grant_names(c);
    let for_names = granted(&names);
    if let Some(out) = crate::dispatch::verbs::stage_line(&c.hold_bin, "land", &for_names) {
        park(c, &out, &names)?;
        let why = since(&out);
        // gate: al-hold-gate
        return fail(
            "hold",
            format!(
                "land is held: {why}. Nothing merged: {}",
                way_out(c, "land")
            ),
        );
    }
    let scopes = scopes(c)?;
    if scopes.is_empty() {
        return Ok(());
    }
    let name = repo_name(c);
    if name.is_empty() {
        // gate: al-hold-gate
        return fail("hold", format!("could not tell #{0}'s repo, and a hold has a --scope, so whether it locks #{0}'s files is unknown; re-run with --repo <owner>/<repo>", c.pr));
    }
    if !scopes
        .lines()
        .any(|l| crate::field(l, 1).eq_ignore_ascii_case(&name))
    {
        return Ok(());
    }
    let files = c.files().or_else(|why| {
        // gate: al-hold-gate
        fail(
            "hold",
            format!(
                "could not read #{}'s changed files ({why}), and a hold scopes {name}; re-run",
                c.pr
            ),
        )
    })?;
    let Err(out) = covers(c, &name, &for_names, &files) else {
        return Ok(());
    };
    park(c, &out, &names)?;
    let res = out.lines().find_map(resource).unwrap_or("");
    let why = out.replace('\n', "; ");
    // gate: al-hold-gate
    fail(
        "hold",
        format!("{why}. Nothing merged: {}", way_out(c, res)),
    )
}

/// Each repo or path a hold in force locks, a line each.
fn scopes(c: &Ctx) -> Gate<String> {
    let (rc, scopes, err) = run(Command::new(&c.hold_bin).arg("scopes").stdin(Stdio::null()));
    if rc != 0 {
        // gate: al-hold-gate
        return fail(
            "hold",
            format!(
                "agent-hold scopes: {}, so whether a hold locks #{}'s files is unknown; re-run",
                lastline(if err.is_empty() { &scopes } else { &err }),
                c.pr
            ),
        );
    }
    Ok(scopes)
}

/// The PR's repo, less its owner.
fn repo_name(c: &Ctx) -> String {
    let full = match c.nwo() {
        Some(r) => r.to_string(),
        None if !c.repo.is_empty() => c.repo.clone(),
        None => agent_core::forge::remote::origin_repo("."),
    };
    full.rsplit('/').next().unwrap_or("").to_string()
}

/// `agent-hold covers`: Err with its lines when a hold locks one of FILES, or it cannot say.
fn covers(c: &Ctx, name: &str, for_names: &[&str], files: &str) -> Result<(), String> {
    let mut cmd = Command::new(&c.hold_bin);
    let (rc, out, err) = piped(
        cmd.args(["covers", name]).args(for_names),
        &format!("{files}\n"),
    );
    if rc == 0 {
        return Ok(());
    }
    let said = [out, err];
    Err(said
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The way out a refusal names when no requeue ran (a hand session, a dry run). The item waits behind the hold and its
/// release starts it again, so no grant ask is named: sessions asked the human for a grant per PR under
/// ar-8003-landings (hSxXoj, 12-09) and finished work waited on those asks for a week.
fn way_out(c: &Ctx, res: &str) -> String {
    let item = if c.item.is_empty() {
        "<item>"
    } else {
        c.item.as_str()
    };
    let res = if res.is_empty() { "<resource>" } else { res };
    format!("put {item} behind it (agent-queue requeue {item} --hold {res}) and end the session: the hold's release starts it again, so post no grant ask")
}

/// Park the item's own session behind the first hold OUT names that stands for it, since no re-run here passes while it
/// stands and an idle lander holds a dispatch slot. A scoped hold parks it until release, even if a later push drops
/// the covered files. Any other landing goes on to the refusal: a hand session, a dry run, a PR not named owner/repo#N
/// (open_pr: could not name it), or a hold that is free for the item or cannot be read.
fn park(c: &Ctx, out: &str, names: &[String]) -> Gate {
    if !c.own_run() || c.nwo().is_none() {
        return Ok(());
    }
    for res in out.lines().filter_map(resource) {
        if let Some(line) = held(c, res, names) {
            // gate: al-hold-gate
            return requeue(c, res, &line, &format!("the hold gate refused #{}", c.pr));
        }
    }
    Ok(())
}

/// RES's hold line while it stands for the item as dispatch reads it (`--no-caller`, its grant NAMES, looked up when
/// none are given); None when it is free, the read fails or there is no item.
pub fn held(c: &Ctx, res: &str, names: &[String]) -> Option<String> {
    if c.item.is_empty() {
        return None;
    }
    let read = if names.is_empty() {
        grant_names(c)
    } else {
        Vec::new()
    };
    check(c, res, &[names, &read].concat())
}

/// RES's hold line while it stands for NAMES (`agent-hold check --no-caller`); None when it is free or the read fails.
fn check(c: &Ctx, res: &str, names: &[String]) -> Option<String> {
    let mut cmd = Command::new(&c.hold_bin);
    cmd.args(["check", res, "--no-caller"])
        .args(granted(&names));
    let (rc, out, err) = run(cmd.stdin(Stdio::null()));
    let line = lastline(if err.is_empty() { &out } else { &err }).to_string();
    (rc == 1).then_some(line)
}

/// The item goes back to the queue behind hold RES, with this PR in `open_pr:` for the next run's brief: exit 6. The
/// requeue is first, so one that fails leaves the item as it was; it is said, and the caller refuses as before.
fn requeue(c: &Ctx, res: &str, line: &str, why: &str) -> Gate {
    let item = &c.item;
    if let Err(e) = c.aq_do(&["requeue", item, "--hold", res]) {
        eprintln!("agent-land: requeueing {item} behind hold {res} failed: {e}");
        return Ok(());
    }
    let r = c.aq(&["set", item, &format!("open_pr=+{}", c.pr_ref)]);
    if r.rc != 0 {
        eprintln!(
            "agent-land: could not record open_pr:{} on {item}: {}",
            c.pr_ref,
            last(&r)
        );
    }
    eprintln!("agent-land: {why} while {}, so no re-run can pass: {item} is requeued behind hold {res} with {} in open_pr:, and dispatch restarts it on release; end this session now (/wind-down, not auto)", since(line), c.pr_ref);
    Err(Stop::Exit(6)) // mechanism: agent-land's handed-off exit
}

/// A read of a dotfiles landing's forges (WHAT) failed, WHY saying why no snapshot stood in for it. While the pair hold
/// stands for the item, that is the outage the hold names and a re-run cannot pass: the item's own session parks it
/// (exit 6), a hand session or a dry run is refused with the requeue command. No hold returns, and the caller refuses
/// as before. Why: on 2026-12-13 sessions died here on the private forge's 403 under the forgejo hold with "re-run",
/// held green PRs for hours each day (ar-9614).
pub fn pair_held(c: &Ctx, what: &str, why: &str) -> Gate {
    let ours = |r: &str| r.ends_with("/.dotfiles") || r.ends_with("/.dotfiles-private");
    let res = pair();
    let Some(line) = c.nwo().filter(|r| ours(r)).and_then(|_| held(c, &res, &[])) else {
        return Ok(());
    };
    stands(c, &res, &line, &format!("{what} failed"), why)
}

/// The hold resource that keeps Rust compiles off this host (`agent-hold set rust-builds`).
pub fn builds() -> String {
    crate::var_or("AGENT_LAND_BUILD_HOLD", "rust-builds")
}

/// A build here is the only way on (WHAT: what was not built, WHY: why no CI build fits): while the build hold stands
/// for the item, or with no item at all, it refuses as `pair_held` does and starts nothing. Why: under the hold the
/// overlay gate still ran cargo for the landed tree on the workstation (ar-12467).
pub fn builds_held(c: &Ctx, what: &str, why: &str) -> Gate {
    let res = builds();
    let line = if c.item.is_empty() {
        check(c, &res, &[])
    } else {
        held(c, &res, &[])
    };
    let Some(line) = line else {
        return Ok(());
    };
    stands(c, &res, &line, what, why)
}

/// LINE says hold RES stands, so WHAT (WHY in parentheses) cannot pass on a re-run: the item's own session goes behind
/// it (exit 6), any other landing, or one whose requeue failed, is refused with the re-run and requeue lines: Ok would
/// read as no hold, and `builds_held`'s caller would then start the build the hold forbids.
fn stands(c: &Ctx, res: &str, line: &str, what: &str, why: &str) -> Gate {
    let why = crate::text::paren(why);
    if c.own_run() {
        requeue(c, res, line, &format!("{what}{why}"))?;
    }
    let item = if c.item.is_empty() {
        "<item>"
    } else {
        c.item.as_str()
    };
    // gate: al-hold-gate
    die(format!("{what} while {}{why}, nothing touched: re-run once it is released, or put {item} behind it (agent-queue requeue {item} --hold {res}) and end the session", since(line)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_line_names_its_resource() {
        assert_eq!(resource("held: land since 1 by x"), Some("land"));
        assert_eq!(resource("agent-hold: no such verb"), None);
        assert_eq!(since("held: land since 1"), "land since 1");
        let none: Vec<&str> = vec![];
        assert_eq!(granted(&[]), none);
        assert_eq!(granted(&["a".into(), "b".into()]), ["--for", "a", "b"]);
    }

    #[test]
    fn a_landing_with_no_item_is_told_which_words_to_fill() {
        let c = Ctx::default();
        assert!(way_out(&c, "").contains("requeue <item> --hold <resource>)"));
        assert_eq!(held(&c, "land", &[]), None);
    }
}
