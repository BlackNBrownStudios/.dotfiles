//! The spend checkpoints: an item's budget by its `#size/` tag, the budget sample that holds a
//! queue session to it, and the PR park that parks a session waiting on its own PR.

use super::ledger::note;
use super::rows::{clean, kept, s, tostring, Doc};
use super::sys::{self, cmd, last_reason};
use super::Ctx;
use crate::json::{num, Value};

/// The first `#size/` tag of a row's text, as row-tags.sh `tag_of` reads it: before any `<!--`,
/// after whitespace, its last character no dot.
pub fn size_tag(text: &str) -> &str {
    let body = text.split("<!--").next().unwrap_or("");
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    let mut prev_space = true; // tag_of reads " " + the text
    for (i, c) in body.char_indices() {
        if prev_space && body[i..].starts_with("#size/") {
            let rest = &body[i + 6..];
            let run = &rest[..rest.find(|c: char| !ok(c)).unwrap_or(rest.len())];
            let tag = run.trim_end_matches('.');
            if !tag.is_empty() {
                return tag;
            }
        }
        prev_space = matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r');
    }
    ""
}

/// A task's size and the `FLEET_SHEPHERD_BUDGET_<key>` its dollars come from: by row_size_set's
/// one size, and an xl or unsized item gets the unsized budget, having none of its own.
pub fn size_of(task: &str) -> (&'static str, &'static str) {
    match size_tag(task).to_ascii_lowercase().as_str() {
        "s" => ("s", "S"),
        "m" => ("m", "M"),
        "l" => ("l", "L"),
        _ => ("unsized", "USD"),
    }
}

/// `<size> <usd>` of a task, from the budgets the entry passed.
pub fn item_budget<'a>(ctx: &'a Ctx, task: &str) -> (&'static str, &'a str) {
    let (size, key) = size_of(task);
    let usd = match key {
        "S" => &ctx.budget_s,
        "M" => &ctx.budget_m,
        "L" => &ctx.budget_l,
        _ => &ctx.budget_usd,
    };
    (size, usd)
}

fn show(slug: &str) -> Option<Value> {
    let r = sys::run(cmd(&["agent-queue", "show", slug, "--json"]));
    (r.rc == 0).then(|| crate::json::parse(&r.out)).flatten()
}

fn busy(out: &str) -> bool {
    out.contains("busy mid-turn") || out.contains("background shells")
}

/// Hold each queue session to its item's budget, as checkpoints. Each whole budget an item's
/// sessions pass is one checkpoint, handled once: a WORKING session carries on (logged) up to
/// `--budget-extend` budgets; one STALLED at a checkpoint, or still WORKING past the last, is parked
/// (`claude-acct park`, resumable) and the human is paged once. A park refused because the turn is
/// running is pending and retried every sample until its turn ends. A session waiting on the
/// human, or finished, costs nothing more, so it is only logged. An unpark buys one more budget
/// before the next checkpoint. No cost read means no checkpoint.
pub fn budget_sample(ctx: &Ctx) -> i32 {
    let costs = sys::run(cmd(&["claude-acct", "cost"]));
    if costs.rc != 0 || costs.out.is_empty() {
        return 0;
    }
    let costs = crate::json::parse(&costs.out).unwrap_or(Value::Null);
    if !sys::touch(&ctx.ledger.join(".budget")) {
        return 0;
    }
    let Some(doc) = Doc::read(&ctx.state) else {
        return 0;
    };
    for r in doc.sessions() {
        if let Some(dispatch) = r.at("dispatch").as_str().filter(|_| !kept(r)) {
            budget_row(ctx, &costs, r, dispatch);
        }
    }
    0
}

/// The dollars an item's sessions spent: its own and the row's, each counted once.
fn item_spend(costs: &Value, item: &Value, r: &Value) -> f64 {
    let mut sids: Vec<&str> = s(item.at("sessions"))
        .split(' ')
        .chain(s(r.at("session_id")).split(' '))
        .filter(|x| !x.is_empty())
        .collect();
    sids.sort_unstable();
    sids.dedup();
    sids.iter()
        .map(|sid| costs.at(sid).as_f64().unwrap_or(0.0))
        .sum()
}

