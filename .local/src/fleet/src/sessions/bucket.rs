//! A session's bucket from its facts: the classifier `collect` runs once per row (session_bucket),
//! the work half of DONE a session checks mid-turn (session_finished), and every reason that half is
//! false (work_blockers). It reads only its arguments and the settings, and calls nothing: the facts
//! (git, PRs, the queue, the transcript) are gathered by the pass before it.
//!
//! The arguments keep the bash positions, so the pass passes the same list it passed the bash
//! function: `Facts` documents each. A position read as a
//! number that is not one compares false both ways, as `[ x -gt 0 ]` does in bash.

use std::ops::ControlFlow::{self, Break, Continue};

/// The settings the classifier reads (conf.rs): FLEET_IDLE_MIN, FLEET_SHELL_STALE_MIN,
/// HUNG_REASON and ENDED_REASON.
pub struct Rule {
    pub idle_min: i64,
    pub stale_min: i64,
    pub hung: String,
    pub ended: String,
}

/// session_bucket's arguments, by their 1-based bash position:
///
/// ```text
/// session_bucket <status> <plan: 1 when status is waiting on an ExitPlanMode approval, else 0> <asks> <heavy 0|1> <idle_min> <git 0|1> \
///                <dirty> <ahead> <pr#|-> <pr_state|-> <ci PASS|FAIL|NOSTART|PENDING|NONE|-> <head_in_pr 0|1> \
///                <main_red: workflows this session's merged PR is a suspect for, or -> \
///                <phases: - (no plan file) | missing (a recorded plan file that is nowhere) | none (no checklist) | done/total> <next phase|-> \
///                <conflicts: yes|no|- (merging its base branch in would conflict)> \
///                <open job: gate|queue|marked|test|build|checkout|agent|human|jobs|none|hung|wait|ended|- (agent-panel's open_job, or a live gate/test/build process in the worktree or under its claude: live_wait, marked a fleet-sessions gate-run; hung: self_wait, a shell waiting on itself; wait: self_wait, a tail --pid on another process or an event_wait (gh event listen, journalctl -f, systemctl wait); ended: watched_gate, a pgrep loop on a gate that no longer runs; - unknown)> \
///                <dirty names: the first dirty paths, shown beside the count, or -> \
///                <landed: this session's own PRs ("#N,#M") when its transcript names a merged one,
///                 none open and every state known (a closed one was replaced or dropped), else
///                 the merged PR its done queue item recorded, or -;
///                 a session in the main checkout lands from worktrees, so its branch never has
///                 a PR of its own>
///                <item: the queue item this session worked, by its sessions: or session:, as
///                 own:<slug>[,<slug>...] while one runs here, moved:<slug> (<where>) once it is done,
///                 requeued or running in another session,
///                 review:<slug> pr <n|-> parked here in review (<n>, the item's PR, is handed off),
///                 handed:<slug> pr <n> when another open item names the open PR in its pr: or open_pr: or is its land step, or the PR's Item: lines name items none of which is a moved-on session's own (handed.rs handed_item), handed:row:<id> pr <n>
///                 when the item was returned to its gated board row and the row names the PR (handed back), or ->
///                [<landing wait: "after: <item>" (its chain), the item's validate wait or "failed <validate slug>", "GitHub's merge queue", "consent <id>", the human's yes its protected file waits on,
///                 or "base red, owned by <item>" (landing.rs pr_wait), or ->]
///                [<cron: yes when a recurring cron the session scheduled is still live (wakes.rs wake_facts), or ->]
///                [<merged PRs: work_blockers' 23rd, - here>]
///                [<carried: the live items its own running items filed (carried_by) and the open PRs they record (item_open_prs, "<repo>#<n>"), comma-separated, or ->]
///                [<detached: an idle session's gate, test or queue process (probes.rs detached_gate) runs detached: the session's next
///                 wake-up (wakes.rs wake_facts' wake, not tied to the gate's end), none when it has none, or - when no such process runs>]
///                [<landers: its own running items own_parked_pr stamped pr_owner: land (handoffs.rs item_landers), comma-separated, or ->]
///                [<asked: 1 when its last turn ended asking the human (the panel's asks_human: a question, a step for them, an open dialog), else 0 or ->]
///                [<draft: 1 when the PR is a draft (the PR store's draft, gitfacts Pr), else 0 or empty>]
///                [<held: the head branch of the open PR when it only holds HEAD and is not this session's (gitfacts.rs Pr::held), or ->]
///   -> "<bucket> <reason>"
/// ```
///
/// `<git>` is 1 in a repo, 0 outside one, gone when the cwd itself no longer exists (a reaped worktree).
/// Who must act decides before whether the session is active: an ask waits on the human, and
/// a PR that is otherwise ready but cannot merge wastes the wait, however busy the session is.
/// Ready is green checks, or no checks and the session idle. A conflict on a red or running PR
/// only rides along in the reason of its other bucket: resolving it before the PR is ready
/// invites the next conflict and a fresh gate. On 2026-11-02 main's submodule pin moved
/// several times and ~30 open PRs drew 55 conflict nudges in 6h, most of them not ready.
#[derive(Clone)]
pub struct Facts(Vec<String>);

fn num(s: &str) -> Option<i64> {
    s.trim().parse().ok()
}

fn gt(a: &str, b: i64) -> bool {
    num(a).is_some_and(|a| a > b)
}

fn ge(a: &str, b: i64) -> bool {
    num(a).is_some_and(|a| a >= b)
}

fn lt(a: &str, b: i64) -> bool {
    num(a).is_some_and(|a| a < b)
}

/// `done/total` with every phase done (`[ "${p%/*}" -ge "${p#*/}" ]`).
fn all_done(phases: &str) -> bool {
    let done = phases.rsplit_once('/').map_or(phases, |(a, _)| a);
    let total = phases.split_once('/').map_or(phases, |(_, b)| b);
    matches!((num(done), num(total)), (Some(d), Some(t)) if d >= t)
}

/// `${s#*<sep>}`: after the first `sep`, or `s` with none.
fn after_first<'a>(s: &'a str, sep: &str) -> &'a str {
    s.split_once(sep).map_or(s, |(_, b)| b)
}

/// `${s##*<sep>}`: after the last `sep`, or `s` with none.
fn after_last<'a>(s: &'a str, sep: &str) -> &'a str {
    s.rsplit_once(sep).map_or(s, |(_, b)| b)
}

/// `${s%%<sep>*}`: before the first `sep`.
fn before_first<'a>(s: &'a str, sep: &str) -> &'a str {
    s.split_once(sep).map_or(s, |(a, _)| a)
}

impl Facts {
    pub fn new(args: &[String]) -> Facts {
        Facts(args.to_vec())
    }

    /// `$n`, empty when unset.
    fn raw(&self, n: usize) -> &str {
        self.0.get(n - 1).map_or("", String::as_str)
    }

    /// `${n:--}`.
    fn or_dash(&self, n: usize) -> &str {
        match self.raw(n) {
            "" => "-",
            s => s,
        }
    }

    fn status(&self) -> &str {
        self.raw(1)
    }
    fn asks(&self) -> &str {
        self.raw(3)
    }
    fn idle(&self) -> &str {
        self.raw(5)
    }
    fn git(&self) -> &str {
        self.raw(6)
    }
    fn dirty(&self) -> &str {
        self.raw(7)
    }
    fn ahead(&self) -> &str {
        self.raw(8)
    }
    fn pr(&self) -> &str {
        self.raw(9)
    }
    fn state(&self) -> &str {
        self.raw(10)
    }
    fn ci(&self) -> &str {
        self.raw(11)
    }
    fn in_pr(&self) -> &str {
        self.raw(12)
    }
    fn red(&self) -> &str {
        self.or_dash(13)
    }
    fn phases(&self) -> &str {
        self.or_dash(14)
    }
    fn next(&self) -> &str {
        self.or_dash(15)
    }
    fn job(&self) -> &str {
        self.or_dash(17)
    }
    /// ` (<dirty names>)`, or nothing.
    fn names(&self) -> String {
        match self.or_dash(18) {
            "-" => String::new(),
            n => format!(" ({n})"),
        }
    }
    fn landed(&self) -> &str {
        self.or_dash(19)
    }
    fn item(&self) -> &str {
        self.or_dash(20)
    }
    fn wait_on(&self) -> &str {
        self.or_dash(21)
    }
    fn cron(&self) -> &str {
        self.or_dash(22)
    }
    fn carried(&self) -> &str {
        self.or_dash(24)
    }
    fn asked(&self) -> &str {
        self.raw(27)
    }
    fn landers(&self) -> &str {
        self.or_dash(26)
    }
    fn draft(&self) -> bool {
        self.raw(28) == "1"
    }
    fn held(&self) -> &str {
        self.or_dash(29)
    }

