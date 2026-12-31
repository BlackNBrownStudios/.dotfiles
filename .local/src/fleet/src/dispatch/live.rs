//! The `fleet-dispatch store` ops over the live-session rule (crate::live_sessions); `--since` drops a
//! document generated before that epoch second:
//! live-counts --file F [--since T]   `{live, needs, working, dispatch, stalled}`; nothing for a missing, unreadable or stale document (pace.sh)
//! live-held --runner dispatch|other --parked DIR --profiles P --run-types F --harnesses F --file F [--since T] [--snap LINES] < item_sessions
//!                                     `<project>/<area> <weight>[ <host>]` for each row that runner holds units or load for
//!                                     whose tmux session is alive (hostlive.rs session_live; pace.sh live_runs, live_hand).
//!                                     --snap is the answers a pass already asked, `<host>|<server>|<session> <rc>` a line,
//!                                     used for a worker's session (rc 1 only is gone)

use super::ladder::{harness_map, launcher_of};
use super::ledgers::ledger_value;
use super::op::{int, lines, Ops};
use crate::live_sessions::{counts, document, freed_items};
use crate::runtypes::RunTypes;
use fleet_base::call::{need, Call};
use fleet_base::json::Value;
use std::path::{Path, PathBuf};

/// What decides which of the queue's running items hold this runner's units or load.
struct Held<'a> {
    /// The runner's own starts (live_runs), else every other one (live_hand).
    dispatch: bool,
    parked: &'a Path,
    /// None when the profile file fails its check: no run is then a panel run.
    types: Option<RunTypes>,
    harnesses: Value,
    freed: Vec<String>,
}

impl Held<'_> {
    /// Whether the agent's sessions are on the panel (panel_lists), as its own harness or its
    /// launcher profiles it.
    fn on_panel(&self, agent: &str) -> bool {
        let Some(types) = &self.types else {
            return false;
        };
        types.liveness(agent, &launcher_of(&self.harnesses, agent)) == "panel"
    }

    /// The row of one item_sessions line that holds units or load, or nothing. A hand launch or a
    /// restore holds no run unit of the runner's: a dozen restored sessions must not stop dispatch
    /// for the day. A parked session holds none either, its claude has exited. The target is
    /// Claude's, so a codex or gateway run holds its own source's room. A session here waiting on
    /// the human or its landing turn is freed (a worker's row is a pass behind: it keeps its unit).
    fn row(&self, line: &str) -> Option<String> {
        let f: Vec<&str> = line.split('\x1f').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or_default();
        let (slug, server, sess, by) = (at(0), at(1), at(2), at(3));
        let (project, area, weight, agent) = (at(4), at(5), at(7), at(8));
        let (sids, host) = (at(10), at(11));
        if sess.is_empty() || (by == "dispatch") != self.dispatch {
            return None;
        }
        if self.dispatch && !self.on_panel(agent) {
            return None;
        }
        if host.is_empty() {
            if park_ledger(self.parked, sess, sids).is_some() {
                return None;
            }
            if self.dispatch && self.freed.iter().any(|s| s == slug) {
                return None;
            }
        }
        let on = if host.is_empty() {
            String::new()
        } else {
            format!(" {host}")
        };
        Some(format!(
            "{sess}\x1f{server}\x1f{host}\x1f{project}/{area} {weight}{on}"
        ))
    }
}

/// park_ledger: the claude-acct ledger in `dir` of this tmux session, or of one of its windows
/// (`<session>:<n>`, in name order after the session's own), that names one of the item's session ids,
/// or no id to tell them apart. A parked pane's claude exited on purpose: reap keeps its item, and it
/// holds no run unit.
pub(super) fn park_ledger(dir: &Path, sess: &str, sids: &str) -> Option<PathBuf> {
    let window = format!("{sess}:");
    let mut windows: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&window))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    windows.sort();
    std::iter::once(dir.join(sess))
        .chain(windows)
        .filter(|p| p.is_file())
        .find(|p| {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            let id = ledger_value(&text, "session_id").unwrap_or_default();
            sids.is_empty() || id.is_empty() || sids.split_whitespace().any(|s| s == id)
        })
}

/// The rows that hold units or load, then the ones whose session is alive.
fn live_held(c: &Call) -> Result<i32, String> {
    let dispatch = match need(c, "--runner")? {
        "dispatch" => true,
        "other" => false,
        r => return Err(format!("{}: --runner {r} is not dispatch or other", c.op)),
    };
    lines(live_lines(c, dispatch, &c.stdin_text()?)?)
}