/// The ledger's last checkpoint for the slug and its state, `(0, "-")` for none.
fn budget_had(ledger: &str, slug: &str) -> (i64, String) {
    ledger
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f[0] == slug).then(|| {
                let had = f.get(1).and_then(|h| h.parse::<f64>().ok()).unwrap_or(0.0) as i64;
                let st = f.get(2).copied().filter(|x| !x.is_empty()).unwrap_or("-");
                (had, st.to_string())
            })
        })
        .next_back()
        .unwrap_or((0, "-".into()))
}

/// One checkpoint at `n` budgets: what the sample does with it.
struct Checkpoint<'a> {
    slug: &'a str,
    target: &'a str,
    bucket: &'a str,
    n: i64,
    why: String,
    pending: bool,
}

/// One dispatched row: its checkpoint, if it passed a new one or one is pending.
fn budget_row(ctx: &Ctx, costs: &Value, r: &Value, dispatch: &str) {
    // `sub("^[^:]*: "; "")`: the slug after its `<project>: ` head.
    let slug = match dispatch.split_once(": ") {
        Some((head, rest)) if !head.contains(':') => rest,
        _ => dispatch,
    };
    let Some(item) = show(slug) else { return };
    let (size, cap_text) = item_budget(ctx, s(item.at("task")));
    let Ok(cap) = cap_text.parse::<f64>() else {
        eprintln!("fleet-shepherd: the {size} budget {cap_text:?} is not a number, so {slug} has no checkpoint (runner.shepherd budget settings)");
        return;
    };
    if cap <= 0.0 {
        return;
    }
    let u = item_spend(costs, &item, r);
    let usd = num((u * 100.0).round() / 100.0);
    let n = (u / cap).floor() as i64;
    let (had, st) = budget_had(&sys::slurp(&ctx.ledger.join(".budget")), slug);
    let c = Checkpoint {
        slug,
        target: s(r.at("target")),
        bucket: s(r.at("bucket")),
        n,
        why: format!("{slug} spent ${usd}, {n}x its ${cap_text} {size} budget"),
        pending: st == "pending",
    };
    let (target, bucket, why) = (c.target, c.bucket, &c.why);
    if !c.pending {
        if n <= had {
            return;
        }
        match bucket {
            "WORKING" if n < ctx.budget_extend => {
                let line = format!(
                    "budget: {target} ({why}), still working: carries on to {}x",
                    n + 1
                );
                return budget_mark(ctx, slug, n, "extended", &line);
            }
            "WORKING" | "STALLED" => {}
            _ => {
                let line =
                    format!("budget: {target} ({why}), {bucket}: not parked, it is not spending");
                return budget_mark(ctx, slug, n, "left", &line);
            }
        }
    }
    budget_park(ctx, &c);
}

/// Park the session at its checkpoint, paging once; a busy turn leaves it pending.
fn budget_park(ctx: &Ctx, c: &Checkpoint) {
    let (slug, target, bucket, n, why) = (c.slug, c.target, c.bucket, c.n, &c.why);
    let out = sys::run_both(cmd(&["claude-acct", "park", target, "--why", "budget"]));
    if out.rc == 0 {
        budget_mark(
            ctx,
            slug,
            n,
            "parked",
            &format!("budget: parked {target} ({why}, {bucket})"),
        );
        if !c.pending {
            budget_page(ctx, &format!("Session parked at its budget: {target}"), &format!("{why}, {bucket}. Resume it with claude-acct unpark {target}; it runs one more budget before the next checkpoint."));
        }
    } else if busy(&out.out) {
        if c.pending {
            return;
        }
        budget_mark(
            ctx,
            slug,
            n,
            "pending",
            &format!("budget: {target} ({why}, {bucket}) parks once its turn ends"),
        );
        budget_page(ctx, &format!("Session past its budget: {target}"), &format!("{why}, {bucket}. It parks once its turn ends; claude-acct unpark {target} resumes it."));
    } else {
        let line = format!(
            "budget: could not park {target} ({why}): {}",
            last_reason(&out.out)
        );
        budget_mark(ctx, slug, n, "left", &line);
    }
}

/// One checkpoint handled, in the ledger and log.md.
fn budget_mark(ctx: &Ctx, slug: &str, n: i64, state: &str, line: &str) {
    let file = ctx.ledger.join(".budget");
    let head = format!("{slug}\t");
    let mut body: String = sys::slurp(&file)
        .lines()
        .filter(|l| !l.starts_with(&head))
        .map(|l| format!("{l}\n"))
        .collect();
    body.push_str(&format!("{slug}\t{n}\t{state}\n"));
    let _ = sys::replace(&file, &body);
    note(ctx, line);
}

