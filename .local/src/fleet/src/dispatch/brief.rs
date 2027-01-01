//! The prompt a queue item's session starts on (plan P233): the start's brief builders. A start in
//! plan mode gets its task as typed and a oneshot one its kind's entry skill; a trainee, a cloud
//! session, a resumed thread and a parked PR's fix or land try each get a brief of their own.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table); both read the item on stdin:
//! item-brief --harness H --tries N --codex-sessions DIR   the item's whole brief on harness H, N the tries a parked PR gets (startrun.rs brief)
//! partial-waits                the PRs a parked partial's final landing waits on, space-joined; exit 1 when none (adopt.sh partial_waits_on)
//! partial-left                 the PRs a partial has still to land, space-joined (adopt.sh, settle.sh)

use super::closers::BoardRow;
use super::ladder::{harness_flag, harness_map};
use super::locks::{partial_rest, words};
use super::op::{item, text_out, verdict, Ops};
use super::reapclose::red_retried;
use super::routing::last_thread;
use super::start::{comments, handoff_line, lost_line, salvage_line};
use super::startrows::{awaiting_line, doc_ask_brief, DocAsk};
use super::trainee_gate::{kind_or, Gate};
use super::validate::{fj_pr_read, plan_land_args};
use super::walkload::{Kinds, RowHead};
use super::{covered, key_text, reads, shell_text, sys, trainee};
use crate::ask::cli;
use crate::board_keys::{key_watch, WATCH_KEY_ERE};
use crate::dispatch_conf::Conf;
use crate::dispatch_constants::DISPATCH_ORPHAN_HOURS;
use crate::queue::setlink::ref_id;
use crate::row_tags::human_approves;
use agent_core::md;
use fleet_base::call::need;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::path::Path;

pub(super) const OPS: &Ops = &[
    (
        "item-brief",
        &["--harness", "--tries", "--codex-sessions"],
        0,
        |c| {
            let (h, tries) = (need(c, "--harness")?, need(c, "--tries")?);
            let threads = Path::new(need(c, "--codex-sessions")?);
            Ok(text_out(&item_brief(&item(c)?, h, tries, threads)?))
        },
    ),
    ("partial-waits", &[], 0, |c| {
        let rest = partial_rest(&item(c)?);
        text_out(&rest.join(" "));
        Ok(verdict(!rest.is_empty()))
    }),
    ("partial-left", &[], 0, |c| {
        Ok(text_out(&partial_left(&item(c)?).join(" ")))
    }),
];

/// `${s:+<text>}`: `text` when `s` is set, else nothing.
fn with(s: &str, text: impl FnOnce() -> String) -> String {
    if s.is_empty() {
        String::new()
    } else {
        text()
    }
}

/// ` at <the head's first 12>`, or nothing with no head.
fn at_head(head: &str) -> String {
    with(head, || format!(" at {}", short(head)))
}

fn short(head: &str) -> String {
    head.chars().take(12).collect()
}

/// What the session-free landing at `head` said when it stopped (`land_stop: ended|unknown <head>[ <why>]`,
/// headless.rs), as the lander's brief line: its reason is the work. None for another stop or head.
fn land_stop_line(it: &Value, head: &str) -> Option<String> {
    let v = key_text(it, "land_stop");
    let mut w = v.splitn(3, ' ');
    let (stop, at, why) = (w.next()?, w.next()?, w.next().unwrap_or(""));
    if head.is_empty() || at != short(head) {
        return None;
    }
    match stop {
        "ended" => Some(format!("Its session-free landing (agent-land with no session) ran at {at} and stopped without landing it, saying: \"{why}\". Start from that: it is the work this session is for.")),
        "unknown" => Some(format!("Its session-free landing (agent-land with no session) ran at {at} and stopped without landing it, leaving no line saying why: run agent-land as below and read what it says.")),
        _ => None,
    }
}

/// The first word of the tags that opens with `<name>:`, without it.
fn tag_value<'a>(tags: &'a str, name: &str) -> &'a str {
    tags.split(' ')
        .filter_map(|t| t.strip_prefix(name)?.strip_prefix(':'))
        .find(|v| !v.is_empty())
        .unwrap_or("")
}

/// The first line of the item's title, else of its task.
fn first_line(it: &Value) -> String {
    let t = it.at("title");
    let t = if t.truthy() { t } else { it.at("task") };
    let t = if t.truthy() { t.text() } else { String::new() };
    t.split('\n').next().unwrap_or("").to_string()
}

/// The id of each ask gate, in either spelling.
fn tag_asks(tags: &str) -> impl Iterator<Item = String> + '_ {
    tags.split_whitespace()
        .filter_map(crate::queue::gatetag::ask_id)
}

