//! The landing verdict a done item is stamped with (`outcome:`), the one every reader counts: hub-core
//! (closed_as reads it first), fleet-bench and model-lane's scorecards, fleet-dispatch's reap and verdicts,
//! agent-land's partial path. Each close stamps it from the item's own header ([`outcome`]):
//!
//! - `cancelled` for a cancelled item;
//! - `unrated` for a canary's run (scored by its oracle, not by landing) and an end in UNRATED_ENDS
//!   (lib/end-reasons.sh, passed as `--unrated`: a cause outside the model, landed_by_other's PR included);
//! - `landed` for a close ok with a `pr:` (agent-land's merge); `failed` for a failed close;
//! - for any other close ok, `unrated` for a `verify` item (a proof whatever its kind, as fleet-dispatch
//!   starts it) and an item from an ask (`ask:<id>`), a merge train's runner (`auto:train`) or a session
//!   (`session`): each ends in an answer carried out, a merge or a proof, not a PR of its own, while its
//!   title carries the kind of the work, so it is read by its `from:` as a canary is (ar-9063);
//! - else `no-pr` when its kind ends in a PR (kinds.json `exit`, `--kinds`, by the item's `type`; a kind it
//!   does not name ends in one), `unrated` when it ends in a report, a doc or a proof, so a clean check is
//!   no miss;
//! - none for any other status.
//!
//! Ops:
//! - `outcome-stamp <file> --held --kinds <kinds.json> --unrated <ends>`: write or drop the done item's
//!   `outcome:` (store/set.rs write_header), the caller holding the exclusive lock; an unchanged item is not
//!   rewritten. Every close calls it (move done, close in cancelverbs.rs), and so does a set on a done item.
//! - `outcome-of <file> [--status S] [--end E] --kinds .. --unrated ..`: print the outcome the header gives
//!   with those fields put in first (close.rs close-check asks the same of a close ok).
//! - `outcome-backfill --kinds .. --unrated .. -- [--days N] [--dry-run]`: the verb backfill-outcome. The
//!   done items of the last N days (30) whose outcome is missing or no longer what their header says are
//!   read with no lock (holding it held every writer off for 10 s and 12 missed, 2026-11-29, ar-5532), then
//!   each is stamped under its own short lock from its header as it is by then, so a set or reopen in
//!   between wins and a writer waits for one file at most.
//!
//! Exit: 0 done; 1 no such file (outcome-of); EX_IOERR a write that failed; EX_TEMPFAIL the lock stayed
//! busy (outcome-backfill).

use super::cli::{take_exclusive, whole, EX_IOERR, EX_NO};
use super::items::header_last;
use super::store;
use crate::call::Call;
use crate::clock;
use crate::json::{self, Value};
use crate::store::set::write_header;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) const OPS: [(&str, &[&str]); 3] = [
    ("outcome-stamp", &["--kinds", "--unrated", "--held"]),
    ("outcome-of", &["--kinds", "--unrated", "--status", "--end"]),
    ("outcome-backfill", &["--kinds", "--unrated"]),
];

const BACKFILL_USAGE: &str = "usage: agent-queue backfill-outcome [--days N] [--dry-run]";
const BACKFILL_DAYS: u64 = 30; // mechanism: a hand-run verb's window, which its caller sets with --days

/// What the verdict reads past the header: each kind's exit and the ends that rate nothing.
pub(crate) struct Rule {
    /// kinds.json; Null when it is unreadable, so every kind ends in a PR.
    kinds: Value,
    unrated: Vec<String>,
}

impl Rule {
    pub(crate) fn of(c: &Call) -> Result<Rule, String> {
        let kinds = std::fs::read_to_string(c.need("--kinds")?)
            .ok()
            .and_then(|s| json::parse(&s))
            .unwrap_or(Value::Null);
        let unrated = c.need("--unrated")?;
        Ok(Rule {
            kinds,
            unrated: unrated.split_whitespace().map(String::from).collect(),
        })
    }

