//! The spend checkpoints: an item's budget by its `#size/` tag, the budget sample that holds a
//! queue session to it, and the PR park that parks a session waiting on its own PR.

use super::ledger::note;
use super::rows::{clean, kept, s, tostring, Doc};
use super::sys::{self, last_reason};
use super::Ctx;
use crate::{acct, queue};
use agent_core::forge::pr_ref;
use fleet_base::json::{num, Value};

/// A task's size and the dollars one queue item of it may spend before its session is parked: by
/// row_tags::size's one size, and an xl or unsized item gets the unsized budget, having none of its own.
pub fn size_of(task: &str) -> (&'static str, u32) {
    match crate::row_tags::tag_of(task, "size")
        .to_ascii_lowercase()
        .as_str()
    {
        "s" => ("s", 12),
        "m" => ("m", 25),
        "l" => ("l", 50),
        _ => ("unsized", 25),
    }
}

fn show(slug: &str) -> Option<Value> {
    let r = sys::tool(queue::TOOL.call(&["show", slug, "--json"]));
    (r.rc == 0)
        .then(|| fleet_base::json::parse(&r.out))
        .flatten()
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
    let costs = sys::tool(acct::TOOL.call(&["cost"]));
    if costs.rc != 0 || costs.out.is_empty() {
        return 0;
    }
    let costs = fleet_base::json::parse(&costs.out).unwrap_or(Value::Null);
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
    let slug = slug_of(dispatch);
    let Some(item) = show(slug) else { return };
    let (size, cap) = size_of(s(item.at("task")));
    let (usd, n) = spent(item_spend(costs, &item, r), cap);
    let (had, st) = budget_had(&sys::slurp(&ctx.ledger.join(".budget")), slug);
    let c = Checkpoint {
        slug,
        target: s(r.at("target")),
        bucket: s(r.at("bucket")),
        n,
        why: format!("{slug} spent ${usd}, {n}x its ${cap} {size} budget"),
        pending: st == "pending",
    };
    let (target, bucket, why) = (c.target, c.bucket, &c.why);
    match checkpoint_act(&c, had, ctx.budget_extend) {
        Act::Pass => {}
        Act::Extend => {
            let line = format!(
                "budget: {target} ({why}), still working: carries on to {}x",
                n + 1
            );
            budget_mark(ctx, slug, n, "extended", &line);
        }
        Act::Leave => {
            let line =
                format!("budget: {target} ({why}), {bucket}: not parked, it is not spending");
            budget_mark(ctx, slug, n, "left", &line);
        }
        Act::Park => budget_park(ctx, &c),
    }
}

/// The slug after a dispatch's `<project>: ` head, `sub("^[^:]*: "; "")`.
fn slug_of(dispatch: &str) -> &str {
    match dispatch.split_once(": ") {
        Some((head, rest)) if !head.contains(':') => rest,
        _ => dispatch,
    }
}

/// Dollars as the log shows them, in whole cents, and how many whole budgets of `cap` they are.
fn spent(u: f64, cap: u32) -> (String, i64) {
    (
        num((u * 100.0).round() / 100.0),
        (u / f64::from(cap)).floor() as i64,
    )
}

/// What a row at a checkpoint gets, `had` being the last one handled for its item.
#[derive(Debug, PartialEq)]
enum Act {
    Pass,
    Extend,
    Leave,
    Park,
}

/// Each checkpoint is acted on once, a pending park until it lands.
fn checkpoint_act(c: &Checkpoint, had: i64, extend: i64) -> Act {
    match c.bucket {
        _ if c.pending => Act::Park,
        _ if c.n <= had => Act::Pass,
        "WORKING" if c.n < extend => Act::Extend,
        "WORKING" | "STALLED" => Act::Park,
        _ => Act::Leave,
    }
}

/// Park the session at its checkpoint, paging once; a busy turn leaves it pending.
fn budget_park(ctx: &Ctx, c: &Checkpoint) {
    let (slug, target, bucket, n, why) = (c.slug, c.target, c.bucket, c.n, &c.why);
    let out = sys::tool_both(acct::TOOL.call(&["park", target, "--why", "budget"]));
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
    if let Some(old) = crate::store::read_or_set_aside(&file) {
        let mut body: String = old
            .lines()
            .filter(|l| !l.starts_with(&head))
            .map(|l| format!("{l}\n"))
            .collect();
        body.push_str(&format!("{slug}\t{n}\t{state}\n"));
        sys::report_write(&file, sys::replace(&file, &body));
    }
    note(ctx, line);
}