    /// These facts with position `n` set to `v` (a missing position in between reads empty).
    pub(crate) fn with(&self, n: usize, v: &str) -> Facts {
        let mut a = self.0.clone();
        if a.len() < n {
            a.resize(n, String::new());
        }
        a[n - 1] = v.to_string();
        Facts(a)
    }
}

/// validate_failed_bucket reads DONE: the item went back to the queue and nothing here is outside
/// the PR.
pub fn validate_failed_done(item: &str, dirty: &str, in_pr: &str) -> bool {
    item.starts_with("moved:") && dirty == "0" && in_pr == "1"
}

/// The bucket of an open PR whose head a second agent failed (validate_hold).
fn validate_failed_bucket(pr: &str, slug: &str, item: &str, dirty: &str, in_pr: &str) -> String {
    if validate_failed_done(item, dirty, in_pr) {
        format!("DONE PR #{pr} failed validation ({slug}), its item went back to the queue with the findings")
    } else if item.starts_with("moved:") {
        format!("STALLED PR #{pr} failed validation ({slug}), its item went back to the queue, and work here is outside the PR")
    } else {
        let s = before_first(before_first(after_first(item, ":"), " "), ",");
        format!("STALLED PR #{pr} failed validation ({slug}): fix its findings (agent-queue show {s}) and push")
    }
}

/// No live gate or queue waiter still runs in the background.
fn no_waiter(job: &str) -> bool {
    job != "gate" && job != "queue"
}

/// The session's open PR stays with an item that closed without landing it (cancelled or failed),
/// nothing here is outside the PR, and no waiter runs: the item's close note owns it (ar-5878).
pub fn pr_left(item: &str, pr: &str, ci: &str, dirty: &str, in_pr: &str, job: &str) -> bool {
    let w = after_last(item, " moved on (");
    let w = w.strip_suffix(')').unwrap_or(w);
    let shaped = item.len() > "moved:".len()
        && item.starts_with("moved:")
        && item.ends_with(')')
        && item["moved:".len()..item.len() - 1].contains(" moved on (");
    let why = before_first(w, " ");
    shaped
        && (why == "cancelled" || why == "failed")
        && (!w.contains(" pr ") || after_last(w, " pr ") == after_last(pr, "#"))
        && ci != "FAIL"
        && dirty == "0"
        && in_pr == "1"
        && no_waiter(job)
}

/// This session's open PR is another item's (`review:<slug> pr <n>` or `handed:<slug> pr <n>`)
/// and nothing here is outside it: the item owns it once the session ends (ar-5184).
pub fn handed_off(item: &str, pr: &str, dirty: &str, in_pr: &str, job: &str) -> bool {
    let shaped =
        (item.starts_with("review:") || item.starts_with("handed:")) && item.contains(" pr ");
    shaped
        && after_last(item, " pr ") == after_last(pr, "#")
        && dirty == "0"
        && in_pr == "1"
        && no_waiter(job)
}

/// The open PR only holds this session's HEAD and another branch heads it (`held`), and nothing
/// here is outside it: its red and conflict are the head-branch owner's (ar-12625: dotfiles #7589
/// held four phase sessions STALLED whose parts were pushed to its shared branch). Not while its CI
/// runs and it does not conflict: a stacked base still waits on the PR built on it (ar-82).
fn held_off(f: &Facts) -> bool {
    f.held() != "-"
        && (f.ci() != "PENDING" || f.or_dash(16) == "yes")
        && f.dirty() == "0"
        && f.in_pr() == "1"
        && no_waiter(f.job())
}

/// An `own:<slugs>` answer without its lander slugs, `-` when none is left, any other answer as
/// given. A live gate or queue waiter is the lander still landing, so the answer is left whole.
pub fn lander_rest(item: &str, landers: &str, job: &str) -> String {
    let Some(own) = item.strip_prefix("own:") else {
        return item.to_string();
    };
    if landers == "-" || !no_waiter(job) {
        return item.to_string();
    }
    let rest: Vec<&str> = own
        .split(',')
        .filter(|s| !format!(",{landers},").contains(&format!(",{s},")))
        .collect();
    let rest = rest.join(",");
    if rest.is_empty() {
        "-".to_string()
    } else {
        format!("own:{rest}")
    }
}

/// The row's item is open while every phase is done or queued (`held`), or is still running here.
fn plan_done(why: &str, own: &str, tail: &str, held: bool, carried: &str) -> String {
    if own == "-" {
        format!("DONE {why}{tail}")
    } else if carried != "-" {
        format!("WORKING {why}, its item {own} is carried by live items: {carried}")
    } else if held {
        format!("STALLED {why}, its item {own} is still open with every phase done or queued")
    } else {
        format!("STALLED {why}, its item {own} is running here")
    }
}

/// The bucket a tree with no plan file reads from its item alone.
fn no_plan(why: &str, item: &str, own: &str, carried: &str) -> String {
    if let Some(m) = item.strip_prefix("moved:") {
        format!("DONE {why}, no plan file, its item {m}")
    } else if !item.starts_with("own:") {
        format!("CHAT {why}, no plan file, no queue item: the human's conversation")
    } else if carried == "-" {
        format!("STALLED {why}, no plan file, its item {own} is running here")
    } else {
        format!("WORKING {why}, no plan file, its item {own} is carried by live items: {carried}")
    }
}

/// The bucket a landed or clean tree reads from its plan's phases and `item` (the row's item, or
/// what is left of it past its landers).
fn plan_bucket(f: &Facts, why: &str, merged: bool, item: &str) -> String {
    let (phases, next, carried) = (f.phases(), f.next(), f.carried());
    // The first running item names the row, so a side item starting or ending is not a new fact.
    let own = item
        .strip_prefix("own:")
        .map_or("-", |o| before_first(o, ","));
    let done = |tail: &str, held: bool| plan_done(why, own, tail, held, carried);
    match phases {
        "-" if merged => done(", no plan file, its PR landed", false),
        "-" => no_plan(why, item, own, carried),
        "none" if merged => done(", single-phase plan, its PR landed", false),
        "none" => format!("LANDED {why}, plan has no ## Phases checklist"),
        // A recorded plan that is nowhere is never finished, unless its item moved on (ar-2368).
        "missing" => match item.strip_prefix("moved:") {
            Some(m) => format!("DONE {why}, its plan file is missing, its item {m}"),
            None => format!("STALLED {why}, its plan file is missing"),
        },
        _ if all_done(phases) => done(
            &format!(", all {} phases done", after_first(phases, "/")),
            true,
        ),
        _ => match next.strip_prefix("queued:") {
            Some(q) => done(&format!(", its next phases are queue items: {q}"), true),
            None if f.cron() == "yes" => {
                format!("WORKING {why}, a live cron runs its next phase: {next}")
            }
            None => format!("LANDED {why}, next phase: {next}"),
        },
    }
}

/// A clean tree with nothing on the branch and no PR: DONE once every own item is a lander that
/// ended its turn, else the plan's answer.
fn clean_bucket(f: &Facts) -> String {
    let rest = lander_rest(f.item(), f.landers(), f.job());
    let landed = f.landed();
    if let (Some(own), "-") = (f.item().strip_prefix("own:"), rest.as_str()) {
        format!("DONE clean, nothing on the branch, its lander item {own} ended its turn: reap hands it back to own_parked_pr")
    } else if landed != "-" {
        let why = format!("clean, nothing on the branch, its PRs {landed} merged");
        plan_bucket(f, &why, true, &rest)
    } else {
        plan_bucket(f, "clean, nothing on the branch", false, &rest)
    }
}