    /// Whether kind `t` ends in a PR: its `exit`, `pr` when it has none or kinds.json does not name it.
    fn ends_in_pr(&self, t: &str) -> bool {
        match self.kinds.get(t).and_then(|k| k.get("exit")) {
            None | Some(Value::Null) => true,
            Some(e) => e.as_str() == Some("pr"),
        }
    }
}

/// The outcome a done item's header gives, none for a status that is not a close.
pub(crate) fn outcome(h: &HashMap<String, String>, r: &Rule) -> Option<&'static str> {
    let get = |k: &str| h.get(k).map(String::as_str);
    let at = |k: &str| get(k).unwrap_or("");
    let status = get("status");
    let from = at("from");
    Some(if status == Some("cancelled") {
        "cancelled"
    } else if from == "canary" || r.unrated.iter().any(|e| e == at("end_reason")) {
        "unrated"
    } else if status == Some("ok") && !at("pr").is_empty() {
        "landed"
    } else if status == Some("failed") {
        "failed"
    } else if status != Some("ok") {
        return None;
    } else if format!(" {} ", at("tags")).contains(" verify ")
        || from == "session"
        || from == "auto:train"
        || from.starts_with("ask:")
        || !r.ends_in_pr(at("type"))
    {
        "unrated"
    } else {
        "no-pr"
    })
}

/// The outcome file `f` should carry when it differs from the one it has ("" to drop it), none when it
/// agrees or the file is gone.
fn stale(f: &str, r: &Rule) -> Option<(String, &'static str)> {
    let h = header_last(f)?;
    let want = outcome(&h, r).unwrap_or("");
    let has = h.get("outcome").map(String::as_str).unwrap_or("");
    (has != want).then(|| (h.get("slug").cloned().unwrap_or_default(), want))
}

/// Stamp `f` from its header as it reads now; the caller holds the exclusive lock. A file gone since is
/// left, as a reopen moved it out of done/.
fn stamp(f: &str, r: &Rule) -> Result<(), String> {
    let Some((_, want)) = stale(f, r) else {
        return Ok(());
    };
    let res = if want.is_empty() {
        write_header(Path::new(f), &[], &["outcome"])
    } else {
        write_header(Path::new(f), &[("outcome".into(), want.into())], &[])
    };
    match res {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("could not stamp outcome: on {f}: {e}"))
        }
        _ => Ok(()),
    }
}

fn op_stamp(c: &Call, r: &Rule) -> Result<i32, String> {
    let f = c.word(0, "an item file")?;
    if c.flag("--held").is_none() {
        return Err("outcome-stamp: the caller holds the exclusive lock (--held)".into());
    }
    Ok(match stamp(f, r) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("agent-queue: {e}");
            EX_IOERR
        }
    })
}

fn op_of(c: &Call, r: &Rule) -> Result<i32, String> {
    let Some(mut h) = header_last(c.word(0, "an item file")?) else {
        return Ok(EX_NO);
    };
    for (flag, key) in [("--status", "status"), ("--end", "end_reason")] {
        if let Some(v) = c.flag(flag) {
            h.insert(key.into(), v.into());
        }
    }
    crate::call::emit(outcome(&h, r).unwrap_or(""));
    Ok(0)
}

/// The done item files of the days from `since` on (done/<day>/*.md, as the store lists them).
fn done_since(dir: &Path, since: &str) -> Vec<PathBuf> {
    store::done_days(dir)
        .iter()
        .filter(|d| {
            d.file_name()
                .is_some_and(|n| n.to_string_lossy().as_ref() >= since)
        })
        .flat_map(|d| store::items_in(d))
        .collect()
}

