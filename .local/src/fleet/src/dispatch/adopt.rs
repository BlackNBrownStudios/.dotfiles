//! `fleet-dispatch adopt-prs [--dry-run]`, native: give each stranded or blocked PR that no queue
//! item names (bench/prs.rs owners, which reads the PR's body too, ar-11358) the owner own_parked_pr gives a parked one: a queued oneshot item stamped pr:,
//! pr_owner and `<owner>_tries: 1 <head>[ conflict]`, so its brief (brief.rs) is land
//! (green, or in conflict with its base) or fix_ci (red), and once that session parks it in
//! review/, own_parked_pr's tries and escalation carry it. On 2026-11-28 34 of the 43 stranded PRs
//! had no item, and only a red session working the whole pile by hand ever owned one, so the pile
//! grew back after each (ar-4011). A blocked PR (idle past pr_blocked_h_max on a conflict or a red)
//! is the same PR sooner, and pr-blocked tripped on it with nobody to own it (ar-9893).
//!
//! It reads the PRs from the bench store's report (bench_store::prs), which the probe that tripped the
//! watch wrote, and files no owner for one its forge no longer reads as open at the head the
//! report read (head_of) or one a live item has come to own since (unowned).
//!
//! A GitHub PR, or a Forgejo one, which fleet-bench names host/owner/repo#N: its item records the
//! host/owner/repo#N, so a worker cannot read its GitHub mirror's same number. A PR on neither forge is left alone. A
//! PR whose item (pr_item_slug) exists in any state has had its owner: it stays on the watch for a
//! red session, never adopted twice. Once it queues any owner it rechecks each of ADOPT_WATCHES
//! (recheck), as agent-land does on an adopted PR's merge (watch_gate_adopt). The pass runs it once
//! a probe of one of them (adopt_due, lib/adopt.sh).
//!
//! A blocked PR whose owner is an item returned to its board row (queue::returned) gets a keeper:
//! a fix-ci item `<pr slug>-keep-<head>` stamped `keeps: <returned slug>`, which fixes the conflict or
//! red on the PR's branch and parks in review. It never lands the PR: the returned item does, once its
//! row's gate clears and the row's promote reopens it (own_parked_pr holds a green keeper, and drops it as
//! that item's twin once it runs). With no keeper the PR sat in conflict until the gate cleared, and 21 of
//! the 29 PRs pr-blocked named on 2026-12-31 were such returned rows (ar-12812). One keeper per head, and
//! none while any live item owns the PR (unowned). A red Forgejo PR gets none while that row is gated on an
//! open blocker (stacked): each push gave it a new keeper that found nothing of the branch's to fix (ar-12972).

use super::blocker::forgejo_blocker;
use super::scope::workflow_scope;
use super::stage::hash6;
use super::sys::{
    self, forge_pr, item_state, last_line, logline, map_path, pr_dir, ref_forge, show, split_ref,
    TOOL,
};
use crate::ask::sys::{run, Opt};
use crate::dispatch::key_text;
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use fleet_store::dispatch_conf::{Conf, EX_CONFIG};

/// What the verb reads before it adopts anything: the try cap its note names, the off projects
/// and the watches it rechecks.
struct Ctx {
    tries: String,
    off: String,
    watches: String,
    dry: bool,
}

/// One PR fleet-bench lists with no owner, or with a returned owner a keeper works for, as its row reads.
struct Pr {
    full: String,
    /// The returned item a keeper keeps the PR mergeable for; None for a PR with no owner.
    keeps: Option<String>,
    url: String,
    head: String,
    checks: String,
    mergeable: String,
    title: String,
    class: String,
}

pub fn verb(args: &[String]) -> i32 {
    let cx = match context(args) {
        Ok(cx) => cx,
        Err((why, rc)) => {
            say(TOOL, &why);
            return rc;
        }
    };
    if !cx.dry {
        stamp_probe();
    }
    let prs = match rows() {
        Ok(prs) => prs,
        Err(e) => {
            say(
                TOOL,
                &format!(
                    "adopt-prs: fleet-bench prs could not be read, so no PR was adopted ({e})"
                ),
            );
            return 1;
        }
    };
    let mut adopted = false;
    for pr in &prs {
        adopted |= adopt(&cx, pr);
    }
    if adopted {
        recheck(&cx.watches);
    }
    0
}