/// One line per ask: tag naming what was decided and by whom (`agent-ask decision --brief`). The ask
/// that released an item has no session left to hear its answer, so the brief is where the answer
/// reaches the work; a judge's answer releases one too (ar-10766).
fn ask_decisions(tags: &str) -> Vec<String> {
    let root = agent_core::asks::root();
    tag_asks(tags)
        .map(|id| cli::brief_decision(&root, &id))
        .map(|line| line.trim_end_matches('\n').to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

/// Whether the human answered any ask: tag: a plan builds only on their approval, never a judge's.
fn human_decided(tags: &str) -> bool {
    let root = agent_core::asks::root();
    tag_asks(tags).any(|id| !cli::human_decision(&root, &id).is_empty())
}

/// The merge ask the item records for `head` (`merge_ask: <id> <head>`), when the human answered it
/// approve (or approved) and nothing else but case and closing punctuation: the word anywhere in free
/// text would read "do not approve, fix the contact address" as a go and merge a PR the human declined
/// (validate-ar-10621-08f723bf).
pub(super) fn merge_approved(it: &Value, head: &str) -> Option<String> {
    let ask = key_text(it, "merge_ask");
    let mut w = ask.split_whitespace();
    let (id, at) = (w.next()?, w.next()?);
    if at != head {
        return None;
    }
    let said = cli::human_answer(&agent_core::asks::root(), id)?;
    approve_said(&said).then(|| id.to_string())
}

/// Whether the human's answer is approve: the word alone, bar case, closing punctuation and the
/// prefix of an answer typed in a session.
pub(crate) fn approve_said(said: &str) -> bool {
    let said = said.strip_prefix("in session: ").unwrap_or(said);
    Ere::new(r"^[[:space:]]*approved?[[:space:][:punct:]]*$").is_match(&said.to_lowercase())
}

/// The PRs a partial has merged: each pr: with its merged: commit while the two lists are in step,
/// then those landed_by records. Never the raw pr:, which also holds the PRs still open: ar-10626's
/// brief said a Forgejo PR "merged as a partial" while it was open (ar-10646).
pub(super) fn partial_landed(it: &Value) -> Vec<String> {
    let mut all = words(it, "pr");
    if all.len() != words(it, "merged").len() {
        all.clear();
    }
    let by = words(it, "landed_by").into_iter();
    all.extend(by.map(|w| w.split_once('=').map_or(w.clone(), |(_, r)| r.to_string())));
    let mut out: Vec<String> = vec![];
    for r in all.into_iter().filter(|r| !r.is_empty()) {
        if !out.iter().any(|o| ref_id(o) == ref_id(&r)) {
            out.push(r);
        }
    }
    out
}

/// What partial_landed leaves of the PRs a partial names: the part still to land.
pub(super) fn partial_left(it: &Value) -> Vec<String> {
    let done: Vec<String> = partial_landed(it).iter().map(|r| ref_id(r)).collect();
    let mut rest = partial_rest(it);
    rest.retain(|r| !done.contains(&ref_id(r)));
    rest
}

/// Where a brief sends the session for a PR.
enum Forge {
    /// `host/owner/repo`, on Forgejo: gh reads the GitHub mirror, whose same number is another PR (ar-6518).
    Forgejo(String),
    GitHub,
    /// The forge could not be read, with agent-core forge's exit: said, never read as GitHub.
    Unread(i32),
}

impl Forge {
    /// The PR's forge as reap reads it: its ref on its checkout, or the project map's slug with none.
    fn of(it: &Value, pr: &str) -> Forge {
        if !sys::is_repo_ref(pr) {
            return Forge::GitHub;
        }
        let dir = sys::pr_dir(pr, &key_text(it, "project"));
        let r = sys::forge_pr(&["ref-forge", pr, &dir], false);
        match (r.code, r.out.trim_end_matches('\n')) {
            // rc 2 is a Forgejo-canonical clone with no listed remote, whose ref keeps its GitHub reading
            (0, "") | (1 | 2, _) => Forge::GitHub,
            (0, fj) => Forge::Forgejo(fj.to_string()),
            (rc, _) => Forge::Unread(rc),
        }
    }
}

fn unread(rc: i32) -> String {
    format!("which forge it is on could not be read here (agent-core forge ref-forge rc {rc}), so find that first (git remote -v of its checkout) and use gh only for a GitHub one: gh reads the GitHub mirror, whose same number is another PR")
}

fn number(pr: &str) -> &str {
    sys::split_ref(pr).1
}

/// `<flag><owner/repo>` for a ref that names its repo, else nothing.
fn repo_flag(pr: &str, flag: &str) -> String {
    if sys::is_repo_ref(pr) {
        format!(
            "{flag}{}",
            agent_core::forge::remote::url_repo(sys::split_ref(pr).0)
        )
    } else {
        String::new()
    }
}

fn gh_checkout(pr: &str) -> String {
    format!("gh pr checkout {}{}", number(pr), repo_flag(pr, " -R "))
}

fn host_repo(fj: &str) -> (&str, &str) {
    fj.split_once('/').unwrap_or((fj, fj))
}

/// Each step stops the next: a local branch that holds other commits than the PR's head fails the merge.
const FJ_CHECKOUT: &str = "git fetch <remote> <head> && { git show-ref -q --verify refs/heads/<head> || git branch --track <head> <remote>/<head>; } && git worktree add ~/.worktrees/<repo>-<dir> <head> && git -C ~/.worktrees/<repo>-<dir> merge --ff-only <remote>/<head>";

/// How to check out Forgejo PR `n`'s head branch to push to, whether or not this clone has the branch: an
/// earlier run's is reused and brought up to the PR's head, never cut again. Worktrees are flat, so a slash
/// in the branch is a dash in the directory.
fn fj_checkout(fj: &str, n: &str) -> String {
    format!(
        "{FJ_CHECKOUT}, where <remote> is this checkout's remote on {} (git remote -v), <dir> is <head> with each / made a - and <head> is .head.ref from {} (when git says <head> is already used by a worktree, work in that one, after git -C <that worktree> merge --ff-only <remote>/<head>)",
        host_repo(fj).0,
        fj_pr_read(fj, n)
    )
}

/// How to comment on Forgejo PR `n` and close it: the close waits on the comment's 201, so a refused
/// comment (a token without write:issue, ar-9994) or a refused close fails the item, never a silent
/// one. Forgejo answers 201 to the PATCH too, never 200 (ar-11251).
fn fj_close(fj: &str, n: &str, slug: &str) -> String {
    let (host, repo) = host_repo(fj);
    format!(
        r##"through the Forgejo API, the token on curl's stdin as in the read: POST https://{host}/api/v1/repos/{repo}/issues/{n}/comments with {{"body": "<reason>"}}, reading its HTTP status (curl -w '%{{http_code}}'); only when that POST returns 201, PATCH https://{host}/api/v1/repos/{repo}/pulls/{n} with {{"state": "closed"}}, reading its status the same way. On any other POST status do not PATCH, and on a PATCH status other than 201: the PR is still open, so end the item naming that status, agent-queue move {slug} done --status failed --why "Forgejo <POST comment|PATCH close> on #{n} returned <status>, PR left open""##
    )
}

/// How to check out the PR's head branch on its own forge.
fn checkout_words(it: &Value, pr: &str) -> String {
    match Forge::of(it, pr) {
        Forge::Forgejo(fj) => format!(
            "it is on Forgejo ({fj}), so use no gh for it: {}",
            fj_checkout(&fj, number(pr))
        ),
        Forge::Unread(rc) => unread(rc),
        Forge::GitHub => gh_checkout(pr),
    }
}

/// An earlier run of the item opened its PR and stopped without closing the item: the new session
/// continues that PR, or after a partial landing makes the rest, never a second PR for the same work.
/// open_pr: when no pr: is recorded: an item requeued with its PR still open continues it.
fn pr_line(it: &Value) -> Option<String> {
    let pr = key_text(it, "pr");
    let pr = if pr.is_empty() {
        key_text(it, "open_pr")
    } else {
        pr
    };
    let pr = pr.split(' ').next().filter(|p| !p.is_empty())?;
    if red_retried(it) {
        return Some(format!("An earlier run of this item merged {pr} as its fix, and the red was still there {DISPATCH_ORPHAN_HOURS}h later, so that fix did not hold. Find what is still red (fix-red) and land a new PR for it with agent-land; {pr} is merged, so do not push to it."));
    }
    if key_text(it, "partial") != "yes" {
        let now = now_head(it, pr).map_or(String::new(), |h| {
            format!(" Its head is at {} now.", short(&h))
        });
        return Some(format!("An earlier run of this item already opened {pr}: check out its head branch ({}), continue the work there and push to it.{now} Do not open a second PR.", checkout_words(it, pr)));
    }
    let (landed, left) = (partial_landed(it), partial_left(it));
    if let Some(first) = left.first() {
        let landed = if landed.is_empty() {
            "a PR".to_string()
        } else {
            landed.join(" ")
        };
        return Some(format!("An earlier run of this item merged {landed} as a partial landing (agent-land --partial), and {} has no landing recorded yet: check out {first}'s head branch ({}), finish it there and land it with agent-land without --partial, which closes the item (a PR already merged is only recorded). Do not open a second PR.", left.join(" "), checkout_words(it, first)));
    }
    let last = landed.last().map_or(pr, String::as_str);
    let said = if landed.is_empty() {
        pr.to_string()
    } else {
        landed.join(" ")
    };
    Some(format!("An earlier run of this item merged {said} as a partial landing (agent-land --partial): do the part that is left in the other repo, and land it with agent-land without --partial, which closes the item. If nothing is left, close it that way on {last}."))
}

/// What a `fix_tries:` or `land_tries:` stamp (`<n> <head> [conflict|queue]`) and its item say of the PR.
struct Try {
    pr: String,
    n: String,
    head: String,
    conflict: bool,
    /// Its merge queue dropped it on failed checks.
    dropped: bool,
    /// The head its forge read at this start, when it moved off the stamped one (now_head).
    moved: Option<String>,
}

impl Try {
    fn of(it: &Value, key: &str) -> Try {
        let own = key_text(it, "own_pr");
        let stamp = key_text(it, key);
        let mut w = stamp.split(' ');
        let mut next = || w.next().unwrap_or("").to_string();
        let (n, head, why) = (next(), next(), next());
        let pr = if own.is_empty() {
            key_text(it, "pr")
        } else {
            own
        };
        let moved = now_head(it, &pr).filter(|now| *now != head);
        Try {
            pr,
            n,
            head,
            conflict: why == "conflict",
            dropped: why == "queue",
            moved,
        }
    }

    /// The head the PR is at: its forge's at this start, else the stamped one.
    fn now(&self) -> &str {
        self.moved.as_deref().unwrap_or(&self.head)
    }

    /// The sentence that says its head moved since the try was stamped, or nothing.
    fn moved_line(&self) -> String {
        self.moved.as_ref().map_or(String::new(), |now| {
            format!(
                " Its head has moved since that try was stamped{}: it is at {} now, so read its checks and diff there.",
                at_head(&self.head),
                short(now)
            )
        })
    }
}

/// The head of `pr` its forge read when this start loaded the item (startload.rs pr_head: `<pr> <head>`).
fn now_head(it: &Value, pr: &str) -> Option<String> {
    let v = key_text(it, "pr_head");
    let (of, head) = v.split_once(' ')?;
    (of == pr && !head.is_empty()).then(|| head.to_string())
}

/// A `cause` item's brief (fleet-triage triage queues one, the owner, for a red that came back after
/// TRIAGE_CAUSE_BACKS closes of its family): every close of its cause, or of its alert on any label,
/// before it was queued, read from the queue now, each merged PR body holding that fix's probe output,
/// and the watch's probe output file when it has one. A read that names none points at fleet-bench reds.
fn cause_line(it: &Value, tags: &str) -> String {
    let cause = tag_value(tags, "cause");
    let queued = Ere::new(r"\.[0-9]+").replace(&key_text(it, "queued"), "", false);
    let title = first_line(it);
    let alert = title.starts_with("check(alert): ");
    let watch = if alert {
        title
    } else {
        key_watch(&Ere::new(WATCH_KEY_ERE), &title).unwrap_or_default()
    };
    let at = clock::from_utc_iso(&queued).map(|t| t.to_string());
    let out = match at {
        Ok(at) if !cause.is_empty() => {
            let mut w = vec!["fleet-triage", "triage", "--backs", cause, &at];
            if !watch.is_empty() {
                w.push(&watch);
            }
            sys::read(&w, None).out
        }
        _ => String::new(),
    };
    let (mut fixes, mut probe) = (vec![], vec![]);
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("");
        if at(0) == "probe" {
            probe.push(at(1));
            continue;
        }
        let how = if at(1) == "-" {
            "no merge, it cleared"
        } else {
            at(1)
        };
        fixes.push(format!("{how} (item {}, finished {})", at(0), at(2)));
    }
    let fixes = if fixes.is_empty() {
        format!(" (fleet-bench reds lists them, cause:{cause})")
    } else {
        format!(": {}", fixes.join(", "))
    };
    let probe = probe.join("\n");
    let probe = with(&probe, || format!("; the probe output now is in {probe}"));
    let rule = if alert {
        "; for an alert, its rule's for: duration or threshold"
    } else {
        ""
    };
    format!("Its red came back after each earlier close{fixes}. So this is its cause item, the one owner of the loop: triage queues no other item for it (an alert's other labels firing with it included) while this is open. Each merged PR body holds that fix's probe output before and after (fix-red step 5){probe}. Before any fix, do the root-cause pass of fix-red section 3 across all of them: what they share and why each did not hold, said on the item. A red that keeps returning often means the check is wrong (its bound, window or what it counts{rule}), not the system: say so on the item when it is. Close it only with that cause fixed; if the red comes back after this closes, triage queues nothing more and asks the human, with what you wrote on the note.")
}

/// What an earlier item recorded on its note and cancel reason, on one line, 600 characters at most.
fn finding(slug: &str) -> String {
    let Some(it) = sys::show(slug) else {
        return String::new();
    };
    let said: Vec<String> = ["note", "cancel_why"]
        .iter()
        .map(|k| it.at(k).clone())
        .filter(|v| !matches!(v, Value::Null))
        .map(|v| v.text())
        .filter(|t| !t.is_empty())
        .collect();
    let one_line = Ere::new("[\t\n\r]+").replace(&said.join(" "), " ", true);
    one_line.chars().take(600).collect()
}

/// A `final` item's brief (fleet-bench triage queues one once a red's escalation did not hold): what
/// each earlier try (its retry: slugs) recorded, read from the queue now, and how to end when the fix is
/// a step only the human can take. A slug the queue cannot show is named with no finding.
fn final_line(slug: &str, tags: &str) -> String {
    let found: Vec<String> = tag_value(tags, "retry")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| match finding(s) {
            f if f.is_empty() => format!("{s}: nothing recorded"),
            f => format!("{s}: {f}"),
        })
        .collect();
    let found = if found.is_empty() {
        "none named (retry: is empty)".to_string()
    } else {
        found.join("; ")
    };
    format!("Every fix for this red did not hold, its escalation included, so this is its final item: triage queues none after it. What each earlier item found: {found}. Before any fix, do the root-cause pass of fix-red section 3 across them, and fix it if an agent can. If the fix is a step only the human can take (the human-only table of ~/.local/src/docs/capabilities.md, a key from its Key column), post no ask yourself: close this item with agent-queue move {slug} done --status cancelled --why \"capability: <key> <the step, one sentence> <what you found>\"; triage then asks the human once for every red of its family (fix-red section 6).")
}

