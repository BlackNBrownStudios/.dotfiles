//! The verbs that read the holds: check, grants, list, aged, scopes, covers and show.

use super::{
    bad_resource, callers, die, expired, field, hold_kind, in_names, name_of, need_resource,
    owns_claim, Ctx, Run,
};
use std::collections::HashSet;
use std::io::Read;

/// What `check` answers: its exit code, then its stdout and stderr line, if any.
struct Checked {
    rc: i32,
    out: Option<String>,
    err: Option<String>,
}

fn told(rc: i32, err: String) -> Checked {
    Checked {
        rc,
        out: None,
        err: Some(err),
    }
}

/// check's flags: --no-caller, and the work --for names.
fn check_args(rest: &[String]) -> Result<(bool, Vec<String>), String> {
    let (mut nocaller, mut work) = (false, Vec::new());
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--no-caller" => {
                nocaller = true;
                i += 1;
            }
            "--for" => {
                i += 1;
                while i < rest.len() && !rest[i].starts_with("--") {
                    work.push(rest[i].clone());
                    i += 1;
                }
            }
            a => return Err(format!("agent-hold check: unknown argument {a}")),
        }
    }
    Ok((nocaller, work))
}

/// The grant that lets the caller go: a session (matched against the caller's names) first, else
/// every row, epic or plan id of --for (the work asked about) it names.
fn granted_for(granted: &str, me: &[String], work: &[String]) -> Option<String> {
    let mut hit = Vec::new();
    for name in granted.split(',') {
        if in_names(name, me) {
            return Some(name.to_string());
        }
        if in_names(name, work) {
            hit.push(name);
        }
    }
    (!hit.is_empty()).then(|| hit.join(" "))
}

/// check: exit 1 (and print the hold) while held; 0 when free, past its until, or when the caller
/// is granted or holds the claim. --no-caller asks as no session (agent-queue's hold:<resource>
/// asks for a session that does not exist yet), so neither counts. --for names the work asked
/// about (its row, epic and plan ids), and a grant naming any passes, every granted one said, so
/// one call answers a batch of rows (agent-queue gate --all).
fn check(ctx: &Ctx, args: &[String]) -> Checked {
    let resource = args.first().map_or("", String::as_str);
    if let Some(m) = bad_resource(resource) {
        return told(2, m);
    }
    let (nocaller, work) = match check_args(args.get(1..).unwrap_or(&[])) {
        Ok(a) => a,
        Err(m) => return told(2, m),
    };
    let f = ctx.file(resource);
    if !f.is_file() {
        return Checked {
            rc: 0,
            out: None,
            err: None,
        };
    }
    if expired(&f) {
        let until = field(&f, "until");
        return told(
            0,
            format!(
                "expired: {resource} at {until}, released once agent-hold release {resource} runs"
            ),
        );
    }
    let me = if nocaller { Vec::new() } else { callers() };
    if field(&f, "kind") == "claim" && owns_claim(&f, &me) {
        return told(0, format!("claimed: {resource} by {}", field(&f, "by")));
    }
    if let Some(name) = granted_for(&field(&f, "granted"), &me, &work) {
        return told(0, format!("granted: {resource} for {name}"));
    }
    let held = format!(
        "held: {resource} since {} by {}: {}",
        field(&f, "since"),
        field(&f, "by"),
        field(&f, "reason")
    );
    Checked {
        rc: 1,
        out: Some(held),
        err: None,
    }
}

pub(super) fn check_verb(ctx: &Ctx, args: &[String]) -> i32 {
    let c = check(ctx, args);
    if let Some(o) = c.out {
        println!("{o}");
    }
    if let Some(e) = c.err {
        eprintln!("{e}");
    }
    c.rc
}

/// grants: the names the hold in force grants, one a line; nothing when it is free, past its
/// until, or grants none. agent-queue reads it once per listing, so an item under a hold that
/// grants nothing asks no check --for (ar-7706).
pub(super) fn grants(ctx: &Ctx, args: &[String]) -> Run {
    if args.len() != 1 {
        // gate: none
        return Err(die(2, "agent-hold grants: takes one resource"));
    }
    need_resource(&args[0])?;
    let f = ctx.file(&args[0]);
    if f.is_file() && !expired(&f) {
        for name in field(&f, "granted").split(',').filter(|n| !n.is_empty()) {
            println!("{name}");
        }
    }
    Ok(0)
}

