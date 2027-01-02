//! Reap's closes on PR proof (plan P230, slice 1): an active plan item whose phases other work landed
//! (settle_landed), a queued item whose own PRs all merged (settle_queued_merged), and agent-queue's own
//! settle passes (reap_settle_after).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! settle-landed --fields F < active items   close each plan item whose phases are ticked as landed by merged PRs; what came of each row
//! queued-merged --jobs N --watch-wait S --fields F [--held WHY]   close each queued item whose own PRs all merged, or hand its one GitHub PR to a headless agent-land held by WHY; exit 3 when a close found a lock busy
//! settle-after                    agent-queue phases-resolve and settle-after, each one's lines to the journal
//!
//! The first two print what the closer did with each row as `closers::tell` does, and a stuck row goes
//! to stuck.rs reap_stuck.

use super::closers::{close_row, item_pr_state, pr_line, tell};
use super::headless::{left_to_dispatch, Held};
use super::key_text;
use super::op::{text_out, Ops};
use super::startload::{start_merged, Merged, BUSY};
use super::stats::REAP_BY;
use super::sys;
use super::trainee_gate::repo_path;
use agent_core::forge::remote::origin_repo;
use fleet_base::call::need;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub(crate) const OPS: &Ops = &[
    ("settle-landed", &["--fields"], 0, |c| {
        let fields = need(c, "--fields")?;
        // A list that does not read closes nothing and keeps every stamp, as the bash's failed jq did.
        if let Ok(items) = json::slurp(&c.stdin_text()?, "active items") {
            settle_landed(&items, fields);
        }
        Ok(0)
    }),
    (
        "queued-merged",
        &["--jobs", "--watch-wait", "--fields", "--held"],
        0,
        |c| {
            let jobs = need(c, "--jobs")?.parse::<usize>().unwrap_or(8).max(1);
            let (wait, fields) = (need(c, "--watch-wait")?, need(c, "--fields")?);
            // A merged PR has no lander to place on a worker, so the gate's why alone holds its headless landing.
            let held = Held {
                why: c.flag("--held").unwrap_or(""),
                remote: false,
            };
            let (busy, said) = queued_merged(jobs, wait, fields, &held);
            if let Some(s) = said {
                text_out(&s);
            }
            Ok(if busy { BUSY } else { 0 })
        },
    ),
    ("settle-after", &[], 0, |_| {
        settle_after();
        Ok(0)
    }),
];