fn budget_page(ctx: &Ctx, title: &str, msg: &str) {
    let r = format!("file:{}", super::ledger::live_log(&ctx.ledger).display());
    sys::page(&["-p", "high", "-t", title, "-r", &r, msg]);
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
        let out = sys::tool_both(acct::TOOL.call(&[
            "park", &target, "--why", "pr", "--for", &slug, "--pr", &reff,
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
    if let Some(old) = crate::store::read_or_set_aside(&file) {
        let mut body: String = old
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
        sys::report_write(&file, sys::replace(&file, &body));
    }
    note(ctx, line);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::json::parse;
    use fleet_base::test_util::Scratch;

    #[test]
    fn pr_park_rows_take_a_quiet_own_session_on_a_pending_pr() {
        let base = r#""session_id":"s1","target":"hub/d:1","dispatch":"d: x","item":{"is":"own","slug":"x"},"bucket":"WORKING","pr_state":"OPEN","ci":"PENDING","idle_min":30"#;
        let doc = |extra: &str| Doc {
            doc: fleet_base::json::parse(&format!(r#"{{"sessions":[{{{base}{extra}}}]}}"#))
                .unwrap(),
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

    #[test]
    fn a_budget_follows_the_size_tag() {
        assert_eq!(size_of("x #size/s"), ("s", 12));
        assert_eq!(size_of("x #size/M"), ("m", 25));
        assert_eq!(size_of("x #size/l"), ("l", 50));
        assert_eq!(size_of("x #size/xl"), ("unsized", 25));
        assert_eq!(size_of("x"), ("unsized", 25));
    }

    #[test]
    fn a_dispatch_names_its_slug_after_one_project_head() {
        assert_eq!(slug_of("dotfiles: ar-1"), "ar-1");
        assert_eq!(slug_of("dotfiles: fix: a"), "fix: a");
        assert_eq!(slug_of("ar-1"), "ar-1");
        assert_eq!(slug_of("a:b: c"), "a:b: c");
    }

    #[test]
    fn a_session_shared_by_the_item_and_its_row_is_counted_once() {
        let costs = parse(r#"{"a":1.5,"b":2,"c":40}"#).unwrap();
        let item = parse(r#"{"sessions":"a b gone"}"#).unwrap();
        let spend = |sid: &str| {
            let r = parse(&format!(r#"{{"session_id":"{sid}"}}"#)).unwrap();
            item_spend(&costs, &item, &r)
        };
        assert_eq!(spend("b"), 3.5);
        assert_eq!(spend("c"), 43.5);
    }

    #[test]
    fn spend_is_shown_in_cents_and_counted_in_whole_budgets() {
        assert_eq!(spent(24.996, 25), ("25".into(), 0));
        assert_eq!(spent(25.0, 25), ("25".into(), 1));
        assert_eq!(spent(61.256, 12), ("61.26".into(), 5));
    }

    fn at<'a>(bucket: &'a str, n: i64, pending: bool) -> Checkpoint<'a> {
        Checkpoint {
            slug: "x",
            target: "hub/d:1",
            bucket,
            n,
            why: String::new(),
            pending,
        }
    }

    #[test]
    fn a_checkpoint_is_handled_once_and_work_is_extended_before_it_is_parked() {
        let act = |bucket, n, had| checkpoint_act(&at(bucket, n, false), had, 3);
        assert_eq!(act("WORKING", 0, 0), Act::Pass);
        assert_eq!(act("STALLED", 2, 2), Act::Pass, "handled already");
        assert_eq!(act("WORKING", 2, 1), Act::Extend);
        assert_eq!(act("WORKING", 3, 2), Act::Park, "past its extensions");
        assert_eq!(act("STALLED", 1, 0), Act::Park);
        for b in ["NEEDS", "DONE", "CHAT"] {
            assert_eq!(act(b, 5, 0), Act::Leave, "{b} is not spending");
        }
        assert_eq!(
            checkpoint_act(&at("WORKING", 1, true), 1, 3),
            Act::Park,
            "a pending park is retried"
        );
    }

    #[test]
    fn a_park_refused_mid_turn_is_busy() {
        assert!(busy("refused: busy mid-turn"));
        assert!(busy("2 background shells"));
        assert!(!busy("no such session"));
    }

    #[test]
    fn a_checkpoint_replaces_the_items_last_one_only() {
        let s = Scratch::new("shep-budget");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let file = c.ledger.join(".budget");
        std::fs::write(&file, "x\t1\textended\nxy\t4\tparked\n").unwrap();
        assert_eq!(budget_had(&sys::slurp(&file), "x"), (1, "extended".into()));
        budget_mark(&c, "x", 2, "pending", "budget: a line");
        let text = sys::slurp(&file);
        assert_eq!(text, "xy\t4\tparked\nx\t2\tpending\n");
        assert_eq!(budget_had(&text, "x"), (2, "pending".into()));
        assert_eq!(budget_had(&text, "z"), (0, "-".into()));
        assert_eq!(budget_had("x\t1\ta\nx\t3\t\n", "x"), (3, "-".into()));
        assert!(crate::shepherd::ledger::log_text(&c.ledger).contains("budget: a line"));
    }

    #[test]
    fn a_waited_pr_is_the_rows_repo_or_the_items_own_of_that_number() {
        let item = parse(r#"{"open_pr":"kb/a#17 junk#7","pr":"kb/b#7 kb/c#8"}"#).unwrap();
        assert_eq!(pr_reff(&item, "kb/r", "9"), "kb/r#9");
        assert_eq!(pr_reff(&item, "-", "7"), "kb/b#7");
        assert_eq!(pr_reff(&item, "-", "17"), "kb/a#17");
        assert_eq!(pr_reff(&item, "-", "5"), "");
    }

    #[test]
    fn a_pr_parks_state_is_its_sessions_on_that_pr_until_it_parks() {
        let s = Scratch::new("shep-prpark");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let file = c.ledger.join(".pr-park");
        std::fs::write(&file, "s1\tkb/r#1\tleft\ns2\tkb/r#1\tpending\n").unwrap();
        let st = |sid: &str, reff: &str| pr_park_state(&sys::slurp(&file), sid, reff);
        assert_eq!(st("s1", "kb/r#1"), "left");
        assert_eq!(st("s1", "kb/r#2"), "");
        pr_park_mark(&c, "s1", "kb/r#1", "pending", "l");
        assert_eq!(st("s1", "kb/r#1"), "pending");
        pr_park_mark(&c, "s1", "kb/r#1", "-", "l");
        assert_eq!(sys::slurp(&file), "s2\tkb/r#1\tpending\n");
    }
}
