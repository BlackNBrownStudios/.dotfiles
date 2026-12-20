//! The NIGHTLY rows of a pass (`store main-rows`, collect.sh's `main_rows`), read from the files
//! the pass left in its cache dir: one row per repo whose main read RED or UNKNOWN (`main_<slug>`,
//! health.rs main_health), one per repo with a PR-only workflow no PR can start (`prstuck_<slug>`,
//! health.rs stuck_fill), and one for a run ledger down for every repo (`ledger_down`, runs.rs).
//!
//! A NIGHTLY row's ledger id is `main-<slug>`, so the shepherd escalates a nightly red once per
//! fact, and a red that shrinks as some of its workflows go green is the fact already paged
//! (ledger.rs narrowed_red, ar-10615). Its owners are the live sessions whose merge is a suspect
//! (the pass's `owners`, filed by stops.rs merged_red) and the sessions running a nightly item for
//! that repo (`item_owners`). A red a later run may already have cleared waits for that run until
//! main_health's settle epoch, its wait_until (ar-7198). A PR-only workflow that fails to start on
//! every PR is its own row, id `prstuck-<slug>`, due at once and ownerless: it is no base red, so
//! no session's row reads it as main_red (ar-9632).
//!
//! A repo whose run ledger is down for a cause every repo shares (main_health's `ledger`: a GitHub
//! rate limit, no sync pass) has no row of its own (its sessions' rows keep their last cells): the
//! pass has one row instead, id `main-run-ledger`, naming the cause, a rate limit's reset, and the
//! repos it hides. Its fact leaves the repos out, so a repo joining is not a new fact. Its
//! wait_until is the reset plus the grace minutes, before which the shepherd has nothing due for it
//! (a limit clears itself); past that, or with no reset known, it is due as an ownerless NIGHTLY
//! row is (ar-230: on 2026-10-26 13:32 one rate limit was a CI unreadable row per repo, each one a
//! high page).

use crate::clock;
use crate::json;
use std::path::Path;

/// One NIGHTLY row before its ledger cells: `line` prints it with them.
#[derive(Debug, PartialEq)]
pub struct Nightly {
    pub repo: String,
    pub sid: String,
    pub reason: String,
    pub fact: String,
    /// The owner sessions, comma-joined, `-` for none.
    pub owners: String,
    /// The epoch before which the shepherd has nothing due for it, `-` for none.
    pub until: String,
}

impl Nightly {
    /// The row's 44 tab-separated cells, `nudged` and `escalated` from the shepherd ledger for its
    /// fact. Column 44, a session's main_red, is a NIGHTLY row's wait_until (tick.rs json_rows).
    pub fn line(&self, nudged: bool, escalated: bool) -> String {
        let (nu, e) = (u8::from(nudged), u8::from(escalated));
        let Nightly {
            repo,
            sid,
            reason,
            fact,
            owners,
            until,
        } = self;
        format!(
            "NIGHTLY\t{repo}\t{sid}\t-\t-\t-\t0\t0\t-\t{nu}\t{reason}\t-\t{e}\t{owners}\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\t{fact}\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0\t{until}"
        )
    }
}

/// `<repo slug>\t<session>` per running nightly-green-* or nightly-fix-* item in `qlive` (the
/// pass's live queue lines; the owner and fix items of fix-ci, "A red on main"), its repo its
/// project's checkout (`slug_of`), its session the Claude session it last ran in, else its tmux
/// session. An item with no session recorded owns nothing; one whose session is gone is moved off
/// running by `fleet-dispatch reap`, which each timed dispatch pass runs. Why: 2026-11-15
/// unity-core-playground read owners [] while two nightly-fix items ran, so a covered red read as
/// the human's (ar-2467).
pub fn item_owners(qlive: &str, slug_of: impl Fn(&str) -> Option<String>) -> Vec<String> {
    qlive
        .lines()
        .filter_map(json::parse)
        .filter(|i| {
            i.at("state").as_str() == Some("running")
                && i.at("slug").as_str().is_some_and(|s| {
                    s.starts_with("nightly-green-") || s.starts_with("nightly-fix-")
                })
        })
        .filter_map(|i| {
            let who = i
                .at("sessions")
                .as_str()
                .and_then(|s| s.split(' ').rfind(|w| !w.is_empty()))
                .or_else(|| i.at("session").as_str())
                .filter(|w| !w.is_empty())?;
            let slug = slug_of(i.at("project").as_str().unwrap_or(""))?;
            Some(format!("{slug}\t{who}"))
        })
        .collect()
}

