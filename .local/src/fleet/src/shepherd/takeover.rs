//! The takeover step (ar-3741). A STALLED row (`takeover_row`) whose nudge is `--takeover-min`
//! old and which has been quiet that long has its window closed through wind-down close, the one
//! closer close_sample's WINDOW path uses, once its work is safe: a clean tree, commits on a
//! remote, a branch off the trunk and a queue item of its own. fleet-dispatch reap then gives the
//! step to a fresh agent (own_parked_pr, takeover_branch); the shepherd starts nothing. Only a pane
//! at an empty idle prompt is closed, so a draft is left. A row it cannot hand over, a close that
//! fails, or a branch already taken over `--takeover-tries` times pages once per fact: since a
//! STALLED row no longer escalates, that page is the only one it gets until the session works again
//! (unpage). The tries are counted on the branch in `.takeover`, since a taker is a new session. A
//! fleet worker's row is read and closed on its machine over the one ssh path (pane_run), by its
//! own stowed wind-down as close_sample does; a worker that does not answer (ssh's 255) is
//! neither closed nor paged, and the next check tries again.
//! A headless run (`gateway_run`: an opencode eval, stdin /dev/null) is never nudged, since nothing
//! reaches it, so it needs no nudge mark: quiet `--takeover-min` is enough, and it is closed with
//! no idle prompt, having none and no draft to lose. Its work is checked like any other's, so a
//! dirty tree pages the human (ar-9347).
//! A nudged row whose only blocker is a dirty tree is read before it is paged (ar-13037): while its
//! pane's footer shows a turn or background shells it is left for the next check (up to `BUSY_WAIT`),
//! and once quiet its tracked edits are committed on its machine and pushed to its own branch, so the
//! takeover goes on. Untracked files, another branch checked out, a merge under way, or a failed
//! step pages, naming why.

use super::ledger::note;
use super::rows::{self, clean, gateway_run, Doc};
use super::say::pane_takes_keys;
use super::screen::busy_footer;
use super::sys::{self, now};
use super::Ctx;
use fleet_base::json::Value;
use std::path::Path;

/// No verdict this check: the worker did not answer over ssh, or the pane of a dirty tree still runs
/// a turn or background shells. The next check tries again.
struct Later;

const DIRTY: &str = "its tree has uncommitted changes";

fn closes_of(ledger: &str, branch: &str) -> i64 {
    ledger
        .lines()
        .filter(|l| {
            let mut f = l.split('\t');
            f.next() == Some("close") && f.next() == Some(branch)
        })
        .count() as i64
}

/// Why no fresh agent can take the row over, `None` when one can. A dirty tree on a nudged row's own
/// branch is committed and pushed first (`save_tree`).
fn blocker(ctx: &Ctx, row: &Row, srv: &str, ledger: &str) -> Result<Option<String>, Later> {
    let why = |s: &str| Ok(Some(s.to_string()));
    if row.item == "-" {
        return why("no queue item owns it, so no agent would take it over");
    }
    if matches!(row.branch.as_str(), "-" | "main" | "master" | "HEAD") {
        return why("it holds no branch of its own");
    }
    if row.dirty == "x" {
        return why("its tree state could not be read");
    }
    if row.dirty != "0" {
        if row.headless {
            return why(DIRTY);
        }
        if let Some(failed) = save_tree(ctx, row, srv)? {
            return Ok(Some(failed));
        }
    }
    let host = row.host.as_str();
    let rc = sys::quiet(sys::pane_run(
        ctx,
        host,
        &["git", "-C", &row.cwd, "rev-parse", "-q", "--verify", "HEAD"],
    ));
    if host != "-" && rc == 255 {
        return Err(Later);
    }
    if rc != 0 {
        return why("its checkout cannot be read");
    }
    let out = sys::run(sys::pane_run(
        ctx,
        host,
        &["git", "-C", &row.cwd, "branch", "-r", "--contains", "HEAD"],
    ));
    if host != "-" && out.rc == 255 {
        return Err(Later);
    }
    if !out.out.lines().any(|l| !l.is_empty()) {
        return why("its commits are not pushed");
    }
    let n = closes_of(ledger, &row.branch);
    if n >= ctx.takeover_tries {
        return Ok(Some(format!(
            "branch {} was taken over {n} times and stalled again",
            row.branch
        )));
    }
    Ok(None)
}

