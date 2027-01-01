//! feed-pulled: one chain-shaped line in `$SYNC_DIR/pulled.jsonl` for each queue item a pull brought into a new
//! state (added, or moved to another state dir), and one per intake-ledger line a pull brought in, so a reader on
//! any machine (coord-watch) sees what peers did. The chain record is each machine's own and only the lease
//! holder imports workers' lines, so a coordinator elsewhere slept five hours through a close made on razer-laptop
//! (2026-12-03, hc-1467, ar-7518). SYNC_BASE is the pre-pull HEAD, so a line is only what came in; its ts is the
//! pull's, in the record's local form, so a reader's cursor compares it with this machine's clock only.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use super::Ctx;
use fleet_base::ere::Ere;
use fleet_base::json::Value;

/// Lines kept: about two days of moves and ledger lines (1000-1400 moves, 600 triage and 3400 dispatch-step ledger
/// lines a day, 2026-12-17); trimmed once the feed is twice this.
const KEEP: usize = 10000; // mechanism: the feed file's own trim size, sized to the move rate above, no operator choice

/// The verbs this module answers, `None` for any other.
pub fn run(ctx: &Ctx, verb: &str, _args: &[&str]) -> Option<i32> {
    if verb != "feed-pulled" {
        return None;
    }
    if let (true, Some(base)) = (ctx.name == "agent", crate::env_set("SYNC_BASE")) {
        // This machine's chain record, which the lease holder's import fills with its workers' lines.
        let record = crate::env_set("PULLED_RECORD").unwrap_or_else(|| {
            format!(
                "{}/.local/state/notes/ingest.jsonl",
                fleet_base::var("HOME")
            )
        });
        let head = ctx.text(&["rev-parse", "HEAD"], None);
        if let Some(head) = head.filter(|h| *h != base) {
            let ts = stamp();
            let mut out = moves(ctx, &base, &head, &ts);
            out.extend(ledger(ctx, &base, &head, Path::new(&record), &ts));
            append(&ctx.sync_dir.join("pulled.jsonl"), &out);
        }
    }
    Some(0)
}

/// The pull's stamp, `2026-12-30T08:00:00.123456000-08:00`: microseconds, so two pulls in one second still
/// order after a reader's cursor.
fn stamp() -> String {
    let n = fleet_base::clock::nanos();
    let is = fleet_base::clock::local_is((n / 1_000_000_000) as i64);
    let (at, zone) = is.split_at(19.min(is.len()));
    format!("{at}.{:06}000{zone}", (n / 1000) % 1_000_000)
}