/// The pass files `main-rows` reads, each from the pass's cache dir.
pub struct Sources {
    /// Each `main_<slug>` file's first line, by slug, in slug order.
    pub mains: Vec<(String, String)>,
    /// Each non-empty `prstuck_<slug>` file's text, by slug, in slug order.
    pub stuck: Vec<(String, String)>,
    /// `<repo slug>\t<session>` lines: the pass's `owners` and the nightly item owners.
    pub owners: Vec<String>,
    /// The first line of `ledger_down`, empty for none.
    pub ledger_down: String,
    /// FLEET_LEDGER_GRACE_MIN.
    pub grace_min: i64,
}

impl Sources {
    /// The `main_<slug>` and `prstuck_<slug>` files of `cache`; a name whose slug is not a repo
    /// slug (pass_fill's half-landed `main_<slug>.<pid>`) is none of them, as in green_mains.
    pub fn read(cache: &Path, owners: Vec<String>, grace_min: i64) -> Sources {
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let mut names: Vec<String> = std::fs::read_dir(cache)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        let of = |prefix: &str| -> Vec<(String, String)> {
            names
                .iter()
                .filter_map(|n| {
                    let slug = n.strip_prefix(prefix)?;
                    let ok = !slug.is_empty()
                        && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                    ok.then(|| (slug.to_string(), read(&cache.join(n))))
                })
                .collect()
        };
        let first = |t: String| t.lines().next().unwrap_or("").to_string();
        Sources {
            mains: of("main_")
                .into_iter()
                .map(|(s, t)| (s, first(t)))
                .collect(),
            stuck: of("prstuck_")
                .into_iter()
                .filter(|(_, t)| !t.is_empty())
                .collect(),
            owners,
            ledger_down: first(read(&cache.join("ledger_down"))),
            grace_min,
        }
    }
}

/// A line's tab-separated fields as bash's `IFS=$'\t' read -r` splits them: a tab is IFS white
/// space, so empty fields collapse, and the last of `n` takes the rest.
fn fields(line: &str, n: usize) -> Vec<String> {
    let f: Vec<&str> = line.split('\t').filter(|s| !s.is_empty()).collect();
    (0..n)
        .map(|i| match i + 1 == n {
            true => f.get(i..).map_or(String::new(), |r| r.join("\t")),
            false => f.get(i).copied().unwrap_or("").to_string(),
        })
        .collect()
}

/// The owner sessions of repo `slug`, first seen first over the sorted owner lines, comma-joined;
/// `-` for none. Sorted: row shards append as each row finishes, so a tick's owners keep their order.
fn owners_of(sorted: &[String], slug: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for l in sorted {
        if let Some((s, who)) = l.split_once('\t') {
            let who = who.split('\t').next().unwrap_or("");
            if s == slug && !seen.contains(&who) {
                seen.push(who);
            }
        }
    }
    match seen.is_empty() {
        true => "-".into(),
        false => seen.join(","),
    }
}

/// The reset epoch of a cause that ends `, resets YYYY-MM-DDTHH:MM:SSZ`, with the cause before it.
fn reset_of(cause: &str) -> Option<(&str, i64)> {
    let (head, stamp) = cause.rsplit_once(", resets ")?;
    let b = stamp.as_bytes();
    let shape = b.len() == 20
        && b.iter().enumerate().all(|(i, &c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            11..=18 => c.is_ascii_digit() || c == b':',
            19 => c == b'Z',
            _ => c.is_ascii_digit(),
        });
    Some((head, clock::iso_epoch(stamp).filter(|_| shape)?))
}

/// A row whose fact is its reason, NIGHTLY-prefixed.
fn row(repo: &str, sid: String, reason: String, owners: String, until: String) -> Nightly {
    Nightly {
        repo: repo.into(),
        sid,
        fact: format!("NIGHTLY {reason}"),
        reason,
        owners,
        until,
    }
}

/// `-` for an empty cell.
fn dash(s: String) -> String {
    if s.is_empty() {
        "-".into()
    } else {
        s
    }
}

/// The row of repo `slug`'s `main_<slug>` line: a RED or an UNKNOWN; None for a green main, or
/// for one hidden by a ledger down for every repo, whose repo name goes to `down`.
fn main_row(slug: &str, line: &str, owners: &[String], down: &mut Vec<String>) -> Option<Nightly> {
    let [st, wfs, _, repo, kind]: [String; 5] = fields(line, 5).try_into().ok()?;
    let (reason, settle) = match st.as_str() {
        "RED" => (format!("{repo} red: {wfs}"), kind),
        "UNKNOWN" if kind == "ledger" => {
            down.push(repo);
            return None;
        }
        "UNKNOWN" => (
            format!("{repo} main CI unreadable (the run ledger has no fresh sync of it)"),
            String::new(),
        ),
        _ => return None,
    };
    let sid = format!("main-{slug}");
    Some(row(
        &repo,
        sid,
        reason,
        owners_of(owners, slug),
        dash(settle),
    ))
}