/// How long a dirty row's pane may show a turn or background shells before it pages anyway, in
/// multiples of `--takeover-min` quiet: a dev server or watcher left as a shell never ends.
const BUSY_WAIT: i64 = 3; // mechanism: a multiple of --takeover-min, the operator's knob for this wait

/// Each git call of the save is bounded: a repo's hooks (lint, fmt, secret scan) run inside the
/// shepherd's check. measured: this repo's pre-push refused in 19s and passed in under a minute
/// (2026-12-31, two runs); past this the call exits 124 and the row pages.
const SAVE_SECS: &str = "180";

/// Commit a quiet row's dirty tree on its machine and push it to its own branch (ar-13037), so a
/// taker finds the work on the remote. Err(Later) while its pane's footer shows a turn or
/// background shells (for up to `BUSY_WAIT` times `--takeover-min` quiet), or while its worker does
/// not answer; Some(why) when the save is refused or a step failed, which pages.
fn save_tree(ctx: &Ctx, row: &Row, srv: &str) -> Result<Option<String>, Later> {
    let host = row.host.as_str();
    let Some(screen) = sys::capture(ctx, host, srv, &row.pane) else {
        // capture gives no rc, so a worker's failed read may be ssh's: tried again next check.
        if host != "-" {
            return Err(Later);
        }
        return Ok(Some(format!("{DIRTY} and its pane could not be read")));
    };
    if busy_footer(&screen) {
        if row.idle < BUSY_WAIT * ctx.takeover_min {
            return Err(Later);
        }
        return Ok(Some(format!(
            "{DIRTY} and its pane has shown a turn or background shells for {}m",
            row.idle
        )));
    }
    match commit_and_push(ctx, row) {
        Ok(true) => note(
            ctx,
            &format!(
                "takeover: {}: committed its dirty tree and pushed it to {}",
                row.target, row.branch
            ),
        ),
        Ok(false) => {}
        Err(None) => return Err(Later),
        Err(Some(failed)) => return Ok(Some(failed)),
    }
    Ok(None)
}

/// In the row's checkout on its machine: refuse a checkout off `row.branch` or mid-merge,
/// cherry-pick or revert, and one with untracked files (unread, they may hold a secret or a dump);
/// else `git add -u`, a commit when anything is staged, and a push of HEAD to the row's branch,
/// never forced. Ok(true) when it committed; nothing staged means the document's count was older
/// than the tree, and the push still runs. Err(None) when the worker did not answer, Err(Some(why))
/// when the save was refused or a step failed.
fn commit_and_push(ctx: &Ctx, row: &Row) -> Result<bool, Option<String>> {
    let host = row.host.as_str();
    let git = |step: &str, args: &[&str], ok: &[i32]| {
        let mut argv = vec!["timeout", SAVE_SECS, "git", "-C", row.cwd.as_str()];
        argv.extend_from_slice(args);
        match sys::run(sys::pane_run(ctx, host, &argv)) {
            o if o.rc == 255 && host != "-" => Err(None),
            o if ok.contains(&o.rc) => Ok(o),
            o => Err(Some(format!(
                "{DIRTY} and {step} them failed (exit {})",
                o.rc
            ))),
        }
    };
    let on = git(
        "reading",
        &["symbolic-ref", "--short", "-q", "HEAD"],
        &[0, 1],
    )?;
    let on = on.out.trim();
    if on != row.branch {
        let on = if on.is_empty() { "a detached HEAD" } else { on };
        return Err(Some(format!(
            "{DIRTY} and its checkout is on {on}, not branch {}",
            row.branch
        )));
    }
    for op in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        if git("reading", &["rev-parse", "-q", "--verify", op], &[0, 1])?.rc == 0 {
            return Err(Some(format!("{DIRTY} and its checkout is mid-{op}")));
        }
    }
    let others = git(
        "reading",
        &["ls-files", "--others", "--exclude-standard"],
        &[0],
    )?;
    if others.out.lines().any(|l| !l.is_empty()) {
        return Err(Some(format!(
            "{DIRTY}, among them untracked files the shepherd does not push unread"
        )));
    }
    git("staging", &["add", "-u"], &[0])?;
    let staged = git("staging", &["diff", "--cached", "--quiet"], &[0, 1])?.rc == 1;
    if staged {
        let msg = format!(
            "wip(takeover): the uncommitted tree of session {}, saved for item {}",
            row.sid, row.item
        );
        git("committing", &["commit", "-q", "-m", &msg], &[0])?;
    }
    let refspec = format!("HEAD:refs/heads/{}", row.branch);
    git("pushing", &["push", "-q", "origin", &refspec], &[0])?;
    Ok(staged)
}