/// A question blocks only the step that needs it. Reap returns a session's item to its board row
/// behind the ask once the session is gone, so the session never moves it itself; an item with no row
/// waits held on the ask instead, so its window stays open. With a row the session ends with /wind-down
/// auto, whose teardown reopens it on the answer (agent-ask reopen-on-answer).
fn ask_rule(row: &str) -> String {
    let rule = "If a step needs a decision from the human, only that step is blocked, not the task: ask it here and file it with agent-ask post (your recommendation in --recommend), build the rest with that step switched off, and ";
    if row.is_empty() {
        format!("{rule}end your turn on the question only when nothing else is left, leaving this window open.")
    } else {
        format!("{rule}once the ask is all that is left, run /wind-down auto: the teardown sets the ask to reopen this conversation on the answer. If wind-down will not close, end your turn on the question and leave this window open.")
    }
}

/// ask_rule for a headless harness, whose run ends when it stops: reap puts the item where ask_home
/// says, and the answer starts it again with the decision in its brief (ar-7309).
fn no_human(slug: &str) -> String {
    format!("If a step needs a decision from the human, file it with agent-ask post --task {slug} (your recommendation in --recommend) and stop: reap puts the item back on its board row behind the ask, and the answer starts it again. Nobody watches this run, and one that stops with its item still running and no ask counts as failed.")
}

/// What a headless plan item does first: write the plan, post it as an approval ask and stop. The
/// answer resumes the run with the decision in its brief, where a Claude plan item waits in its pane at
/// the plan. A start that cannot resume, after the human decided, builds on that decision instead.
fn plan_stage(slug: &str, tags: &str) -> Vec<String> {
    if human_decided(tags) {
        return vec![
            format!("This is a plan item whose plan, ~/.claude/plans/{slug}.md, the human has decided on below: build it if they approved it, or revise it and post it for approval again if they asked for changes."),
            String::new(),
        ];
    }
    vec![
        format!("This is a plan item: plan first, and change nothing in any repo until the human approves the plan. Write it to ~/.claude/plans/{slug}.md, then post it: agent-ask post --kind approval --options 'approve=build the plan as written|revise=change the plan first' --recommend approve --why \"<one sentence>\" --context \"The plan is ~/.claude/plans/{slug}.md\" \"Approve the plan for {slug}?\". Post it with --task {slug} and stop: reap puts the item back on its board row behind the ask, and the answer starts it again, with the decision in its brief; you build only once it approves."),
        "Once the plan is approved, build it as below.".to_string(),
        String::new(),
    ]
}

/// The extra brief of an item whose PR the human approves whatever its tier (fill.sh promote tags it
/// from the judge's rule): it stops at its PR, and own_parked_pr asks them once it is green (merge_ask).
fn human_pr(what: &str) -> &'static str {
    if what == "legal" {
        "This drafts privacy and terms pages: write them with the compliance-counsel agent, which checks each claim against what the site really collects and uses, and name in the PR body every fact only the human can confirm (legal entity, contact address, jurisdiction, vendors). Open the PR and do not merge: the human approves the text (dispatch asks them once the PR is green), and their approval or their own merge lands it."
    } else {
        "This changes login or access-control code, which the human merges: have the security-engineer agent review the diff, then run /code-review high, fix or answer each finding of both in the PR, and put the line \"Review: security-engineer and /code-review high, <what they found and what you did>\" in the PR body. Never read, write or move key material, secrets or credentials, and change no live data. Open the PR and do not merge: the human approves it (dispatch asks them once the PR is green), and their approval or their own merge lands it."
    }
}

/// What the item's kind and tags make of its run: the skill it enters on, the kind its close names,
/// and how it ends.
struct Shape {
    entry: String,
    exit: String,
    kind: String,
    /// ` --pr-only` for a run that stops at its open PR, else empty.
    pr_only: &'static str,
    /// legal or auth, when the PR is the human's to approve.
    human: &'static str,
}

/// A start's whole brief for the item on `harness`, its lines joined.
pub(super) fn item_brief(
    it: &Value,
    harness: &str,
    tries: &str,
    threads: &Path,
) -> Result<String, String> {
    let map = harness_map(&sys::harnesses());
    let s = Start {
        it,
        slug: key_text(it, "slug"),
        tags: format!(" {} ", key_text(it, "tags")),
        harness,
        map: &map,
        tries,
        threads,
        cleanup: Conf::load()?.need("DISPATCH_CLEANUP_PROJECTS")?,
    };
    Ok(s.brief()?.join("\n"))
}

/// One start of an item: the item, the harness it runs on, and the settings the brief names.
struct Start<'a> {
    it: &'a Value,
    slug: String,
    /// The item's tags, a space at each end.
    tags: String,
    harness: &'a str,
    map: &'a Value,
    tries: &'a str,
    /// Codex's sessions dir, where a resumable thread keeps its rollout.
    threads: &'a Path,
    /// The conf's DISPATCH_CLEANUP_PROJECTS, which the item's tier reads.
    cleanup: String,
}