/// git's args: the fixed words, then the revs and paths.
pub(super) fn args<'a>(words: &'a str, rest: &[&'a str]) -> Vec<&'a str> {
    words.split(' ').chain(rest.iter().copied()).collect()
}

/// One line per queue item the pull added or moved. No rename detection: a close rewrites a short item past git's
/// 50% similarity, so a delete and an add of one file name are the move.
fn moves(ctx: &Ctx, base: &str, head: &str, ts: &str) -> Vec<String> {
    let diff = "diff --name-status --no-renames --diff-filter=AD";
    let changes = ctx.text(&args(diff, &[base, head, "--", "queue/"]), None);
    let changes = changes.unwrap_or_default();
    let rows = changes.split('\n').filter_map(|l| l.split_once('\t'));
    let (gone, added): (Vec<_>, Vec<_>) = rows.partition(|r| r.0 == "D");
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let gone: HashMap<_, _> = gone.into_iter().map(|r| (name(r.1), r.1)).collect();
    let range = format!("{base}..{head}");
    let mut out = Vec::new();
    for (_, path) in added.into_iter().filter(|r| r.0 == "A") {
        let Some(to) = path_state(path) else { continue };
        let from = gone.get(&name(path)).and_then(|g| path_state(g));
        let from = from.unwrap_or("");
        // A claim is noise in the chain record (item-claimed), so it is here too.
        let act = match (from, to) {
            _ if from == to => continue,
            ("", _) => "item-added",
            ("queued", "running") => "item-claimed",
            _ => "item-moved",
        };
        let hdr = ctx.text(&["show", &format!("{head}:{path}")], None);
        let Some(hdr) = hdr else { continue };
        let log = args("log -1 --no-merges --format=%s", &[&range, "--", path]);
        let subject = ctx.text(&log, None).unwrap_or_default();
        let host = subject.split(' ').next().unwrap_or("");
        out.extend(move_line(&hdr, ts, act, from, to, host));
    }
    out
}

/// The feed line of one move from the item's text, its header ahead of the first `---` line; none for a header
/// with no slug. A key set twice reads its last value, and an empty value is left out.
fn move_line(item: &str, ts: &str, act: &str, from: &str, to: &str, host: &str) -> Option<String> {
    let key = Ere::new("^([a-z_-]+): ?(.*)$");
    let hdr = item.split("\n---\n").next().unwrap_or("");
    let lines = hdr.split('\n').filter(|l| key.is_match(l));
    let h: HashMap<_, _> = lines.map(|l| (key.group(l, 1), key.group(l, 2))).collect();
    let g = |k: &str| h.get(k).map_or("", String::as_str);
    let status = Some(g("status")).filter(|s| !s.is_empty());
    let status = status.map(|s| format!(" ({s})")).unwrap_or_default();
    let by = Some(host)
        .filter(|h| !h.is_empty())
        .map(|h| format!(" from {h}"));
    let was = Some(from).filter(|f| !f.is_empty()).unwrap_or("new");
    let why = format!(
        "{was} -> {to}{status}, pulled by store-sync{}",
        by.unwrap_or_default()
    );
    let id = g("row").rsplit_once(':').map_or(g("row"), |(_, r)| r);
    let keys = [
        "ts", "action", "from", "to", "text", "id", "why", "by", "stage", "item", "pr",
    ];
    let (project, title, slug, pr) = (g("project"), g("title"), g("slug"), g("pr"));
    let values = [
        ts,
        act,
        project,
        to,
        title,
        id,
        why.as_str(),
        "store-sync",
        "queue",
        slug,
        pr,
    ];
    let kept = keys.into_iter().zip(values).filter(|(_, v)| !v.is_empty());
    let line = Value::obj(kept.map(|(k, v)| (k, Value::Str(v.into()))).collect());
    (!slug.is_empty()).then(|| line.to_json())
}

/// One line per intake-ledger line the pull appended (notes-cli intake_ledger.rs, `intake/<host>/<day>.jsonl`
/// and the segments in `intake/<host>/<day>.d/`):
/// a peer's triage verdict or dispatch step reaches only that host's chain record (ar-10172, ar-10400, ar-10587).
/// A peer's line arrives after its own stamp, so it takes the pull's ts, its stamp and host going in why.
fn ledger(ctx: &Ctx, base: &str, head: &str, record: &Path, ts: &str) -> Vec<String> {
    let day = Ere::new("^intake/[^/]+/[0-9]{4}-[0-9]{2}-[0-9]{2}(\\.jsonl|\\.d/[^/]+\\.jsonl)$");
    let diff = "diff --no-color --no-ext-diff --no-renames --no-prefix -U0";
    let diff = ctx.run(&args(diff, &[base, head, "--", "intake/"]), None);
    let diff = String::from_utf8_lossy(&diff.unwrap_or_default()).into_owned();
    let (mut host, mut pairs, mut gone) = ("", Vec::new(), HashMap::<&str, usize>::new());
    for l in diff.split('\n') {
        if let Some(p) = l.strip_prefix("+++ ") {
            // awk's `split($2, p, "/")`: the second field's second part.
            let word = p.split_whitespace().next().filter(|_| day.is_match(p));
            host = word.and_then(|w| w.split('/').nth(1)).unwrap_or("");
        } else if !host.is_empty() && l.starts_with("+{") {
            pairs.push((host, &l[1..]));
        } else if l.starts_with("-{") {
            *gone.entry(&l[1..]).or_default() += 1;
        }
    }
    // A segment the peer sealed holds lines its live file held before, so they left one file as they
    // came into the other: a moved line is not a new one, and each removal cancels one addition.
    pairs.retain(|(_, l)| match gone.get_mut(l) {
        Some(n) if *n > 0 => {
            *n -= 1;
            false
        }
        _ => true,
    });
    let fed = not_held(pairs, record).into_iter();
    fed.filter_map(|(h, l)| stamped(h, l, ts)).collect()
}

/// The pairs less each whose line this machine's chain record holds word for word: the lease holder's import copies
/// a worker's record into its own, so feeding that line too would wake each coordinator there twice.
fn not_held<'a>(pairs: Vec<(&'a str, &'a str)>, record: &Path) -> Vec<(&'a str, &'a str)> {
    if pairs.is_empty() {
        return pairs;
    }
    let text = super::read(record);
    let held: HashSet<&str> = text.split('\n').collect();
    pairs
        .into_iter()
        .filter(|(_, l)| !held.contains(l))
        .collect()
}

