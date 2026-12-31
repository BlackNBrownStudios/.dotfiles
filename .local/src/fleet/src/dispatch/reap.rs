//! The P231 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/reconcile.sh, lib/asks.sh, and the
//! reap_once group of lib/settle.sh, each now Rust. reaploop.rs is the reap itself (cmd_reap and its steps); this file
//! keeps the asks (ask_read, oom_ask, host_takers), the archive of a reaped slot and the verify task of a landed epic.
//! Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its answer the bash's
//! stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).

use super::active::slot_holder;
use super::board::item_ask;
use super::hostlive::on_host;
use super::kickpace::active_items;
use super::op::{item, Ops};
use super::pick::oom_here;
use super::stuck::{ask_stuck, park_on_ask, Stuck};
use super::switch::{item_state, Pass};
use super::sys;
use crate::ask::sys::Opt;
use fleet_base::call::{need, say, Call};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::Path;

const ARCHIVE_FLAGS: &[&str] = &[
    "--slug",
    "--server",
    "--session",
    "--host",
    "--scratch",
    "--me",
];
pub(super) const OPS: &Ops = &[("reap-archive", ARCHIVE_FLAGS, 0, reap_archive_op)];

/// reap-archive --slug S --server V --session N --host H --scratch D --me M, the item on stdin (settle.sh reap_settle).
/// `--me` is this machine's fleet name: fleet-dispatch keeps FLEET_HOST unexported, so it is passed.
fn reap_archive_op(c: &Call) -> Result<i32, String> {
    let mut pass = Pass {
        fleet_host: c.flag("--me").unwrap_or_default().to_string(),
        ..Pass::default()
    };
    pass.pace.scratch = c.flag("--scratch").unwrap_or_default().to_string();
    let it = item(c)?;
    reap_archive(
        &mut pass,
        need(c, "--slug")?,
        need(c, "--server")?,
        need(c, "--session")?,
        c.flag("--host").unwrap_or_default(),
        &it,
    )
}

/// lib/asks.sh `ask_read`: agent-ask's answer to these words, its stdout trimmed, its stderr dropped; fails on a
/// nonzero exit. `$AGENT_ASK` when set (a test's stub, as ask/forqueue.rs posts), else agent-ask in this process.
pub fn ask_read(_pass: &mut Pass, rest: &[&str]) -> Result<String, String> {
    let (rc, out) = match fleet_base::var("AGENT_ASK") {
        a if !a.is_empty() => {
            let r = sys::read(&[[a.as_str()].as_slice(), rest].concat(), Some(""));
            (r.code, r.out)
        }
        _ => {
            let r = crate::ask::TOOL.call(rest).run();
            (r.rc, r.out.trim_end_matches('\n').to_string())
        }
    };
    match rc {
        0 => Ok(out),
        _ => Err(format!(
            "agent-ask {} exited {rc}",
            rest.first().unwrap_or(&"")
        )),
    }
}

/// lib/asks.sh `oom_ask` (deleted): an item held on gate oom (pick.rs oom_here) that no worker outside its `oom:` may
/// ever take (host_takers may) gets one approval ask, as the judge answers a gate ask unseen, and waits on it
/// (park_on_ask). Either answer starts it again, so a queued item's `oom:` loses this machine at once and the ask's hold
/// keeps it off until then (ar-11286). A dry run and the trainee floor ask nobody. `item` is the item as the round read
/// it; it is read again, since a later round of this pass still holds the item as it was before an earlier one parked it.
pub fn oom_ask(pass: &mut Pass, item: &str) -> Result<i32, String> {
    if pass.dry || pass.round.trainee_pass {
        return Ok(0);
    }
    let slug = json::parse(item).map_or(String::new(), |v| super::key_text(&v, "slug"));
    let Some(it) = sys::show(&slug) else {
        return Ok(0);
    };
    let me = pass.fleet_host.clone();
    if item_state(pass, &slug, Some(&it))? != "queued" || !oom_here(&it, &me) {
        return Ok(0);
    }
    let oom = super::key_text(&it, "oom");
    let killed: Vec<&str> = oom.split(' ').collect();
    let takers = host_takers(pass, &it.to_json(), "may")?;
    if takers.lines().any(|name| !killed.contains(&name)) {
        return Ok(0);
    }
    let Ok(open) = crate::ask::cli::list_open() else {
        return Ok(0);
    };
    if item_ask(&slug, &it, &open).is_empty() {
        // The cause names the item: a shared one would join a second item's ask to the first's question and answer.
        let ask = Stuck {
            cause: &format!("oom-killed here {slug}"),
            question: &format!("Queue item {slug} was OOM-killed on {me} and no other worker takes it: run it again?"),
            context: &format!("its run was OOM-killed on {me}, and no other fleet worker takes it. Either answer starts a session on it again, there too: retry works it again, so it can be OOM-killed again; close has that session close it."),
            kind: "approval",
        };
        if ask_stuck(&slug, &it, &ask).is_err() {
            return Ok(0);
        }
    }
    let why = format!("OOM-killed on {me} and no other worker takes it");
    let Some(did) = park_on_ask(&slug, &why, &["queued"]) else {
        return Ok(0);
    };
    sys::logline(&format!("queue item {slug}: {did}"));
    if item_state(pass, &slug, None)? == "queued" {
        let left: Vec<&str> = killed.into_iter().filter(|h| *h != me).collect();
        let set = format!("oom={}", left.join(" "));
        if !sys::call_ran(sys::queue(&["set", &slug, &set])).ok() {
            say(
                sys::TOOL,
                &format!("queue item {slug}: parked on its ask, but its oom: mark was not cleared"),
            );
        }
    }
    Ok(0)
}

