//! The takeover step (ar-3741). A STALLED row (`takeover_row`) whose nudge is `--takeover-min`
//! old and which has been quiet that long has its window closed through wind-down.sh close, the one
//! closer close_sample's WINDOW path uses, once its work is safe: a clean tree, commits on a
//! remote, a branch off the trunk and a queue item of its own. fleet-dispatch reap then gives the
//! step to a fresh agent (own_parked_pr, takeover_branch); the shepherd starts nothing. Only a pane
//! at an empty idle prompt is closed, so a draft is left. A row it cannot hand over, a close that
//! fails, or a branch already taken over `--takeover-tries` times pages once per fact: since a
//! STALLED row no longer escalates, that page is the only one it gets until the session works again
//! (unpage). The tries are counted on the branch in `.takeover`, since a taker is a new session. A
//! fleet worker's row is read and closed on its machine over the one ssh path (pane_run), by its
//! own stowed wind-down.sh as close_sample does; a worker that does not answer (ssh's 255) is
//! neither closed nor paged, and the next check tries again.
//! A headless run (`gateway_run`: an opencode eval, stdin /dev/null) is never nudged, since nothing
//! reaches it, so it needs no nudge mark: quiet `--takeover-min` is enough, and it is closed with
//! no idle prompt, having none and no draft to lose. Its work is checked like any other's, so a
//! dirty tree pages the human (ar-9347).
//! A canary eval's row (its item's `canary` in the state doc) is closed with no branch, tree or
//! push check: it runs on a detached HEAD by design, and its diff is a throwaway the score puts
//! aside, not work to save. reap then settles its item by its asks, else failed. 6 of the 7 "no
//! branch of its own" pages from 11-20 to 12-07 were canaries, 7h of one trip (ar-5878).

use super::ledger::note;
use super::rows::{self, clean, gateway_run, Doc};
use super::say::pane_takes_keys;
use super::sys::{self, now};
use super::Ctx;
use fleet_base::json::Value;
use std::path::Path;

/// The worker did not answer over ssh: no verdict, the next check tries again.
struct Unreachable;

fn closes_of(ledger: &str, branch: &str) -> i64 {
    ledger
        .lines()
        .filter(|l| {
            let mut f = l.split('\t');
            f.next() == Some("close") && f.next() == Some(branch)
        })
        .count() as i64
}

/// Why no fresh agent can take the row over, `None` when one can.
fn blocker(ctx: &Ctx, row: &Row, ledger: &str) -> Result<Option<String>, Unreachable> {
    let why = |s: &str| Ok(Some(s.to_string()));
    if row.item == "-" {
        return why("no queue item owns it, so no agent would take it over");
    }
    if row.canary != "-" {
        return Ok(None);
    }
    if matches!(row.branch.as_str(), "-" | "main" | "master" | "HEAD") {
        return why("it holds no branch of its own");
    }
    if row.dirty == "x" {
        return why("its tree state could not be read");
    }
    if row.dirty != "0" {
        return why("its tree has uncommitted changes");
    }
    let host = row.host.as_str();
    let rc = sys::quiet(sys::pane_run(
        ctx,
        host,
        &["git", "-C", &row.cwd, "rev-parse", "-q", "--verify", "HEAD"],
    ));
    if host != "-" && rc == 255 {
        return Err(Unreachable);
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
        return Err(Unreachable);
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
    let gen = doc.doc.at("generated_epoch").as_f64();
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
            match (gen, r.at("idle_min").as_f64(), at) {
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
    canary: String,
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
                canary: field(r.at("item").at("canary"), "-"),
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
    let paged = ledger.lines().any(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        f.len() > 2 && f[0] == "page" && f[1] == row.sid && f[2] == row.fact
    });
    if paged || (row.host != "-" && !sys::hosts_ok(ctx)) {
        return false;
    }
    let why = match blocker(ctx, row, &ledger) {
        Err(Unreachable) => return false,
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
    if row.canary != "-" {
        let _ = sys::append(
            file,
            &format!("close\t{}\t{start}\t{}\n", row.canary, row.sid),
        );
        note(ctx, &format!("takeover: {target}: closed its window, quiet {idle}m {past}; canary {} has no work to save, reap settles it", row.canary));
    } else {
        let n = closes_of(ledger, &row.branch);
        let _ = sys::append(
            file,
            &format!("close\t{}\t{start}\t{}\n", row.branch, row.sid),
        );
        note(ctx, &format!("takeover: {target}: closed its window, quiet {idle}m {past}; item {} takes branch {} over (try {} of {})", row.item, row.branch, n + 1, ctx.takeover_tries));
    }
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
    let _ = sys::append(
        file,
        &format!("page\t{}\t{}\t{}\n", row.sid, row.fact, now()),
    );
    note(
        ctx,
        &format!("takeover-failed: {}: paged, {why}", row.target),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (
                r.idle,
                r.host.as_str(),
                r.dirty.as_str(),
                r.cwd.as_str(),
                r.canary.as_str()
            ),
            (70, "razer", "0", "-", "-")
        );
        assert_eq!(
            (r.fact.as_str(), r.item.as_str(), r.headless),
            ("-", "ar-1", false)
        );
    }
}