fn budget_page(ctx: &Ctx, title: &str, msg: &str) {
    let r = format!("file:{}", ctx.ledger.join("log.md").display());
    sys::page(&["-p", "high", "-t", title, "-r", &r, msg]);
}

/// `owner/repo#N`.
fn pr_ref(t: &str) -> bool {
    let name = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    let Some((repo, n)) = t.split_once('#') else {
        return false;
    };
    let Some((owner, name_part)) = repo.split_once('/') else {
        return false;
    };
    name(owner) && name(name_part) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())
}

/// The rows PR park reads: a dispatched session of this machine on its own item, with an open PR
/// that is not red and is pending or waited on, quiet `--idle-close-min`, asking nothing, not in
/// plan mode and not on screen. `[sid, target, slug, pr number, repo]`, `-` for none.
fn pr_park_rows(doc: &Doc, idle: i64) -> Vec<[String; 5]> {
    doc.sessions()
        .iter()
        .filter(|r| !kept(r))
        .filter(|r| {
            matches!(r.at("host"), Value::Null)
                && !matches!(r.at("dispatch"), Value::Null)
                && s(r.at("item").at("is")) == "own"
                && !s(r.at("item").at("slug")).is_empty()
                && matches!(s(r.at("bucket")), "WORKING" | "STALLED")
                && s(r.at("pr_state")) == "OPEN"
                && !matches!(r.at("ci").as_str(), Some("FAIL"))
                && (matches!(r.at("ci").as_str(), Some("PENDING"))
                    || !matches!(r.at("wait_min"), Value::Null))
                && r.at("own_asks").as_f64().unwrap_or(0.0) == 0.0
                && !r.at("in_plan_mode").truthy()
                && !r.at("attached").truthy()
                && r.at("idle_min").as_f64().unwrap_or(0.0) >= idle as f64
        })
        .filter_map(|r| {
            let sid = clean(r.at("session_id"))?;
            let target = clean(r.at("target"))?;
            let slug = clean(r.at("item").at("slug"))?;
            let wait = r.at("wait_pr");
            let pr = match (wait, r.at("pr")) {
                (Value::Null | Value::Bool(false), Value::Null | Value::Bool(false)) => "-".into(),
                (Value::Null | Value::Bool(false), p) => tostring(p),
                (w, _) => tostring(w),
            };
            let repo = match (wait, r.at("wait_repo")) {
                (Value::Null, _) => "-".into(),
                (_, Value::Null | Value::Bool(false)) => "-".into(),
                (_, w) => tostring(w),
            };
            Some([sid.into(), target.into(), slug.into(), pr, repo])
        })
        .collect()
}

/// Park a session whose only wait is its own open PR, with why=pr, so its slot is free while CI
/// runs; claude-acct reads the PR store again before it parks. A park refused because the turn is
/// running is pending, as in budget_sample, and tried again every sample. A refusal that is not a
/// busy turn is logged once per PR and tried again next sample.
pub fn pr_park_sample(ctx: &Ctx) -> i32 {
    let file = ctx.ledger.join(".pr-park");
    if !sys::touch(&file) {
        return 0;
    }
    let Some(doc) = Doc::read(&ctx.state) else {
        return 0;
    };
    for [sid, target, slug, num, repo] in pr_park_rows(&doc, ctx.idle_close_min) {
        if num == "-" {
            continue;
        }
        let Some(item) = show(&slug) else { continue };
        let reff = pr_reff(&item, &repo, &num);
        if !pr_ref(&reff) {
            continue;
        }
        let st = pr_park_state(&sys::slurp(&file), &sid, &reff);
        let out = sys::run_both(cmd(&[
            "claude-acct",
            "park",
            &target,
            "--why",
            "pr",
            "--for",
            &slug,
            "--pr",
            &reff,
        ]));
        if out.rc == 0 {
            pr_park_mark(ctx, &sid, &reff, "-", &format!("pr park: parked {target} on {reff}, waiting on its checks or its landing turn ({slug})"));
        } else if busy(&out.out) {
            if st != "pending" {
                pr_park_mark(ctx, &sid, &reff, "pending", &format!("pr park: {target} waits on {reff} ({slug}) and parks once its turn and background shells end"));
            }
        } else if st != "left" {
            pr_park_mark(
                ctx,
                &sid,
                &reff,
                "left",
                &format!(
                    "pr park: could not park {target} on {reff} ({slug}): {}",
                    last_reason(&out.out)
                ),
            );
        }
    }
    0
}

