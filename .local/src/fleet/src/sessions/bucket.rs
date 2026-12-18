//! A session's bucket from its facts: the classifier `collect` runs once per row (session_bucket),
//! the work half of DONE a session checks mid-turn (session_finished), and every reason that half is
//! false (work_blockers). It reads only its arguments and the settings, and calls nothing: the facts
//! (git, PRs, the queue, the transcript) are gathered by the pass before it.
//!
//! The arguments keep the bash positions, so the pass passes the same list it passed the bash
//! function (`lib/bucket.sh` documents each position): `Facts` names them. A position read as a
//! number that is not one compares false both ways, as `[ x -gt 0 ]` does in bash.

use crate::ere::Ere;

/// The settings the classifier reads: the entry's FLEET_IDLE_MIN, FLEET_SHELL_STALE_MIN,
/// HUNG_REASON, ENDED_REASON and CANARY_SLUG_RE.
pub struct Rule {
    pub idle_min: i64,
    pub stale_min: i64,
    pub hung: String,
    pub ended: String,
    /// Empty: no slug is a canary.
    pub canary: String,
}

/// session_bucket's arguments, by their 1-based bash position.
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
    fn landers(&self) -> &str {
        self.or_dash(26)
    }

    /// These facts with position `n` set to `v` (a missing position in between reads empty).
    fn with(&self, n: usize, v: &str) -> Facts {
        let mut a = self.0.clone();
        if a.len() < n {
            a.resize(n, String::new());
        }
        a[n - 1] = v.to_string();
        Facts(a)
    }
}

/// The slug of a canary item still running for this session (`own:`, or `moved:` while it runs
/// under another name), else none. Every lane runs the same four-step canary brief, and a canary's
/// dirty tree is its run's diff, which nothing ever lands (ar-5878).
pub fn canary_open(item: &str, rule: &Rule) -> Option<String> {
    let s = if let Some(s) = item.strip_prefix("own:") {
        s
    } else if item.starts_with("moved:") && item.contains("(running in ") {
        &item["moved:".len()..]
    } else {
        return None;
    };
    if rule.canary.is_empty() {
        return None;
    }
    let re = Ere::new(&rule.canary);
    before_first(s, " ")
        .split(',')
        .find(|slug| re.is_match(slug))
        .map(str::to_string)
}