/// lib/hosts.sh `host_takers` (deleted): the machines provisioned for the item, one a line, in the inventory's order, this
/// machine last when the roster does not list it (route.rs takers); with `may` "may", also an unreachable one (oom_ask).
pub fn host_takers(pass: &mut Pass, item: &str, may: &str) -> Result<String, String> {
    let mut args = vec!["host-takers"];
    if !may.is_empty() {
        args.extend(["--may", may]);
    }
    let kept = std::mem::replace(&mut pass.pace.place_item, item.to_string());
    let out = super::pass::place_routed(pass, &args);
    pass.pace.place_item = kept;
    out
}

/// The bash `epic_verify_task` (lib/reconcile.sh, deleted): the task of a verify item (reapepics.rs reconcile_epics), its lines
/// joined: what the epic promised, proof of it seen live, and the epic closed on that proof. item_brief gives
/// a `verify` item the proof brief's close (its own story row and the item), never a PR. `ev` is the evidence
/// store reconcile_epics made, where the session keeps a file it cites as proof (ar-9787).
pub fn epic_verify_task(
    _pass: &mut Pass,
    profile: &str,
    project: &str,
    id: &str,
    title: &str,
    ev: &str,
) -> Result<String, String> {
    let pf = match profile {
        "" => String::new(),
        p => format!(" --profile {p}"),
    };
    Ok([
        format!("Verify epic {id} on {project}: \"{title}\". Every leaf has landed, so it waits on proof of its outcome, and a PR only proves a leaf landed."),
        format!("Read what it promised: its row on the human sheet and its leaves, plans and PRs (notes{pf} projects --roadmap {project} --json). Then see that outcome work live and keep the evidence: a run id, a URL, a command and its output, and a file kept as proof (a screenshot, a saved feed) saved as {ev}/{id}-<what>-<date>-<time>.<ext>, its path named in the proof."),
        "Count started or unowned board rows with `fleet-dispatch row-state --dry-run --json`, never an ad hoc scan of item: lines: select `rows[]` on `.project` (and `.key`, `.state`), a row is unowned when `.live` is false. `counts[]` and `board_unowned_rows` cover the whole board. rc 1 above 0 still prints the JSON; rc 2 prints `unreadable:`, which is no count.".to_string(),
        format!("When it works, close the epic on that evidence: notes{pf} ptask {project} done {id} --proof \"<evidence>\". An open check(...): verify {id} row on the human sheet is this same check: close it with the same proof."),
        format!("When part of it does not work, send one follow-up per gap under the epic (notes{pf} ptask {project} --owner agent add --detail \"goal: <the outcome that gap must reach>\" --detail \"check: <a command or observable state that proves it>\" -- \"fix(<area>): <gap> #size/<s|m|l> #of/{id}\", which goes to the outbox for inbox-triage to file, or onto the board while inbox-triage is off). Every gap row carries both the goal: and the check: line: without them the board's ready check keeps the row in the Inbox and the epic stalls. Leave the epic open, and close this item with those gaps named as its proof: the rows filed, once they land, queue the epic's next verify."),
        "Only when no artifact can prove it (a look, a feel, a play only the human can judge) post one agent-ask naming what to try and what counts as yes, and once they answer yes close the epic with --proof \"human: <their words>\".".to_string(),
    ]
    .join("\n"))
}