/// settle_landed: an active plan item (any state, no job) whose every phase line (its `phases:`, read by
/// plan_phase_list) is ticked with the PRs that landed it, `- [x] ... (<owner>/<repo>#N)` as `agent-queue
/// plan-tick` writes or `(#N)` (the project's origin repo), each merged, is done ok with no ask: `pr:` and
/// `merged:` from those lines, `end_reason: landed_by_other` (unrated: a run it had did not do the work),
/// and its board row, started or not, closes on merge proof. How a tick is read: `tick_refs`.
/// A PR not merged or not read, or an item that records a PR of its own (settle_item, agent-land and,
/// queued, queued_merged settle that), closes nothing and is said once in the journal per verdict,
/// stamped in `landed-wait/<slug>`; an unread PR does not rewrite a stamp already there.
/// Why: "done by other work" was no way to close, so a session cancelled the item and the cancel guard
/// asked the human "drop the duplicate?", 7 of 11 asks on 2026-12-01 (ar-7266).
pub(super) fn settle_landed(items: &[Value], fields: &str) {
    let waits_dir = sys::dir().join("landed-wait");
    let mut lists: HashMap<String, Vec<Value>> = HashMap::new();
    let mut waits: HashSet<String> = HashSet::new();
    let map = sys::project_map();
    for it in items {
        let (plan, phases) = (key_text(it, "plan"), key_text(it, "phases"));
        if plan.is_empty() || phases.is_empty() || key_text(it, "mode") == "job" {
            continue;
        }
        let list = lists
            .entry(plan.clone())
            .or_insert_with(|| crate::plans::phase_list(&plan));
        let Some(refs) = landed_refs(list, &phases) else {
            continue;
        };
        let (slug, st) = (key_text(it, "slug"), key_text(it, "state"));
        match merged_refs(it, &refs, &map, fields) {
            Ok((prs, oids)) => landed(&slug, &st, &prs.join(" "), &oids.join(" ")),
            Err((why, soft)) => {
                let why = format!("queue item {slug}: its phases are ticked as landed by other work, but {why}, so it stays {st}");
                stamp_wait(&waits_dir.join(&slug), &why, soft);
                waits.insert(slug);
            }
        }
    }
    // A stamp whose item no longer waits goes, so it is said again should the item wait once more.
    for e in std::fs::read_dir(&waits_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        if !waits.contains(&*e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The ticked `refs` as full PR refs, each once, and their merge commits, read live; else why they do
/// not settle the item, and whether that is a PR that could not be read (soft). An item that records
/// a PR of its own is settled by that PR. A bare `#N` is the project's origin repo.
fn merged_refs(
    it: &Value,
    refs: &[String],
    map: &Value,
    fields: &str,
) -> Result<(Vec<String>, Vec<String>), (String, bool)> {
    let mut own: Vec<String> = ["pr", "open_pr"]
        .iter()
        .map(|k| key_text(it, k))
        .filter(|p| !p.is_empty())
        .collect();
    own.sort();
    own.dedup();
    if !own.is_empty() {
        let own = own.join(" ");
        return Err((
            format!("it records a PR of its own, {own}, which settles it"),
            false,
        ));
    }
    let project = key_text(it, "project");
    let (mut prs, mut oids): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for r in refs {
        let full = match r.starts_with('#') {
            true => match origin_repo(&repo_path(map, &project)) {
                repo if repo.is_empty() => {
                    let why = format!("no origin repo for project {project} to read {r} in");
                    return Err((why, false));
                }
                repo => format!("{repo}{r}"),
            },
            false => r.clone(),
        };
        if prs.iter().any(|p| p.eq_ignore_ascii_case(&full)) {
            continue;
        }
        let info = pr_line(&full, &project, fields, ".").unwrap_or_default();
        let mut w = info.split(' ');
        match (w.next().unwrap_or(""), w.next().unwrap_or("")) {
            ("", _) => return Err((format!("PR {full} could not be read"), true)),
            ("MERGED", oid) if !oid.is_empty() && oid != "-" => oids.push(oid.to_string()),
            (s, _) => return Err((format!("PR {full} {s}, not merged"), false)),
        }
        prs.push(full);
    }
    Ok((prs, oids))
}

/// Say `why` once in the journal, stamped in `f`: a new verdict rewrites the stamp, but an unread PR
/// (soft) does not rewrite one already there.
fn stamp_wait(f: &std::path::Path, why: &str, soft: bool) {
    let was = std::fs::read_to_string(f).unwrap_or_default();
    if was.trim_end_matches('\n') == why || soft && f.exists() {
        return;
    }
    let wrote = f
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(f, format!("{why}\n")));
    if wrote.is_ok() {
        sys::logline(why);
    }
}

/// Record `prs` and their merge commits on the item, close it done landed_by_other if it is still in
/// `st`, and close its row on merge proof. A close refused puts back the PRs it recorded, unless
/// another closer moved it done since.
fn landed(slug: &str, st: &str, prs: &str, oids: &str) {
    let set = ["set", slug, &format!("pr={prs}"), &format!("merged={oids}")];
    if sys::queue_quiet(sys::queue(&set).env("AQ_PR_PROVEN", "1")) != 0 {
        sys::logline(&format!(
            "queue item {slug}: landed by {prs}, but recording them failed"
        ));
        return;
    }
    let close = [
        "move",
        slug,
        "done",
        "--status",
        "ok",
        "--end",
        "landed_by_other",
        "--if",
        st,
    ];
    if sys::queue(&close).env("AGENT_QUEUE_BY", REAP_BY).run().rc != 0 {
        let cur = sys::show(slug).unwrap_or(Value::Null);
        if key_text(&cur, "state") != "done" && key_text(&cur, "pr") == prs {
            sys::queue_quiet(sys::queue(&["set", slug, "pr=", "merged="]));
        }
        return;
    }
    let _ = std::fs::remove_file(sys::dir().join("landed-wait").join(slug));
    sys::logline(&format!(
        "queue item {slug} done: its phases were landed by {prs} (end_reason landed_by_other)"
    ));
    text_out(&format!("closed queue item {slug} (landed by {prs})"));
    if let Some(done) = sys::show(slug) {
        tell(slug, &done, close_row(slug, &done, true));
    }
}

/// The PRs an item's phases were landed by, sorted and each once: every phase number in `phases`
/// is one line of `list`, ticked, its last `(...)` naming only `#N` or `owner/repo#N` refs. None when
/// a phase is open, ambiguous, or its tick names anything else (`no PR: ...`, a ref with words after).
fn landed_refs(list: &[Value], phases: &str) -> Option<Vec<String>> {
    let mut refs = vec![];
    for n in phases.split(' ').filter(|n| !n.is_empty()) {
        let lines: Vec<&Value> = list
            .iter()
            .filter(|p| super::shell_text(p.at("n")) == n)
            .collect();
        match lines[..] {
            [p] if p.str_at("state") == "done" => refs.extend(tick_refs(p.str_at("name"))?),
            _ => return None,
        }
    }
    refs.sort();
    refs.dedup();
    (!refs.is_empty()).then_some(refs)
}

/// The refs the closing `(...)` of a ticked phase's name lists, split at `,` or `;`. It counts when its
/// first element is a ref: an element that starts with words is a note, passed over, and a ref with
/// words after it is a caveat that settles nothing. `(#N, #M; not deployed)` reads #N and #M, while
/// `(#N reverted)`, `(#N, #M reverted)` and `(#N / #M)` are None. Why: 591 of about 6000 ticked lines
/// read that way, and a done phase item sat queued 8.5h (ar-4554).
fn tick_refs(name: &str) -> Option<Vec<String>> {
    let body = name.trim_end().strip_suffix(')')?;
    let inner = &body[body.rfind('(')? + 1..];
    if inner.contains(')') {
        return None;
    }
    let mut refs = vec![];
    for (i, piece) in inner.split([',', ';']).map(str::trim).enumerate() {
        match (i, pr_ref(piece)) {
            (0, None) => return None,
            (_, None) => {}
            (_, Some(None)) => return None,
            (_, Some(Some(r))) => refs.push(r),
        }
    }
    Some(refs)
}

/// `([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)?#[0-9]+` at the start of `s`: None when it is not there,
/// Some(None) when words follow it, else the ref.
fn pr_ref(s: &str) -> Option<Option<String>> {
    let hash = s.find('#')?;
    let repo = &s[..hash];
    let name = |w: &str| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if !repo.is_empty()
        && !repo
            .split_once('/')
            .is_some_and(|(o, r)| name(o) && name(r))
    {
        return None;
    }
    let rest = &s[hash + 1..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let end = hash + 1 + digits;
    Some(s[end..].trim().is_empty().then(|| s[..end].to_string()))
}

/// queued_merged's gate once it started a headless agent-land.
const ONE_START: &str = "held: one headless agent-land a queued-merged pass started already";

/// settle_queued_merged: a queued item (no job, no partial, no `merged:` yet) whose own PRs (`pr:` and `open_pr:`, each
/// `owner/repo#N`) all read MERGED closes as a start would close it (startload::start_merged: one GitHub PR goes to a
/// headless agent-land, which `held`, the pass's land_gate why, may hold), its PRs read `jobs` at once. All must read
/// MERGED: ar-10195-settings-fixture kept an old merged `pr:` beside an open `open_pr:`. Once a close finds a lock busy
/// the rest wait no more for it. Answers whether one did, and what its headless starts said. Why: the reap's session
/// reads list no queued item and its PR reads only review ones whose session is gone, so an item requeued onto its PR
/// and then held by a start gate never read the merge: ucp-4534 sat 6 days after unity-core-playground#3821 merged
/// (ar-10522). A review item whose landing left its PR in a merge queue, or held on a red base (left_to_dispatch), is
/// read too: the window that landed it may stay open for days, and nothing waits on it.
pub(super) fn queued_merged(
    jobs: usize,
    wait: &str,
    fields: &str,
    held: &Held,
) -> (bool, Option<String>) {
    let todo: Vec<(String, Value)> =
        sys::queue_items(&["list", "--json", "--state", "queued,held,review"])
            .unwrap_or_default()
            .into_iter()
            .filter(|it| key_text(it, "state") != "review" || left_to_dispatch(it))
            .filter_map(own_prs)
            .collect();
    let mut busy = false;
    // The gate's why was read once, before the pass: one headless start a pass, so the next reads the load that start
    // adds (LAND_STARTED) and a backlog of merged items never starts at once.
    let mut said: Vec<String> = vec![];
    let once = Held {
        why: ONE_START,
        remote: false,
    };
    for (slug, it, line) in merged_lines(&todo, jobs, fields) {
        let w = if busy { "0" } else { wait };
        let gate = if said.is_empty() { held } else { &once };
        match start_merged(&slug, &it, Some(&line), w, gate) {
            Merged::Busy => busy = true,
            Merged::Closed(done, did) => {
                tell(&slug, &done, did);
            }
            Merged::Landing(Some(s)) => said.push(s),
            Merged::Landing(None) | Merged::GoOn => {}
        }
    }
    (busy, (!said.is_empty()).then(|| said.join("\n")))
}

/// A queued item settle_queued_merged reads, its `pr:` the union of `pr:` and `open_pr:`.
fn own_prs(mut it: Value) -> Option<(String, Value)> {
    if key_text(&it, "mode") == "job"
        || key_text(&it, "partial") == "yes"
        || !key_text(&it, "merged").is_empty()
    {
        return None;
    }
    let mut prs: Vec<String> = ["pr", "open_pr"]
        .iter()
        .filter_map(|k| it.at(k).as_str().map(str::to_string))
        .flat_map(|v| {
            v.split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();
    prs.sort();
    prs.dedup();
    if prs.is_empty() || !prs.iter().all(|p| full_ref(p)) {
        return None;
    }
    it.put("pr", Value::Str(prs.join(" ")));
    Some((key_text(&it, "slug"), it))
}

/// `^[^/ ]+/[^/# ]+#[0-9]+$`.
fn full_ref(p: &str) -> bool {
    let Some((owner, rest)) = p.split_once('/') else {
        return false;
    };
    let Some((repo, n)) = rest.split_once('#') else {
        return false;
    };
    !owner.is_empty()
        && !owner.contains(' ')
        && !repo.is_empty()
        && !repo.contains(['/', ' '])
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// queued_pr_line, `jobs` at once: each item whose PR state line reads MERGED, with that line, in the
/// list's order.
fn merged_lines(
    todo: &[(String, Value)],
    jobs: usize,
    fields: &str,
) -> Vec<(String, Value, String)> {
    let next = Mutex::new(todo.iter().enumerate());
    let done = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(todo.len()) {
            s.spawn(|| loop {
                let todo = next.lock().expect("no holder of this lock panics").next();
                let Some((i, (slug, it))) = todo else {
                    break;
                };
                if let Ok(line) = item_pr_state(slug, it, fields) {
                    if line.starts_with("MERGED ") {
                        done.lock().expect("no holder of this lock panics").push((
                            i,
                            slug.clone(),
                            it.clone(),
                            line,
                        ));
                    }
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no holder of this lock panics");
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|(_, s, it, l)| (s, it, l)).collect()
}

/// reap_settle_after: the guard for queued items a failed close left waiting on it for good (ar-6144);
/// agent-queue move settles them as it closes, so this finds only a close from before that, or a settle
/// that did not finish. First phases-resolve moves each queued plan item's `after:` to its plan lines as
/// they read now (ar-7789), then settle-after. What each says goes to the journal, a failure as its last
/// line.
pub(super) fn settle_after() {
    for verb in ["phases-resolve", "settle-after"] {
        let r = sys::queue(&[verb, "--all"]).run_both();
        let said = r.out.trim_end_matches('\n');
        if r.rc != 0 {
            let last = said.rsplit('\n').next().unwrap_or("");
            sys::logline(&format!("reap: agent-queue {verb} --all failed: {last}"));
        }
        if !said.is_empty() {
            sys::logline(&format!("reap: {verb}: {}", said.replace('\n', "; ")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn phase(n: u64, state: &str, name: &str) -> Value {
        Value::obj(vec![
            ("state", Value::Str(state.into())),
            ("name", Value::Str(name.into())),
            ("n", json::number(&n.to_string()).unwrap()),
        ])
    }

    #[test]
    fn tick_refs_reads_the_closing_parens() {
        let r = |s: &str| tick_refs(s);
        assert_eq!(r("P1 do it (o/r#12)"), Some(vec!["o/r#12".into()]));
        assert_eq!(
            r("P1 do it (#12, o/r#3; #4 )  "),
            Some(vec!["#12".into(), "o/r#3".into(), "#4".into()])
        );
        assert_eq!(r("P1 do it (#12, see notes)"), Some(vec!["#12".into()]));
        assert_eq!(r("P1 do it (no PR: a data pass)"), None);
        assert_eq!(r("P1 do it (#12 and more)"), None);
        assert_eq!(r("P1 do it (#12abc)"), None);
        assert_eq!(r("P1 do it (a) b)"), None);
        assert_eq!(r("P1 do it"), None);
        assert_eq!(r("P1 do it ()"), None);
        assert_eq!(r("P1 do it (bad/repo/x#1)"), None);
    }

    #[test]
    fn landed_refs_needs_every_phase_ticked_once() {
        let list = vec![
            phase(1, "done", "a (o/r#2)"),
            phase(2, "done", "b (#1, o/r#2)"),
            phase(3, "open", "c"),
            phase(4, "done", "d (no PR: rows)"),
        ];
        assert_eq!(
            landed_refs(&list, "1 2"),
            Some(vec!["#1".into(), "o/r#2".into()])
        );
        assert_eq!(landed_refs(&list, "1 3"), None);
        assert_eq!(landed_refs(&list, "4"), None);
        assert_eq!(landed_refs(&list, "9"), None);
        assert_eq!(landed_refs(&list, " "), None);
        let twice = vec![phase(1, "done", "a (o/r#2)"), phase(1, "done", "b (o/r#3)")];
        assert_eq!(landed_refs(&twice, "1"), None);
    }

    #[test]
    fn own_prs_takes_the_union_of_full_refs() {
        let it = |kv: Vec<(&str, &str)>| {
            Value::obj(
                kv.into_iter()
                    .map(|(k, v)| (k, Value::Str(v.into())))
                    .collect(),
            )
        };
        let (_, got) = own_prs(it(vec![
            ("slug", "a"),
            ("pr", "o/r#2 o/r#1"),
            ("open_pr", "o/r#1"),
        ]))
        .unwrap();
        assert_eq!(got.str_at("pr"), "o/r#1 o/r#2");
        assert!(own_prs(it(vec![("slug", "a"), ("pr", "#2")])).is_none());
        assert!(own_prs(it(vec![("slug", "a")])).is_none());
        assert!(own_prs(it(vec![("slug", "a"), ("pr", "o/r#2"), ("partial", "yes")])).is_none());
        assert!(own_prs(it(vec![("slug", "a"), ("pr", "o/r#2"), ("merged", "abc")])).is_none());
        assert!(own_prs(it(vec![("slug", "a"), ("pr", "o/r#2"), ("mode", "job")])).is_none());
    }

    #[test]
    fn a_full_ref_is_an_owner_a_repo_and_a_number() {
        assert!(full_ref("o/r#12"));
        for bad in [
            "", "o", "o/r", "/r#1", "o/#1", "o/r#", "o/r#x", "o/r#1x", "a b/r#1", "o/r r#1",
            "o/a/r#1",
        ] {
            assert!(!full_ref(bad), "{bad}");
        }
    }

    #[test]
    fn a_phase_lands_by_its_ticked_prs_only_when_each_one_merged() {
        let none = json::parse("{}").unwrap();
        let refs = |it: &str, view: i32, line: &str, refs: &[&str]| {
            let s = Script::new();
            s.ok("agent-core forge dir", "")
                .on("agent-core forge view", view, "{}", "")
                .ok("agent-core pr-ci line", line);
            let refs: Vec<String> = refs.iter().map(|r| r.to_string()).collect();
            let got = merged_refs(&json::parse(it).unwrap(), &refs, &none, "state");
            (got, s.count("forge view"))
        };
        let item = r#"{"slug":"t","project":"p"}"#;
        // One PR under two spellings is read and counted once.
        let (got, reads) = refs(item, 0, "MERGED abc\n", &["o/r#1", "O/R#1", "o/r#2"]);
        let (prs, oids) = got.unwrap();
        assert_eq!(
            (prs.join(" "), oids.join(" ")),
            ("o/r#1 o/r#2".into(), "abc abc".into())
        );
        assert_eq!(reads, 2);
        // NEGATIVE CONTROL: open, merged with no commit, unread, and an item with a PR of its own. Only the
        // unread one is asked again.
        let (got, _) = refs(item, 0, "OPEN -\n", &["o/r#1"]);
        assert_eq!(
            got.unwrap_err(),
            ("PR o/r#1 OPEN, not merged".into(), false)
        );
        let (got, _) = refs(item, 0, "MERGED -\n", &["o/r#1"]);
        assert_eq!(
            got.unwrap_err(),
            ("PR o/r#1 MERGED, not merged".into(), false)
        );
        let (got, _) = refs(item, 1, "", &["o/r#1"]);
        assert_eq!(
            got.unwrap_err(),
            ("PR o/r#1 could not be read".into(), true)
        );
        for own in [r#"{"pr":"o/r#9"}"#, r#"{"open_pr":"o/r#9","pr":"o/r#9"}"#] {
            let (got, reads) = refs(own, 0, "MERGED abc\n", &["o/r#1"]);
            let (why, unread) = got.unwrap_err();
            assert_eq!(why, "it records a PR of its own, o/r#9, which settles it");
            assert_eq!((unread, reads), (false, 0));
        }
    }
}