fn op_backfill(c: &Call, r: &Rule) -> Result<i32, String> {
    let (mut days, mut dry) = (BACKFILL_DAYS, false);
    let mut w = c.words.iter();
    while let Some(a) = w.next() {
        match a.as_str() {
            "--days" => {
                let v = w.next().ok_or("--days needs a number")?;
                days = whole(v).ok_or("--days is a whole number of days")?;
            }
            "--dry-run" => dry = true,
            _ => return Err(BACKFILL_USAGE.into()),
        }
    }
    let back = i64::try_from(days)
        .unwrap_or(i64::MAX)
        .saturating_mul(86_400);
    let since = clock::local_day(clock::now().saturating_sub(back));
    let dir: PathBuf = c.need("--dir")?.into();
    let files = done_since(&dir, &since);
    let mut n = 0;
    let mut todo = Vec::new();
    for f in &files {
        let f = f.to_string_lossy();
        let Some((slug, want)) = stale(&f, r) else {
            continue;
        };
        n += 1;
        if dry {
            let said = if want.is_empty() { "no outcome" } else { want };
            crate::call::emit(format!("{slug}: {said}"));
        } else {
            todo.push(f.into_owned());
        }
    }
    for f in &todo {
        let held = match take_exclusive(c, &dir)? {
            Ok(held) => held,
            Err(busy) => return Ok(busy),
        };
        let res = stamp(f, r);
        drop(held);
        if let Err(e) = res {
            eprintln!("agent-queue: {e}");
            return Ok(EX_IOERR);
        }
    }
    let did = if dry { "would stamp" } else { "stamped" };
    crate::call::emit(format!(
        "{did} {n} of {} done items since {since}",
        files.len()
    ));
    Ok(0)
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let r = Rule::of(c)?;
    match c.op.as_str() {
        "outcome-stamp" => op_stamp(c, &r),
        "outcome-of" => op_of(c, &r),
        "outcome-backfill" => op_backfill(c, &r),
        _ => unreachable!("OPS lists every op"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn rule() -> Rule {
        Rule {
            kinds: json::parse(r#"{"check":{"exit":"none"},"fix":{},"doc":{"exit":"pr"}}"#)
                .unwrap(),
            unrated: "refused limit provider cut handoff landed_by_other"
                .split(' ')
                .map(String::from)
                .collect(),
        }
    }

    fn of(kv: &[(&str, &str)]) -> Option<&'static str> {
        let h = kv
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        outcome(&h, &rule())
    }

    type Case = (
        &'static [(&'static str, &'static str)],
        Option<&'static str>,
    );

    #[test]
    fn a_source_leaves_unrated_only_an_ok_close_with_no_pr() {
        let cases: [Case; 4] = [
            // ar-9063: the source decides a no-PR close only for those three.
            (&[("status", "ok"), ("from", "human")], Some("no-pr")),
            (&[("status", "ok"), ("from", "item:x")], Some("no-pr")),
            (
                &[("status", "failed"), ("from", "auto:train")],
                Some("failed"),
            ),
            (
                &[
                    ("status", "ok"),
                    ("from", "session"),
                    ("pr", "o/r#1"),
                    ("merged", "abc123"),
                ],
                Some("landed"),
            ),
        ];
        for (kv, want) in cases {
            assert_eq!(of(kv), want, "{kv:?}");
        }
    }

    #[test]
    fn each_close_gets_the_verdict_its_header_gives() {
        let cases: [Case; 17] = [
            (
                &[("status", "cancelled"), ("pr", "o/r#1")],
                Some("cancelled"),
            ),
            (
                &[("status", "ok"), ("from", "canary"), ("pr", "o/r#1")],
                Some("unrated"),
            ),
            (&[("status", "failed"), ("from", "canary")], Some("unrated")),
            (
                &[("status", "ok"), ("end_reason", "handoff"), ("pr", "o/r#1")],
                Some("unrated"),
            ),
            (
                &[("status", "ok"), ("end_reason", "timeout")],
                Some("no-pr"),
            ),
            (&[("status", "ok"), ("pr", "o/r#1")], Some("landed")),
            (&[("status", "ok"), ("pr", "")], Some("no-pr")),
            (&[("status", "failed"), ("pr", "o/r#1")], Some("failed")),
            (&[("pr", "o/r#1")], None),
            (&[("status", "review")], None),
            (&[("status", "ok"), ("tags", "a verify b")], Some("unrated")),
            (&[("status", "ok"), ("tags", "verifying")], Some("no-pr")),
            (&[("status", "ok"), ("from", "session")], Some("unrated")),
            (&[("status", "ok"), ("from", "auto:train")], Some("unrated")),
            (&[("status", "ok"), ("from", "ask:a-1")], Some("unrated")),
            (&[("status", "ok"), ("type", "check")], Some("unrated")),
            (&[("status", "ok"), ("type", "fix")], Some("no-pr")),
        ];
        for (kv, want) in cases {
            assert_eq!(of(kv), want, "{kv:?}");
        }
        assert_eq!(of(&[("status", "ok"), ("type", "doc")]), Some("no-pr"));
        assert_eq!(
            of(&[("status", "ok"), ("type", "new")]),
            Some("no-pr"),
            "a kind kinds.json does not name ends in a PR"
        );
        let none = Rule {
            kinds: Value::Null,
            unrated: vec![],
        };
        let h = [
            ("status".to_string(), "ok".to_string()),
            ("type".into(), "check".into()),
        ]
        .into();
        assert_eq!(
            outcome(&h, &none),
            Some("no-pr"),
            "an unreadable kinds.json: every kind ends in a PR"
        );
    }

    /// ar-8942: agent-land --outage files its recheck under a check title, whose kinds.json exit is a report, so a green
    /// run closed with no PR is no miss; the ci kind it had ends in a PR, and that same close read no-pr.
    #[test]
    fn the_outage_recheck_kind_closed_clean_is_unrated_and_the_old_ci_kind_no_pr() {
        let real = Rule {
            kinds: json::parse(include_str!(
                "../../../../../.config/fleet-dispatch/kinds.json"
            ))
            .unwrap(),
            unrated: vec![],
        };
        let close = |kind: &str| {
            let h = [
                ("status".to_string(), "ok".to_string()),
                ("type".into(), kind.into()),
            ]
            .into();
            outcome(&h, &real)
        };
        assert_eq!(close("check"), Some("unrated"));
        assert_eq!(close("ci"), Some("no-pr"));
    }

    #[test]
    fn a_repeated_key_reads_its_last_value_as_the_record_does() {
        let s = Scratch::new("outcome-last");
        let f = s.0.join("done/2026-12-19/1-a.md");
        write(
            &f,
            "slug: a\nstatus: failed\nstatus: ok\npr: o/r#2\n---\nstatus: cancelled\n",
        );
        let (slug, want) = stale(&f.to_string_lossy(), &rule()).unwrap();
        assert_eq!(
            (slug.as_str(), want),
            ("a", "landed"),
            "the last header value, never the body"
        );
    }

    #[test]
    fn a_stamp_writes_the_verdict_drops_one_the_rule_no_longer_gives_and_leaves_a_right_one() {
        let s = Scratch::new("outcome-stamp");
        let f = s.0.join("done/2026-12-19/1-a.md");
        let p = f.to_string_lossy().into_owned();
        write(&f, "slug: a\nstatus: ok\ntype: fix\n---\nbody\n");
        stamp(&p, &rule()).unwrap();
        assert_eq!(header_last(&p).unwrap()["outcome"], "no-pr");
        let before = std::fs::metadata(&f).unwrap().modified().unwrap();
        stamp(&p, &rule()).unwrap();
        assert_eq!(
            std::fs::metadata(&f).unwrap().modified().unwrap(),
            before,
            "an unchanged item is not rewritten"
        );
        write(&f, "slug: a\noutcome: no-pr\n---\nbody\n");
        stamp(&p, &rule()).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text, "slug: a\n---\nbody\n");
        stamp(&s.0.join("done/gone.md").to_string_lossy(), &rule()).unwrap();
    }

    #[test]
    fn backfill_reads_the_days_from_since_on_and_skips_dot_names() {
        let s = Scratch::new("outcome-days");
        for p in [
            "done/2026-12-01/1-a.md",
            "done/2026-12-19/2-b.md",
            "done/2026-12-19/.x.md",
            "done/2026-12-19/c.txt",
            "done/.tmp/3-c.md",
            "done/2000-01-01/4-d.md",
        ] {
            write(&s.0.join(p), "slug: x\n---\n");
        }
        let got: Vec<String> = done_since(&s.0, "2026-12-01")
            .iter()
            .map(|p| p.strip_prefix(&s.0).unwrap().display().to_string())
            .collect();
        assert_eq!(got, ["done/2026-12-01/1-a.md", "done/2026-12-19/2-b.md"]);
    }
}