/// The bucket the work facts name, past the process: what is left to land and to finish.
pub fn bucket_facts(f: &Facts, rule: &Rule) -> String {
    let (pr, dirty, in_pr, item) = (f.pr(), f.dirty(), f.in_pr(), f.item());
    let nm = f.names();
    if f.raw(4) == "1" {
        return "WORKING heavy child process".into();
    }
    if gt(f.asks(), 0) {
        return format!("NEEDS {} pending ask(s)", f.asks());
    }
    if lt(f.idle(), rule.idle_min) {
        return format!("WORKING idle {}m", f.idle());
    }
    // wt done reaps a worktree once its work landed; nothing is left here to land or lose.
    if f.git() == "gone" {
        return "DONE its worktree was removed".into();
    }
    if f.git() != "1" {
        return "CHAT not in a git repo".into();
    }
    match f.state() {
        "MERGED" => {
            // A merge that may have turned a nightly red is not landed, whatever the tree says.
            if f.red() != "-" {
                format!("STALLED nightly red after PR #{pr}: {}", f.red())
            } else if gt(dirty, 0) {
                format!("STALLED PR #{pr} merged, {dirty} dirty file(s) left{nm}")
            } else if in_pr != "1" {
                format!("STALLED commits after merged PR #{pr}")
            } else {
                plan_bucket(f, &format!("PR #{pr} merged, tree clean"), true, item)
            }
        }
        "OPEN" => open_bucket(f),
        "CLOSED" => {
            // Closed beside a merged PR of its own was replaced; alone it is the session's to explain.
            if f.landed() != "-" {
                let why = format!("PR #{pr} closed, its PRs {} merged", f.landed());
                plan_bucket(f, &why, true, item)
            } else {
                format!("STALLED PR #{pr} closed without merging")
            }
        }
        _ => no_pr_bucket(f),
    }
}

/// bucket_facts with no PR: the work left in the tree, else the plan's answer.
fn no_pr_bucket(f: &Facts) -> String {
    let (dirty, ahead, nm) = (f.dirty(), f.ahead(), f.names());
    if gt(dirty, 0) {
        format!("STALLED {dirty} dirty file(s){nm}, no PR")
    } else if gt(ahead, 0) {
        format!("STALLED {ahead} file(s) not on the default branch, no PR")
    } else {
        clean_bucket(f)
    }
}

/// bucket_facts for an open PR: handed to another item, waiting on a landing, left with an item
/// that closed, else its CI.
fn open_bucket(f: &Facts) -> String {
    let (pr, dirty, in_pr, item, phases, next) =
        (f.pr(), f.dirty(), f.in_pr(), f.item(), f.phases(), f.next());
    let held = held_off(f);
    if held || handed_off(item, pr, dirty, in_pr, f.job()) {
        let slug = before_first(after_first(item, ":"), " ");
        let why = if held {
            format!(
                "PR #{pr} holds this work, its head branch {} owns it",
                f.held()
            )
        } else if item.starts_with("handed:row:") {
            let row = slug.strip_prefix("row:").unwrap_or(slug);
            format!("PR #{pr} handed back to board row {row}, which owns it")
        } else if item.starts_with("handed:") {
            format!("PR #{pr} handed to item {slug}, which owns it")
        } else {
            format!("PR #{pr} parked for review, its item {slug} owns it")
        };
        return match phases {
            "-" | "none" => format!("DONE {why}"),
            "missing" => format!("STALLED {why}, its plan file is missing"),
            _ if all_done(phases) || next.starts_with("queued:") => format!("DONE {why}"),
            _ => format!("LANDED {why}, next phase: {next}"),
        };
    }
    let wait = f.wait_on();
    if let Some(v) = wait.strip_prefix("failed ") {
        return validate_failed_bucket(pr, v, item, dirty, in_pr);
    }
    if let Some(b) = wait_bucket(pr, wait, f.ci()) {
        return b;
    }
    if pr_left(item, pr, f.ci(), dirty, in_pr, f.job()) {
        let s = item.strip_prefix("moved:").unwrap_or(item);
        return format!(
            "DONE PR #{pr} stays with its item {}, which {}",
            before_first(s, " "),
            after_first(s, " ")
        );
    }
    if f.draft() && !matches!(f.ci(), "FAIL" | "NOSTART" | "PENDING") {
        return draft_bucket(f);
    }
    match f.ci() {
        "FAIL" => format!("STALLED PR #{pr} CI red"),
        "NOSTART" => {
            format!("WORKING PR #{pr} CI never started (its jobs ran no steps), waiting on billing")
        }
        "PENDING" => format!("WORKING PR #{pr} CI running"),
        "-" => format!("STALLED PR #{pr} open, CI unknown, not merged"),
        "NONE" => format!("STALLED PR #{pr} open, no checks, not merged"),
        _ => format!("STALLED PR #{pr} green, not merged"),
    }
}

/// The bucket of an open PR's landing wait (pr_wait), or None when it waits on nothing.
fn wait_bucket(pr: &str, wait: &str, ci: &str) -> Option<String> {
    if wait == "-" {
        return None;
    }
    // Only the human's yes lands it, so a nudge to merge it is noise (agent-23, PR #7086, ar-12226).
    Some(match wait.strip_prefix("consent ") {
        Some(id) => {
            let ci = if ci == "PASS" { "green" } else { "open" };
            format!("NEEDS PR #{pr} {ci}, not merged: its protected file waits on pending ask {id}")
        }
        None => format!("WORKING PR #{pr} waiting on {wait}"),
    })
}

/// An open draft PR whose CI is green or unknown: a draft is not for merging, so it is no
/// "not merged" fact (ar-12451: the shepherd nudged sessions to merge drafts on shared branches).
/// The session's other facts decide: dirty files, commits after the PR, else the plan's answer.
/// A red draft keeps its CI red bucket.
fn draft_bucket(f: &Facts) -> String {
    let (pr, dirty, nm) = (f.pr(), f.dirty(), f.names());
    if gt(dirty, 0) {
        format!("STALLED {dirty} dirty file(s){nm} beside draft PR #{pr}")
    } else if f.in_pr() != "1" {
        format!("STALLED commits after draft PR #{pr}")
    } else {
        plan_bucket(
            f,
            &format!("draft PR #{pr} open, not for merging"),
            false,
            f.item(),
        )
    }
}

/// The work half of DONE: phases all ticked, no ask, nothing unlanded, not a red-main suspect. It
/// skips status, plan mode, a heavy child and the idle threshold, so a session can check its own
/// row mid-turn, when that row always reads WORKING busy.
pub fn session_finished(f: &Facts, rule: &Rule) -> bool {
    let idle = rule.idle_min.to_string();
    let g = f.with(1, "-").with(2, "0").with(4, "0").with(5, &idle);
    bucket_facts(&g, rule).starts_with("DONE")
}

/// `BUCKET reason` for one session. Who must act decides before whether the session is active: an
/// ask waits on the human, and a PR that is otherwise ready but cannot merge wastes the wait.
pub fn session_bucket(f: &Facts, rule: &Rule) -> String {
    let st = f.status();
    // Parked on purpose: its claude is gone, so a message would wake nothing.
    if st == "parked" {
        return "PARKED claude exited to save usage; claude-acct unpark resumes it".into();
    }
    // Its pane is gone and its window runs another session (facts::vacated_lines): a nudge or an
    // unpark there would reach that session, so nothing is sent (ar-12715).
    if st == "gone" {
        return "PARKED its pane is gone and its window holds another session; nothing to nudge or unpark".into();
    }
    // A headless run's replay: its item, not this tree, carries the work.
    if st == "done" {
        return "DONE headless run ended; its window shows the transcript until fleet-dispatch reap closes it".into();
    }
    if st == "waiting" {
        return if f.raw(2) == "1" {
            "NEEDS plan awaiting approval".into()
        } else {
            "NEEDS waiting on a prompt or permission".into()
        };
    }
    if gt(f.asks(), 0) {
        return ask_bucket(f, rule);
    }
    let cn = match conflicts(f, rule) {
        Break(b) => return b,
        Continue(cn) => cn,
    };
    // A background subagent's work lands in its own worktree, so this tree's facts say nothing
    // about it until it ends (2026-11-03 agent-10 read DONE mid-phase).
    let note = match st {
        "busy" => return format!("WORKING busy{cn}"),
        "idle" => idle_note(f, rule, cn),
        "shell" => shell_note(f, rule, cn),
        _ => Continue(String::new()),
    };
    let b = match note {
        Break(b) => b,
        Continue(note) => format!("{}{cn}{note}", bucket_facts(f, rule)),
    };
    asked_bucket(f, b)
}