/// live-held's lines over `sessions` (item_sessions' lines), the runner's own (`dispatch`) or the
/// others', with the flags of live-held but `--runner`.
pub(super) fn live_lines(c: &Call, dispatch: bool, sessions: &str) -> Result<Vec<String>, String> {
    let me = fleet_store::hosts::this_host();
    let snap = c.flag("--snap").unwrap_or_default();
    Ok(held_rows(c, dispatch, sessions)?
        .into_iter()
        .filter(|r| {
            let key = format!("{}|{}|{}", r.host, r.server, r.sess);
            match (r.host.is_empty() || r.host == me, asked(snap, &key)) {
                (false, Some(rc)) => rc != 1,
                _ => super::hostlive::session_live(&r.server, &r.sess, &r.host),
            }
        })
        .map(|r| r.line)
        .collect())
}

/// The rc a pass already asked for `key` (`<host>|<server>|<session>`), a line of `--snap`.
fn asked(snap: &str, key: &str) -> Option<i32> {
    snap.lines().find_map(|l| {
        l.strip_prefix(key)?
            .strip_prefix(' ')?
            .trim()
            .parse::<i32>()
            .ok()
    })
}

struct Row {
    sess: String,
    server: String,
    host: String,
    line: String,
}

fn held_rows(c: &Call, dispatch: bool, sessions: &str) -> Result<Vec<Row>, String> {
    let mut held = Held {
        dispatch,
        parked: Path::new(need(c, "--parked")?),
        types: None,
        harnesses: Value::Null,
        freed: Vec::new(),
    };
    // A hand session holds load whether or not it is on the panel or freed: only live_runs asks.
    if dispatch {
        if need(c, "--profiles")? == "ok" {
            held.types = Some(RunTypes::load(need(c, "--run-types")?)?);
        }
        held.harnesses = harness_map(need(c, "--harnesses")?);
        held.freed = read(c)?.map(|d| freed_items(&d)).unwrap_or_default();
    }
    Ok(sessions
        .lines()
        .filter_map(|l| held.row(l))
        .map(|r| {
            let f: Vec<&str> = r.splitn(4, '\x1f').collect();
            Row {
                sess: f[0].into(),
                server: f[1].into(),
                host: f[2].into(),
                line: f[3].into(),
            }
        })
        .collect())
}

/// live-held's flags, which headroom takes too.
pub(super) const FLAGS: &[&str] = &[
    "--runner",
    "--parked",
    "--profiles",
    "--run-types",
    "--harnesses",
    "--file",
    "--since",
    "--snap",
];

pub(super) const OPS: &Ops = &[
    ("live-counts", &["--file", "--since"], 0, |c| {
        lines(
            read(c)?
                .and_then(|d| counts(&d))
                .map(|v| v.to_json())
                .into_iter()
                .collect(),
        )
    }),
    ("live-held", FLAGS, 0, live_held),
];