/// A ledger line as the feed writes it, its why saying who pulled it from where and its own stamp; none for a line
/// that is not an object or whose why is not text (jq's error on that line).
fn stamped(host: &str, line: &str, ts: &str) -> Option<String> {
    let mut v = fleet_base::json::parse(line).filter(|v| matches!(v, Value::Obj(_)))?;
    let why = match v.get("why") {
        None | Some(Value::Null | Value::Bool(false)) => String::new(),
        Some(Value::Str(s)) if s.is_empty() => String::new(),
        Some(Value::Str(s)) => format!("{s}; "),
        Some(_) => return None,
    };
    let own = match v.get("ts") {
        None | Some(Value::Null | Value::Bool(false)) => "-".to_string(),
        Some(Value::Str(s)) => s.clone(),
        Some(t) => t.to_json(),
    };
    let why = format!("{why}pulled by store-sync from {host}, stamped {own}");
    v.put("why", Value::Str(why));
    v.put("ts", Value::Str(ts.into()));
    Some(v.to_json())
}

/// Appends the lines and keeps the last KEEP once the feed holds over twice that.
fn append(feed: &Path, out: &[String]) {
    let made = feed
        .parent()
        .is_none_or(|d| std::fs::create_dir_all(d).is_ok());
    if out.is_empty() || !made {
        return;
    }
    let mut add = std::fs::OpenOptions::new();
    if let Ok(mut f) = add.create(true).append(true).open(feed) {
        let _ = f.write_all(
            out.iter()
                .map(|l| l.clone() + "\n")
                .collect::<String>()
                .as_bytes(),
        );
    }
    let text = super::read(feed);
    if text.matches('\n').count() > KEEP * 2 {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let _ = agent_core::files::replace(feed, lines[lines.len() - KEEP..].concat());
    }
}