pub(super) fn list(ctx: &Ctx, args: &[String]) -> Run {
    let (mut want, mut ended) = ("", false);
    match args.first().map(String::as_str) {
        None | Some("") => {}
        Some("--expired") => {
            if args.len() != 1 {
                // gate: none
                return Err(die(2, "agent-hold list: --expired takes no value"));
            }
            ended = true;
        }
        Some("--kind") => {
            if args.len() != 2 {
                // gate: none
                return Err(die(2, "agent-hold list: --kind takes one value"));
            }
            want = &args[1];
            if !matches!(want, "load" | "resource" | "claim") {
                // gate: none
                return Err(die(
                    2,
                    format!("agent-hold list: --kind is load, resource or claim, not '{want}'"),
                ));
            }
        }
        // gate: none
        Some(a) => return Err(die(2, format!("agent-hold list: unknown argument {a}"))),
    }
    for f in ctx.holds() {
        if expired(&f) != ended || (!want.is_empty() && hold_kind(&f) != want) {
            continue;
        }
        let (g, c) = (field(&f, "granted"), field(&f, "class"));
        let class = if c.is_empty() {
            String::new()
        } else {
            format!("[{c}] ")
        };
        let granted = if g.is_empty() {
            String::new()
        } else {
            format!(" (granted: {g})")
        };
        println!(
            "{}\t{}\t{}\t{class}{}{granted}",
            name_of(&f),
            field(&f, "since"),
            field(&f, "by"),
            field(&f, "reason")
        );
    }
    Ok(0)
}

/// How old a hold by: human set --until released grows before aged pages it: the reminder the
/// human chose for a hold they keep on purpose, where a day's page would be noise (ar-7723).
const HUMAN_RELEASED_AGE_DAYS: &str = "7";

/// aged: one line per standing hold set N days ago or longer (--days, else 1), then how to end it and `page: high`; exit 1 when any. A standing hold is one only the
/// human ends: a resource hold, or any hold by: human. A load hold (the shepherd lifts it) and a
/// claim (it ends with its skill) are exempt, and so is a hold with an until: it ends on its own. A
/// hold by: human with no until was set --until released, and ages to 7 days before it pages. It
/// reads and never releases: a hold with no until ends only by a release, so its age is a page,
/// never a timeout (ask GwQIYE, 2026-11-21). Event-free by necessity: a hold growing old has no
/// event, so the hold-age watch samples it.
pub(super) fn aged(ctx: &Ctx, args: &[String]) -> Run {
    let mut days = "1".to_string();
    let mut hdays = HUMAN_RELEASED_AGE_DAYS.to_string();
    match args.first().map(String::as_str) {
        None | Some("") => {}
        Some("--days") => {
            let d = args.get(1).map_or("", String::as_str);
            if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
                // gate: none
                return Err(die(2, "agent-hold aged: --days takes a whole number"));
            }
            (days, hdays) = (d.to_string(), d.to_string());
        }
        // gate: none
        Some(a) => return Err(die(2, format!("agent-hold aged: unknown argument {a}"))),
    }
    // A day count `test -ge` cannot read leaves every hold out, as it did in the bash.
    let (min, hmin) = (days.parse::<i64>().ok(), hdays.parse::<i64>().ok());
    let now = fleet_base::clock::now();
    let mut n = 0;
    for f in ctx.holds() {
        let (kind, by) = (hold_kind(&f), field(&f, "by"));
        if !(kind == "resource" || (kind != "claim" && by == "human"))
            || !field(&f, "until").is_empty()
        {
            continue;
        }
        // A since no date reads is a hold nobody can age: it shows, since it is as old as anything.
        let since = field(&f, "since");
        let s = if since.is_empty() {
            None
        } else {
            fleet_base::clock::epoch_of(&since)
        };
        let age = (now - s.unwrap_or(0)) / 86_400;
        let floor = if by == "human" { hmin } else { min };
        if floor.is_none_or(|d| age < d) {
            continue;
        }
        n += 1;
        let since = if since.is_empty() {
            "an unreadable time"
        } else {
            &since
        };
        println!(
            "{}: held {age}d, since {since} by {by}: {}",
            name_of(&f),
            field(&f, "reason")
        );
    }
    if n == 0 {
        return Ok(0);
    }
    println!("{n} hold(s) set {days} day(s) ago or longer ({hdays} for one the human set until released); release each that is done (agent-hold release <resource>) or ask its setter; nothing releases them on age");
    println!("page: high");
    Ok(1)
}

/// One --scope entry of a hold in force: its resource, repo, path (`None` for the whole repo) and
/// the names it grants.
struct Scope {
    resource: String,
    repo: String,
    path: Option<String>,
    granted: String,
}