/// Drop each page line whose session worked again since its page (ar-8341): the state document
/// shows it on another fact, or active after the page (generated_epoch minus idle_min later than
/// the line's epoch). Without it a session back on the same STALLED fact was never paged again, and
/// its takeover_paged kept freeing its pace slot (ar-8000). A session the document does not show, a
/// blind row, a row with no idle_min, and a line with no epoch (written before ar-8341) are kept:
/// no fact read is no move.
fn unpage(ctx: &Ctx, file: &Path) {
    let Ok(ledger) = std::fs::read_to_string(file) else {
        return;
    };
    if !ledger.lines().any(|l| l.starts_with("page")) {
        return;
    }
    let Some(doc) = Doc::read(&ctx.state) else {
        eprintln!(
            "fleet-shepherd: takeover_unpage could not read {} or {}: no page line expires this check",
            ctx.state.display(),
            file.display()
        );
        return;
    };
    let keep = unpaged(&doc, &ledger);
    if keep == ledger.trim_end_matches('\n') {
        return;
    }
    let body = if keep.is_empty() { keep } else { keep + "\n" };
    if sys::replace(file, &body).is_err() {
        eprintln!(
            "fleet-shepherd: takeover_unpage could not rewrite {}",
            file.display()
        );
    }
}

/// The ledger's lines less the page lines whose session worked again, joined by newlines.
fn unpaged(doc: &Doc, ledger: &str) -> String {
    let generated = doc.doc.at("generated_epoch").as_f64();
    let mut rows: Vec<(&str, &Value)> = Vec::new();
    for r in doc.sessions() {
        if let Some(sid) = r.at("session_id").as_str() {
            if !r.at("blind").truthy() {
                rows.retain(|(s, _)| *s != sid);
                rows.push((sid, r));
            }
        }
    }
    ledger
        .split('\n')
        .filter(|l| !l.is_empty())
        .filter(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let sid = f.get(1).copied().unwrap_or("");
            let Some((_, r)) = rows
                .iter()
                .find(|(s, _)| *s == sid)
                .filter(|_| f[0] == "page")
            else {
                return true;
            };
            if rows::fact(r) != f.get(2).copied().unwrap_or("") {
                return false;
            }
            let at = f
                .get(3)
                .filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()));
            match (generated, r.at("idle_min").as_f64(), at) {
                (Some(g), Some(idle), Some(at)) => {
                    g - idle * 60.0 <= at.parse::<f64>().unwrap_or(f64::MAX)
                }
                _ => true,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

struct Row {
    sid: String,
    target: String,
    pane: String,
    fact: String,
    idle: i64,
    branch: String,
    cwd: String,
    dirty: String,
    item: String,
    headless: bool,
    host: String,
}

/// A field as the row's TSV wrote it: its text, `-` when empty, tabs and newlines as spaces.
fn field(v: &Value, alt: &str) -> String {
    let t = match v {
        Value::Null | Value::Bool(false) => alt.to_string(),
        v => rows::tostring(v),
    };
    if t.is_empty() {
        "-".into()
    } else {
        rows::tsv(&t.replace(['\t', '\n'], " "))
    }
}

fn takeover_rows(doc: &Doc) -> Vec<Row> {
    doc.sessions()
        .iter()
        .filter(|r| doc.takeover_row(r))
        .filter_map(|r| {
            let target = clean(r.at("target"))?.to_string();
            Some(Row {
                sid: clean(r.at("session_id"))?.to_string(),
                pane: clean(r.at("pane"))?.to_string(),
                fact: rows::fact(r),
                idle: rows::idle(r),
                branch: field(r.at("branch"), "-"),
                cwd: field(r.at("cwd"), "-"),
                dirty: field(r.at("dirty"), "x"),
                item: field(r.at("item").at("slug"), "-"),
                headless: gateway_run(r),
                host: sys::pane_host(&target).to_string(),
                target,
            })
        })
        .collect()
}

pub fn takeover_sample(ctx: &Ctx) -> i32 {
    let file = ctx.ledger.join(".takeover");
    let start = now();
    if !sys::touch(&file) {
        return 0;
    }
    unpage(ctx, &file);
    let Some(doc) = Doc::read(&ctx.state) else {
        return 0;
    };
    let mut acted = false;
    for row in takeover_rows(&doc) {
        acted |= takeover_one(ctx, &file, &row, start);
    }
    if acted {
        sys::state_refresh(ctx, now() + 1);
    }
    0
}

/// How the row is past its nudge: a headless run with none, else a nudge `--takeover-min` old;
/// None while it is not.
fn past_nudge(ctx: &Ctx, row: &Row, start: i64) -> Option<&'static str> {
    if row.headless {
        return Some("as a headless run no nudge reaches");
    }
    let mark = sys::slurp(&ctx.ledger.join(&row.sid));
    let when = mark
        .lines()
        .find_map(|l| l.strip_prefix("at: "))
        .and_then(fleet_base::clock::iso_epoch)?;
    (start - when >= ctx.takeover_min * 60).then_some("past its nudge")
}