/// lease_guard and forge_ready: a verb that writes the queue or the boards runs on the lease holder alone,
/// with a forge reader built; else the line to say and its exit.
pub(super) fn ready(verb: &str) -> Result<(), (String, i32)> {
    lease_held(verb)?;
    forge_ready(verb)
}

/// lease_guard: this machine holds the fleet lease; else the line to say and fleet-lease's rc (1 another machine
/// holds it, 2 this machine cannot tell).
pub(super) fn lease_held(verb: &str) -> Result<(), (String, i32)> {
    lease_check(verb, "held")
}

/// `fleet-lease <sub>` for `verb`: `held` only reads the lease, `fleet-dispatch` takes it when it is free (the
/// gate every singleton unit has: a run pass or a kick).
pub(super) fn lease_check(verb: &str, sub: &str) -> Result<(), (String, i32)> {
    let lease = run(
        &["fleet-lease", sub],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !lease.ok() {
        let said = format!("{}{}", lease.out, lease.err);
        let said = said.trim_end_matches('\n');
        let said = said.strip_prefix("fleet-lease: ").unwrap_or(said);
        return Err((format!("{verb}: {said}"), lease.code));
    }
    Ok(())
}

/// forge_ready: the fleet-forge reader is built; else the line to say and exit 1.
pub(super) fn forge_ready(verb: &str) -> Result<(), (String, i32)> {
    // forge_ready: past the lease an unbuilt fleet-forge stops it, or ref-forge would read every
    // Forgejo repo as GitHub. The bin is this one's sibling, as lib/origin-repo.sh finds it.
    let forge = fleet_base::checkout::own_exe().map_or_else(
        |_| "fleet-forge".into(),
        |e| e.with_file_name("fleet-forge"),
    );
    let ready = run(
        &[&forge.to_string_lossy(), "hosts"],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !ready.ok() {
        let why = Some(last_line(&ready)).filter(|w| !w.is_empty());
        let why = why.unwrap_or_else(|| format!("fleet-forge is not built at {}", forge.display()));
        return Err((format!("{verb}: {why}"), 1));
    }
    Ok(())
}

/// The conf, the off list, the lease, the forge client and the arguments, in the bash's order: a
/// conf that lost a key exits 78 before anything runs, a lease held elsewhere with fleet-lease's rc,
/// an unbuilt fleet-forge with 1.
fn context(args: &[String]) -> Result<Ctx, (String, i32)> {
    let conf = |e: String| (e, EX_CONFIG);
    let tries = Conf::load()
        .and_then(|c| c.need("DISPATCH_FIX_TRIES"))
        .map_err(conf)?;
    let off = crate::switches::off_list().map_err(|e| conf(format!("adopt-prs: {e}")))?;
    let watches = fleet_store::queue::redclose::adopt_watches().join(" ");
    ready("adopt-prs")?;
    let dry = match args {
        [] => false,
        [a] if a == "--dry-run" => true,
        _ => return Err(("usage: fleet-dispatch adopt-prs [--dry-run]".into(), 2)),
    };
    Ok(Ctx {
        tries,
        off,
        watches,
        dry,
    })
}

/// Touch `$DIR/adopt-prs` before the read, so a read that fails waits for the next probe too, never
/// every pass (passentry.rs adopt_due reads its time). A dir it cannot make or a stamp it cannot write is the
/// next pass's adoption again, as the bash's `mkdir -p && touch` under `|| :` was.
fn stamp_probe() {
    let dir = sys::dir();
    let _ = std::fs::create_dir_all(&dir);
    let f = std::fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join("adopt-prs"));
    if let Ok(f) = f {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// The stranded and blocked PRs with no owner in fleet-bench's last report, and the blocked ones a
/// returned item owns (keeps_for); Err when there is none to act on.
fn rows() -> Result<Vec<Pr>, String> {
    let v = crate::bench_store::prs::read()?;
    let Value::Arr(prs) = v.at("prs") else {
        return Err("prs.json: no prs".into());
    };
    // gsub("[\r\n\u001f]+"; " "): each run of line breaks and unit separators one space.
    let one_line = |s: String| {
        let (mut out, mut sep) = (String::with_capacity(s.len()), false);
        for ch in s.chars() {
            let brk = matches!(ch, '\r' | '\n' | '\x1f');
            if !brk {
                out.push(ch);
            } else if !sep {
                out.push(' ');
            }
            sep = brk;
        }
        out
    };
    Ok(prs
        .iter()
        .filter(|p| matches!(p.at("class").as_str(), Some("stranded" | "blocked")))
        .filter(|p| matches!(p.at("owner"), Value::Null) || keeps_for(p).is_some())
        .map(|p| Pr {
            keeps: keeps_for(p),
            full: json::join_cell(p.at("ref")),
            url: key_text(p, "url"),
            head: key_text(p, "head"),
            checks: key_text(p, "checks"),
            mergeable: key_text(p, "mergeable"),
            title: one_line(key_text(p, "title")),
            class: key_text(p, "class"),
        })
        .collect())
}

/// The returned item a blocked PR's keeper works for: the report's owner, when it is an item returned
/// to its board row (bench/prs.rs owners puts `returned`) that no agent-hold holds (`held`: a paused item's
/// PR stays parked, as own_parked_pr's tag_held keeps it). A returned keeper names the item it keeps (`keeps`),
/// so a new head's keeper works for that item, never for the old keeper (ar-13416). None for any other PR.
fn keeps_for(p: &Value) -> Option<String> {
    let o = p.at("owner");
    let returned = matches!(o.at("returned"), Value::Str(_)) && *o.at("held") == Value::Null;
    (p.at("class").as_str() == Some("blocked") && returned)
        .then(|| ["keeps", "slug"].map(|k| key_text(o, k)))
        .and_then(|names| names.into_iter().find(|s| !s.is_empty()))
}

/// A keeper's owner and the try's suffix: fix-ci for a conflict or a red, since it lands nothing; None
/// for a PR it has nothing to fix on.
fn keeper_owner(mergeable: &str, checks: &str) -> Option<(&'static str, &'static str)> {
    match owner_of(mergeable, checks)? {
        ("land", " conflict") => Some(("fix", " conflict")),
        ("fix", why) => Some(("fix", why)),
        _ => None,
    }
}

/// The ref an adopt item records, including a Forgejo PR's host; None on neither forge.
pub fn adopt_ref(full: &str, url: &str) -> Option<String> {
    let mut parts = full.splitn(3, '/');
    let (_, _, rest) = (parts.next(), parts.next(), parts.next());
    if rest.is_some_and(|r| r.contains('#')) {
        return Some(full.to_string());
    }
    url.starts_with("https://github.com/")
        .then(|| full.to_string())
}

/// The owner own_parked_pr would give it and the try's suffix: a conflict needs its base merged in
/// first, whatever its checks read; None while its checks still run or it has none.
pub fn owner_of(mergeable: &str, checks: &str) -> Option<(&'static str, &'static str)> {
    if mergeable == "CONFLICTING" {
        return Some(("land", " conflict"));
    }
    match checks {
        "FAILURE" | "ERROR" => Some(("fix", "")),
        "SUCCESS" => Some(("land", "")),
        _ => None,
    }
}

/// The project whose checkout here holds `repo` (owner/name); None when no project claims it.
fn project_of(repo: &str) -> Option<String> {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let reg = project_map::Registry::from_path(&map_path())?;
    let project = reg.canonical(name);
    let mapped = reg.repo_path(&project).is_some_and(|p| !p.is_empty());
    (mapped && !project.is_empty()).then_some(project)
}

/// Adopt one PR: true once its owner item is queued and stamped.
fn adopt(cx: &Ctx, pr: &Pr) -> bool {
    let Some(rf) = adopt_ref(&pr.full, &pr.url) else {
        return false;
    };
    let Some((owner, why, slug)) = pick(pr, &rf) else {
        return false;
    };
    let label = if owner == "fix" { "fix-ci" } else { owner };
    let class = &pr.class;
    let Some(project) = covered(cx, &rf, class) else {
        return false;
    };
    if !item_state(&slug).is_empty() || !unowned(&rf, class) {
        return false;
    }
    if why.is_empty() && stacked(pr, &rf, &project) {
        return false;
    }
    if cx.dry {
        let kept = kept_text(pr.keeps.as_deref());
        println!("would adopt {rf} as {slug} ({label}{why}{kept})");
        return false;
    }
    let head = match head_of(pr, &rf, &project) {
        Ok(h) => h,
        Err(e) => {
            logline(&format!(
                "adopt-prs: PR {} is {class}, but {e}; the next probe tries again",
                pr.full
            ));
            return false;
        }
    };
    let Some(it) = queue(&rf, &pr.title, &project, &slug, pr.keeps.as_deref()) else {
        return false;
    };
    let o = Own {
        slug: &slug,
        rf: &rf,
        owner,
        try1: &format!("{head}{why}"),
        class,
        keeps: pr.keeps.as_deref(),
    };
    record(cx, &it, &o, &project, &head)
}

/// Stamps an adopted item, then logs it, files its chain event and prints it; false when the stamp failed.
fn record(cx: &Ctx, it: &Value, o: &Own, project: &str, head: &str) -> bool {
    if !stamp(cx, it, o) {
        return false;
    }
    let (slug, rf, class) = (o.slug, o.rf, o.class);
    let label = if o.owner == "fix" { "fix-ci" } else { o.owner };
    let kept = kept_text(o.keeps);
    logline(&format!(
        "adopt-prs: queued {slug} to {label} {class} PR {rf}{kept}"
    ));
    let key = row_key(it);
    fleet_store::queue::itemevent::chain_event(
        "dispatch",
        "requeued",
        project,
        &requeued_text(class, label, o.keeps),
        &[
            ("--item", slug),
            ("--id", &key),
            ("--pr", rf),
            ("--sha", head),
            ("--by", TOOL),
        ],
    );
    println!("adopted {rf} as {slug} ({label}{kept})");
    true
}

/// No live queue item owns PR `rf` now, by the queue's own rule (`owner-check`, a land step counted as
/// `fleet-bench prs` counts it): the report can be hours old, and a session may have taken the PR
/// under another slug since. A queue that cannot be read is no yes; the next probe tries again.
fn unowned(rf: &str, class: &str) -> bool {
    let r = sys::queue_read(&["owner-check", "--land-steps", "--pr", rf]);
    if r.ok() {
        return true;
    }
    let why = r.out.split('\t').nth(1).map_or_else(
        || format!("its owner could not be read ({})", last_line(&r)),
        |slug| format!("{slug} owns it since the report"),
    );
    logline(&format!("adopt-prs: PR {rf} is {class}, but {why}"));
    false
}

/// A red PR whose returned item waits on an open blocker (forgejo_blocker), logged: it gets no keeper until
/// that clears. A conflict is the branch's own, so the caller asks this of a red alone.
fn stacked(pr: &Pr, rf: &str, project: &str) -> bool {
    let Some(on) = pr
        .keeps
        .as_deref()
        .and_then(show)
        .and_then(|kept| forgejo_blocker(rf, project, &kept))
    else {
        return false;
    };
    logline(&format!(
        "adopt-prs: PR {rf} is {}, but it is stacked on {on}, still open; no fix-ci until that clears",
        pr.class
    ));
    true
}

/// The project a worker covers that holds PR `rf`'s repo; None, with the log line saying why, for a
/// repo no project maps or a project on the off list. An off project gets no session from a probe
/// either: its PR waits for the human or the project's return. A backfill project's PR is adopted:
/// its work already started.
fn covered(cx: &Ctx, rf: &str, class: &str) -> Option<String> {
    let Some(project) = project_of(split_ref(rf).0) else {
        logline(&format!(
            "adopt-prs: PR {rf} is {class}, but no project here maps its repo"
        ));
        return None;
    };
    if format!(" {} ", cx.off).contains(&format!(" {project} ")) {
        let why = crate::switches::off_why(&project);
        logline(&format!("adopt-prs: PR {rf} is {class}, but {why}"));
        return None;
    }
    Some(project)
}

/// The head of a PR still open at the report's head. A Forgejo ref must retain its host through
/// the shared reader, including on a worker whose checkout only has the GitHub mirror.
fn head_of(pr: &Pr, rf: &str, project: &str) -> Result<String, String> {
    let full = pr.full.as_str();
    let dir = pr_dir(rf, project);
    if full.matches('/').count() == 2 && ref_forge(rf, &dir).1 != split_ref(full).0 {
        return Err(format!(
            "the forge lookup did not confirm {}, so its ref could read another forge",
            split_ref(full).0
        ));
    }
    let open_head = "select(.state == \"OPEN\") | .headRefOid";
    let r = forge_pr(&["view", rf, &dir, "state,headRefOid", open_head], false);
    let head = r.out.trim().to_string();
    if !r.ok() || head.is_empty() {
        return Err("it is no longer open, or its forge did not give its head".into());
    }
    if head != pr.head {
        return Err(
            "its head is not the one the report read, so its checks there say nothing of it".into(),
        );
    }
    Ok(head)
}

/// File the owner item; its JSON once filed (`{}` when the queue then shows none), None with the
/// refusal said. A refusal (5 a board-only add, 6 a board refusal) is this PR's alone: the next
/// PR is still tried.
fn queue(rf: &str, title: &str, project: &str, slug: &str, keeps: Option<&str>) -> Option<Value> {
    let task = match keeps {
        Some(k) => format!(
            "chore(review): keep returned PR {rf} mergeable for {k}\n\nPR {rf} ({title}) is in conflict with its base or red, and its item {k} went back to its board row, where it waits on that row's gate. Fix the conflict or the red on the PR's own branch with fix-ci and push. Never merge or close it: {k} lands it once its row's gate clears.\n"
        ),
        None => format!(
            "chore(review): land or close stranded PR {rf}\n\nPR {rf} ({title}) sat idle with no queue item, and its session has ended. Land it (fix-ci on a red or a conflict, then agent-land), or close it with a one-line comment naming what superseded it. Never close one whose branch holds work not on its base.\n"
        ),
    };
    let words = [
        "add",
        "--project",
        project,
        "--slug",
        slug,
        "--tags",
        "adopt",
        "--from",
        "auto:adopt",
    ];
    let add = sys::queue(&words).stdin(&task);
    let r = sys::call_ran(add.env("AGENT_QUEUE_START", "0"));
    if !r.ok() {
        say(
            TOOL,
            &format!(
                "adopt-prs: could not queue {slug} for {rf}: {}",
                last_line(&r)
            ),
        );
        return None;
    }
    Some(show(slug).unwrap_or_else(|| Value::obj(vec![])))
}

/// The owner adopt stamps on one filed item.
struct Own<'a> {
    slug: &'a str,
    rf: &'a str,
    owner: &'a str,
    try1: &'a str,
    class: &'a str,
    keeps: Option<&'a str>,
}

/// Stamp the owner on the filed item; one the queue will not stamp is cancelled, false.
fn stamp(cx: &Ctx, it: &Value, o: &Own) -> bool {
    let (slug, rf, owner, try1, class) = (o.slug, o.rf, o.owner, o.try1, o.class);
    let label = if owner == "fix" { "fix-ci" } else { owner };
    let mut words: Vec<String> = vec!["set".into(), slug.into()];
    words.push(format!("pr={rf}"));
    words.push(format!("pr_owner={owner}"));
    words.push(format!("{owner}_tries=1 {try1}"));
    words.push("mode=oneshot".into());
    // A tier-3 lander runs on claude, as own_parked_pr's does: agent-land asks it for /code-review high.
    if owner == "land" && tier(slug) == "3" {
        words.push("agent=claude".into());
    }
    if let Some(tags) = workflow_scope(it, rf) {
        words.push(format!("tags={tags}"));
    }
    let whose = match o.keeps {
        Some(k) => {
            words.push(format!("keeps={k}"));
            format!("of {k}, returned to its row")
        }
        None => "with no item".to_string(),
    };
    words.push(format!(
        "note=PR {rf} {class} {whose}; {label} try 1 of {}",
        cx.tries
    ));
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    if sys::queue_quiet(sys::queue(&w).env("AQ_PR_PROVEN", "1")) == 0 {
        return true;
    }
    say(
        TOOL,
        &format!("adopt-prs: queued {slug} but could not stamp its PR {rf}, so it is cancelled"),
    );
    let why = format!("adopt-prs could not stamp its PR {rf}");
    sys::cancel_item(slug, &why);
    false
}

/// The item's tier as `fleet-dispatch item-tier` prints it, the gate agent-land checks at land;
/// "3" when it cannot be read, as agent-land's review gate counts an unreadable tier.
fn tier(slug: &str) -> String {
    let Ok(exe) = fleet_base::checkout::own_exe() else {
        return "3".into();
    };
    let exe = exe.to_string_lossy();
    let t = run(&[exe.as_ref(), "item-tier", slug], &Opt::quiet())
        .out
        .trim()
        .to_string();
    if t.is_empty() {
        "3".into()
    } else {
        t
    }
}

/// chain_row_key: the key of the board row the item works, its row: else a from: board:, past
/// the profile; empty for none.
pub fn row_key(it: &Value) -> String {
    let row = key_text(it, "row");
    let row = if row.is_empty() {
        key_text(it, "from")
            .strip_prefix("board:")
            .unwrap_or("")
            .to_string()
    } else {
        row
    };
    row.split_once(':')
        .map_or(row.clone(), |(_, k)| k.to_string())
}

/// Recheck each of ADOPT_WATCHES now that owners are queued, so the TRIP of the probe that made it
/// due drops the PRs they own within the recheck, not at the next probe. Why: adopt-prs owned
/// platform#1809 and .dotfiles#6074 at 19:52Z, pr-stranded kept the TRIP of its 19:43Z probe, and
/// triage at 20:18Z reopened ar-10386 for PRs already owned. It runs as its own transient unit, so
/// the pass never holds its lock through the rechecks (one took 13 s with the Sentinel lock free,
/// 2026-12-18), and the unit outlives the pass's oneshot cgroup. The unit touches the adopt stamp
/// after the rechecks, so they are no new probe for adopt_due. A unit still running from an
/// earlier pass makes the start fail: that recheck covers this one.
fn recheck(watches: &str) {
    let stamp = sys::dir().join("adopt-prs").to_string_lossy().into_owned();
    let words = sys::unit_words(
        "fleet-dispatch-adopt-recheck",
        &[],
        &[
            "bash",
            "-c",
            r#"for w in $1; do watch-companion-loop recheck "$w" >/dev/null 2>&1; done; touch "$2""#,
            "_",
            watches,
            &stamp,
        ],
    );
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if !run(&words, &Opt::silent()).ok() {
        logline(&format!("adopt-prs: the recheck of {watches} did not start (its unit still running, or no user systemd), so the next probe reads them"));
    }
}

/// pr-<owner>-<repo>-<N>, lowercase, each run of characters outside [a-z0-9-] one `-`: the item
/// adopt-prs files for PR <N> of <owner>/<repo>, one per PR. Past 40 (agent-queue's slug cut) the
/// name is cut and a hash of the repo keeps two repos apart, the number whole at the end.
pub fn pr_item_slug(repo: &str, n: &str) -> String {
    let repo = agent_core::forge::remote::url_repo(repo);
    let repo = repo.as_str();
    let (owner, name) = repo.split_once('/').unwrap_or((repo, repo));
    let mut s = String::new();
    for ch in format!("pr-{owner}-{name}-{n}")
        .to_ascii_lowercase()
        .chars()
    {
        let ch = if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            ch
        } else {
            '-'
        };
        if !(ch == '-' && s.ends_with('-')) {
            s.push(ch);
        }
    }
    if s.len() <= 40 {
        return s;
    }
    let keep = 40usize.saturating_sub(n.len() + 8);
    let cut = &s[..keep.min(s.len())];
    let cut = cut.strip_suffix('-').unwrap_or(cut);
    format!("{cut}-{}-{n}", hash6(repo))
}

/// What adopt-prs files for a PR: its owner, the try's suffix and the item's slug. A returned item's PR
/// gets a keeper (fix-ci only, one per head); any other gets the PR's own item.
fn pick(pr: &Pr, rf: &str) -> Option<(&'static str, &'static str, String)> {
    let (repo, n) = split_ref(rf);
    match pr.keeps {
        Some(_) => keeper_owner(&pr.mergeable, &pr.checks)
            .map(|(o, w)| (o, w, keeper_slug(repo, n, &pr.head))),
        None => owner_of(&pr.mergeable, &pr.checks).map(|(o, w)| (o, w, pr_item_slug(repo, n))),
    }
}

/// " for <item>" after a keeper's PR in adopt-prs' lines, nothing after any other.
fn kept_text(keeps: Option<&str>) -> String {
    keeps.map_or(String::new(), |k| format!(" for {k}"))
}

/// The chain event's text for an adopted PR.
fn requeued_text(class: &str, label: &str, keeps: Option<&str>) -> String {
    match keeps {
        Some(k) => format!("{class} PR of {k}, returned to its row: {label} try 1"),
        None => format!("{class} PR with no item: {label} try 1"),
    }
}

/// A keeper's slug: the PR's own (pr_item_slug), which the returned item may hold, then `-keep-` and the
/// head's first 7 characters, so each head gets one keeper and a head it could not fix gets no second.
fn keeper_slug(repo: &str, n: &str, head: &str) -> String {
    let short: String = head.chars().take(7).collect();
    format!("{}-keep-{short}", pr_item_slug(repo, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keeper_works_for_the_returned_item_never_for_a_returned_keeper() {
        let keeps = |owner: &str| {
            let pr = format!(r#"{{"class":"blocked","owner":{owner}}}"#);
            keeps_for(&json::parse(&pr).unwrap())
        };
        let item = r#"{"slug":"tr-717","state":"done","returned":"trader:tr-717"}"#;
        assert_eq!(keeps(item).as_deref(), Some("tr-717"));
        let keeper = r#"{"slug":"pr-o-r-29-keep-e60b47c","state":"done","returned":"trader:tr-9","keeps":"tr-717"}"#;
        assert_eq!(keeps(keeper).as_deref(), Some("tr-717"));
        // NEGATIVE CONTROLS: a live owner, and a returned one an agent-hold holds
        assert_eq!(
            keeps(r#"{"slug":"x","state":"review","keeps":"tr-717"}"#),
            None
        );
        assert_eq!(
            keeps(r#"{"slug":"x","returned":"t:1","held":"hold/x"}"#),
            None
        );
    }

    #[test]
    fn a_forgejo_ref_keeps_its_host_and_a_github_one_itself() {
        assert_eq!(
            adopt_ref("git.example/o/r#5", "https://git.example/o/r/pulls/5").as_deref(),
            Some("git.example/o/r#5")
        );
        assert_eq!(
            adopt_ref("o/r#5", "https://github.com/o/r/pull/5").as_deref(),
            Some("o/r#5")
        );
        assert_eq!(adopt_ref("o/r#5", "https://elsewhere/o/r/5"), None);
        assert_eq!(adopt_ref("", ""), None);
    }

    #[test]
    fn a_conflict_is_a_landing_whatever_its_checks_and_pending_checks_wait() {
        assert_eq!(
            owner_of("CONFLICTING", "FAILURE"),
            Some(("land", " conflict"))
        );
        assert_eq!(owner_of("MERGEABLE", "ERROR"), Some(("fix", "")));
        assert_eq!(owner_of("UNKNOWN", "SUCCESS"), Some(("land", "")));
        assert_eq!(owner_of("MERGEABLE", "PENDING"), None);
        assert_eq!(owner_of("", ""), None);
    }

    #[test]
    fn a_blocked_pr_of_a_returned_item_gets_a_keeper_for_that_item_and_no_other_pr_does() {
        let pr = |s: &str| json::parse(s).unwrap();
        let back = r#""owner":{"slug":"ar-1","state":"done","returned":"agent-runtime:ar-1"}"#;
        assert_eq!(
            keeps_for(&pr(&format!(r#"{{"class":"blocked",{back}}}"#))).as_deref(),
            Some("ar-1")
        );
        // NEGATIVE CONTROLS: a stranded one, a live owner, a held one, no owner
        assert_eq!(
            keeps_for(&pr(&format!(r#"{{"class":"stranded",{back}}}"#))),
            None
        );
        let live = r#"{"class":"blocked","owner":{"slug":"ar-1","state":"running"}}"#;
        assert_eq!(keeps_for(&pr(live)), None);
        let held = r#"{"class":"blocked","owner":{"slug":"ar-1","state":"done","returned":"b:ar-1","held":"hold/x"}}"#;
        assert_eq!(keeps_for(&pr(held)), None);
        assert_eq!(keeps_for(&pr(r#"{"class":"blocked","owner":null}"#)), None);
    }

    #[test]
    fn a_keeper_fixes_a_conflict_or_a_red_and_takes_no_green() {
        assert_eq!(
            keeper_owner("CONFLICTING", "SUCCESS"),
            Some(("fix", " conflict"))
        );
        assert_eq!(keeper_owner("MERGEABLE", "FAILURE"), Some(("fix", "")));
        assert_eq!(keeper_owner("MERGEABLE", "SUCCESS"), None);
        assert_eq!(keeper_owner("MERGEABLE", "PENDING"), None);
        assert_eq!(
            keeper_slug("Kblack0610/.dotfiles", "7836", "cc74acafcaf6e89f"),
            "pr-kblack0610-dotfiles-7836-keep-cc74aca"
        );
    }

    #[test]
    fn the_row_key_is_the_row_else_the_board_source_past_its_profile() {
        let it = |s: &str| json::parse(s).unwrap();
        assert_eq!(row_key(&it(r#"{"row":"agent-runtime:ar-1"}"#)), "ar-1");
        assert_eq!(
            row_key(&it(r#"{"from":"board:agent-runtime:ar-2"}"#)),
            "ar-2"
        );
        assert_eq!(row_key(&it(r#"{"from":"auto:adopt"}"#)), "");
        assert_eq!(row_key(&Value::obj(vec![])), "");
    }

    #[test]
    fn a_pr_slug_keeps_the_names_live_items_carry() {
        assert_eq!(
            pr_item_slug("Kblack0610/.dotfiles", "3231"),
            "pr-kblack0610-dotfiles-3231"
        );
        assert_eq!(
            pr_item_slug("Studio/platform", "3231"),
            "pr-studio-platform-3231"
        );
        assert_eq!(pr_item_slug("nodash", "3231"), "pr-nodash-nodash-3231");
        let cut = pr_item_slug("someorganization/a-long-game-repository", "3231");
        assert_eq!(cut, "pr-someorganization-a-long-g-4d6c27-3231");
        let cut = pr_item_slug("abcdefghijklmnopqrstu/vwxyzabcdefghijk", "3231");
        assert_eq!(cut, "pr-abcdefghijklmnopqrstu-vwx-451d9f-3231");
    }

    /// What adopt-prs does with red Forgejo PR game#10 of returned item ar-1, whose row ROW gives, its
    /// gate reading STATE: the slug queued for it, and whether the log says it is stacked.
    fn keeper(row: &str, state: &str, mergeable: &str) -> (bool, bool) {
        let s = fleet_base::test_util::calls::Script::new();
        let scratch = fleet_base::test_util::Scratch::new("adopt-stacked");
        let map = scratch.0.join("map.json");
        std::fs::write(&map, r#"{"paths":{"/r/game":"game"}}"#).unwrap();
        let head = "fedcba9876543210fedcba9876543210fedcba98";
        s.env("DISPATCH_PROJECT_MAP", map.to_str().unwrap())
            .on("agent-queue show pr-o-game-10-keep-fedcba9", 1, "", "")
            .ok(
                "agent-queue show ar-1 ",
                r#"{"slug":"ar-1","state":"done","row":"game:ar-1"}"#,
            )
            .on("agent-queue after-open", 1, "", "")
            .ok(
                "agent-queue gate --json after/ar-2",
                &format!(r#"{{"tag":"after/ar-2","state":"{state}"}}"#),
            )
            .ok("agent-queue", "")
            .ok("notes board --json --id ar-1", row)
            .ok("notes ingest", "")
            .ok("agent-core forge dir", "/r/game")
            .ok("agent-core forge ref-forge", "git.example/o/game")
            .ok("agent-core forge view", head)
            .ok("agent-core", "")
            .ok("logger", "");
        let cx = Ctx {
            tries: "2".into(),
            off: String::new(),
            watches: String::new(),
            dry: false,
        };
        let pr = Pr {
            full: "git.example/o/game#10".into(),
            keeps: Some("ar-1".into()),
            url: "https://git.example/o/game/pulls/10".into(),
            head: head.into(),
            checks: "FAILURE".into(),
            mergeable: mergeable.into(),
            title: "a change".into(),
            class: "blocked".into(),
        };
        adopt(&cx, &pr);
        (
            s.count("agent-queue add --project game --slug pr-o-game-10-keep-fedcba9") == 1,
            s.count("is blocked, but it is stacked on #after/ar-2, still open") == 1,
        )
    }

    #[test]
    fn a_red_forgejo_pr_gets_no_keeper_while_its_row_waits_on_an_open_blocker() {
        let gated = r##"{"rows":[{"id":"ar-1","state":"open","tags":["after/ar-2"]}]}"##;
        assert_eq!(keeper(gated, "pending", "MERGEABLE"), (false, true));
        // NEGATIVE CONTROLS: the blocker closed, a row with no gate, and a conflict, the branch's own
        assert_eq!(keeper(gated, "clear", "MERGEABLE"), (true, false));
        let ungated = r##"{"rows":[{"id":"ar-1","state":"open","tags":["size/m"]}]}"##;
        assert_eq!(keeper(ungated, "pending", "MERGEABLE"), (true, false));
        assert_eq!(keeper(gated, "pending", "CONFLICTING"), (true, false));
    }
}