fn scope_rows(ctx: &Ctx) -> Vec<Scope> {
    let mut rows = Vec::new();
    for f in ctx.holds() {
        if expired(&f) {
            continue;
        }
        let (sc, granted) = (field(&f, "scope"), field(&f, "granted"));
        for e in sc.split(',').filter(|e| !e.is_empty()) {
            let (repo, path) = match e.split_once(':') {
                Some((r, p)) => (r, Some(p.to_string())),
                None => (e, None),
            };
            rows.push(Scope {
                resource: name_of(&f),
                repo: repo.to_string(),
                path,
                granted: granted.clone(),
            });
        }
    }
    rows
}

/// scopes: resource, repo, path and granted, tab-separated, for each --scope entry of each hold in
/// force. A whole repo's path is -, since read with IFS=tab folds an empty field into the next one.
pub(super) fn scopes(ctx: &Ctx, args: &[String]) -> Run {
    // gate: none
    if !args.is_empty() {
        return Err(die(2, "agent-hold scopes: takes no argument"));
    }
    for s in scope_rows(ctx) {
        let path = s.path.as_deref().unwrap_or("-");
        println!("{}\t{}\t{path}\t{}", s.resource, s.repo, s.granted);
    }
    Ok(0)
}

/// covers <repo> [--for <id>...] < changed paths: exit 1 with one held: line per hold in force
/// whose scope covers a path (its path, or a file under that directory; a whole-repo entry: any
/// path) of <repo>, compared case-blind, and that check does not pass for the caller or a --for
/// name. Else 0.
pub(super) fn covers(ctx: &Ctx, args: &[String]) -> Run {
    let repo = args.first().map_or("", String::as_str);
    // gate: none
    if repo.is_empty() {
        return Err(die(2, "agent-hold covers: name the repo"));
    }
    let fors: Vec<String> = match args.get(1).map(String::as_str) {
        None | Some("") => Vec::new(),
        Some("--for") => args[1..].to_vec(),
        // gate: none
        Some(a) => return Err(die(2, format!("agent-hold covers: unknown argument {a}"))),
    };
    let files = stdin_paths(std::io::stdin().lock());
    let files = files.trim_end_matches('\n');
    if files.is_empty() {
        return Ok(0);
    }
    let (repo, mut rc, mut seen) = (repo.to_lowercase(), 0, HashSet::new());
    for s in scope_rows(ctx) {
        if s.resource.is_empty() || seen.contains(&s.resource) || s.repo.to_lowercase() != repo {
            continue;
        }
        let path = s.path.as_deref().filter(|p| *p != "-").unwrap_or("");
        let hit = if path.is_empty() {
            files.split('\n').next()
        } else {
            let p = path.to_lowercase();
            files.split('\n').find(|l| {
                let l = l.to_lowercase();
                l == p || l.starts_with(&format!("{p}/"))
            })
        };
        let Some(hit) = hit.filter(|h| !h.is_empty()) else {
            continue;
        };
        seen.insert(s.resource.clone());
        let mut ask = vec![s.resource.clone()];
        ask.extend(fors.iter().cloned());
        let c = check(ctx, &ask);
        if c.rc == 0 {
            continue;
        }
        let at = if path.is_empty() {
            String::new()
        } else {
            format!(":{path}")
        };
        println!(
            "{} (scope {}{at} covers {hit})",
            c.out.unwrap_or_default(),
            s.repo
        );
        rc = 1;
    }
    Ok(rc)
}

/// The changed paths `covers` reads, as `cat` passes them: a byte that is not UTF-8 reads as a
/// replacement character, so an odd name still meets a whole-repo or directory scope and the gate
/// never reads it as no paths.
fn stdin_paths(mut r: impl std::io::Read) -> String {
    let mut raw = Vec::new();
    let _ = r.read_to_end(&mut raw);
    String::from_utf8_lossy(&raw).into_owned()
}

pub(super) fn show(ctx: &Ctx, args: &[String]) -> Run {
    let resource = args.first().map_or("", String::as_str);
    need_resource(resource)?;
    match std::fs::read(ctx.file(resource)) {
        Ok(b) => {
            use std::io::Write;
            let _ = std::io::stdout().write_all(&b);
            Ok(0)
        }
        // gate: none
        Err(_) => Err(die(1, format!("agent-hold: {resource} is not held"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_paths_keeps_a_path_that_is_not_utf8() {
        // A non-UTF-8 name once read as no paths, so covers exited 0: the gate failed open.
        let got = stdin_paths(&b"src/\xffbad.rs\nREADME.md\n"[..]);
        assert_eq!(got, "src/\u{fffd}bad.rs\nREADME.md\n");
        // NEGATIVE CONTROL: empty input is still no paths
        assert_eq!(stdin_paths(&b""[..]), "");
    }
}