/// Whether the takeover ledger holds a page on this session's fact.
fn paged(ledger: &str, sid: &str, fact: &str) -> bool {
    ledger.lines().any(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        f.len() > 2 && f[0] == "page" && f[1] == sid && f[2] == fact
    })
}

/// One STALLED row: closed for a taker, or paged once when none can take it. True when closed.
fn takeover_one(ctx: &Ctx, file: &Path, row: &Row, start: i64) -> bool {
    if row.sid.contains('/') || row.sid == "." || row.sid == ".." {
        return false;
    }
    let srv = sys::pane_server(&row.target);
    if srv.is_empty() || !row.pane.starts_with('%') {
        return false;
    }
    let Some(past) = past_nudge(ctx, row, start) else {
        return false;
    };
    if row.idle < ctx.takeover_min {
        return false;
    }
    let ledger = sys::slurp(file);
    if paged(&ledger, &row.sid, &row.fact) || (row.host != "-" && !sys::hosts_ok(ctx)) {
        return false;
    }
    let why = match blocker(ctx, row, srv, &ledger) {
        Err(Later) => return false,
        Ok(Some(why)) => why,
        Ok(None) => match hand_over(ctx, file, row, srv, past, start, &ledger) {
            Ok(closed) => return closed,
            Err(why) => why,
        },
    };
    takeover_page(ctx, file, row, past, &why);
    false
}

/// Close the row's window for a fresh agent and count the try on its branch. Ok(false) when its
/// pane takes no keys or its worker did not answer; Err with why when the close failed.
fn hand_over(
    ctx: &Ctx,
    file: &Path,
    row: &Row,
    srv: &str,
    past: &str,
    start: i64,
    ledger: &str,
) -> Result<bool, String> {
    let host = row.host.as_str();
    if !row.headless && !pane_takes_keys(ctx, host, srv, &row.pane) {
        return Ok(false);
    }
    let rc = sys::quiet(sys::wind_down_close(ctx, host, srv, &row.pane, &row.sid));
    if host != "-" && rc == 255 {
        return Ok(false);
    }
    if rc != 0 {
        return Err(format!("closing its window failed (exit {rc})"));
    }
    let (target, idle) = (&row.target, row.idle);
    let n = closes_of(ledger, &row.branch);
    sys::report_write(
        file,
        sys::append(
            file,
            format!("close\t{}\t{start}\t{}\n", row.branch, row.sid),
        ),
    );
    note(ctx, &format!("takeover: {target}: closed its window, quiet {idle}m {past}; item {} takes branch {} over (try {} of {})", row.item, row.branch, n + 1, ctx.takeover_tries));
    Ok(true)
}