impl Start<'_> {
    fn tagged(&self, tag: &str) -> bool {
        self.tags.contains(&format!(" {tag} "))
    }

    fn flag(&self, key: &str) -> bool {
        harness_flag(self.map, self.harness, key)
    }

    fn headless(&self) -> bool {
        self.flag("headless")
    }

    /// The task as the item holds it.
    fn task(&self) -> String {
        self.it.at("task").text()
    }

    /// What this item was told since it last ran: the answers of the asks that released it, then its
    /// comments.
    fn brief_words(&self) -> Vec<String> {
        let mut out = ask_decisions(&self.tags);
        out.extend(comments(self.it));
        out
    }

    fn resumes(&self) -> bool {
        last_thread(self.map, self.it, self.harness, self.threads).is_some()
    }

    fn brief(&self) -> Result<Vec<String>, String> {
        let it = self.it;
        if self.tagged("validate") {
            return Ok(vec![self.task()]);
        }
        if self
            .map
            .at("harnesses")
            .at(self.harness)
            .at("sandbox")
            .truthy()
        {
            return Ok(vec![trainee::brief(it, &Gate::load()?.trees(it))]);
        }
        if self.harness == "claude-cloud" {
            return Ok(self.cloud());
        }
        if self.resumes() {
            return Ok(self.resume());
        }
        if !key_text(it, "pr").is_empty() {
            let owner = key_text(it, "pr_owner");
            let parked = match owner.as_str() {
                "" | "fix" if !key_text(it, "fix_tries").is_empty() => Some(self.fix_ci()),
                "land" if !key_text(it, "land_tries").is_empty() => Some(self.land()),
                _ => None,
            };
            if let Some(mut out) = parked {
                out.extend(comments(it));
                out.extend(awaiting_line(it));
                return Ok(out);
            }
        }
        let kinds = Kinds::load(Path::new(
            &crate::env_set("DISPATCH_KINDS").unwrap_or_default(),
        ))?;
        Ok(self.work(&kinds))
    }

    /// The board row's key as a brief names it, empty for an item with no row.
    fn row_key(row: &Option<BoardRow>) -> &str {
        row.as_ref().map_or("", |r| &r.key)
    }

    fn cloud(&self) -> Vec<String> {
        let row = BoardRow::of(self.it);
        let key = Self::row_key(&row);
        let slug = &self.slug;
        let mut out = vec![self.task(), String::new()];
        out.extend(self.brief_words());
        out.extend([
            "This runs in a Claude Code cloud session on a fresh clone of the repo: no local skills, hooks, agent-queue or agent-land. Follow the repo's own CLAUDE.md and tooling.".to_string(),
            "Work on a new branch, run the repo's own tests for what you changed, push, and open a pull request. Never merge it.".to_string(),
            format!("The PR body carries the line \"Item: {slug}\"{}: fleet-dispatch finds the PR by that line, and the human's merge closes the item.", task_line(key)),
            "If a step needs a decision from the human, put the question in the PR body, build the rest with that step off, and end the session.".to_string(),
        ]);
        out
    }

    /// The prompt a resumed run continues on: its thread already holds the first brief, so this says why
    /// it stopped, what the human decided since, where its work is now (agent-codex checked it out at the
    /// salvage sha, or there is none) and how to stop again.
    fn resume(&self) -> Vec<String> {
        let (it, slug) = (self.it, &self.slug);
        let why = if key_text(it, "end_reason") == "limit" {
            "stopped at the plan's usage limit, and the plan has room again."
        } else {
            "stopped before the item closed, and this run takes it up."
        };
        let first = format!("This is agent-queue item {slug}. Your last run on it {why}");
        let mut out = vec![first];
        out.extend(self.brief_words());
        if key_text(it, "mode") == "plan" {
            out.push("If the human approved your plan, build it now. If they asked for changes, revise the plan and post it for approval again, the same way.".into());
        }
        let salvage = key_text(it, "salvage");
        out.push(if salvage.is_empty() {
            "Your last run left no work the trunk lacks: start from the current directory.".into()
        } else {
            let (on, sha) = salvage.rsplit_once('@').unwrap_or((&salvage, &salvage));
            format!("The current directory holds the work your last run left, checked out at {sha} (on {on} on origin): build on it here. If a PR is already open from {on}, push to that branch instead of opening a second one.")
        });
        out.push("Carry on with the task from where you stopped, under the brief you were first given: what it said about the PR, the item and closing still holds.".into());
        out.push(no_human(slug));
        out
    }

    /// The brief of an item own_parked_pr requeued red, or in conflict when the human merges it: its work
    /// is its open PR at the head `fix_tries:` names, so the session owns that red or conflict through the
    /// fix-ci skill on the PR's own branch. It never merges: a green one gets a lander (land), except a
    /// keeper's (`keeps:`, adopt.rs), which the item it keeps lands from its board row (ar-12812).
    fn fix_ci(&self) -> Vec<String> {
        let slug = &self.slug;
        let keeps = key_text(self.it, "keeps");
        let t = Try::of(self.it, "fix_tries");
        let (pr, n, tries) = (&t.pr, &t.n, self.tries);
        let checkout = match Forge::of(self.it, pr) {
            Forge::Forgejo(fj) => format!(
                "it is on Forgejo ({fj}), so use no gh for it (fix-ci, \"A Forgejo repo\"): {}",
                fj_checkout(&fj, number(pr))
            ),
            Forge::Unread(rc) => unread(rc),
            Forge::GitHub => format!("{} here", gh_checkout(pr)),
        };
        let at = at_head(&t.head);
        let whose = if keeps.is_empty() {
            ", the human merges it,".to_string()
        } else {
            format!(", its item {keeps} went back to its board row to wait on that row's gate,")
        };
        let (state, what, first) = if t.conflict {
            (
                format!("in conflict with its base{at}{whose}"),
                "conflict",
                " Merge its base into its branch and resolve the conflicts first, then fix any red.",
            )
        } else if t.dropped {
            (
                format!("green on its own checks, but its base's merge queue dropped it on failed checks{at}"),
                "red",
                " The red is in the queue's run of it, not in its own checks: read that run (gh run list --event merge_group, the branch gh-readonly-queue/<base>/pr-<number>-...), which tested the PR on its base and the PRs ahead of it. Merge the base in, fix what then fails, and push: the queue never takes this same head again.",
            )
        } else {
            (format!("red{at}"), "red", "")
        };
        vec![
            if self.headless() {
                format!("Read ~/.claude/skills/fix-ci/SKILL.md and follow it for PR {pr}.")
            } else {
                format!("/fix-ci {pr}")
            },
            String::new(),
            format!("This is agent-queue item {slug}. Its PR {pr} is {state} and the session that opened it has ended, so this session owns the {what}: fix-ci try {n} of {tries}.{}{first}", t.moved_line()),
            format!("Work on the PR's own branch, never a new one: {checkout} (when git says another worktree has the branch, work in that one: git worktree list), fix the red checks at their cause as /fix-ci says, and push to that branch. Never open a second PR."),
            format!("Do not merge, and touch no board or sheet row: when the checks are green, or fix-ci stops on a red it cannot fix and files its row, run agent-queue move {slug} review and end. {}", if keeps.is_empty() {
                "Once its checks are green, the next pass gives it a lander (own_parked_pr).".to_string()
            } else {
                format!("Never close the PR either: {keeps} lands it once its row's gate clears, and this item closes when it merges.")
            }),
            if self.headless() { no_human(slug) } else { ask_rule("") },
        ]
    }

    /// The brief of an item own_parked_pr requeued green, or in conflict with its base: its work is its
    /// open PR at the head `land_tries:` names, and its session ended without merging it. This session
    /// decides it as one row of ingest-prs: land it, close it with the reason, or ask the human.
    fn land(&self) -> Vec<String> {
        let (it, slug) = (self.it, &self.slug);
        let t = Try::of(it, "land_tries");
        let (pr, n, head, tries) = (&t.pr, &t.n, t.now(), self.tries);
        let num = number(pr);
        let (repo, land_repo) = (repo_flag(pr, " -R "), repo_flag(pr, " --repo "));
        let (how, checkout, close) = match Forge::of(it, pr) {
            Forge::Forgejo(fj) => {
                let (host, path) = host_repo(&fj);
                (
                    format!("it is on Forgejo ({fj}), not GitHub: gh reads the GitHub mirror, whose #{num} is another PR, so use no gh for it. Its title, body, branches and head: {}; its checks: the same curl on https://{host}/api/v1/repos/{path}/commits/<sha>/status; its diff: git fetch <remote> <base> <head> && git diff <remote>/<base>...<remote>/<head>, where <remote> is this checkout's remote on {host} (git remote -v)", fj_pr_read(&fj, num)),
                    fj_checkout(&fj, num),
                    format!(" {}", fj_close(&fj, num, slug)),
                )
            }
            Forge::Unread(rc) => (
                unread(rc),
                "its head branch, once its forge is known".to_string(),
                String::new(),
            ),
            Forge::GitHub => (
                format!("gh pr view {num}{repo}, its diff and checks"),
                gh_checkout(pr),
                String::new(),
            ),
        };
        let at = at_head(&t.head);
        let moved = t.moved_line();
        let mut out = vec![if t.conflict {
            format!("This is agent-queue item {slug}. Its PR {pr} is open and in conflict with its base{at}, so its checks cannot run, and the session that opened it has ended without merging it, so this session decides it: merge its base into its branch and resolve the conflicts (never a rebase or a force push), then land it, or close it (try {n} of {tries}).{moved}")
        } else {
            format!("This is agent-queue item {slug}. Its PR {pr} is open and green{at}, and the session that opened it has ended without merging it, so this session decides it: land it or close it (try {n} of {tries}).{moved}")
        }];
        out.extend(land_stop_line(it, &t.head));
        if human_approves(&self.tags) {
            out.push(if let Some(id) = merge_approved(it, head) {
                format!("This PR is the human's to approve, and they approved its merge at {} in ask {id}: land it as it stands; a change to it needs their approval again.", short(head))
            } else {
                format!("This PR is the human's to approve, and they have not approved it{}: no agent merges it, so fix what blocks it and leave it parked for their approval.", at_head(head))
            });
        }
        out.extend([
            String::new(),
            format!("1. Read the PR ({how}), the item (agent-queue show {slug}) and its board row. Give it one verdict as ~/.claude/skills/ingest-prs/SKILL.md defines them: LAND, FIX-THEN-LAND, or CLOSE when it is superseded, already on its base, or no longer wanted. A draft, or a PR waiting on a human approval, is the human's call (below)."),
            format!("2. LAND or FIX-THEN-LAND: work on the PR's own branch ({checkout}; when another worktree has the branch, work in that one), merge its base in only to resolve a conflict, never a second PR. A tier-3 item (fleet-dispatch item-tier {slug} prints 3) needs /code-review high and the line \"Review: /code-review high, <what it found and what you did>\" in the PR body first. Then run agent-land {num}{land_repo} --item {slug}{} in the foreground.", plan_land_args(it)),
            format!("3. CLOSE: close the PR with a one-line comment giving the reason (superseded by #<n>, on its base at <sha>, \"ask <id>\" for an answered ask, or why it is no longer wanted){close}, never deleting the branch, and end: reap fails the item on its closed PR, except an adopt item whose comment cites a decision (any of those but the last), which it closes as done, dropping its row."),
            if self.headless() {
                no_human(slug)
            } else {
                "If the verdict is the human's call (a product decision, or a repo that needs their approval to merge), file it with agent-ask post (options land and close, your recommendation in --recommend) and end: the item waits on the answer.".to_string()
            },
        ]);
        out
    }

    /// Whether the item measures only, so it closes on a report, not a PR: a `measure` tag, or a headline
    /// that opens with measure or re-measure after its type. The headline is read by the row grammar
    /// (`agent_core::md`) (ar-793's re-measure, ar-1079).
    fn measures(&self) -> bool {
        if self.tagged("measure") {
            return true;
        }
        let head = first_line(self.it);
        md::row_type_area(&head).is_some()
            && Ere::new("^(re-?)?measure([^a-z0-9_]|$)")
                .is_match(&md::row_title(&head).to_lowercase())
    }

    fn tier3(&self) -> bool {
        reads::item_tier(self.it, &self.cleanup) == 3
    }

    fn shape(&self, kinds: &Kinds) -> Shape {
        let mut pr_only = "";
        // A tier-3 item that is no red stops at its PR on a headless harness (pinned there: route sends
        // it no routed one), which cannot run the red-fix gate's review.
        if !self.tagged("red") && self.headless() && self.tier3() {
            pr_only = " --pr-only";
        }
        let mut human = "";
        if let Some(tag) = self.tags.split(' ').find(|t| human_approves(t)) {
            human = if tag == "legal-pr" { "legal" } else { "auth" };
            pr_only = " --pr-only";
        }
        let mut kind = kind_or(self.it, |text| RowHead::of(text).kind);
        let known = kinds.get(&kind);
        let mut entry = known.map(|k| k.entry.clone()).unwrap_or_default();
        if entry.is_empty() {
            entry = "/one-shot".into();
        }
        let mut exit = known.map(|k| k.exit.clone()).unwrap_or_default();
        // A verify item (reconcile_epics) carries its whole method in its task: no entry skill, and it
        // closes on proof, whatever kind its title parses as. So does a measure-only one.
        let own_method = if self.tagged("verify") {
            Some("verify")
        } else {
            (matches!(exit.as_str(), "" | "pr") && self.measures()).then_some("measure")
        };
        if let Some(k) = own_method {
            entry.clear();
            exit = "proof".into();
            kind = k.into();
        }
        // A kind that opens no PR has no PR to stop at, and no tier-3 merge gate to name.
        if matches!(exit.as_str(), "doc+ask" | "proof") {
            pr_only = "";
        }
        Shape {
            entry,
            exit,
            kind,
            pr_only,
            human,
        }
    }

    /// The brief of a run that does the item's work from its start or from where the last one left it.
    fn work(&self, kinds: &Kinds) -> Vec<String> {
        let (it, slug, headless) = (self.it, &self.slug, self.headless());
        let s = self.shape(kinds);
        let plan = key_text(it, "mode") == "plan";
        let mut out = vec![];
        let mut task = self.task();
        if headless {
            if plan {
                out.extend(plan_stage(slug, &self.tags));
            }
            if !s.entry.is_empty() {
                let skill = s.entry.strip_prefix('/').unwrap_or(&s.entry);
                let mode = with(s.pr_only, || format!(" with{}", s.pr_only));
                out.push(format!(
                    "Read ~/.claude/skills/{skill}/SKILL.md and follow it{mode} for this task:"
                ));
            }
        } else if !plan && !s.entry.is_empty() {
            task = format!("{}{} {task}", s.entry, s.pr_only);
        }
        out.extend([task, String::new()]);
        out.extend(self.brief_words());
        out.extend(handoff_line(it));
        out.extend(salvage_line(it));
        out.extend(lost_line(it));
        out.extend(pr_line(it));
        self.red_lines(&s, &mut out);
        let row = BoardRow::of(it);
        match s.exit.as_str() {
            "doc+ask" => out.extend(self.doc_ask(&s.kind, row)),
            "proof" => out.extend(self.proof(&s.kind, row)),
            _ => self.pr_close(&s, plan, &row, &mut out),
        }
        out
    }

    /// What a red, one of its later tries, or a tier-3 item is told before its close.
    fn red_lines(&self, s: &Shape, out: &mut Vec<String>) {
        let red = self.tagged("red");
        if red {
            out.push(
                "This is a red: read ~/.claude/skills/fix-red/SKILL.md first and work to it."
                    .into(),
            );
        }
        if self.tagged("escalate") {
            out.push("Its earlier fixes did not hold (retry: names them), so this is its escalation: before any fix, do the root-cause pass of fix-red section 3 through debug, and say on the item (its note) why each earlier try did not hold. If this one does not hold either, triage queues one final root-cause item that starts from what this item found.".into());
        }
        if self.tagged("cause") {
            out.push(cause_line(self.it, &self.tags));
        }
        if self.tagged("final") {
            out.push(final_line(&self.slug, &self.tags));
        }
        let no_pr = matches!(s.exit.as_str(), "doc+ask" | "proof");
        if !red && s.pr_only.is_empty() && !no_pr && self.tier3() {
            out.push("This is tier 3 (harness or tooling), and it merges only behind the red-fix gate: step 5 of ~/.claude/skills/fix-red/SKILL.md (/code-review high, each finding fixed or answered in the PR, the line \"Review: /code-review high, <what it found and what you did>\" in the PR body). agent-land refuses a tier-3 PR without that line or without checks that ran green. Run no test on the workstation: the PR's CI is its test run, so put that run's result in the PR body.".into());
        }
    }

    /// How an item that opens a PR closes. A clean close with no PR reads as a missed one (no-pr), so an
    /// item whose work a merged PR already did is told to close landed_by_other (ar-8838); a plan phase
    /// ticks its box with that PR instead (plan_item_rows).
    fn pr_close(&self, s: &Shape, plan: bool, row: &Option<BoardRow>, out: &mut Vec<String>) {
        let slug = &self.slug;
        let key = Self::row_key(row);
        let owner = with(s.human, || " pr_owner=human".into());
        if !s.human.is_empty() {
            out.push(human_pr(s.human).into());
        }
        if s.pr_only.is_empty() {
            let from = with(key, || format!(", promoted from the board row \"{key}\""));
            let closes = with(key, || " and closes the row with the PR as proof".into());
            let other = if plan {
                String::new()
            } else {
                format!(" If a merged PR already did this work, open none: agent-queue move {slug} done --status ok --end landed_by_other --why \"landed by <owner>/<repo>#N: <how it covers this>\".")
            };
            out.push(format!("This is agent-queue item {slug}{from}, and that item is its record: touch no other board or sheet row."));
            out.push(format!("Merge with agent-land <N> (AGENT_QUEUE_ITEM={slug} is set): it records the PR on the item, moves it to done{closes}.{other}"));
        } else {
            out.push(if row.is_some() {
                format!("This is agent-queue item {slug}, promoted from a board row that is already started. Open the PR and do not merge: the human's merge closes the row.")
            } else {
                format!("This is agent-queue item {slug}, and that item is its only record: touch no board or sheet row for it.")
            });
            out.push(format!("When the PR is open, its body carrying the Item: line below: agent-queue set {slug} pr=<owner>/<repo>#<N>{owner}; agent-queue move {slug} review (fleet-dispatch reap closes it once the PR merges)"));
        }
        out.push(format!(
            "The PR body carries the line \"Item: {slug}\"{}.",
            task_line(key)
        ));
        if !self.headless() {
            out.push(ask_rule(key));
            return;
        }
        out.push(format!("Right after the PR opens, run: agent-queue set {slug} pr=<owner/repo#N>{owner}. A run cut off with a PR open then waits for the human instead of reading failed."));
        if s.pr_only.is_empty() {
            out.push(
                "Run agent-land in the foreground: a background command dies when this run exits."
                    .into(),
            );
        }
        out.push("Run final-pass (~/.claude/skills/final-pass/SKILL.md) on the diff before the PR opens; skip only its /simplify call. Skip wind-down (this run ends when you stop) and any other step that needs a Claude slash command, and name each step you skipped in the PR body.".into());
        out.push(no_human(slug));
    }

    /// The board an item's close names: its row's, else the item's own project, no profile, on the
    /// agent's lane.
    fn close_row(&self, row: Option<BoardRow>) -> BoardRow {
        let mut row = row.unwrap_or_default();
        if row.project.is_empty() {
            row.project = shell_text(self.it.at("project"));
        }
        row
    }

    /// How a doc+ask kind (kinds.json `exit`, the propose rung) closes: a doc in the project's lab docs/
    /// and one ask, never a PR, a merge or a publish.
    fn doc_ask(&self, kind: &str, row: Option<BoardRow>) -> Vec<String> {
        let row = self.close_row(row);
        let listed = covered::projects(&row.profile);
        let summary = listed.iter().find(|(p, _)| *p == row.project);
        doc_ask_brief(&DocAsk {
            slug: &self.slug,
            kind,
            project: &row.project,
            profile: &row.profile,
            lane: &row.lane,
            key: &row.key,
            summary: summary.map_or("", |(_, s)| s),
        })
    }

    /// How a proof kind (kinds.json `exit`: release) closes: the live proof its entry skill names,
    /// recorded on the item, its row closed on that proof, never a PR or agent-land. A session gone
    /// before the close is settled failed and its row stays started, for a human to look.
    fn proof(&self, kind: &str, row: Option<BoardRow>) -> Vec<String> {
        let slug = &self.slug;
        let row = self.close_row(row);
        let (key, project) = (&row.key, &row.project);
        let from = with(key, || format!(", promoted from the board row \"{key}\""));
        let flag = if matches!(row.lane.as_str(), "" | "agent") {
            " --owner agent"
        } else {
            ""
        };
        let pf = with(&row.profile, || format!(" --profile {}", row.profile));
        let done = with(key, || {
            format!("; notes{pf} ptask {project}{flag} done \"{key}\" --proof \"<proof>\"")
        });
        let (end, rule) = if self.headless() {
            ("", no_human(slug))
        } else {
            ("; then /wind-down auto", ask_rule(key))
        };
        vec![
            format!("This is agent-queue item {slug}{from}, a {kind} row: it ends on live proof, never a PR or agent-land."),
            format!("Close in one turn: agent-queue set {slug} note=\"<proof>\"{done}; agent-queue move {slug} done --status ok{end}."),
            rule,
        ]
    }
}