/// The bash `reap_archive` (lib/reconcile.sh, deleted; settle.sh calls the op): `host` is the item's (empty: this machine); once settle_item has moved the item
/// out of running (into review, requeued, closed, or back on its row), the gone run's worktree is archived on its
/// host with `wt archive`, which keeps a landed, occupied or submodule-holding tree and removes one only after its
/// bundle verifies; the journal names the bundle. The note is left as settle_item wrote it: epics and the requeue
/// guards match its head. A dispatched session is named after its wt slot (`<repo>-agent-<n>`); any other name has
/// no tree, and a slot another open item now names (recycled) is that item's. A running item keeps the tree:
/// restore and ask-resume reopen the run in it. A review item's PR head is pushed and its lander works in `gh pr
/// checkout`, so its tree goes too, tried once per run: reap settles a review item every pass, and each try is an
/// ssh and a fetch (`<dispatch dir>/archived/<slug>@<session>@<started>`, pruned by reap_sweep). The mark is written
/// once wt has answered (archived, kept on purpose: landed, occupied, or no tree left) or another item holds the
/// slot; an ssh or state-read failure tries again next pass. Why: a dead run's tree sat held with no owner (razer
/// 2026-12-12: about 20 of 36 held dotfiles slots, ar-9532; hp-victus 13 of 66, dispatch-stall-after-thursday P2).
pub fn reap_archive(
    pass: &mut Pass,
    slug: &str,
    server: &str,
    sess: &str,
    host: &str,
    it: &Value,
) -> Result<i32, String> {
    if !Ere::new("-agent-[0-9]+$").is_match(sess) {
        return Ok(0);
    }
    let mut mark = String::new();
    match item_state(pass, slug, Some(it).filter(|v| !v.is_null()))?.as_str() {
        "running" => return Ok(0),
        "review" => {
            mark = review_mark(&sys::dir().display().to_string(), slug, sess, host, it);
            if Path::new(&mark).exists() {
                return Ok(0);
            }
        }
        _ => {}
    }
    let Ok(items) = active_items(pass) else {
        sys::logline(&format!(
            "reaped {sess}: queue item {slug}'s tree not archived: the queue did not read"
        ));
        return Ok(0);
    };
    let items = json::values(&items);
    let me = pass.fleet_host.clone();
    if let Some(holder) = slot_holder(&items, &me, slug, &format!("{server}:{sess}"), host) {
        archive_mark(&mark);
        sys::logline(&format!(
            "reaped {sess}: queue item {slug}'s tree not archived: queue item {holder} holds that slot now"
        ));
        return Ok(0);
    }
    let r = on_host(
        host,
        &["wt", "archive", sess],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if matches!(r.code, 0 | 1) {
        archive_mark(&mark);
    }
    sys::logline(&archive_said(slug, sess, host, &r));
    Ok(0)
}

/// The mark of a review run's archive try: `<dir>/archived/<slug, / as _>@[<host>:]<session>@<started, alnum>`.
fn review_mark(dir: &str, slug: &str, sess: &str, host: &str, it: &Value) -> String {
    let started: String = json::text_at(it, "started")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let at = match host {
        "" => String::new(),
        h => format!("{h}:"),
    };
    format!(
        "{dir}/archived/{}@{at}{sess}@{started}",
        slug.replace('/', "_")
    )
}

/// The journal line of a `wt archive` run: where it put the tree, else its exit and last line.
fn archive_said(slug: &str, sess: &str, host: &str, r: &crate::ask::sys::Ran) -> String {
    let on = match host {
        "" => String::new(),
        h => format!(" on {h}"),
    };
    let both = format!("{}\n{}", r.out, r.err);
    let to = both.split_whitespace().collect::<Vec<_>>();
    let bundle = to
        .windows(4)
        .find(|w| w[0] == "archived" && w[2] == "to")
        .map(|w| w[3]);
    match (r.code, bundle) {
        (0, Some(path)) => format!(
            "reaped {sess}: queue item {slug}'s tree archived{on} to {path}; wt revive puts it back"
        ),
        _ => {
            let last = sys::last_line(r);
            let last = if last.is_empty() {
                "no output".to_string()
            } else {
                last
            };
            format!(
                "reaped {sess}: queue item {slug}'s tree not archived{on} (wt archive rc {}): {last}",
                r.code
            )
        }
    }
}

/// The bash `archive_mark` (lib/reconcile.sh, deleted): record reap_archive's try for a review run (empty: not one). A failed write
/// is logged: without its mark, every pass tries that archive again.
fn archive_mark(mark: &str) {
    if mark.is_empty() {
        return;
    }
    let p = Path::new(mark);
    let wrote = p
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::File::create(p).map(drop));
    if wrote.is_err() {
        sys::logline(&format!(
            "reap: could not write the archive mark {mark}; the next pass tries that tree again"
        ));
    }
}