/// The document a call names, unless it is older than the call's `--since`.
pub(super) fn read(c: &Call) -> Result<Option<Value>, String> {
    let since = c.flag("--since").map(|_| int(c, "--since")).transpose()?;
    Ok(document(Path::new(need(c, "--file")?), since))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPES: &str = r#"{"run_types":{"claude":{"kind":"harness","default":true,"harnesses":["claude"],"liveness":"panel"},"codex":{"kind":"harness","harnesses":["codex"],"liveness":"process"}}}"#;

    fn held(dir: &Path, dispatch: bool) -> Held<'_> {
        Held {
            dispatch,
            parked: dir,
            types: RunTypes::parse("t", TYPES),
            harnesses: fleet_base::json::parse(r#"{"harnesses":{"lazer":{"launcher":"claude"}}}"#)
                .unwrap(),
            freed: vec!["freed".into()],
        }
    }

    #[test]
    fn a_snap_answers_only_its_own_key() {
        let snap = "h|s|ab 0\nh|s|a 1\n";
        assert_eq!(asked(snap, "h|s|a"), Some(1));
        assert_eq!(asked(snap, "h|s|ab"), Some(0));
        assert_eq!(asked(snap, "h|s|abc"), None);
        assert_eq!(asked("", "h|s|a"), None);
    }

    fn row(slug: &str, sess: &str, by: &str, agent: &str, sids: &str, host: &str) -> String {
        [
            slug, "srv", sess, by, "p", "a", "running", "heavy", agent, "0", sids, host,
        ]
        .join("\x1f")
    }

    #[test]
    fn a_row_holds_units_unless_it_is_parked_freed_or_off_the_panel() {
        let dir = std::env::temp_dir().join(format!("live-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("parked:1"), "session_id=abc\n").unwrap();
        let d = held(&dir, true);
        assert_eq!(
            d.row(&row("i", "s", "dispatch", "", "", "")).unwrap(),
            "s\x1fsrv\x1f\x1fp/a heavy"
        );
        assert!(d
            .row(&row("i", "s", "dispatch", "lazer", "", "razer"))
            .unwrap()
            .ends_with("p/a heavy razer"));
        for (slug, sess, by, agent, sids) in [
            ("i", "", "dispatch", "claude", ""),
            ("i", "s", "resume", "claude", ""),
            ("i", "s", "dispatch", "codex", ""),
            ("freed", "s", "dispatch", "claude", ""),
            ("i", "parked", "dispatch", "claude", "xyz abc"),
        ] {
            assert_eq!(d.row(&row(slug, sess, by, agent, sids, "")), None, "{sess}");
        }
        // The ledger is another conversation's, and a worker's row is a pass behind.
        assert!(d
            .row(&row("i", "parked", "dispatch", "claude", "xyz", ""))
            .is_some());
        assert!(d
            .row(&row("freed", "s", "dispatch", "claude", "", "razer"))
            .is_some());
        // A hand start adds load whatever runs it.
        let h = held(&dir, false);
        assert!(h
            .row(&row("freed", "s", "resume", "codex", "", ""))
            .is_some());
        assert_eq!(h.row(&row("i", "s", "dispatch", "claude", "", "")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The run units the item lines (agent-queue --json, as item_sessions reads them with `me`) hold on
    /// this machine, through the live_runs rule: live_units in the bats fixtures.
    fn units_here(d: &Held<'_>, items: &str, me: &str) -> i64 {
        let held: Vec<String> =
            super::super::active::item_sessions(&fleet_base::json::values(items), me)
                .iter()
                .filter_map(|l| d.row(l))
                .map(|r| r.splitn(4, '\x1f').nth(3).unwrap_or_default().to_string())
                .collect();
        super::super::pace::units_on(&held.join("\n"), "")
    }

    /// fleet_dispatch_headroom.bats five_of_six_units: two heavy runs and a light one, all this
    /// runner's; `h1` gets `extra` fields.
    fn five_of_six(extra: &str) -> String {
        let it = |s: &str, w: &str, x: &str| {
            format!(
                r#"{{"slug":"{s}","session":"lab:game-agent-{s}","project":"game","state":"running","by":"dispatch","area":"area-{s}","weight":"{w}","agent":"claude"{x}}}"#
            )
        };
        [
            it("h1", "heavy", extra),
            it("h2", "heavy", ""),
            it("l1", "light", ""),
        ]
        .join("\n")
    }

    // a parked runner session holds no run unit (ar-11951)
    #[test]
    fn a_parked_runner_session_or_window_holds_no_run_unit() {
        let dir = std::env::temp_dir().join(format!("live-units-park-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = held(&dir, true);
        let items = five_of_six("");
        assert_eq!(units_here(&d, &items, ""), 5);
        // a ledger of the session that names no session id: claude-acct park's
        std::fs::write(
            dir.join("game-agent-h1"),
            "session=game-agent-h1\nserver=lab\nwhy=park\nparked=1\n",
        )
        .unwrap();
        assert_eq!(units_here(&d, &items, ""), 3);
        // a ledger of one of its windows parks it too
        std::fs::remove_file(dir.join("game-agent-h1")).unwrap();
        std::fs::write(dir.join("game-agent-l1:2"), "").unwrap();
        assert_eq!(units_here(&d, &items, ""), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // fleet_dispatch_headroom.bats "live units: a run recorded under this machine's own name (placed
    // here while a peer held the lease) is this machine's" (ar-11951)
    #[test]
    fn a_run_recorded_under_this_machine_s_own_name_holds_its_units_here() {
        let dir = std::env::temp_dir().join(format!("live-units-host-{}", std::process::id()));
        let d = held(&dir, true);
        assert_eq!(units_here(&d, &five_of_six(r#","host":"ws""#), "ws"), 5);
        // NEGATIVE CONTROL: a peer's name is that peer's run, off this machine's units
        assert_eq!(
            units_here(&d, &five_of_six(r#","host":"other-peer""#), "ws"),
            3
        );
    }
}