/// ` and the line "Task: <key>"` for an item promoted from a board row.
fn task_line(key: &str) -> String {
    with(key, || format!(" and the line \"Task: {key}\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    const MAP: &str = r#"{"harnesses":{"claude":{},"codex":{"headless":true,"resume":true}}}"#;

    #[test]
    fn the_forgejo_checkout_takes_a_new_or_an_existing_branch_with_a_slash() {
        let tmp = fleet_base::test_util::Scratch::new("brief-fj-checkout");
        let root = &tmp.0;
        let sh = |script: &str| {
            let mut c = std::process::Command::new("sh");
            c.args(["-ec", script]).current_dir(root).env("HOME", root);
            for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                c.env_remove(k);
            }
            let o = fleet_base::output(&mut c).unwrap();
            let said = String::from_utf8_lossy(&o.stdout).trim().to_string();
            assert!(o.status.success(), "{script}: {o:?}");
            said
        };
        let commit = "git -C up -c user.name=t -c user.email=t@t commit -q --allow-empty -m";
        sh(&format!(
            "git init -q -b main up; {commit} one; git -C up branch fix/new; git -C up branch fix/old
             git clone -q -o forge up clone; git -C clone branch fix/old forge/fix/old
             git -C up checkout -q fix/old; {commit} two"
        ));
        // fix/old is here already, a commit behind the PR's head; fix/new is only on the remote
        for (head, dir) in [("fix/new", "fix-new"), ("fix/old", "fix-old")] {
            let words = FJ_CHECKOUT
                .replace("<remote>", "forge")
                .replace("<repo>", "game")
                .replace("<head>", head)
                .replace("<dir>", dir);
            sh(&format!("cd clone && {words}"));
            let at = format!("git -C .worktrees/game-{dir}");
            assert_eq!(sh(&format!("{at} branch --show-current")), head);
            let tip = sh(&format!("git -C up rev-parse {head}"));
            assert_eq!(sh(&format!("{at} rev-parse HEAD")), tip, "{head}");
        }
    }

    /// The brief `f` builds of `it` on `harness`, its lines joined.
    fn said(it: &str, harness: &str, f: impl Fn(&Start) -> Vec<String>) -> String {
        let (it, map) = (v(it), v(MAP));
        let s = Start {
            it: &it,
            slug: key_text(&it, "slug"),
            tags: format!(" {} ", key_text(&it, "tags")),
            harness,
            map: &map,
            tries: "2",
            threads: Path::new("/nonexistent"),
            cleanup: String::new(),
        };
        f(&s).join("\n")
    }

    #[test]
    fn a_resume_says_why_the_run_stopped_and_where_its_work_is() {
        let limit = r#"{"slug":"s","end_reason":"limit","salvage":"salvage/s@abc123"}"#;
        let out = said(limit, "codex", |s| s.resume());
        assert!(out.starts_with(
            "This is agent-queue item s. Your last run on it stopped at the plan's usage limit"
        ));
        assert!(out.contains("checked out at abc123 (on salvage/s on origin)"));
        assert!(!out.contains("approved your plan"));
        let out = said(r#"{"slug":"s","mode":"plan"}"#, "codex", |s| s.resume());
        assert!(out.contains("stopped before the item closed"));
        assert!(out.contains("left no work the trunk lacks"));
        assert!(out.contains("If the human approved your plan, build it now."));
    }

    #[test]
    fn a_resume_carries_the_comments_since_its_run_started() {
        let it = |started: &str| {
            format!(
                r#"{{"slug":"s","started":"{started}","comments":[
                {{"at":"2026-12-10T01:00:00Z","by":"human","text":"old"}},
                {{"at":"2026-12-10T03:00:00Z","by":"human","text":"keep it"}}]}}"#
            )
        };
        let out = said(&it("2026-12-10T02:00:00Z"), "codex", |s| s.resume());
        assert!(out.contains("human: keep it") && !out.contains("human: old"));
        let out = said(&it("2026-12-10T04:00:00Z"), "codex", |s| s.resume());
        assert!(!out.contains("Comments left"));
    }

    #[test]
    fn a_fix_try_opens_on_fix_ci_and_names_the_red_or_the_conflict() {
        let red = r#"{"slug":"s","pr":"7","fix_tries":"1 0123456789abcdef"}"#;
        let out = said(red, "claude", |s| s.fix_ci());
        assert!(out.starts_with("/fix-ci 7\n"));
        assert!(out.contains("Its PR 7 is red at 0123456789ab and"));
        assert!(out.contains("fix-ci try 1 of 2."));
        let dropped = r#"{"slug":"s","pr":"7","fix_tries":"1 abc queue"}"#;
        let out = said(dropped, "codex", |s| s.fix_ci());
        assert!(out.contains("its base's merge queue dropped it on failed checks at abc"));
        assert!(out.contains("gh run list --event merge_group"));
        let conflict = r#"{"slug":"s","pr":"7","own_pr":"8","fix_tries":"2 abc conflict"}"#;
        let out = said(conflict, "codex", |s| s.fix_ci());
        assert!(out.starts_with("Read ~/.claude/skills/fix-ci/SKILL.md and follow it for PR 8."));
        assert!(out.contains("in conflict with its base at abc"));
        assert!(out.contains("Merge its base into its branch"));
        assert!(out.contains("agent-ask post --task s"));
    }

    #[test]
    fn a_land_try_names_its_state_and_whether_the_human_approved() {
        let green = r#"{"slug":"s","pr":"7","land_tries":"1 abc"}"#;
        let out = said(green, "claude", |s| s.land());
        assert!(out.contains("Its PR 7 is open and green at abc"));
        assert!(out.contains("agent-land 7 --item s in the foreground"));
        assert!(!out.contains("the human's to approve"));
        let conflict = r#"{"slug":"s","pr":"7","land_tries":"2 abc conflict"}"#;
        assert!(said(conflict, "claude", |s| s.land()).contains("in conflict with its base at abc"));
    }

    #[test]
    fn a_land_try_is_briefed_with_why_its_headless_landing_stopped() {
        let it = |stop: &str| {
            format!(
                r#"{{"slug":"s","pr":"7","land_tries":"1 0123456789abcdef","land_stop":"{stop}"}}"#
            )
        };
        let out = said(
            &it("ended 0123456789ab merge queue: required check failed"),
            "claude",
            |s| s.land(),
        );
        assert!(out.contains("saying: \"merge queue: required check failed\". Start from that"));
        let out = said(&it("unknown 0123456789ab"), "claude", |s| s.land());
        assert!(out.contains("leaving no line saying why"));
        // NEGATIVE CONTROLS: a stop at another head, or one started again headless, adds no line
        for stop in ["ended fedcba987654 old", "start 0123456789ab"] {
            assert!(
                !said(&it(stop), "claude", |s| s.land()).contains("session-free landing"),
                "{stop}"
            );
        }
    }

    #[test]
    fn a_measure_item_closes_on_proof_by_its_tag_or_a_headline_that_opens_with_measure() {
        let brief = |title: &str, tags: &str| {
            let it = format!(
                r#"{{"slug":"m","mode":"oneshot","project":"agent-runtime","title":"{title}","task":"Read the window.","type":"perf","tags":"{tags}","owner":"agent"}}"#
            );
            said(&it, "claude", |s| s.brief().unwrap())
        };
        for (title, tags) in [
            ("perf(claude): re-measure startup after the fix", ""),
            ("perf(claude): Measure startup", ""),
            ("perf(ci): the 24h numbers after #812", "measure"),
        ] {
            let out = brief(title, tags);
            assert!(out.starts_with("Read the window.\n"), "{out}");
            assert!(out.contains("a measure row: it ends on live proof, never a PR or agent-land"));
            for absent in ["/one-shot", "red-fix gate"] {
                assert!(!out.contains(absent), "{title}: {absent}");
            }
        }
        // NEGATIVE CONTROL: a headline that only names a measure lands a PR.
        for title in [
            "perf(ci): settle burst slots on measured load",
            "perf(ci): measured load settles burst slots",
        ] {
            assert!(brief(title, "").starts_with("/one-shot"), "{title}");
        }
    }

    #[test]
    fn a_pr_line_continues_an_open_pr_and_a_partial_finishes_the_part_left() {
        assert_eq!(pr_line(&v(r#"{"pr":null}"#)), None);
        assert_eq!(pr_line(&v("{}")), None);
        // A red item reap requeued because its merged fix did not clear the red (red_retry) makes a new PR.
        let retry = pr_line(&v(
            r#"{"pr":"o/r#7","merged":"abc","red_retry":"o/r#7 abc"}"#,
        ))
        .unwrap();
        assert!(
            retry.contains("merged o/r#7 as its fix") && retry.contains("land a new PR"),
            "{retry}"
        );
        // NEGATIVE CONTROL: once a later run records its own PR, the retry stamp says nothing of it.
        let old = pr_line(&v(
            r#"{"pr":"o/r#9","merged":"abc","red_retry":"o/r#7 abc"}"#,
        ))
        .unwrap();
        assert!(old.contains("already opened o/r#9"), "{old}");
        let open = pr_line(&v(r#"{"open_pr":"7"}"#)).unwrap();
        assert!(open.contains("already opened 7: check out its head branch (gh pr checkout 7)"));
        let part = v(r#"{"partial":"yes","pr":"7 8","landed_by":"s1=8"}"#);
        let said = pr_line(&part).unwrap();
        assert!(said.contains("merged 8 as a partial landing"));
        assert!(said.contains("and 7 has no landing recorded yet"));
        let done = v(r#"{"partial":"yes","pr":"7 8","merged":"a b"}"#);
        let said = pr_line(&done).unwrap();
        assert!(said.contains("merged 7 8 as a partial landing"));
        assert!(said.ends_with("close it that way on 8."));
    }

    #[test]
    fn a_partials_prs_compare_by_repo_whatever_owner_or_case_spells_them() {
        let it = v(r#"{"partial":"yes","pr":"Old/Game#1 o/core#2","landed_by":"s=new/game#1"}"#);
        assert_eq!(partial_landed(&it), ["new/game#1"]);
        assert_eq!(partial_left(&it), ["o/core#2"]);
        // pr: and merged: out of step prove none of the pr: list
        let it = v(r#"{"partial":"yes","pr":"o/a#1 o/b#2","merged":"x"}"#);
        assert!(partial_landed(&it).is_empty());
    }

    #[test]
    fn a_verify_item_starts_on_its_own_task_and_closes_on_proof_whatever_its_title_parses_as() {
        let it = r#"{"slug":"verify-gm-5-3","mode":"oneshot","project":"agent-runtime","title":"check(ui): verify gm-5 ranked matches","task":"Verify epic gm-5 on game.","type":"check","tags":"verify","row":"game:gm-9","owner":"agent"}"#;
        let out = said(it, "claude", |s| s.brief().unwrap());
        assert!(out.starts_with("Verify epic gm-5 on game.\n"), "{out}");
        assert!(out.contains("a verify row: it ends on live proof, never a PR or agent-land"));
        assert!(out.contains(r#"agent-queue set verify-gm-5-3 note="<proof>"; notes ptask game --owner agent done "gm-9" --proof "<proof>"; agent-queue move verify-gm-5-3 done --status ok"#));
        for absent in ["/one-shot", "red-fix gate", "already opened"] {
            assert!(!out.contains(absent), "{absent}");
        }
        // A headless harness gets no entry skill to read either.
        let out = said(it, "codex", |s| s.brief().unwrap());
        assert!(out.starts_with("Verify epic gm-5 on game.\n"), "{out}");
        assert!(!out.contains("SKILL.md"));
        // NEGATIVE CONTROL: without the tag the same check item is a /one-shot that lands a PR.
        let plain = it.replace(r#""tags":"verify","#, "");
        assert!(said(&plain, "claude", |s| s.brief().unwrap()).starts_with("/one-shot"));
    }

    fn kinds() -> Kinds {
        Kinds::parse(
            r#"{"fix":{"entry":"/fix-skill","exit":"pr"},"decide":{"entry":"","exit":"ask"},
            "research":{"entry":"/dig","exit":"doc+ask"},"release":{"entry":"/release","exit":"proof"}}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_session_starts_on_its_kinds_entry_and_on_one_shot_when_it_names_none() {
        let first = |title: &str, ty: &str, harness: &str| {
            let it = format!(
                r#"{{"slug":"s","mode":"oneshot","title":"{title}","task":"{title}","type":"{ty}"}}"#
            );
            let out = said(&it, harness, |s| {
                let shape = s.shape(&kinds());
                // the doc and ask close reads the board for its docs dir: its entry is enough here
                if shape.exit == "doc+ask" {
                    vec![format!("{} {}", shape.entry, s.task())]
                } else {
                    s.work(&kinds())
                }
            });
            out.lines().next().unwrap_or("").to_string()
        };
        // the title's prefix names the kind, and the item's own type outranks it
        assert_eq!(
            first("fix(game): x", "", "claude"),
            "/fix-skill fix(game): x"
        );
        assert_eq!(
            first("fix(game): x", "research", "claude"),
            "/dig fix(game): x"
        );
        for title in ["decide(game): which", "feat(game): a mode", "plain task"] {
            assert_eq!(first(title, "", "claude"), format!("/one-shot {title}"));
        }
        assert_eq!(
            first("fix(game): x", "", "codex"),
            "Read ~/.claude/skills/fix-skill/SKILL.md and follow it for this task:"
        );
    }

    #[test]
    fn a_pr_the_human_approves_or_a_headless_tier_3_one_stops_open() {
        let stop = |tags: &str, harness: &str, title: &str| {
            let it = format!(
                r#"{{"slug":"s","project":"game","title":"{title}","task":"x","tags":"{tags}"}}"#
            );
            said(&it, harness, |s| {
                let shape = s.shape(&kinds());
                vec![format!("{}|{}", shape.pr_only, shape.human)]
            })
        };
        assert_eq!(
            stop("legal-pr", "claude", "fix(game): x"),
            " --pr-only|legal"
        );
        assert_eq!(stop("auth-pr", "claude", "fix(game): x"), " --pr-only|auth");
        assert_eq!(stop("tier3", "codex", "fix(game): x"), " --pr-only|");
        for (tags, harness, title) in [
            ("tier3", "claude", "fix(game): x"),
            ("tier3 red", "codex", "fix(game): x"),
            ("", "codex", "fix(game): x"),
            // a kind that opens no PR has none to stop at
            ("tier3", "codex", "release(game): x"),
        ] {
            assert_eq!(stop(tags, harness, title), "|", "{tags} {harness} {title}");
        }
    }

    #[test]
    fn a_pr_item_is_told_to_land_it_and_how_a_headless_run_does() {
        let it = r#"{"slug":"f","mode":"oneshot","project":"game","title":"fix(game): x","task":"fix(game): x"}"#;
        let out = said(it, "claude", |s| s.work(&kinds()));
        assert!(out.contains("Merge with agent-land <N> (AGENT_QUEUE_ITEM=f is set)"));
        // work a merged PR already did closes landed_by_other, not ok with no PR (ar-8838)
        assert!(out.contains(r#"agent-queue move f done --status ok --end landed_by_other --why "landed by <owner>/<repo>#N"#));
        assert!(out.contains(r#"The PR body carries the line "Item: f"."#));
        // with no board row an ask has nothing to reopen, so the window stays open
        assert!(out.contains("leaving this window open"));
        assert!(!out.contains("Run agent-land in the foreground"));
        let out = said(it, "codex", |s| s.work(&kinds()));
        assert!(out.contains("Right after the PR opens, run: agent-queue set f pr="));
        assert!(out.contains("Run agent-land in the foreground"));
    }

    #[test]
    fn a_release_ends_on_live_proof_with_no_merge_gate_and_no_row_to_close() {
        let it = r#"{"slug":"rel","mode":"oneshot","project":"agent-runtime","title":"release(steam): x","task":"release(steam): x","tags":"tier3"}"#;
        let out = said(it, "claude", |s| s.work(&kinds()));
        assert!(out.starts_with("/release release(steam): x\n"), "{out}");
        assert!(out.contains(r#"agent-queue set rel note="<proof>"; agent-queue move rel done --status ok; then /wind-down auto"#));
        for absent in [
            "red-fix gate",
            "Merge with agent-land",
            "Item: rel",
            "notes ptask",
        ] {
            assert!(!out.contains(absent), "{absent}");
        }
        let out = said(it, "codex", |s| s.work(&kinds()));
        assert!(out.contains("agent-queue move rel done --status ok."));
        assert!(!out.contains("wind-down"));
    }

    #[test]
    fn a_cloud_brief_names_the_item_and_task_lines_and_leaves_out_local_tooling() {
        let it = r#"{"slug":"cloud-fix","mode":"oneshot","project":"game","title":"fix(game): x","task":"fix(game): x"}"#;
        let out = said(it, "claude-cloud", |s| s.brief().unwrap());
        assert!(out.starts_with("fix(game): x\n"), "{out}");
        assert!(out.contains(r#"The PR body carries the line "Item: cloud-fix""#));
        assert!(out.contains("Never merge it"));
        assert!(!out.contains("/one-shot") && !out.contains("agent-land <N>"));
    }

    #[test]
    fn a_tag_value_is_the_first_that_is_not_empty() {
        assert_eq!(tag_value("cause: x cause:disk cause:net", "cause"), "disk");
        assert_eq!(tag_value("because:disk", "cause"), "");
    }

    /// The whole brief of an item that is at no PR yet.
    fn worked(it: &str, harness: &str) -> String {
        said(it, harness, |s| s.brief().unwrap())
    }

    fn has(out: &str, parts: &[&str]) {
        for p in parts {
            assert!(out.contains(p), "no {p:?} in {out}");
        }
    }

    fn lacks(out: &str, parts: &[&str]) {
        for p in parts {
            assert!(!out.contains(p), "{p:?} in {out}");
        }
    }

    const ESCALATION: &str = "this is its escalation: before any fix, do the root-cause pass";

    #[test]
    fn a_red_merges_its_own_pr_by_fix_red_and_only_a_later_try_is_its_escalation() {
        let red = worked(
            r#"{"slug":"r","task":"fix r","tags":"red cause:ab12"}"#,
            "claude",
        );
        assert!(red.starts_with("/one-shot fix r\n"), "{red}");
        has(
            &red,
            &[
                "read ~/.claude/skills/fix-red/SKILL.md first",
                "Merge with agent-land <N>",
            ],
        );
        lacks(&red, &["--pr-only", ESCALATION, "This is tier 3"]);
        let again = worked(
            r#"{"slug":"r2","task":"fix r","tags":"red cause:ab12 escalate retry:r"}"#,
            "claude",
        );
        has(&again, &[ESCALATION]);
        lacks(
            &again,
            &["this is its cause item", "this is its final item"],
        );
        // NEGATIVE CONTROL: a plain item hears nothing of reds
        let plain = worked(r#"{"slug":"p","task":"fix p","tags":"ui tier2"}"#, "claude");
        lacks(&plain, &["fix-red", ESCALATION]);
    }

    #[test]
    fn a_cause_item_names_each_earlier_fix_and_an_alert_its_own_rule() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok(
            "--backs ef56",
            "ar-1\to/r#5\tT1\nar-3\t-\tT2\nprobe\t/st/links.out\n",
        )
        .ok("--backs", "");
        let watch = worked(
            r#"{"slug":"r3","task":"check(watch): links tripped since x","tags":"red cause:ef56 cause","queued":"2026-12-10T00:00:00.123Z"}"#,
            "claude",
        );
        assert_eq!(
            s.log(),
            ["fleet-triage triage --backs ef56 1796860800 links"]
        );
        has(&watch, &[
            "came back after each earlier close: o/r#5 (item ar-1, finished T1), no merge, it cleared (item ar-3, finished T2). So this is its cause item",
            "(fix-red step 5); the probe output now is in /st/links.out. Before any fix",
        ]);
        lacks(&watch, &["for an alert"]);
        let alert = worked(
            r#"{"slug":"r4","task":"check(alert): Drift on h1","tags":"red cause:ab9f cause","queued":"2026-12-10T00:00:00Z"}"#,
            "claude",
        );
        has(
            &alert,
            &[
                "for an alert, its rule's for: duration or threshold",
                "each earlier close (fleet-bench reds lists them, cause:ab9f)",
            ],
        );
        lacks(&alert, &["the probe output now"]);
    }

    #[test]
    fn a_final_item_carries_what_each_earlier_try_recorded() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok(
            "agent-queue show f1",
            r#"{"slug":"f1","note":"tried\na","cancel_why":"the cron never ran"}"#,
        )
        .on("agent-queue show", 1, "", "");
        let out = worked(
            r#"{"slug":"f3","task":"fix f last","tags":"red cause:gh78 final retry:f1,f2"}"#,
            "claude",
        );
        has(&out, &[
            "so this is its final item: triage queues none after it. What each earlier item found: f1: tried a the cron never ran; f2: nothing recorded.",
            "close this item with agent-queue move f3 done --status cancelled --why",
        ]);
        lacks(&out, &[ESCALATION]);
    }

    #[test]
    fn a_pr_the_human_approves_stops_open_with_its_reviewer_and_owner() {
        for (tag, head, reviewer) in [
            (
                "legal-pr tier2",
                "docs(docs): terms",
                "compliance-counsel agent",
            ),
            (
                "auth-pr tier3",
                "feat(web): a login page",
                "Review: security-engineer and /code-review high",
            ),
        ] {
            let it = |tags: &str| format!(r#"{{"slug":"ap","task":"{head}","tags":"{tags}"}}"#);
            let out = worked(&it(tag), "claude");
            assert!(
                out.starts_with(&format!("/one-shot --pr-only {head}\n")),
                "{out}"
            );
            has(
                &out,
                &[
                    reviewer,
                    "pr=<owner>/<repo>#<N> pr_owner=human; agent-queue move ap review",
                ],
            );
            lacks(&out, &["Merge with agent-land"]);
            // NEGATIVE CONTROL: without the tag the same text merges its own PR
            let out = worked(&it("tier2"), "claude");
            has(&out, &["Merge with agent-land <N>"]);
            lacks(&out, &["--pr-only", "pr_owner=human", reviewer]);
        }
    }

    #[test]
    fn a_tier_3_item_merges_behind_the_red_fix_gate_or_stops_at_its_pr_headless() {
        let it = r#"{"slug":"x","task":"fix the gate","tags":"tier3"}"#;
        let pane = worked(it, "claude");
        has(&pane, &["This is tier 3 (harness or tooling)"]);
        lacks(&pane, &["--pr-only"]);
        // a headless harness cannot run that gate's review
        let run = worked(it, "codex");
        has(&run, &["follow it with --pr-only for this task"]);
        lacks(&run, &["This is tier 3", "Merge with agent-land"]);
        // NEGATIVE CONTROL
        let t2 = worked(r#"{"slug":"x","task":"fix it","tags":"tier2"}"#, "claude");
        lacks(&t2, &["This is tier 3"]);
    }

    #[test]
    fn a_headless_brief_reads_the_skill_and_files_its_ask_where_a_pane_asks_here() {
        let it = r#"{"slug":"x","task":"Fix the menu","tags":"tier1"}"#;
        let run = worked(it, "codex");
        assert!(
            run.starts_with("Read ~/.claude/skills/one-shot/SKILL.md and follow it for this task:"),
            "{run}"
        );
        let (ask, land) = (
            "agent-ask post --task x (your recommendation in --recommend) and stop",
            "Run agent-land in the foreground",
        );
        has(&run, &["pr=<owner/repo#N>", ask, land]);
        lacks(&run, &["/one-shot Fix", "ask it here"]);
        // NEGATIVE CONTROL: a watched pane takes the slash command and the question
        let pane = worked(it, "claude");
        has(&pane, &["/one-shot Fix the menu", "ask it here"]);
        lacks(&pane, &[ask, land]);
    }

    #[test]
    fn a_headless_plan_item_posts_its_plan_as_an_approval_ask_and_stops() {
        let it = r#"{"slug":"p","task":"Think","mode":"plan","tags":"tier1"}"#;
        let out = worked(it, "codex");
        assert!(
            out.starts_with("This is a plan item: plan first, and change nothing"),
            "{out}"
        );
        has(
            &out,
            &[
                "Write it to ~/.claude/plans/p.md",
                "agent-ask post --kind approval",
                "Post it with --task p and stop",
                "Read ~/.claude/skills/one-shot/SKILL.md and follow it",
            ],
        );
    }

    #[test]
    fn a_handed_off_item_reads_its_note_first_and_a_parked_pr_only_an_awaited_one() {
        let out = worked(
            r#"{"slug":"x","task":"t","tags":"tier1","handoff":"/p/x.md","salvage":"feat/menu@abc123"}"#,
            "claude",
        );
        let note = out.find("(agent-queue handoff): read /p/x.md first");
        let work = out.find("on branch feat/menu at abc123 on origin");
        assert!(note.is_some() && note < work, "{out}");
        let parked = |owner: &str, more: &str| {
            format!(
                r#"{{"slug":"x","task":"t","tags":"tier1","pr":"o/r#42","pr_owner":"{owner}","{owner}_tries":"1 abc","handoff":"/p/l.md"{more}}}"#
            )
        };
        for owner in ["land", "fix"] {
            let out = worked(&parked(owner, r#","awaiting":"o/r#42""#), "claude");
            has(&out, &["left o/r#42 to its checks or its merge queue and ended (agent-queue handoff --await): read /p/l.md first"]);
            // NEGATIVE CONTROL: a plain handoff's stale note is no lander's plan
            let out = worked(&parked(owner, ""), "claude");
            lacks(&out, &["/p/l.md"]);
        }
    }
}