/// A stall whose last turn handed the human a question or a step waits on them, filed as an ask or
/// not: hub %1014 slippi (2026-12-22) handed the human a sudo install step, filed no ask and read
/// STALLED for 14h, drawing nudges its busy prompt refused and tripping fleet-bottleneck. Only a
/// stall turns, and only with no subagent or detached job running: working, finished and conflict
/// facts stay what they were, and the stall's reason rides along.
fn asked_bucket(f: &Facts, b: String) -> String {
    let running = f.job() == "agent" || f.or_dash(25) != "-";
    match b.strip_prefix("STALLED").and_then(|r| r.strip_prefix(' ')) {
        Some(why) if f.status() == "idle" && f.asked() == "1" && !running => {
            format!("NEEDS its last turn hands you a question or a step ({why})")
        }
        _ => b,
    }
}

/// A session with an open question carries on with what does not depend on the answer: the
/// bucket stays NEEDS, but one whose activity alone would read working says so, and one whose own PR
/// conflicts says so too, so the conflict is a fact of its own to nudge: the ask does not stop the base
/// merge, and a PR left conflicting behind an ask stayed blocked past pr_blocked_h_max (.dotfiles#7335, ar-12104).
fn ask_bucket(f: &Facts, rule: &Rule) -> String {
    let alone = session_bucket(&f.with(3, "0"), rule);
    if alone == format!("STALLED PR #{} conflicts with its base branch", f.pr()) {
        return format!(
            "NEEDS {} pending ask(s), PR #{} conflicts with its base branch",
            f.asks(),
            f.pr()
        );
    }
    let busy = ["WORKING busy", "WORKING shell", "WORKING subagent"]
        .iter()
        .any(|p| alone.starts_with(p))
        || alone
            .strip_prefix("WORKING ")
            .is_some_and(|r| r.contains(" running detached"));
    if busy {
        format!("NEEDS {} pending ask(s), carrying on", f.asks())
    } else {
        format!("NEEDS {} pending ask(s)", f.asks())
    }
}

/// An open PR that conflicts with its base: the bucket when nothing else holds it (its CI green, or
/// unknown on a quiet session), else the clause every other reason carries.
fn conflicts(f: &Facts, rule: &Rule) -> ControlFlow<String, &'static str> {
    // A held PR's conflict is its head-branch owner's to merge up, not even a clause here.
    if f.state() != "OPEN" || f.or_dash(16) != "yes" || held_off(f) {
        return Continue("");
    }
    if conflict_ready(f, rule) && !pr_owned_elsewhere(f) {
        return Break(format!(
            "STALLED PR #{} conflicts with its base branch",
            f.pr()
        ));
    }
    Continue(", conflicts with its base branch")
}

/// The open PR is handed to another item (`handed:`) or left with one that closed (`moved:`): that item's
/// next start merges the base in, not this session, so its conflict is no STALLED here and open_bucket reads
/// DONE (ar-10379). A `review:` PR stays this session's to merge up (ar-10282), and a wait reason outranks a
/// left PR in open_bucket, so one waiting keeps its STALLED. Only the STALLED bucket yields: the conflict
/// clause still rides on every other reason.
fn pr_owned_elsewhere(f: &Facts) -> bool {
    let (item, pr, dirty, in_pr, job) = (f.item(), f.pr(), f.dirty(), f.in_pr(), f.job());
    (item.starts_with("handed:") && handed_off(item, pr, dirty, in_pr, job))
        || (f.wait_on() == "-" && pr_left(item, pr, f.ci(), dirty, in_pr, job))
}

/// An open PR that conflicts with its base and is otherwise ready (its CI green, or none or unknown on a
/// quiet session: a fresh PR reads NONE until its checks register): the one test of the STALLED-conflict bucket (conflicts) and of its blocker (open_blockers).
fn conflict_ready(f: &Facts, rule: &Rule) -> bool {
    f.state() == "OPEN"
        && f.or_dash(16) == "yes"
        && match f.ci() {
            "PASS" => true,
            "FAIL" | "NOSTART" | "PENDING" => false,
            _ => f.status() == "idle" && ge(f.idle(), rule.idle_min),
        }
}

/// An idle session's bucket when a subagent or a detached gate holds it, else the note its work
/// facts carry.
fn idle_note(f: &Facts, rule: &Rule, cn: &str) -> ControlFlow<String, String> {
    let (idle, job, stale) = (f.idle(), f.job(), rule.stale_min);
    let mut note = String::new();
    // Claude writes shell only for a background Bash; a background subagent leaves it idle.
    if job == "agent" && ge(idle, rule.idle_min) {
        if lt(idle, stale) {
            return Break(format!("WORKING subagent running{cn}"));
        }
        note = format!(", subagent running over {stale}m");
    }
    // A gate started with & runs on after its Bash call returned, so Claude reads idle (ar-1085):
    // the reason says what wakes the session when the gate ends.
    let detached = f.or_dash(25);
    if detached == "-" || job == "agent" {
        return Continue(note);
    }
    let what = if matches!(job, "test" | "marked") {
        "test"
    } else {
        "gate"
    };
    if ge(idle, rule.idle_min) && session_finished(f, rule) {
        return Continue(format!(", detached {what} still running"));
    }
    if !(lt(idle, stale) || matches!(job, "queue" | "marked")) {
        return Continue(format!(", detached {what} idle over {stale}m"));
    }
    // A wait the facts name (CI running, GitHub's merge queue) says more.
    let facts = bucket_facts(f, rule);
    if facts.starts_with("WORKING") && !facts.starts_with("WORKING idle ") {
        return Break(format!("{facts}{cn}"));
    }
    let wakes = if detached == "none" {
        "nothing wakes the session when it ends".to_string()
    } else {
        format!("its next wake-up is {detached}")
    };
    Break(format!("WORKING {what} running detached, {wakes}{cn}"))
}

/// A session in a background shell: WORKING while the shell is young or a queue gate,
/// else the note that says why the shell is not the work.
fn shell_note(f: &Facts, rule: &Rule, cn: &str) -> ControlFlow<String, String> {
    let (idle, job, stale) = (f.idle(), f.job(), rule.stale_min);
    let quiet = ge(idle, rule.idle_min);
    Continue(if quiet && job != "agent" && session_finished(f, rule) {
        // A finished plan is not waiting on its shell: DONE tells it to stop the shell first.
        ", background shell still running".into()
    } else if quiet && job == "hung" {
        // 2026-11-09 agent-51 read WORKING 100m on a shell waiting for its own parent.
        format!(", {}", rule.hung)
    } else if quiet && job == "ended" {
        // A pgrep loop on a gate that exited never ends (ar-5157).
        format!(", {}", rule.ended)
    } else if quiet && (job == "jobs" || job == "none") {
        // Only a gate, test, build, checkout, subagent or event wait is work worth 120m.
        ", background shell is not a gate or test".into()
    } else if lt(idle, stale) || matches!(job, "queue" | "marked") {
        // queue: a live queue gate (agent-land) outlasts the threshold by design (ar-2346); marked: a
        // fleet-sessions gate-run the session marked, which its own cap ends (ar-11860).
        return Break(format!("WORKING shell{cn}"));
    } else {
        // The threshold, not the minutes: a reason that changed every pass would re-nudge.
        format!(", background shell idle over {stale}m")
    })
}

/// Every reason session_finished is false, `; `-separated, empty when it is true. `ids` are the
/// open ask ids, comma-separated; bucket_facts names only the first reason, and a session told it
/// is unfinished needs all of them.
pub fn work_blockers(ids: &str, f: &Facts, rule: &Rule) -> String {
    let mut w = Blockers {
        b: Vec::new(),
        // A closed or absent PR beside a merged PR of its own was replaced.
        merged: matches!(f.state(), "-" | "CLOSED") && f.landed() != "-",
        left: false,
        item: f.item().to_string(),
    };
    let ids: Vec<&str> = words(ids).collect();
    if !ids.is_empty() {
        w.b.extend(ids.iter().map(|id| format!("open ask {id}")));
    } else if gt(f.asks(), 0) {
        w.b.push(format!("{} open ask(s)", f.asks()));
    }
    match f.git() {
        "gone" => {}
        "1" => {
            match f.state() {
                "MERGED" => merged_blockers(f, &mut w),
                "OPEN" => open_blockers(f, rule, &mut w),
                "CLOSED" if !w.merged => w.b.push(format!("PR #{} closed without merging", f.pr())),
                "CLOSED" => {}
                _ => no_pr_blockers(f, &mut w),
            }
            plan_blockers(f, &mut w);
        }
        _ => w.b.push("not in a git repo".into()),
    }
    let mut out = w.b.join("; ");
    // A finished session is told to stop its shell; any other one is held up by it.
    if !out.is_empty() && f.status() == "shell" && f.job() == "hung" && ge(f.idle(), rule.idle_min)
    {
        out = format!("{out}; {}", rule.hung);
    }
    out
}