/// What an open canary does next, as its brief words it (canary-queue.sh canary_brief).
pub fn canary_step(slug: &str) -> String {
    format!(
        "canary {slug} still open: fleet-bench canary score unless one is recorded (a run that recorded none is not the one score), then fleet-dispatch canary-close {slug}; a canary opens no PR"
    )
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

/// The bucket a landed or clean tree reads from its plan's phases and its item.
fn plan_bucket(
    why: &str,
    phases: &str,
    next: &str,
    merged: bool,
    item: &str,
    cron: &str,
    carried: &str,
) -> String {
    // The first running item names the row, so a side item starting or ending is not a new fact.
    let own = item
        .strip_prefix("own:")
        .map_or("-", |o| before_first(o, ","));
    match phases {
        "-" if merged => plan_done(why, own, ", no plan file, its PR landed", false, carried),
        "-" => {
            if let Some(m) = item.strip_prefix("moved:") {
                format!("DONE {why}, no plan file, its item {m}")
            } else if item.starts_with("own:") {
                if carried == "-" {
                    format!("STALLED {why}, no plan file, its item {own} is running here")
                } else {
                    format!("WORKING {why}, no plan file, its item {own} is carried by live items: {carried}")
                }
            } else {
                format!("CHAT {why}, no plan file, no queue item: the human's conversation")
            }
        }
        "none" if merged => plan_done(
            why,
            own,
            ", single-phase plan, its PR landed",
            false,
            carried,
        ),
        "none" => format!("LANDED {why}, plan has no ## Phases checklist"),
        // A recorded plan that is nowhere is never finished, unless its item moved on (ar-2368).
        "missing" => match item.strip_prefix("moved:") {
            Some(m) => format!("DONE {why}, its plan file is missing, its item {m}"),
            None => format!("STALLED {why}, its plan file is missing"),
        },
        _ if all_done(phases) => {
            let total = after_first(phases, "/");
            plan_done(
                why,
                own,
                &format!(", all {total} phases done"),
                true,
                carried,
            )
        }
        _ => match next.strip_prefix("queued:") {
            Some(q) => plan_done(
                why,
                own,
                &format!(", its next phases are queue items: {q}"),
                true,
                carried,
            ),
            None if cron == "yes" => {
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
    let (landed, phases, next) = (f.landed(), f.phases(), f.next());
    if let (Some(own), "-") = (f.item().strip_prefix("own:"), rest.as_str()) {
        format!("DONE clean, nothing on the branch, its lander item {own} ended its turn: reap hands it back to own_parked_pr")
    } else if landed != "-" {
        let why = format!("clean, nothing on the branch, its PRs {landed} merged");
        plan_bucket(&why, phases, next, true, &rest, f.cron(), f.carried())
    } else {
        plan_bucket(
            "clean, nothing on the branch",
            phases,
            next,
            false,
            &rest,
            f.cron(),
            f.carried(),
        )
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
                let why = format!("PR #{pr} merged, tree clean");
                plan_bucket(
                    &why,
                    f.phases(),
                    f.next(),
                    true,
                    item,
                    f.cron(),
                    f.carried(),
                )
            }
        }
        "OPEN" => open_bucket(f),
        "CLOSED" => {
            // Closed beside a merged PR of its own was replaced; alone it is the session's to explain.
            if f.landed() != "-" {
                let why = format!("PR #{pr} closed, its PRs {} merged", f.landed());
                plan_bucket(
                    &why,
                    f.phases(),
                    f.next(),
                    true,
                    item,
                    f.cron(),
                    f.carried(),
                )
            } else {
                format!("STALLED PR #{pr} closed without merging")
            }
        }
        _ => {
            let cs = canary_open(item, rule);
            let ahead = f.ahead();
            match cs {
                Some(cs) if gt(dirty, 0) => {
                    format!("STALLED {dirty} dirty file(s){nm}, {}", canary_step(&cs))
                }
                Some(cs) if gt(ahead, 0) => format!(
                    "STALLED {ahead} file(s) not on the default branch, {}",
                    canary_step(&cs)
                ),
                _ if gt(dirty, 0) => format!("STALLED {dirty} dirty file(s){nm}, no PR"),
                _ if gt(ahead, 0) => {
                    format!("STALLED {ahead} file(s) not on the default branch, no PR")
                }
                _ => clean_bucket(f),
            }
        }
    }
}

/// bucket_facts for an open PR: handed to another item, waiting on a landing, left with an item
/// that closed, else its CI.
fn open_bucket(f: &Facts) -> String {
    let (pr, dirty, in_pr, item, phases, next) =
        (f.pr(), f.dirty(), f.in_pr(), f.item(), f.phases(), f.next());
    if handed_off(item, pr, dirty, in_pr, f.job()) {
        let slug = before_first(after_first(item, ":"), " ");
        let why = if item.starts_with("handed:row:") {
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
    if let Some(t) = wait.strip_prefix("lapsed ") {
        return format!("STALLED PR #{pr} rides {t} with nobody landing it: run its gate again");
    }
    if let Some(v) = wait.strip_prefix("failed ") {
        return validate_failed_bucket(pr, v, item, dirty, in_pr);
    }
    if wait != "-" {
        return format!("WORKING PR #{pr} waiting on {wait}");
    }
    if pr_left(item, pr, f.ci(), dirty, in_pr, f.job()) {
        let s = item.strip_prefix("moved:").unwrap_or(item);
        return format!(
            "DONE PR #{pr} stays with its item {}, which {}",
            before_first(s, " "),
            after_first(s, " ")
        );
    }
    match f.ci() {
        "FAIL" => format!("STALLED PR #{pr} CI red"),
        "NOSTART" => {
            format!("WORKING PR #{pr} CI never started (its jobs ran no steps), waiting on billing")
        }
        "PENDING" => format!("WORKING PR #{pr} CI running"),
        "-" => format!("STALLED PR #{pr} open, CI unknown, not merged"),
        _ => format!("STALLED PR #{pr} green, not merged"),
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
    // A session with an open question carries on with what does not depend on the answer: the
    // bucket stays NEEDS, but one whose activity alone would read working says so.
    if gt(f.asks(), 0) {
        let alone = session_bucket(&f.with(3, "0"), rule);
        let busy = ["WORKING busy", "WORKING shell", "WORKING subagent"]
            .iter()
            .any(|p| alone.starts_with(p))
            || alone
                .strip_prefix("WORKING ")
                .is_some_and(|r| r.contains(" running detached"));
        return if busy {
            format!("NEEDS {} pending ask(s), carrying on", f.asks())
        } else {
            format!("NEEDS {} pending ask(s)", f.asks())
        };
    }
    let (idle, pr) = (f.idle(), f.pr());
    let mut cn = "";
    if f.state() == "OPEN" && f.or_dash(16) == "yes" {
        let ready = match f.ci() {
            "PASS" => true,
            "FAIL" | "NOSTART" | "PENDING" => false,
            _ => st == "idle" && ge(idle, rule.idle_min),
        };
        if ready {
            return format!("STALLED PR #{pr} conflicts with the default branch");
        }
        cn = ", conflicts with the default branch";
    }
    // A background subagent's work lands in its own worktree, so this tree's facts say nothing
    // about it until it ends (2026-11-03 agent-10 read DONE mid-phase).
    let job = f.job();
    let stale = rule.stale_min;
    let mut note = String::new();
    match st {
        "busy" => return format!("WORKING busy{cn}"),
        "idle" => {
            // Claude writes shell only for a background Bash; a background subagent leaves it idle.
            if job == "agent" && ge(idle, rule.idle_min) {
                if lt(idle, stale) {
                    return format!("WORKING subagent running{cn}");
                }
                note = format!(", subagent running over {stale}m");
            }
            // A gate started with & runs on after its Bash call returned, so Claude reads idle
            // (ar-1085): the reason says what wakes the session when the gate ends.
            let detached = f.or_dash(25);
            if detached != "-" && job != "agent" {
                let what = if job == "test" { "test" } else { "gate" };
                let wakes = if detached == "none" {
                    "nothing wakes the session when it ends".to_string()
                } else {
                    format!("its next wake-up is {detached}")
                };
                if ge(idle, rule.idle_min) && session_finished(f, rule) {
                    note = format!(", detached {what} still running");
                } else if lt(idle, stale) || job == "queue" {
                    // A wait the facts name (CI running, a train, the landing queue) says more.
                    let facts = bucket_facts(f, rule);
                    if facts.starts_with("WORKING") && !facts.starts_with("WORKING idle ") {
                        return format!("{facts}{cn}");
                    }
                    return format!("WORKING {what} running detached, {wakes}{cn}");
                } else {
                    note = format!(", detached {what} idle over {stale}m");
                }
            }
        }
        "shell" => {
            let quiet = ge(idle, rule.idle_min);
            if quiet && job != "agent" && session_finished(f, rule) {
                // A finished plan is not waiting on its shell: DONE tells it to stop the shell first.
                note = ", background shell still running".into();
            } else if quiet && job == "hung" {
                // 2026-11-09 agent-51 read WORKING 100m on a shell waiting for its own parent.
                note = format!(", {}", rule.hung);
            } else if quiet && job == "ended" {
                // A pgrep loop on a gate that exited never ends (ar-5157).
                note = format!(", {}", rule.ended);
            } else if quiet && (job == "jobs" || job == "none") {
                // Only a gate, test, build, checkout, subagent or event wait is work worth 120m.
                note = ", background shell is not a gate or test".into();
            } else if lt(idle, stale) || job == "queue" {
                // queue: a live landing-queue gate outlasts the threshold by design (ar-2346).
                return format!("WORKING shell{cn}");
            } else {
                // The threshold, not the minutes: a reason that changed every pass would re-nudge.
                note = format!(", background shell idle over {stale}m");
            }
        }
        _ => {}
    }
    format!("{}{cn}{note}", bucket_facts(f, rule))
}

/// Every reason session_finished is false, `; `-separated, empty when it is true. `ids` are the
/// open ask ids, comma-separated; bucket_facts names only the first reason, and a session told it
/// is unfinished needs all of them.
pub fn work_blockers(ids: &str, f: &Facts, rule: &Rule) -> String {
    let (pr, state, dirty, ahead, in_pr) = (f.pr(), f.state(), f.dirty(), f.ahead(), f.in_pr());
    let (phases, next, item20) = (f.phases(), f.next(), f.item());
    let nm = f.names();
    let mut item = item20.to_string();
    let mut b: Vec<String> = Vec::new();
    let (mut merged, mut left) = (false, false);
    // A PR of its own merged while another is open: nothing is landed until every PR settles, but
    // "nothing merged" would deny the PR the transcript names (ar-165).
    let mwhy = match f.or_dash(23) {
        "-" => "nothing merged".to_string(),
        m => format!("only {m} merged"),
    };
    if (state == "-" || state == "CLOSED") && f.landed() != "-" {
        merged = true;
    }
    let ids: Vec<&str> = ids
        .split([',', ' ', '\t', '\n'])
        .filter(|s| !s.is_empty())
        .collect();
    if !ids.is_empty() {
        b.extend(ids.iter().map(|id| format!("open ask {id}")));
    } else if gt(f.asks(), 0) {
        b.push(format!("{} open ask(s)", f.asks()));
    }
    match f.git() {
        "gone" => {}
        "1" => {
            match state {
                "MERGED" => {
                    merged = true;
                    if f.red() != "-" {
                        b.push(format!("nightly red after PR #{pr}: {}", f.red()));
                    }
                    if gt(dirty, 0) {
                        b.push(format!("{dirty} dirty file(s){nm}"));
                    }
                    if in_pr != "1" {
                        b.push(format!("commits after merged PR #{pr}"));
                    }
                }
                "OPEN" => {
                    let wait = f.wait_on();
                    if handed_off(item20, pr, dirty, in_pr, f.job()) {
                        merged = true;
                    } else if let Some(v) = wait.strip_prefix("failed ") {
                        if validate_failed_done(item20, dirty, in_pr) {
                            (merged, left) = (true, true);
                        } else {
                            b.push(format!("PR #{pr} failed validation ({v})"));
                        }
                    } else if let Some(t) = wait.strip_prefix("lapsed ") {
                        b.push(format!("PR #{pr} open, {t} has nobody landing it"));
                    } else if wait != "-" {
                        b.push(format!("PR #{pr} open, waiting on {wait}"));
                    } else if pr_left(item20, pr, f.ci(), dirty, in_pr, f.job()) {
                        (merged, left) = (true, true);
                    } else {
                        let ci = match f.ci() {
                            "" => "-",
                            c => c,
                        };
                        b.push(format!("PR #{pr} open, CI {ci}"));
                    }
                }
                "CLOSED" => {
                    if !merged {
                        b.push(format!("PR #{pr} closed without merging"));
                    }
                }
                _ => {
                    let cs = canary_open(item20, rule);
                    if num(dirty).unwrap_or(0) + num(ahead).unwrap_or(0) <= 0 {
                        item = lander_rest(&item, f.landers(), f.job());
                    }
                    match cs {
                        Some(cs) if gt(dirty, 0) => {
                            b.push(format!("{dirty} dirty file(s){nm}, {}", canary_step(&cs)))
                        }
                        Some(cs) if gt(ahead, 0) => b.push(format!(
                            "{ahead} file(s) not on the default branch, {}",
                            canary_step(&cs)
                        )),
                        _ => {
                            if gt(dirty, 0) {
                                b.push(format!("{dirty} dirty file(s){nm}, no PR"));
                            }
                            if gt(ahead, 0) {
                                b.push(format!("{ahead} file(s) not on the default branch, no PR"));
                            }
                        }
                    }
                }
            }
            // A failed validation, an item that moved on with the PR, or a lander that ended its
            // turn took its phases along.
            let moved = item20.starts_with("moved:");
            let finished = all_done(phases) || next.starts_with("queued:");
            if !(left || (item20.starts_with("own:") && item == "-")) {
                match phases {
                    // An item that moved on took the work with it.
                    "-" if !(merged || moved) => b.push(format!("no plan file and {mwhy}")),
                    "none" if !merged => {
                        b.push(format!("plan has no ## Phases checklist and {mwhy}"))
                    }
                    "missing" if !moved => b.push("its plan file is missing".into()),
                    "-" | "none" | "missing" => {}
                    _ if !finished => b.push(format!("next phase: {next}")),
                    _ => {}
                }
            }
            if let Some(own) = item.strip_prefix("own:") {
                // Every phase ticked or held by another item leaves only the item to close, so its
                // close verdict is after, not keep (ucp-agent-82 2026-11-11).
                let held = !matches!(phases, "-" | "none" | "missing") && finished;
                for id in own.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()) {
                    b.push(if held {
                        format!("its item {id} is still open with every phase done or queued")
                    } else {
                        format!("its item {id} is running here")
                    });
                }
            }
        }
        _ => b.push("not in a git repo".into()),
    }
    let mut out = b.join("; ");
    // A finished session is told to stop its shell; any other one is held up by it.
    if !out.is_empty() && f.status() == "shell" && f.job() == "hung" && ge(f.idle(), rule.idle_min)
    {
        out = format!("{out}; {}", rule.hung);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> Rule {
        Rule {
            idle_min: 10,
            stale_min: 120,
            hung: "HUNG".into(),
            ended: "ENDED".into(),
            canary: "^canary-[a-z0-9-]+-20[0-9]{2}w[0-9]{2}(-[a-z0-9-]+)?$".into(),
        }
    }

    /// Facts from bash-style words: `b idle 0 0 0 30 1 ...`.
    fn f(words: &str) -> Facts {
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
    fn a_conflict_stalls_a_ready_pr_and_rides_along_on_any_other() {
        let r = rule();
        let base = "busy 0 0 0 0 1 0 0 9 OPEN PASS 1 - - - yes";
        assert_eq!(
            session_bucket(&f(base), &r),
            "STALLED PR #9 conflicts with the default branch"
        );
        let running = at(base, &[(11, "PENDING")]);
        assert_eq!(
            session_bucket(&running, &r),
            "WORKING busy, conflicts with the default branch"
        );
        // No checks: ready only once the session is idle past the threshold.
        let none = at(base, &[(1, "idle"), (5, "30"), (11, "NONE")]);
        assert_eq!(
            session_bucket(&none, &r),
            "STALLED PR #9 conflicts with the default branch"
        );
    }

    #[test]
    fn bucket_facts_reads_the_tree_then_the_pr_then_the_plan() {
        let r = rule();
        let b = |w: &str| session_bucket(&f(w), &r);
        assert_eq!(b("idle 0 0 1 30 1 0 0"), "WORKING heavy child process");
        assert_eq!(b("idle 0 0 0 3 1 0 0"), "WORKING idle 3m");
        assert_eq!(b("idle 0 0 0 30 gone 0 0"), "DONE its worktree was removed");
        assert_eq!(b("idle 0 0 0 30 0 0 0"), "CHAT not in a git repo");
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 Tests"),
            "STALLED nightly red after PR #875: Tests"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 2 0 875 MERGED PASS 1 - - - - - a,b"),
            "STALLED PR #875 merged, 2 dirty file(s) left (a,b)"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 0"),
            "STALLED commits after merged PR #875"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3"),
            "DONE PR #875 merged, tree clean, all 3 phases done"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 Phase-2"),
            "LANDED PR #875 merged, tree clean, next phase: Phase-2"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 queued:x-p2"),
            "DONE PR #875 merged, tree clean, its next phases are queue items: x-p2"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - none"),
            "DONE PR #875 merged, tree clean, single-phase plan, its PR landed"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing"),
            "STALLED PR #875 merged, tree clean, its plan file is missing"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 9 OPEN FAIL 1"),
            "STALLED PR #9 CI red"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 9 OPEN PENDING 1"),
            "WORKING PR #9 CI running"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 9 OPEN - 1"),
            "STALLED PR #9 open, CI unknown, not merged"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 9 OPEN PASS 1"),
            "STALLED PR #9 green, not merged"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 0 9 CLOSED - 1"),
            "STALLED PR #9 closed without merging"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 3 0 - - - 1"),
            "STALLED 3 dirty file(s), no PR"
        );
        assert_eq!(
            b("idle 0 0 0 30 1 0 2 - - - 1"),
            "STALLED 2 file(s) not on the default branch, no PR"
        );
        assert_eq!(b("idle 0 0 0 30 1 0 0 - - - 1"), "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation");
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
        assert_eq!(w("train #3", "-"), "WORKING PR #9 waiting on train #3");
        assert_eq!(
            w("lapsed train #3", "-"),
            "STALLED PR #9 rides train #3 with nobody landing it: run its gate again"
        );
        assert_eq!(
            w("failed v-1", "moved:s (requeued)"),
            "DONE PR #9 failed validation (v-1), its item went back to the queue with the findings"
        );
        assert_eq!(
            w("failed v-1", "own:s,t"),
            "STALLED PR #9 failed validation (v-1): fix its findings (agent-queue show s) and push"
        );
    }

    #[test]
    fn a_detached_gate_or_shell_reads_by_what_it_is_and_how_long() {
        let r = rule();
        let det = at(
            "idle 0 0 0 30 1 0 0 9 OPEN PASS 1",
            &[(17, "gate"), (25, "none")],
        );
        assert_eq!(
            session_bucket(&det, &r),
            "WORKING gate running detached, nothing wakes the session when it ends"
        );
        let ci = at(
            "idle 0 0 0 30 1 0 0 9 OPEN PENDING 1",
            &[(17, "test"), (25, "in 5m")],
        );
        assert_eq!(session_bucket(&ci, &r), "WORKING PR #9 CI running");
        let old = at(
            "idle 0 0 0 200 1 0 0 9 OPEN PASS 1",
            &[(17, "gate"), (25, "none")],
        );
        assert_eq!(
            session_bucket(&old, &r),
            "STALLED PR #9 green, not merged, detached gate idle over 120m"
        );
        assert_eq!(
            session_bucket(&at("idle 0 0 0 30 1", &[(17, "agent")]), &r),
            "WORKING subagent running"
        );
        assert_eq!(
            session_bucket(
                &at("shell 0 0 0 30 1 0 0 9 OPEN PASS 1", &[(17, "hung")]),
                &r
            ),
            "STALLED PR #9 green, not merged, HUNG"
        );
        assert_eq!(
            session_bucket(
                &at("shell 0 0 0 30 1 0 0 9 OPEN PASS 1", &[(17, "ended")]),
                &r
            ),
            "STALLED PR #9 green, not merged, ENDED"
        );
        assert_eq!(
            session_bucket(
                &at("shell 0 0 0 30 1 0 0 9 OPEN PASS 1", &[(17, "none")]),
                &r
            ),
            "STALLED PR #9 green, not merged, background shell is not a gate or test"
        );
        assert_eq!(
            session_bucket(
                &at("shell 0 0 0 30 1 0 0 9 OPEN PASS 1", &[(17, "test")]),
                &r
            ),
            "WORKING shell"
        );
        assert_eq!(
            session_bucket(
                &at(
                    "shell 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3",
                    &[(17, "test")]
                ),
                &r
            ),
            "DONE PR #875 merged, tree clean, all 3 phases done, background shell still running"
        );
    }

    #[test]
    fn an_open_canary_names_its_brief_not_a_pr() {
        let r = rule();
        let slug = "canary-telemetry-r-1975-2026w50-haiku";
        assert_eq!(
            canary_open(&format!("own:x,{slug}"), &r).as_deref(),
            Some(slug)
        );
        assert_eq!(
            canary_open(&format!("moved:{slug} (running in lab:a)"), &r).as_deref(),
            Some(slug)
        );
        assert_eq!(
            canary_open(&format!("moved:{slug} moved on (done)"), &r),
            None
        );
        assert_eq!(canary_open("own:ar-1", &r), None);
        let off = Rule {
            canary: String::new(),
            ..rule()
        };
        assert_eq!(canary_open(&format!("own:{slug}"), &off), None);
        let row = at(
            "idle 0 0 0 30 1 2 0 - - - 1",
            &[(20, &format!("own:{slug}"))],
        );
        assert_eq!(
            session_bucket(&row, &r),
            format!("STALLED 2 dirty file(s), {}", canary_step(slug))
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