/// The row of repo `slug`'s `prstuck_<slug>` lines (`workflow \t newest run \t branches \t repo`).
fn stuck_row(slug: &str, text: &str) -> Nightly {
    let repo = fields(text.lines().next().unwrap_or(""), 4)
        .pop()
        .unwrap_or_default();
    let each: Vec<String> = text
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("");
            format!("{} ({} branches, newest run {})", at(0), at(2), at(1))
        })
        .collect();
    let reason = format!(
        "{repo} PR-only workflow fails to start on PRs: {}",
        each.join(", ")
    );
    row(
        &repo,
        format!("prstuck-{slug}"),
        reason,
        "-".into(),
        "-".into(),
    )
}

/// The one row of a run ledger down for every repo, naming the repos in `down` it hides.
fn ledger_row(down: &[String], ledger_down: &str, grace_min: i64) -> Nightly {
    let mut cause = ledger_down
        .strip_prefix("ledger down: ")
        .unwrap_or("")
        .to_string();
    let mut until = "-".to_string();
    if let Some((head, reset)) = reset_of(&cause) {
        cause = format!("{head}, resets {}", clock::local_clock(reset));
        until = (reset + grace_min * 60).to_string();
    }
    let cause = if cause.is_empty() {
        "no cause given".into()
    } else {
        cause
    };
    let reason = format!("CI run ledger unreadable: {cause}");
    let hides = format!("{reason} (main CI of {} waits on it)", down.join(", "));
    Nightly {
        fact: format!("NIGHTLY {reason}"),
        ..row(
            "run ledger",
            "main-run-ledger".into(),
            hides,
            "-".into(),
            until,
        )
    }
}