/// The reasons a settled PR alone leaves, `state` MERGED or CLOSED: what `work_blockers` says of a session
/// with that PR, every phase ticked and nothing else open or unlanded.
pub fn settled_pr_blockers(pr: &str, state: &str, ci: &str, rule: &Rule) -> String {
    let words = [
        "idle", "0", "0", "0", "30", "1", "0", "0", pr, state, ci, "1", "-", "1/1", "-",
    ];
    work_blockers("", &Facts::new(&fleet_base::call::strs(&words)), rule)
}

/// work_blockers' running answer: the reasons so far, whether the work counts as merged, whether
/// an item took the PR along (`left`), and the row's item less its landers.
struct Blockers {
    b: Vec<String>,
    merged: bool,
    left: bool,
    item: String,
}

/// The words of a comma- or blank-separated list.
fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty())
}

fn merged_blockers(f: &Facts, w: &mut Blockers) {
    let (pr, dirty) = (f.pr(), f.dirty());
    w.merged = true;
    if f.red() != "-" {
        w.b.push(format!("nightly red after PR #{pr}: {}", f.red()));
    }
    if gt(dirty, 0) {
        w.b.push(format!("{dirty} dirty file(s){}", f.names()));
    }
    if f.in_pr() != "1" {
        w.b.push(format!("commits after merged PR #{pr}"));
    }
}

fn open_blockers(f: &Facts, rule: &Rule, w: &mut Blockers) {
    let (pr, dirty, in_pr, item, wait) = (f.pr(), f.dirty(), f.in_pr(), f.item(), f.wait_on());
    if held_off(f) {
        w.merged = true;
    } else if handed_off(item, pr, dirty, in_pr, f.job()) {
        w.merged = true;
        // Its own item parked in review leaves merging the base in to this session, so a conflict that reads
        // STALLED (conflicts) keeps it: dotfiles-agent-14 read STALLED with PR #6116 conflicting and parked for
        // review, and its close verdict read "now: quiet 60m, nothing to land" (ar-10282). A PR handed to another
        // item is that item's to merge up.
        if item.starts_with("review:") && conflict_ready(f, rule) {
            w.b.push(format!("PR #{pr} open, conflicts with its base branch"));
        }
    } else if (wait.starts_with("failed ") || wait.starts_with("after: "))
        && validate_failed_done(item, dirty, in_pr)
    {
        (w.merged, w.left) = (true, true);
    } else if let Some(v) = wait.strip_prefix("failed ") {
        w.b.push(format!("PR #{pr} failed validation ({v})"));
    } else if wait != "-" {
        w.b.push(format!("PR #{pr} open, waiting on {wait}"));
    } else if pr_left(item, pr, f.ci(), dirty, in_pr, f.job()) {
        (w.merged, w.left) = (true, true);
    } else {
        w.b.push(match f.ci() {
            "NONE" => format!("PR #{pr} open, no checks"),
            "" => format!("PR #{pr} open, CI -"),
            c => format!("PR #{pr} open, CI {c}"),
        });
    }
}

fn no_pr_blockers(f: &Facts, w: &mut Blockers) {
    let (dirty, ahead, nm) = (f.dirty(), f.ahead(), f.names());
    if num(dirty).unwrap_or(0) + num(ahead).unwrap_or(0) <= 0 {
        w.item = lander_rest(&w.item, f.landers(), f.job());
    }
    if gt(dirty, 0) {
        w.b.push(format!("{dirty} dirty file(s){nm}, no PR"));
    }
    if gt(ahead, 0) {
        w.b.push(format!("{ahead} file(s) not on the default branch, no PR"));
    }
}