/// Page once per fact that no fresh agent can take the row over. A page agent-notify refused is
/// not recorded, so the next check tries it again.
fn takeover_page(ctx: &Ctx, file: &Path, row: &Row, past: &str, why: &str) {
    let taken = sys::page(&[
        "-p",
        "high",
        "-k",
        "decision",
        "-t",
        &format!("{}: stalled and not taken over", row.target),
        "-r",
        &format!("tmux:{}", row.target),
        &format!(
            "{} has sat STALLED {}m {past} and no fresh agent can take it over: {why}. Finish or close it by hand.",
            row.target, row.idle
        ),
    ]);
    if !taken {
        return;
    }
    sys::report_write(
        file,
        sys::append(
            file,
            format!("page\t{}\t{}\t{}\n", row.sid, row.fact, now()),
        ),
    );
    note(
        ctx,
        &format!("takeover-failed: {}: paged, {why}", row.target),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use agent_core::git_fixture::git;
    use fleet_base::test_util::Scratch;
    use std::path::PathBuf;

    fn doc(sessions: &str) -> Doc {
        Doc {
            doc: fleet_base::json::parse(&format!(
                r#"{{"generated_epoch":1000,"sessions":[{sessions}]}}"#
            ))
            .unwrap(),
            fin: vec![],
        }
    }

    #[test]
    fn unpage_drops_a_page_whose_session_moved_on() {
        let d = doc(
            r#"{"session_id":"a","fact":"f1","idle_min":5},{"session_id":"b","fact":"f2","idle_min":1},{"session_id":"c","fact":"other","idle_min":0},{"session_id":"z","blind":true,"fact":"q"}"#,
        );
        let ledger = "close\tbr\t1\ta\npage\ta\tf1\t600\npage\tb\tf2\t500\npage\tc\tf3\t1\npage\tz\tzz\t1\npage\tgone\tf\t1\npage\ta\tf1\n";
        // a: same fact, active at 1000-300=700 > 600: dropped. b: active at 940 > 500: dropped.
        // c: on another fact: dropped. z: blind, kept. gone: not shown, kept. a with no epoch: kept.
        assert_eq!(
            unpaged(&d, ledger),
            "close\tbr\t1\ta\npage\tz\tzz\t1\npage\tgone\tf\t1\npage\ta\tf1"
        );
        let quiet = doc(r#"{"session_id":"a","fact":"f1","idle_min":10}"#);
        assert_eq!(
            unpaged(&quiet, "page\ta\tf1\t600"),
            "page\ta\tf1\t600",
            "quiet since its page: kept"
        );
    }

    /// A checkout on branch agent-9-x pushed to a bare `remote.git`, with one tracked file edited,
    /// and the takeover Row for it on this machine.
    fn dirty_checkout(s: &Scratch) -> (Row, PathBuf) {
        let (remote, wt) = (s.0.join("remote.git"), s.0.join("wt"));
        git(&s.0, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        git(&s.0, &["init", "-q", "-b", "agent-9-x", "wt"]);
        // commit_and_push runs plain git, so the checkout carries what git_fixture passes per call.
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            git(&wt, &["config", k, v]);
        }
        std::fs::write(wt.join("f.txt"), "one\n").unwrap();
        git(&wt, &["add", "f.txt"]);
        git(&wt, &["commit", "-q", "-m", "one"]);
        git(&wt, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&wt, &["push", "-q", "origin", "agent-9-x"]);
        std::fs::write(wt.join("f.txt"), "work\n").unwrap();
        let row = Row {
            sid: "s1".into(),
            target: "lab/1:1".into(),
            pane: "%1".into(),
            fact: "STALLED f".into(),
            idle: 400,
            branch: "agent-9-x".into(),
            cwd: wt.to_str().unwrap().into(),
            dirty: "1".into(),
            item: "it-1".into(),
            headless: false,
            host: "-".into(),
        };
        (row, remote)
    }

    fn scratch_ctx(name: &str) -> (Scratch, Ctx) {
        let s = Scratch::new(name);
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        (s, c)
    }

    #[test]
    fn a_quiet_dirty_tree_is_committed_and_pushed_to_its_own_branch() {
        let (s, c) = scratch_ctx("shep-takeover-save");
        let (row, remote) = dirty_checkout(&s);
        assert_eq!(commit_and_push(&c, &row), Ok(true));
        assert_eq!(
            git(&remote, &["log", "-1", "--format=%s", "agent-9-x"]),
            "wip(takeover): the uncommitted tree of session s1, saved for item it-1"
        );
        assert_eq!(git(&remote, &["show", "agent-9-x:f.txt"]), "work");
        assert_eq!(git(&row.cwd, &["status", "--porcelain"]), "");
        // The pushed head is what the blocker's next read finds on a remote.
        assert!(!git(&row.cwd, &["branch", "-r", "--contains", "HEAD"]).is_empty());
        // A count older than the tree: nothing staged, no second commit, the push still runs.
        assert_eq!(commit_and_push(&c, &row), Ok(false));
        assert_eq!(git(&remote, &["rev-list", "--count", "agent-9-x"]), "2");
    }

    #[test]
    fn a_save_is_refused_for_untracked_files_another_branch_or_a_merge_under_way() {
        let (s, c) = scratch_ctx("shep-takeover-refuse");
        let (row, remote) = dirty_checkout(&s);
        let refused = |r: &Row| commit_and_push(&c, r).unwrap_err().unwrap();
        std::fs::write(Path::new(&row.cwd).join("creds.json"), "{}").unwrap();
        assert!(refused(&row).ends_with("untracked files the shepherd does not push unread"));
        std::fs::remove_file(Path::new(&row.cwd).join("creds.json")).unwrap();
        let s2 = Scratch::new("shep-takeover-other");
        let other = Row {
            branch: "agent-9-y".into(),
            ..dirty_checkout(&s2).0
        };
        assert!(refused(&other).ends_with("its checkout is on agent-9-x, not branch agent-9-y"));
        let head = git(&row.cwd, &["rev-parse", "HEAD"]);
        std::fs::write(Path::new(&row.cwd).join(".git/MERGE_HEAD"), head + "\n").unwrap();
        assert!(refused(&row).ends_with("its checkout is mid-MERGE_HEAD"));
        assert_eq!(
            git(&remote, &["rev-list", "--count", "agent-9-x"]),
            "1",
            "nothing pushed"
        );
    }

    #[test]
    fn a_failed_push_pages_naming_the_step() {
        let (s, c) = scratch_ctx("shep-takeover-fail");
        let (row, remote) = dirty_checkout(&s);
        std::fs::remove_dir_all(&remote).unwrap();
        let why = commit_and_push(&c, &row).unwrap_err().unwrap();
        assert!(
            why.starts_with("its tree has uncommitted changes and pushing them failed (exit "),
            "{why}"
        );
    }

    #[test]
    fn closes_count_only_close_lines_of_that_branch() {
        let l = "close\tb1\t1\ts\nclose\tb2\t1\ts\npage\tb1\tf\t1\nclose\tb1\t2\tt\n";
        assert_eq!(closes_of(l, "b1"), 2);
        assert_eq!(closes_of(l, "b3"), 0);
    }

    #[test]
    fn takeover_rows_write_their_fields_as_the_ledger_reads_them() {
        let d = doc(
            r#"{"session_id":"s","target":"razer@agents/d:1","pane":"%3","bucket":"STALLED","nudged":true,"idle_min":70.6,"branch":"agent-1","dirty":0,"item":{"slug":"ar-1"}},{"session_id":"t","target":"hub/d:2","pane":"%4","bucket":"STALLED"}"#,
        );
        let r = takeover_rows(&d);
        assert_eq!(r.len(), 1, "the un-nudged row is not one");
        let r = &r[0];
        assert_eq!(
            (r.idle, r.host.as_str(), r.dirty.as_str(), r.cwd.as_str()),
            (70, "razer", "0", "-")
        );
        assert_eq!(
            (r.fact.as_str(), r.item.as_str(), r.headless),
            ("-", "ar-1", false)
        );
    }

    fn local(item: &str, branch: &str, dirty: &str) -> Row {
        Row {
            sid: "s1".into(),
            target: "lab/1:1".into(),
            pane: "%1".into(),
            fact: "f".into(),
            idle: 400,
            branch: branch.into(),
            cwd: "/nonexistent".into(),
            dirty: dirty.into(),
            item: item.into(),
            headless: true,
            host: "-".into(),
        }
    }

    fn held(c: &Ctx, row: &Row, ledger: &str) -> Option<String> {
        match blocker(c, row, "lab", ledger) {
            Ok(why) => why,
            Err(Later) => panic!("no verdict for a local row"),
        }
    }

    #[test]
    fn a_row_with_work_a_taker_could_not_see_is_held() {
        let (_s, c) = scratch_ctx("shep-takeover-blocker");
        let why = |item: &str, branch: &str, dirty: &str| {
            held(&c, &local(item, branch, dirty), "").unwrap_or_default()
        };
        assert!(why("-", "b", "0").starts_with("no queue item owns it"));
        for b in ["-", "main", "master", "HEAD"] {
            assert_eq!(why("i", b, "0"), "it holds no branch of its own", "{b}");
        }
        assert_eq!(why("i", "b", "x"), "its tree state could not be read");
        assert_eq!(why("i", "b", "2"), DIRTY, "a headless run is never saved");
        assert_eq!(why("i", "b", "0"), "its checkout cannot be read");
    }

    #[test]
    fn pushed_work_is_handed_over_until_its_branch_runs_out_of_tries() {
        let (s, c) = scratch_ctx("shep-takeover-tries");
        let (mut row, _) = dirty_checkout(&s);
        row.dirty = "0".into();
        let once = "close\tagent-9-x\t1\ta\n";
        assert_eq!(held(&c, &row, once), None);
        assert_eq!(
            held(&c, &row, &once.repeat(2)).as_deref(),
            Some("branch agent-9-x was taken over 2 times and stalled again")
        );
        git(&row.cwd, &["commit", "-q", "-am", "two"]);
        assert_eq!(
            held(&c, &row, "").as_deref(),
            Some("its commits are not pushed")
        );
    }

    #[test]
    fn a_nudge_gets_its_whole_wait_and_a_headless_run_needs_none() {
        let (_s, c) = scratch_ctx("shep-takeover-nudge");
        let start = 1_800_000_000;
        let mut row = local("i", "b", "0");
        assert_eq!(
            past_nudge(&c, &row, start),
            Some("as a headless run no nudge reaches")
        );
        row.headless = false;
        assert_eq!(past_nudge(&c, &row, start), None, "never nudged");
        let nudged = |ago: i64| {
            let at = fleet_base::clock::utc_z(start - ago);
            std::fs::write(c.ledger.join("s1"), format!("fact: f\nat: {at}\n")).unwrap();
            past_nudge(&c, &row, start)
        };
        assert_eq!(nudged(60 * 60 - 1), None);
        assert_eq!(nudged(60 * 60), Some("past its nudge"));
    }

    #[test]
    fn a_row_still_moving_or_already_paged_is_left() {
        let (_s, c) = scratch_ctx("shep-takeover-left");
        let file = c.ledger.join(".takeover");
        std::fs::write(&file, "page\ts1\tf\t1\n").unwrap();
        let left = |r: &Row| {
            assert!(!takeover_one(&c, &file, r, now()));
            assert_eq!(sys::slurp(&file), "page\ts1\tf\t1\n", "nothing recorded");
        };
        left(&local("-", "b", "0"));
        left(&Row {
            idle: 59,
            fact: "new".into(),
            ..local("-", "b", "0")
        });
        left(&Row {
            sid: "a/b".into(),
            ..local("-", "b", "0")
        });
        left(&Row {
            pane: "1".into(),
            fact: "new".into(),
            ..local("-", "b", "0")
        });
    }

    #[test]
    fn a_field_is_its_text_on_one_line_and_a_dash_when_empty() {
        let f = |json: &str, alt: &str| field(&fleet_base::json::parse(json).unwrap(), alt);
        assert_eq!(f("null", "x"), "x");
        assert_eq!(f("false", "x"), "x");
        assert_eq!(f("\"\"", "x"), "-");
        assert_eq!(f("3", "x"), "3");
        assert_eq!(f(r#""a\tb\nc""#, "x"), "a b c");
    }

    #[test]
    fn a_page_is_sent_once_for_a_session_and_its_fact() {
        let ledger = "close\ta\tf1\npage\ta\tf2\t2026-12-01T10:00:00Z\npage\tb\n";
        assert!(paged(ledger, "a", "f2"));
        assert!(!paged(ledger, "a", "f1"), "a close is no page");
        assert!(!paged(ledger, "b", "f2"));
        assert!(!paged(ledger, "a", "f3"), "a new fact is paged again");
    }
}