/// An item path's state dir: queued, running, review or done; none for any other path (a log, the queue's own
/// files).
fn path_state(p: &str) -> Option<&'static str> {
    let live = Ere::new("^queue/(queued|running|review)/[^/]+\\.md$").group(p, 1);
    let done = Ere::new("^queue/done/[^/]+/[^/]+\\.md$").is_match(p);
    ["queued", "running", "review"]
        .into_iter()
        .find(|s| *s == live)
        .or(done.then_some("done"))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        agent_core::git_fixture::git(dir, args)
    }

    pub(crate) fn commit(dir: &Path, msg: &str) -> String {
        git(dir, &["add", "-A"]);
        let who = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ];
        git(
            dir,
            &[
                &who[..],
                &["-c", "core.hooksPath=/dev/null", "commit", "-qm", msg],
            ]
            .concat(),
        );
        git(dir, &["rev-parse", "HEAD"])
    }

    #[test]
    fn an_item_path_names_its_state_dir() {
        assert_eq!(path_state("queue/queued/a.md"), Some("queued"));
        assert_eq!(path_state("queue/review/a.md"), Some("review"));
        assert_eq!(path_state("queue/done/2026-12-30/a.md"), Some("done"));
        assert_eq!(path_state("queue/done/a.md"), None);
        assert_eq!(path_state("queue/queued/.md"), None);
        assert_eq!(path_state("queue/queued/x/a.md"), None);
        assert_eq!(path_state("queue/parked/a.md"), None);
        assert_eq!(path_state(""), None);
    }

    #[test]
    fn a_line_the_chain_record_holds_is_not_fed() {
        let s = Scratch::new("feed-held");
        let record = s.0.join("ingest.jsonl");
        write(&record, "{\"a\":1}\n{\"b\":2} \n");
        let pairs = vec![("h", "{\"a\":1}"), ("h", "{\"b\":2}"), ("h", "{\"c\":3}")];
        assert_eq!(
            not_held(pairs.clone(), &record),
            vec![("h", "{\"b\":2}"), ("h", "{\"c\":3}")]
        );
        assert_eq!(not_held(pairs.clone(), &s.0.join("none")).len(), 3);
    }

    #[test]
    fn a_move_line_keeps_its_key_order_and_drops_empty_values() {
        let item = "slug: x\ntitle: T\ntitle: T2\nrow: agent-runtime:ar-1\nproject:\nstatus: ok\n---\npr: 9\n";
        assert_eq!(
            move_line(item, "TS", "item-moved", "running", "review", "razer").unwrap(),
            r#"{"ts":"TS","action":"item-moved","to":"review","text":"T2","id":"ar-1","why":"running -> review (ok), pulled by store-sync from razer","by":"store-sync","stage":"queue","item":"x"}"#
        );
        assert!(move_line("title: T\n", "TS", "item-added", "", "queued", "").is_none());
    }

    #[test]
    fn a_ledger_line_takes_the_pull_stamp_and_says_its_own() {
        assert_eq!(
            stamped("h", r#"{"ts":"T0","why":"w","x":1}"#, "TS").unwrap(),
            r#"{"ts":"TS","why":"w; pulled by store-sync from h, stamped T0","x":1}"#
        );
        assert_eq!(
            stamped("h", r#"{"a":1}"#, "TS").unwrap(),
            r#"{"a":1,"why":"pulled by store-sync from h, stamped -","ts":"TS"}"#
        );
        assert!(stamped("h", "[1]", "TS").is_none());
        assert!(stamped("h", r#"{"why":3}"#, "TS").is_none());
    }

    #[test]
    fn a_pull_feeds_each_move_and_new_ledger_line() {
        let s = Scratch::new("feed-pull");
        let st = s.0.join("store");
        git(&s.0, &["init", "-q", "store"]);
        write(&st.join("queue/queued/x.md"), "slug: x\nproject: p\n---\n");
        write(&st.join("queue/queued/log.txt"), "n\n");
        write(&st.join("intake/h/2026-12-30.jsonl"), "{\"a\":0}\n");
        let base = commit(&st, "workstation: add");
        std::fs::remove_file(st.join("queue/queued/x.md")).unwrap();
        write(&st.join("queue/running/x.md"), "slug: x\nproject: p\n---\n");
        write(&st.join("queue/review/y.md"), "slug: y\n---\n");
        write(
            &st.join("intake/h/2026-12-30.jsonl"),
            "{\"a\":0}\n{\"a\":1}\n{\"a\":2}\n",
        );
        let head = commit(&st, "razer claim");
        let record = s.0.join("ingest.jsonl");
        write(&record, "{\"a\":2}\n");
        let ctx = Ctx {
            store: st,
            sync_dir: s.0.join("sync"),
            host: "h".into(),
            name: "agent".into(),
        };
        let mut out = moves(&ctx, &base, &head, "TS");
        out.extend(ledger(&ctx, &base, &head, &record, "TS"));
        assert_eq!(out.len(), 3, "{out:?}");
        // git's diff order: review/y.md, then running/x.md.
        assert!(
            out[0].contains(r#""action":"item-added","to":"review""#),
            "{}",
            out[0]
        );
        assert!(
            out[1].contains(r#""action":"item-claimed","from":"p","to":"running""#),
            "{}",
            out[1]
        );
        assert!(out[1].contains("queued -> running, pulled by store-sync from razer"));
        assert_eq!(
            out[2],
            r#"{"a":1,"why":"pulled by store-sync from h, stamped -","ts":"TS"}"#
        );
        append(&ctx.sync_dir.join("pulled.jsonl"), &out);
        assert_eq!(
            super::super::read(&ctx.sync_dir.join("pulled.jsonl"))
                .lines()
                .count(),
            3
        );
    }

    #[test]
    fn a_pull_feeds_a_segments_new_lines_and_not_the_lines_a_seal_moved() {
        let s = Scratch::new("feed-seg");
        let st = s.0.join("store");
        git(&s.0, &["init", "-q", "store"]);
        let live = "intake/h/2026-12-31.d/live-h.jsonl";
        write(&st.join(live), "{\"a\":1}\n{\"a\":2}\n");
        let base = commit(&st, "peer: live");
        // The peer sealed its live file (the same lines under a new name) and went on in a new live one.
        std::fs::remove_file(st.join(live)).unwrap();
        write(
            &st.join("intake/h/2026-12-31.d/1798000000-h.jsonl"),
            "{\"a\":1}\n{\"a\":2}\n",
        );
        write(&st.join(live), "{\"a\":3}\n");
        // NEGATIVE CONTROL: a file under the day's directory that is no segment feeds nothing.
        write(&st.join("intake/h/2026-12-31.d/notes.txt"), "{\"a\":9}\n");
        let head = commit(&st, "peer: sealed");
        let ctx = Ctx {
            store: st,
            sync_dir: s.0.join("sync"),
            host: "w".into(),
            name: "agent".into(),
        };
        let out = ledger(&ctx, &base, &head, &s.0.join("none.jsonl"), "TS");
        assert_eq!(
            out,
            [r#"{"a":3,"why":"pulled by store-sync from h, stamped -","ts":"TS"}"#]
        );
    }
}