/// The plan's phases and the row's own items. A failed validation, an item that moved on with the
/// PR, or a lander that ended its turn took its phases along.
fn plan_blockers(f: &Facts, w: &mut Blockers) {
    let (phases, next, item20) = (f.phases(), f.next(), f.item());
    // A PR of its own merged while another is open: nothing is landed until every PR settles, but
    // "nothing merged" would deny the PR the transcript names (ar-165).
    let mwhy = match f.or_dash(23) {
        "-" => "nothing merged".to_string(),
        m => format!("only {m} merged"),
    };
    let moved = item20.starts_with("moved:");
    let finished = all_done(phases) || next.starts_with("queued:");
    if !(w.left || (item20.starts_with("own:") && w.item == "-")) {
        match phases {
            // An item that moved on took the work with it.
            "-" if !(w.merged || moved) => w.b.push(format!("no plan file and {mwhy}")),
            "none" if !w.merged => {
                w.b.push(format!("plan has no ## Phases checklist and {mwhy}"))
            }
            "missing" if !moved => w.b.push("its plan file is missing".into()),
            "-" | "none" | "missing" => {}
            _ if !finished => w.b.push(format!("next phase: {next}")),
            _ => {}
        }
    }
    if let Some(own) = w.item.strip_prefix("own:") {
        // Every phase ticked or held by another item leaves only the item to close, so its close
        // verdict is after, not keep (ucp-agent-82 2026-11-11).
        let held = !matches!(phases, "-" | "none" | "missing") && finished;
        let lines: Vec<String> = words(own)
            .map(|id| {
                if held {
                    format!("its item {id} is still open with every phase done or queued")
                } else {
                    format!("its item {id} is running here")
                }
            })
            .collect();
        w.b.extend(lines);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn rule() -> Rule {
        Rule {
            idle_min: 10,
            stale_min: 120,
            hung: "HUNG".into(),
            ended: "ENDED".into(),
        }
    }

    /// Facts from bash-style words: `b idle 0 0 0 30 1 ...`.
    pub(crate) fn f(words: &str) -> Facts {
        Facts::new(
            &words
                .split(' ')
                .map(|w| {
                    if w == "''" {
                        String::new()
                    } else {
                        w.to_string()
                    }
                })
                .collect::<Vec<_>>(),
        )
    }

    /// Facts with position `n` (1-based) set to each `(n, v)`, the rest from `base`.
    fn at(base: &str, set: &[(usize, &str)]) -> Facts {
        set.iter().fold(f(base), |acc, (n, v)| acc.with(*n, v))
    }

    #[test]
    fn the_status_decides_before_any_fact() {
        let r = rule();
        assert!(session_bucket(&f("parked 0 0 0 30 1 0 0"), &r).starts_with("PARKED "));
        assert!(session_bucket(&f("done 0 0 0 30 1 0 0"), &r).starts_with("DONE headless"));
        assert_eq!(
            session_bucket(&f("waiting 1 0 0 0 1"), &r),
            "NEEDS plan awaiting approval"
        );
        assert_eq!(
            session_bucket(&f("waiting 0 0 0 0 1"), &r),
            "NEEDS waiting on a prompt or permission"
        );
    }

    #[test]
    fn a_wait_on_its_own_background_agent_is_no_needs() {
        // ar-11109: Claude writes busy (2.1.355, probed 2026-12-21) or idle for this wait, never waiting.
        let r = rule();
        let busy = f("busy 0 0 0 0 1 0 0");
        assert_eq!(session_bucket(&busy, &r), "WORKING busy");
        let idle = busy.with(1, "idle").with(5, "20").with(17, "agent");
        assert_eq!(session_bucket(&idle, &r), "WORKING subagent running");
    }

    #[test]
    fn an_ask_reads_needs_and_says_when_the_session_carries_on() {
        let r = rule();
        assert_eq!(
            session_bucket(&f("busy 0 2 0 0 1 0 0"), &r),
            "NEEDS 2 pending ask(s), carrying on"
        );
        assert_eq!(
            session_bucket(&f("idle 0 1 0 30 1 0 0 - - - 1"), &r),
            "NEEDS 1 pending ask(s)"
        );
    }

    #[test]
    fn an_ask_beside_a_conflicting_ready_pr_names_the_conflict() {
        let r = rule();
        let ask = "idle 0 1 0 30 1 0 0 9 OPEN PASS 1 - - - yes";
        assert_eq!(
            session_bucket(&f(ask), &r),
            "NEEDS 1 pending ask(s), PR #9 conflicts with its base branch"
        );
        // CI running: the conflict is not the blocker yet, the ask reads as before.
        assert_eq!(
            session_bucket(&at(ask, &[(11, "PENDING")]), &r),
            "NEEDS 1 pending ask(s)"
        );
        // CI red: the conflict rides on the red's reason and is no conflict nudge, ask or not.
        assert_eq!(
            session_bucket(&at(ask, &[(11, "FAIL")]), &r),
            "NEEDS 1 pending ask(s)"
        );
    }

    #[test]
    fn a_conflict_stalls_a_ready_pr_and_rides_along_on_any_other() {
        let r = rule();
        let base = "busy 0 0 0 0 1 0 0 9 OPEN PASS 1 - - - yes";
        assert_eq!(
            session_bucket(&f(base), &r),
            "STALLED PR #9 conflicts with its base branch"
        );
        let running = at(base, &[(11, "PENDING")]);
        assert_eq!(
            session_bucket(&running, &r),
            "WORKING busy, conflicts with its base branch"
        );
        // No checks (ar-12510): ready once the session is idle, as unknown CI is; a busy one waits.
        let busy_none = at(base, &[(11, "NONE")]);
        assert_ne!(
            session_bucket(&busy_none, &r),
            "STALLED PR #9 conflicts with its base branch"
        );
        let none = at(base, &[(1, "idle"), (5, "30"), (11, "NONE")]);
        assert_eq!(
            session_bucket(&none, &r),
            "STALLED PR #9 conflicts with its base branch"
        );
        // Unknown CI: ready only once the session is idle past the threshold.
        let unknown = at(base, &[(1, "idle"), (5, "30"), (11, "-")]);
        assert_eq!(
            session_bucket(&unknown, &r),
            "STALLED PR #9 conflicts with its base branch"
        );
        // No checks and no conflict reads as no checks, never green; the blocker agrees on CI.
        let clear = at(base, &[(1, "idle"), (5, "30"), (11, "NONE"), (16, "no")]);
        assert_eq!(
            session_bucket(&clear, &r),
            "STALLED PR #9 open, no checks, not merged"
        );
        assert!(work_blockers("", &clear, &r).contains("PR #9 open, no checks"));
    }

    /// ar-12625, dotfiles #7589 on 2026-12-30: phase sessions whose parts were pushed to the shared
    /// branch port/dispatch-switch read its red and conflict as STALLED.
    #[test]
    fn a_shared_pr_held_by_another_branch_stalls_only_its_owner() {
        let r = rule();
        let held = |line: &str| at(line, &[(14, "1/1"), (29, "port/dispatch-switch")]);
        let why = "PR #7589 holds this work, its head branch port/dispatch-switch owns it";
        let red = held("idle 0 0 0 60 1 0 0 7589 OPEN FAIL 1 - - - no");
        assert_eq!(session_bucket(&red, &r), format!("DONE {why}"));
        assert!(session_finished(&red, &r));
        assert_eq!(work_blockers("", &red, &r), "");
        let conflict = held("idle 0 0 0 60 1 0 0 7589 OPEN PASS 1 - - - yes");
        assert_eq!(session_bucket(&conflict, &r), format!("DONE {why}"));
        assert_eq!(work_blockers("", &conflict, &r), "");
        let next = conflict.with(14, "1/2").with(15, "P2");
        assert_eq!(
            session_bucket(&next, &r),
            format!("LANDED {why}, next phase: P2")
        );
        // NEGATIVE CONTROL: while the held PR's CI runs, the session still waits on it (ar-82).
        let running = held("idle 0 0 0 60 1 0 0 7589 OPEN PENDING 1 - - - no");
        assert!(!session_bucket(&running, &r).contains("holds this work"));
        let green = held("idle 0 0 0 60 1 0 0 7589 OPEN PASS 1 - - - no");
        assert_eq!(session_bucket(&green, &r), format!("DONE {why}"));
        // NEGATIVE CONTROLS: the owner (no held branch) stalls on the same PR, and work here
        // outside the PR keeps the red this session's.
        let own = red.with(29, "-");
        assert_eq!(session_bucket(&own, &r), "STALLED PR #7589 CI red");
        let own = conflict.with(29, "-");
        assert_eq!(
            session_bucket(&own, &r),
            "STALLED PR #7589 conflicts with its base branch"
        );
        let dirty = red.with(7, "2");
        assert_eq!(session_bucket(&dirty, &r), "STALLED PR #7589 CI red");
        let after = red.with(12, "0");
        assert_eq!(session_bucket(&after, &r), "STALLED PR #7589 CI red");
    }

    #[test]
    fn a_conflicting_pr_handed_to_its_item_is_still_a_blocker() {
        // dotfiles-agent-14, 2026-12-17 18:51: PR #6116 parked for review with its item, conflicting, quiet 60m (ar-10282).
        let r = rule();
        let row = at(
            "idle 0 0 0 60 1 0 0 6116 OPEN PASS 1 - - - yes",
            &[(20, "review:what-coudl-we-cut-tidy-fairy-p10 pr 6116")],
        );
        assert_eq!(
            session_bucket(&row, &r),
            "STALLED PR #6116 conflicts with its base branch"
        );
        assert_eq!(
            work_blockers("", &row, &r),
            "PR #6116 open, conflicts with its base branch"
        );
        // NEGATIVE CONTROLS: a PR handed to another item, or left with an item that moved on, is not this
        // session's to merge up; clean, the handoff holds nothing here; a running PR's conflict only rides along.
        assert_eq!(work_blockers("", &row.with(20, "handed:x pr 6116"), &r), "");
        // ... and its bucket agrees: DONE, not a STALLED conflict nobody here can act on (ar-10379).
        assert!(session_bucket(&row.with(20, "handed:x pr 6116"), &r)
            .starts_with("DONE PR #6116 handed to item x, which owns it"));
        assert!(session_bucket(&row.with(20, "handed:row:ar-1 pr 6116"), &r).starts_with("DONE "));
        assert!(
            session_bucket(&row.with(20, "moved:s moved on (cancelled)"), &r)
                .starts_with("DONE PR #6116 stays with its item s, which moved on (cancelled)")
        );
        // NEGATIVE CONTROLS: dirty files, or a live gate, keep the PR this session's.
        assert!(
            session_bucket(&row.with(20, "handed:x pr 6116").with(7, "2"), &r)
                .starts_with("STALLED")
        );
        assert!(
            session_bucket(&row.with(20, "handed:x pr 6116").with(17, "gate"), &r)
                .starts_with("STALLED")
        );
        assert_eq!(
            work_blockers("", &row.with(20, "moved:s moved on (cancelled)"), &r),
            ""
        );
        assert_eq!(work_blockers("", &row.with(16, "no"), &r), "");
        assert!(
            session_bucket(&row.with(16, "no"), &r).starts_with("DONE PR #6116 parked for review")
        );
        assert_eq!(work_blockers("", &row.with(11, "PENDING"), &r), "");
        // A PR still this session's names its CI, never a second conflict line.
        assert_eq!(
            work_blockers("", &row.with(20, "-"), &r),
            "PR #6116 open, CI PASS; no plan file and nothing merged"
        );
    }

    #[test]
    fn bucket_facts_reads_the_tree_then_the_pr_then_the_plan() {
        let r = rule();
        let table = [
            ("idle 0 0 1 30 1 0 0", "WORKING heavy child process"),
            ("idle 0 0 0 3 1 0 0", "WORKING idle 3m"),
            ("idle 0 0 0 30 gone 0 0", "DONE its worktree was removed"),
            ("idle 0 0 0 30 0 0 0", "CHAT not in a git repo"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 Tests", "STALLED nightly red after PR #875: Tests"),
            ("idle 0 0 0 30 1 2 0 875 MERGED PASS 1 - - - - - a,b", "STALLED PR #875 merged, 2 dirty file(s) left (a,b)"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 0", "STALLED commits after merged PR #875"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3", "DONE PR #875 merged, tree clean, all 3 phases done"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 Phase-2", "LANDED PR #875 merged, tree clean, next phase: Phase-2"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 queued:x-p2", "DONE PR #875 merged, tree clean, its next phases are queue items: x-p2"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - none", "DONE PR #875 merged, tree clean, single-phase plan, its PR landed"),
            ("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing", "STALLED PR #875 merged, tree clean, its plan file is missing"),
            ("idle 0 0 0 30 1 0 0 9 OPEN FAIL 1", "STALLED PR #9 CI red"),
            ("idle 0 0 0 30 1 0 0 9 OPEN PENDING 1", "WORKING PR #9 CI running"),
            ("idle 0 0 0 30 1 0 0 9 OPEN - 1", "STALLED PR #9 open, CI unknown, not merged"),
            ("idle 0 0 0 30 1 0 0 9 OPEN PASS 1", "STALLED PR #9 green, not merged"),
            ("idle 0 0 0 30 1 0 0 9 CLOSED - 1", "STALLED PR #9 closed without merging"),
            ("idle 0 0 0 30 1 3 0 - - - 1", "STALLED 3 dirty file(s), no PR"),
            ("idle 0 0 0 30 1 0 2 - - - 1", "STALLED 2 file(s) not on the default branch, no PR"),
            ("idle 0 0 0 30 1 0 0 - - - 1", "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"),
        ];
        for (words, want) in table {
            assert_eq!(session_bucket(&f(words), &r), want, "{words}");
        }
    }

    /// ar-12451: a session on a shared branch whose PR is an open draft holding HEAD read STALLED
    /// "green, not merged" (or "CI unknown"), and the shepherd nudged it to merge a draft.
    #[test]
    fn a_draft_pr_is_no_not_merged_fact_its_other_facts_decide() {
        let r = rule();
        for ci in ["PASS", "-", "NONE"] {
            let base = format!("idle 0 0 0 30 1 0 0 9 OPEN {ci} 1");
            let draft = |set: &[(usize, &str)]| {
                let mut all = vec![(28, "1")];
                all.extend_from_slice(set);
                session_bucket(&at(&base, &all), &r)
            };
            assert_eq!(
                draft(&[(14, "1/3"), (15, "P2")]),
                "LANDED draft PR #9 open, not for merging, next phase: P2",
                "{ci}"
            );
            assert_eq!(
                draft(&[]),
                "CHAT draft PR #9 open, not for merging, no plan file, no queue item: the human's conversation",
                "{ci}"
            );
            assert_eq!(
                draft(&[(7, "2"), (18, "a,b")]),
                "STALLED 2 dirty file(s) (a,b) beside draft PR #9",
                "{ci}"
            );
            assert_eq!(
                draft(&[(12, "0")]),
                "STALLED commits after draft PR #9",
                "{ci}"
            );
            // NEGATIVE CONTROL: the same PR ready for review keeps its not-merged fact.
            let ready = session_bucket(&at(&base, &[(28, "0")]), &r);
            assert!(ready.ends_with("not merged"), "{ci}: {ready}");
        }
        // A red draft keeps its CI red, and a running one its CI running.
        let red = at("idle 0 0 0 30 1 0 0 9 OPEN FAIL 1", &[(28, "1")]);
        assert_eq!(session_bucket(&red, &r), "STALLED PR #9 CI red");
        let running = at("idle 0 0 0 30 1 0 0 9 OPEN PENDING 1", &[(28, "1")]);
        assert_eq!(session_bucket(&running, &r), "WORKING PR #9 CI running");
    }

    #[test]
    fn an_open_pr_handed_or_left_belongs_to_its_item() {
        let r = rule();
        let base = "idle 0 0 0 30 1 0 0 9 OPEN FAIL 1";
        let h = at(base, &[(20, "handed:ucp-3413 pr 9")]);
        assert_eq!(
            session_bucket(&h, &r),
            "DONE PR #9 handed to item ucp-3413, which owns it"
        );
        let row = at(
            base,
            &[(20, "handed:row:ar-1 pr 9"), (14, "1/3"), (15, "P2")],
        );
        assert_eq!(
            session_bucket(&row, &r),
            "LANDED PR #9 handed back to board row ar-1, which owns it, next phase: P2"
        );
        let rv = at(base, &[(20, "review:s pr 9")]);
        assert_eq!(
            session_bucket(&rv, &r),
            "DONE PR #9 parked for review, its item s owns it"
        );
        // A live gate still lands it here.
        let gate = at(base, &[(20, "review:s pr 9"), (17, "gate")]);
        assert_eq!(session_bucket(&gate, &r), "STALLED PR #9 CI red");
        let left = at(
            "idle 0 0 0 30 1 0 0 9 OPEN PASS 1",
            &[(20, "moved:db-527 moved on (cancelled)")],
        );
        assert_eq!(
            session_bucket(&left, &r),
            "DONE PR #9 stays with its item db-527, which moved on (cancelled)"
        );
        assert!(session_finished(&left, &r));
    }

    #[test]
    fn pr_left_needs_a_closed_item_and_nothing_outside_the_pr() {
        let m = "moved:s moved on (cancelled)";
        assert!(pr_left(m, "9", "PASS", "0", "1", "-"));
        assert!(pr_left(
            "moved:s moved on (failed pr 9)",
            "o/r#9",
            "PASS",
            "0",
            "1",
            "-"
        ));
        assert!(!pr_left(
            "moved:s moved on (failed pr 8)",
            "9",
            "PASS",
            "0",
            "1",
            "-"
        ));
        assert!(!pr_left(
            "moved:s moved on (done)",
            "9",
            "PASS",
            "0",
            "1",
            "-"
        ));
        assert!(!pr_left(m, "9", "FAIL", "0", "1", "-"));
        assert!(!pr_left(m, "9", "PASS", "1", "1", "-"));
        assert!(!pr_left(m, "9", "PASS", "0", "0", "-"));
        for j in ["gate", "queue"] {
            assert!(!pr_left(m, "9", "PASS", "0", "1", j));
        }
        assert!(!pr_left("own:s", "9", "PASS", "0", "1", "-"));
    }

    #[test]
    fn a_landing_wait_names_what_the_pr_waits_on() {
        let r = rule();
        let base = "idle 0 0 0 30 1 0 0 9 OPEN PASS 1";
        let w = |v: &str, item: &str| session_bucket(&at(base, &[(21, v), (20, item)]), &r);
        assert_eq!(
            w("GitHub's merge queue", "-"),
            "WORKING PR #9 waiting on GitHub's merge queue"
        );
        assert_eq!(
            w("failed v-1", "moved:s (requeued)"),
            "DONE PR #9 failed validation (v-1), its item went back to the queue with the findings"
        );
        assert_eq!(
            w("failed v-1", "own:s,t"),
            "STALLED PR #9 failed validation (v-1): fix its findings (agent-queue show s) and push"
        );
        // a green PR held on a pending protected-file ask waits on the human, not the session
        assert_eq!(
            w("consent XIurjr", "own:s"),
            "NEEDS PR #9 green, not merged: its protected file waits on pending ask XIurjr"
        );
        // an agent's answered ask hold (proof.rs ask_hold) stays the session's, not the human's
        assert_eq!(
            w("ask eD0bNA, answered", "own:s"),
            "WORKING PR #9 waiting on ask eD0bNA, answered"
        );
    }

    #[test]
    fn a_detached_gate_or_shell_reads_by_what_it_is_and_how_long() {
        let r = rule();
        let b = |words: &str, set: &[(usize, &str)]| session_bucket(&at(words, set), &r);
        let det = [(17, "gate"), (25, "none")];
        let wakes = "WORKING gate running detached, nothing wakes the session when it ends";
        assert_eq!(b("idle 0 0 0 30 1 0 0 9 OPEN PASS 1", &det), wakes);
        let ci = b(
            "idle 0 0 0 30 1 0 0 9 OPEN PENDING 1",
            &[(17, "test"), (25, "in 5m")],
        );
        assert_eq!(ci, "WORKING PR #9 CI running");
        let old = "STALLED PR #9 green, not merged, detached gate idle over 120m";
        assert_eq!(b("idle 0 0 0 200 1 0 0 9 OPEN PASS 1", &det), old);
        assert_eq!(
            b("idle 0 0 0 30 1", &[(17, "agent")]),
            "WORKING subagent running"
        );
    }

    #[test]
    fn a_background_shell_reads_by_its_job() {
        let r = rule();
        let sh = |words: &str, job: &str| session_bucket(&at(words, &[(17, job)]), &r);
        let table = [
            ("hung", "STALLED PR #9 green, not merged, HUNG"),
            ("ended", "STALLED PR #9 green, not merged, ENDED"),
            (
                "none",
                "STALLED PR #9 green, not merged, background shell is not a gate or test",
            ),
            ("test", "WORKING shell"),
        ];
        for (job, want) in table {
            assert_eq!(sh("shell 0 0 0 30 1 0 0 9 OPEN PASS 1", job), want, "{job}");
        }
        assert_eq!(
            sh("shell 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3", "test"),
            "DONE PR #875 merged, tree clean, all 3 phases done, background shell still running"
        );
    }

    #[test]
    fn a_lander_that_ended_its_turn_leaves_nothing_here() {
        assert_eq!(lander_rest("own:a,b", "b", "-"), "own:a");
        assert_eq!(lander_rest("own:a", "a", "-"), "-");
        assert_eq!(lander_rest("own:a", "a", "gate"), "own:a");
        assert_eq!(lander_rest("own:a", "-", "-"), "own:a");
        assert_eq!(lander_rest("moved:a", "a", "-"), "moved:a");
        let r = rule();
        let row = at(
            "idle 0 0 0 30 1 0 0 - - - 1",
            &[(20, "own:ar-9624"), (26, "ar-9624")],
        );
        assert!(session_bucket(&row, &r)
            .starts_with("DONE clean, nothing on the branch, its lander item ar-9624"));
        assert!(session_finished(&row, &r));
        assert_eq!(work_blockers("", &row, &r), "");
    }

    #[test]
    fn an_own_item_carried_or_running_reads_working_or_stalled() {
        let r = rule();
        let run = at("idle 0 0 0 30 1 0 0 - - - 1", &[(20, "own:coord")]);
        assert_eq!(
            session_bucket(&run, &r),
            "STALLED clean, nothing on the branch, no plan file, its item coord is running here"
        );
        let carried = run.with(24, "ucp-1");
        assert_eq!(session_bucket(&carried, &r), "WORKING clean, nothing on the branch, no plan file, its item coord is carried by live items: ucp-1");
        assert!(!session_finished(&carried, &r));
    }

    #[test]
    fn a_turn_handing_the_human_a_step_reads_needs_not_stalled() {
        // hub %1014 slippi, 2026-12-23: idle 4.2h, clean, its item running, its last turn handing
        // the human a sudo install step with no ask filed; the prompt took no keys.
        let r = rule();
        let slippi = at(
            "idle 0 0 0 252 1 0 0 - - - 1",
            &[
                (17, "none"),
                (20, "own:set-up-slippi-melee-online-and-the-gamec"),
            ],
        );
        assert!(session_bucket(&slippi, &r).starts_with("STALLED "));
        let asked = slippi.with(27, "1");
        assert_eq!(
            session_bucket(&asked, &r),
            "NEEDS its last turn hands you a question or a step (clean, nothing on the branch, no plan file, its item set-up-slippi-melee-online-and-the-gamec is running here)"
        );
        // A filed ask still says so; a busy turn is still working; the work half is unchanged.
        assert_eq!(
            session_bucket(&asked.with(3, "1"), &r),
            "NEEDS 1 pending ask(s)"
        );
        assert_eq!(session_bucket(&asked.with(1, "busy"), &r), "WORKING busy");
        assert_eq!(session_finished(&asked, &r), session_finished(&slippi, &r));
        // Only a stall turns: a running subagent, a detached gate or a chat session keeps its
        // bucket, and an ask carrying on past one keeps its suffix.
        let sub = asked.with(5, "30").with(17, "agent");
        assert!(session_bucket(&sub, &r).starts_with("WORKING subagent"));
        // Past FLEET_SHELL_STALE_MIN a subagent or detached gate still running stalls, and stays one.
        assert!(session_bucket(&asked.with(17, "agent"), &r).starts_with("STALLED "));
        assert!(session_bucket(&asked.with(25, "none"), &r).starts_with("STALLED "));
        let chat = at("idle 0 0 0 252 1 0 0 - - - 1", &[(27, "1")]);
        assert!(session_bucket(&chat, &r).starts_with("CHAT "));
        assert_eq!(
            session_bucket(&sub.with(3, "1"), &r),
            "NEEDS 1 pending ask(s), carrying on"
        );
    }

    #[test]
    fn a_failed_reviewer_whose_item_is_done_has_no_after_wait_blocker() {
        let r = rule();
        let row = at(
            "idle 0 0 0 30 1 0 1 8207 OPEN PASS 1 - 0/1 review",
            &[
                (20, "moved:validate-ar-13061-d8c99e70 moved on (done)"),
                (21, "after: ar-13061"),
            ],
        );
        assert_eq!(work_blockers("", &row, &r), "");
        assert_eq!(work_blockers("a1", &row, &r), "open ask a1");
        for unfinished in [
            row.with(20, "own:validate-ar-13061-d8c99e70"),
            row.with(7, "1"),
            row.with(12, "0"),
        ] {
            assert!(work_blockers("", &unfinished, &r)
                .contains("PR #8207 open, waiting on after: ar-13061"));
        }
    }

    #[test]
    fn work_blockers_lists_every_reason_session_finished_is_false() {
        let r = rule();
        let wb = |ids: &str, w: &str| work_blockers(ids, &f(w), &r);
        assert_eq!(wb("", "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3"), "");
        assert_eq!(
            wb("a1,a2", "busy 0 2 0 0 1 0 0 875 MERGED PASS 1 - 3/3"),
            "open ask a1; open ask a2"
        );
        assert_eq!(
            wb("", "busy 0 2 0 0 1 0 0 875 MERGED PASS 1 - 3/3"),
            "2 open ask(s)"
        );
        assert_eq!(wb("", "busy 0 0 0 0 0"), "not in a git repo");
        assert_eq!(wb("", "busy 0 0 0 0 1 1 0 875 MERGED PASS 0 Tests 1/3 P2 - - x"),
            "nightly red after PR #875: Tests; 1 dirty file(s) (x); commits after merged PR #875; next phase: P2");
        assert_eq!(
            wb("", "busy 0 0 0 0 1 0 0 9 OPEN - 1"),
            "PR #9 open, CI -; no plan file and nothing merged"
        );
        assert_eq!(
            wb("", "busy 0 0 0 0 1 0 0 9 OPEN '' 1 - none"),
            "PR #9 open, CI -; plan has no ## Phases checklist and nothing merged"
        );
        assert_eq!(
            work_blockers(
                "",
                &at("busy 0 0 0 0 1 0 0 9 OPEN PASS 1 - -", &[(23, "#8")]),
                &r
            ),
            "PR #9 open, CI PASS; no plan file and only #8 merged"
        );
        assert_eq!(wb("", "busy 0 0 0 0 1 0 0 9 CLOSED - 1 - - - - - - #8"), "");
        assert_eq!(wb("", "busy 0 0 0 0 1 2 1 - - - 1 - missing"), "2 dirty file(s), no PR; 1 file(s) not on the default branch, no PR; its plan file is missing");
        let held = at(
            "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3",
            &[(20, "own:a,b")],
        );
        assert_eq!(work_blockers("", &held, &r), "its item a is still open with every phase done or queued; its item b is still open with every phase done or queued");
        let hung = at("shell 0 0 0 30 1 1 0 - - - 1 - 1/1", &[(17, "hung")]);
        assert_eq!(work_blockers("", &hung, &r), "1 dirty file(s), no PR; HUNG");
    }

    #[test]
    fn a_number_that_is_not_one_compares_false_both_ways() {
        let r = rule();
        // `[ "" -lt 10 ]` and `[ "" -ge 10 ]` both fail in bash: neither idle nor past the threshold.
        assert_eq!(session_bucket(&f("idle 0 0 0 '' 1 0 0 - - - 1"), &r), "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation");
        assert!(
            !all_done("x/3")
                && all_done("3/3")
                && all_done("4/3")
                && !all_done("2/3")
                && all_done("3")
        );
    }
}

#[cfg(test)]
mod classifier_tests;