/// The pass's NIGHTLY rows: each RED or UNKNOWN main in slug order, each stuck PR-only workflow's
/// repo, then the one run ledger row when a shared cause hid some repos' mains.
pub fn main_rows(s: &Sources) -> Vec<Nightly> {
    let mut owners = s.owners.clone();
    owners.sort();
    let mut down = Vec::new();
    let mut out: Vec<Nightly> = s
        .mains
        .iter()
        .filter_map(|(slug, line)| main_row(slug, line, &owners, &mut down))
        .collect();
    out.extend(s.stuck.iter().map(|(slug, text)| stuck_row(slug, text)));
    if !down.is_empty() {
        out.push(ledger_row(&down, &s.ledger_down, s.grace_min));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(mains: &[(&str, &str)], owners: &[&str]) -> Sources {
        Sources {
            mains: mains
                .iter()
                .map(|(s, l)| (s.to_string(), l.to_string()))
                .collect(),
            stuck: Vec::new(),
            owners: owners.iter().map(|s| s.to_string()).collect(),
            ledger_down: String::new(),
            grace_min: 15,
        }
    }

    #[test]
    fn a_red_main_is_a_row_with_its_settle_and_owners_in_sorted_first_seen_order() {
        let s = src(
            &[
                ("o_r", "RED\tTests @abc (#1)\tabc\tr\t1700\n"),
                ("o_g", "OK"),
            ],
            &["o_r\tsid-b", "o_x\tsid-c", "o_r\tsid-a", "o_r\tsid-b"],
        );
        let rows = main_rows(&s);
        assert_eq!(
            rows,
            [Nightly {
                repo: "r".into(),
                sid: "main-o_r".into(),
                reason: "r red: Tests @abc (#1)".into(),
                fact: "NIGHTLY r red: Tests @abc (#1)".into(),
                owners: "sid-a,sid-b".into(),
                until: "1700".into(),
            }]
        );
        // NEGATIVE CONTROL: a RED with no settle epoch and no owner reads - for both
        let rows = main_rows(&src(&[("o_r", "RED\tTests\tabc\tr")], &[]));
        assert_eq!(
            (rows[0].owners.as_str(), rows[0].until.as_str()),
            ("-", "-")
        );
    }

    #[test]
    fn an_unknown_main_is_unreadable_unless_its_ledger_is_down_for_all() {
        let rows = main_rows(&src(&[("o_u", "UNKNOWN\t-\t-\tu")], &[]));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].reason,
            "u main CI unreadable (the run ledger has no fresh sync of it)"
        );
        assert_eq!(rows[0].until, "-");
        let mut s = src(
            &[
                ("o_a", "UNKNOWN\t-\t-\ta\tledger"),
                ("o_b", "UNKNOWN\t-\t-\tb\tledger"),
            ],
            &[],
        );
        s.ledger_down = "ledger down: gh rate limit".into();
        let rows = main_rows(&s);
        assert_eq!(rows.len(), 1, "one row for the shared cause, none per repo");
        assert_eq!(rows[0].sid, "main-run-ledger");
        assert_eq!(rows[0].repo, "run ledger");
        assert_eq!(
            rows[0].reason,
            "CI run ledger unreadable: gh rate limit (main CI of a, b waits on it)"
        );
        assert_eq!(
            rows[0].fact,
            "NIGHTLY CI run ledger unreadable: gh rate limit"
        );
        assert_eq!(rows[0].until, "-");
    }

    #[test]
    fn a_rate_limit_with_a_reset_waits_for_it_plus_the_grace() {
        let mut s = src(&[("o_a", "UNKNOWN\t-\t-\ta\tledger")], &[]);
        s.ledger_down = "ledger down: rate limited, resets 2026-10-26T14:00:00Z".into();
        let reset = clock::iso_epoch("2026-10-26T14:00:00Z").unwrap();
        let r = &main_rows(&s)[0];
        assert_eq!(r.until, (reset + 15 * 60).to_string());
        assert_eq!(
            r.fact,
            format!(
                "NIGHTLY CI run ledger unreadable: rate limited, resets {}",
                clock::local_clock(reset)
            )
        );
        // NEGATIVE CONTROL: a cause with no stamp, or none at all, has no wait
        s.ledger_down = "ledger down: rate limited, resets soon".into();
        assert_eq!(main_rows(&s)[0].until, "-");
        s.ledger_down = String::new();
        assert_eq!(
            main_rows(&s)[0].reason,
            "CI run ledger unreadable: no cause given (main CI of a waits on it)"
        );
    }

    #[test]
    fn a_stuck_pr_workflow_is_its_own_ownerless_row() {
        let mut s = src(&[], &["o_r\tsid-a"]);
        s.stuck = vec![("o_r".into(), "Lint\t42\t3\tr\nDocs\t43\t4\tr\n".into())];
        let r = &main_rows(&s)[0];
        assert_eq!(r.sid, "prstuck-o_r");
        assert_eq!(
            r.reason,
            "r PR-only workflow fails to start on PRs: Lint (3 branches, newest run 42), Docs (4 branches, newest run 43)"
        );
        assert_eq!((r.owners.as_str(), r.until.as_str()), ("-", "-"));
    }

    #[test]
    fn the_line_has_the_44_cells_bash_printed() {
        let r = Nightly {
            repo: "r".into(),
            sid: "main-o_r".into(),
            reason: "r red: T".into(),
            fact: "NIGHTLY r red: T".into(),
            owners: "a,b".into(),
            until: "9".into(),
        };
        let l = r.line(true, false);
        let f: Vec<&str> = l.split('\t').collect();
        assert_eq!(f.len(), 44);
        // owners in column 14 and the fact in 30, as json_rows reads them (tick.rs)
        assert_eq!(
            (f[0], f[1], f[2], f[9], f[10], f[12], f[13]),
            ("NIGHTLY", "r", "main-o_r", "1", "r red: T", "0", "a,b")
        );
        assert_eq!((f[29], f[31], f[43]), ("NIGHTLY r red: T", "[]", "9"));
    }

    #[test]
    fn only_running_nightly_items_with_a_session_and_a_repo_own() {
        let q = [
            r#"{"state":"running","slug":"nightly-fix-a","project":"p","sessions":"s1  s2 "}"#,
            r#"{"state":"running","slug":"nightly-green-b","project":"p","sessions":"","session":"tmux-b"}"#,
            r#"{"state":"running","slug":"nightly-fix-c","project":"gone","session":"s3"}"#,
            r#"{"state":"queued","slug":"nightly-fix-d","project":"p","session":"s4"}"#,
            r#"{"state":"running","slug":"ar-1","project":"p","session":"s5"}"#,
            r#"{"state":"running","slug":"nightly-fix-e","project":"p"}"#,
            "not json",
        ]
        .join("\n");
        let got = item_owners(&q, |p| (p == "p").then(|| "o_p".to_string()));
        assert_eq!(got, ["o_p\ts2", "o_p\ttmux-b"]);
    }

    #[test]
    fn the_cache_dir_reads_slugs_and_skips_half_landed_and_empty_files() {
        let d = std::env::temp_dir().join(format!("rows-read-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (n, t) in [
            ("main_o_b", "OK\n"),
            ("main_o_a", "RED\tT\tx\ta\t-\nmore\n"),
            ("main_o_a.123", "RED\tT\tx\ta\t-\n"),
            ("prstuck_o_a", "W\t1\t2\ta\n"),
            ("prstuck_o_b", ""),
            ("ledger_down", "ledger down: x\nmore\n"),
        ] {
            std::fs::write(d.join(n), t).unwrap();
        }
        let s = Sources::read(&d, Vec::new(), 15);
        assert_eq!(
            s.mains,
            [
                ("o_a".to_string(), "RED\tT\tx\ta\t-".to_string()),
                ("o_b".into(), "OK".into())
            ]
        );
        assert_eq!(s.stuck, [("o_a".to_string(), "W\t1\t2\ta\n".to_string())]);
        assert_eq!(s.ledger_down, "ledger down: x");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