/// The PR a row waits on as `owner/repo#N`: its wait repo's, else the one of the item's PRs that
/// ends in its number; empty for none.
fn pr_reff(item: &Value, repo: &str, num: &str) -> String {
    if repo != "-" {
        return format!("{repo}#{num}");
    }
    let open = s(item.at("open_pr")).to_string();
    let pr = match item.at("pr") {
        Value::Null | Value::Bool(false) => String::new(),
        v => tostring(v),
    };
    let tail = format!("#{num}");
    [open, pr]
        .iter()
        .flat_map(|t| t.split(' ').map(str::to_string).collect::<Vec<_>>())
        .find(|t| pr_ref(t) && t.ends_with(&tail))
        .unwrap_or_default()
}

/// The ledger's state for the session on that PR, empty for none.
fn pr_park_state(ledger: &str, sid: &str, reff: &str) -> String {
    ledger
        .lines()
        .find_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() > 1 && f[0] == sid && f[1] == reff)
                .then(|| f.get(2).unwrap_or(&"").to_string())
        })
        .unwrap_or_default()
}

/// One outcome in the ledger (`-` clears it) and log.md.
fn pr_park_mark(ctx: &Ctx, sid: &str, reff: &str, state: &str, line: &str) {
    let file = ctx.ledger.join(".pr-park");
    let mut body: String = sys::slurp(&file)
        .lines()
        .filter(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            !(f.len() > 1 && f[0] == sid && f[1] == reff)
        })
        .map(|l| format!("{l}\n"))
        .collect();
    if state != "-" {
        body.push_str(&format!("{sid}\t{reff}\t{state}\n"));
    }
    let _ = sys::replace(&file, &body);
    note(ctx, line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_tag_reads_the_first_tag_before_any_comment() {
        assert_eq!(size_tag("fix it #size/m #size/l"), "m");
        assert_eq!(size_tag("#size/S. trailing dot"), "S");
        assert_eq!(size_tag("fix it <!-- #size/l -->"), "");
        assert_eq!(
            size_tag("fix#size/m glued"),
            "",
            "a tag after no space is none"
        );
        assert_eq!(
            size_tag("x #size/... #size/xl"),
            "xl",
            "a dots-only tag is skipped"
        );
    }

    #[test]
    fn pr_ref_is_owner_repo_number() {
        assert!(pr_ref("kb/dotfiles#12"));
        assert!(!pr_ref("dotfiles#12"));
        assert!(!pr_ref("kb/dotfiles#"));
        assert!(!pr_ref("kb/dot files#1"));
        assert!(!pr_ref("kb/dotfiles#1a"));
    }

    #[test]
    fn pr_park_rows_take_a_quiet_own_session_on_a_pending_pr() {
        let base = r#""session_id":"s1","target":"hub/d:1","dispatch":"d: x","item":{"is":"own","slug":"x"},"bucket":"WORKING","pr_state":"OPEN","ci":"PENDING","idle_min":30"#;
        let doc = |extra: &str| Doc {
            doc: crate::json::parse(&format!(r#"{{"sessions":[{{{base}{extra}}}]}}"#)).unwrap(),
            fin: vec![],
        };
        let rows = |extra: &str| pr_park_rows(&doc(extra), 20);
        assert_eq!(
            rows(r#","pr":7"#)[0],
            ["s1", "hub/d:1", "x", "7", "-"].map(String::from)
        );
        assert_eq!(
            rows(r#","wait_pr":9,"wait_repo":"kb/r""#)[0][3..],
            ["9".to_string(), "kb/r".to_string()]
        );
        assert!(rows(r#","ci":"FAIL""#).is_empty());
        assert!(rows(r#","ci":null"#).is_empty(), "not pending and no wait");
        assert!(!rows(r#","ci":null,"wait_min":3"#).is_empty());
        assert!(rows(r#","host":"razer""#).is_empty());
        assert!(rows(r#","attached":true"#).is_empty());
        assert!(rows(r#","idle_min":5"#).is_empty());
        assert!(rows(r#","labels":["stay"]"#).is_empty());
        assert!(rows(r#","bucket":"CHAT""#).is_empty());
    }
}
