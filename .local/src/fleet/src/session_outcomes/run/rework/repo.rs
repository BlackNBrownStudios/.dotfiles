//! `rework DIR`: the rework count over a repo's own commits, by the method `run` puts on each merged PR.
//! Every commit on its default branch in the window is read, and the non-fix ones old enough for theirs
//! are the base. The review's figure (54 of 195 on dotfiles, 60 days to 2026-11-06T21:38:18Z) reproduces
//! with `rework ~/.dotfiles --until 2026-11-06T21:38:18Z`.

use super::{commits, read, Commit, CANDIDATE_DAYS, FIX};
use crate::call;
use crate::clock;
use crate::ere::Ere;
use crate::json::Value;
use crate::outcome_rows::{DAY, NAME};
use crate::session_outcomes::env::Env;
use crate::session_outcomes::lessons::effect::{percent, whole_days};
use agent_core::merge_proof::{env_branch, env_remote, merge_proof_branch};
use std::hash::{BuildHasher, RandomState};

/// The window `rework DIR` counts by default.
const DAYS: i64 = 60; // mechanism: the default of --days, the window of the review's figure

struct Asked {
    dir: String,
    days: i64,
    until: Option<String>,
    /// Verified pairs to print at random, for the human's check of the label.
    sample: usize,
}

/// `rework DIR [--days N] [--until T] [--sample N]`.
pub fn verb(args: &[String]) -> i32 {
    let Some(asked) = asked(args) else {
        eprintln!("usage: {NAME} rework DIR [--days N] [--until T] [--sample N]");
        return 2;
    };
    let until = match asked.until.as_deref().map(|t| (t, clock::epoch_of(t))) {
        None => None,
        Some((_, Some(at))) => Some(at),
        Some((t, None)) => {
            eprintln!("{NAME} rework: --until '{t}' is no date");
            return 2;
        }
    };
    match Env::load().and_then(|env| report(&asked, until.unwrap_or(env.now), env.verify_days)) {
        Ok(text) => {
            call::emit(text);
            0
        }
        Err(why) => {
            eprintln!("{NAME} rework: {why}");
            1
        }
    }
}

fn asked(args: &[String]) -> Option<Asked> {
    let mut out = Asked {
        dir: String::new(),
        days: DAYS,
        until: None,
        sample: 0,
    };
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let mut value = || rest.next().filter(|v| !v.is_empty());
        match a.as_str() {
            "--days" => out.days = whole_days(value()?)?,
            "--until" => out.until = Some(value()?.clone()),
            "--sample" => out.sample = value()?.parse().ok()?,
            flag if flag.starts_with('-') => return None,
            dir => out.dir = dir.to_string(),
        }
    }
    (!out.dir.is_empty()).then_some(out)
}

fn report(asked: &Asked, until: i64, verify_days: i64) -> Result<String, String> {
    let dir = asked.dir.as_str();
    let branch = merge_proof_branch(dir, &env_remote(), &env_branch())
        .ok_or_else(|| format!("{dir} has no origin branch"))?;
    let at = format!("origin/{branch}");
    let since = until - asked.days * DAY;
    let unread = || format!("git log of {at} in {dir} failed");
    let index = read(dir, &at, (since, until), verify_days).ok_or_else(unread)?;
    let window = [format!("--since=@{since}"), format!("--until=@{until}")];
    let window = [&at, "--no-merges", &window[0], &window[1]];
    let all = commits(dir, &window, None).ok_or_else(unread)?;
    let mut out = vec![format!(
        "rework in {dir} ({at}), {} commits over {} days:",
        all.len(),
        asked.days
    )];
    out.extend(counts(&all, &index, verify_days));
    if asked.sample > 0 {
        out.push("  sample of the verified label (is each fix a fix of that change?):".into());
        out.extend(sample(&all, &index, asked.sample));
    }
    Ok(out.join("\n"))
}

/// The commits that are no fix.
fn changes(all: &[Commit]) -> impl Iterator<Item = &Commit> {
    let fix = Ere::new(FIX);
    all.iter()
        .filter(move |c| !fix.is_match(&c.subject.to_lowercase()))
}

/// The candidate and the verified line. A commit is old enough by the newest commit's time.
fn counts(all: &[Commit], index: &Value, verify_days: i64) -> [String; 2] {
    let last = all.iter().map(|c| c.at).max().unwrap_or_default();
    let of = |days: i64, hit: &dyn Fn(&Value) -> bool| {
        let old = changes(all).filter(|c| c.at <= last - days * DAY);
        let hits: Vec<bool> = old
            .map(|c| index.at(&c.sha).items().iter().any(hit))
            .collect();
        let n = hits.iter().filter(|h| **h).count();
        (n, hits.len(), percent(n as f64, hits.len() as f64))
    };
    let days = CANDIDATE_DAYS as i64;
    let (n, base, pct) = of(days, &|f| f.at("days").f() <= CANDIDATE_DAYS);
    let candidate = format!("  candidate: {n} of {base} non-fix commits older than {days}d had a line rewritten by a fix within {days}d ({pct})");
    let days = verify_days;
    let (n, base, pct) = of(days, &|f| f.at("named").truthy());
    let verified = format!("  verified:  {n} of {base} non-fix commits older than {days}d were rewritten by a fix within {days}d that names them ({pct})");
    [candidate, verified]
}

/// Up to `n` verified pairs at random, the change and the fix that names it.
fn sample(all: &[Commit], index: &Value, n: usize) -> Vec<String> {
    let short = |sha: &str| sha.chars().take(10).collect::<String>();
    let mut pairs = Vec::new();
    for c in changes(all) {
        let fixes = index.at(&c.sha).items().iter();
        for f in fixes.filter(|f| f.at("named").truthy()) {
            pairs.push(format!(
                "  - {} {} <- {} {} ({}d)",
                short(&c.sha),
                c.subject,
                short(f.str_at("fix")),
                f.str_at("subject"),
                f.at("days").f()
            ));
        }
    }
    let random = RandomState::new();
    pairs.sort_by_cached_key(|p| random.hash_one(p));
    pairs.truncate(n);
    pairs
}
