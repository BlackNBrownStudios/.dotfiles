//! The one budget every bulk wake draws from: fleet-dispatch restore, its unpark of preempted
//! sessions and PR waits, `claude-acct unpark --all`. A wake is a session told to carry on, which
//! reruns its gate, suite or Unity run, so it costs load the 1-minute average does not show for
//! minutes. bash reaches it as `agent-core wake take|room`.
//!
//! 2026-11-17 10:29: a restore woke 22 sessions at once after a reboot, load 127 on 32 cores and
//! Tctl 96 C. One ledger for every caller, taken under one lock, so no caller, and no two callers
//! together, wake more than a fleet-pace GO batch inside the settle window. A hand unpark or start
//! of one session is the human's and never draws on it (the repo CLAUDE.md "Hard limits on budgets").

use crate::settings::Settings;
use crate::whole;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Wakes per settle window, fleet-pace's GO batch; its default and why in pace.conf.
pub const BUDGET_KEY: &str = "pace.WAKE_BUDGET";
/// Minutes a wake counts against the batch, its load not in the 1-minute average yet.
pub const SETTLE_KEY: &str = "pace.WAKE_SETTLE_MIN";

/// The batch and window in force, and the ledger of wakes taken inside the window.
pub struct Wake {
    /// The two numbers as read, or why they could not be (a setting fault, or a number that is
    /// not whole), which wakes nobody. Kept, not said: a caller that takes no wake prints nothing.
    limits: Result<(u64, u64), String>,
    ledger: PathBuf,
}

/// Whether the machine has room for a wake by fleet-assess's probe: false while it reads HOLD
/// (over the high mark, or not back under the low one while a load hold is set); true on a host
/// with no fleet-assess (a Mac runner), which leaves the batch alone.
pub fn assess_ok() -> bool {
    match std::process::Command::new("fleet-assess")
        .arg("--watch-probe")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(s) => s.success(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

impl Wake {
    /// The budget from `s` and the ledger: `WAKE_PACE_LEDGER`, else `wake-pace/wakes` under the
    /// state home.
    pub fn new(s: Result<&Settings, &str>) -> Wake {
        let ledger = crate::paths::state_dir("WAKE_PACE_LEDGER", "wake-pace/wakes");
        let limits = s.map_err(str::to_string).and_then(|s| {
            let read = |k: &str| s.get(k).map(|v| whole(&v));
            match (read(BUDGET_KEY)?, read(SETTLE_KEY)?) {
                (Some(b), Some(m)) => Ok((b, m)),
                _ => Err(format!(
                    "no wake: WAKE_BUDGET or WAKE_SETTLE_MIN is not a whole number in {} or its override (settings get {BUDGET_KEY})",
                    s.conf_file(BUDGET_KEY).unwrap_or_default()
                )),
            }
        });
        Wake { limits, ledger }
    }

    /// `new` over the settings the environment names, `repo` the caller's checkout.
    pub fn from_env(repo: &Path) -> Wake {
        let s = Settings::from_env(repo);
        Wake::new(s.as_ref().map_err(String::as_str))
    }

    /// The budget in words, or why there is none.
    pub fn words(&self) -> Result<String, &str> {
        match &self.limits {
            Ok((n, min)) => Ok(format!("the wake budget is {n} per {min} min")),
            Err(e) => Err(e),
        }
    }

    /// The ledger's lines inside the settle window ending `now`.
    fn window(&self, now: i64, settle: u64) -> Vec<String> {
        let since =
            now.saturating_sub(i64::try_from(settle.saturating_mul(60)).unwrap_or(i64::MAX));
        std::fs::read_to_string(&self.ledger)
            .unwrap_or_default()
            .lines()
            .filter(|l| {
                l.split('\t')
                    .next()
                    .and_then(|t| t.parse::<i64>().ok())
                    .is_some_and(|t| t >= since)
            })
            .map(str::to_string)
            .collect()
    }

    /// How many may wake at `now`: none while `room_ok` says HOLD, else what the batch has left in
    /// the settle window; Err when the numbers cannot be read.
    pub fn room_at(&self, now: i64, room_ok: &dyn Fn() -> bool) -> Result<u64, String> {
        let (budget, settle) = self.limits.clone()?;
        if !room_ok() {
            return Ok(0);
        }
        Ok(budget.saturating_sub(self.window(now, settle).len() as u64))
    }

    /// `room_at` now, by fleet-assess.
    pub fn room(&self) -> Result<u64, String> {
        self.room_at(crate::now(), &assess_ok)
    }

    /// Take one wake for `who` waking `what` at `now`: Ok(true) and one line recorded when the
    /// batch has room, Ok(false) when it has none (HOLD or spent), Err on a fault (unreadable
    /// numbers, the ledger's dir, lock or write), so a caller tells a wait from a break. Under the
    /// ledger's lock, and the ledger keeps only the settle window, so it never grows; replaced
    /// whole (tmp + rename), so a reader never sees half a write.
    pub fn take_at(
        &self,
        who: &str,
        what: &str,
        now: i64,
        room_ok: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        let (_, settle) = self.limits.clone()?;
        let at = |e: std::io::Error| format!("wake ledger {}: {e}", self.ledger.display());
        let dir = self.ledger.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(at)?;
        let mut lock_path = self.ledger.clone().into_os_string();
        lock_path.push(".lock");
        let lock = std::fs::File::create(&lock_path).map_err(at)?;
        lock.lock().map_err(at)?;
        if self.room_at(now, room_ok)? == 0 {
            return Ok(false);
        }
        let mut tmp = self.ledger.clone().into_os_string();
        tmp.push(".tmp");
        let mut text = self.window(now, settle).join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{now}\t{who}\t{what}\n"));
        std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .and_then(|()| std::fs::rename(&tmp, &self.ledger))
            .map_err(at)?;
        Ok(true)
    }

    /// `take_at` now, by fleet-assess.
    pub fn take(&self, who: &str, what: &str) -> Result<bool, String> {
        self.take_at(who, what, crate::now(), &assess_ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wake(tag: &str, limits: Option<(u64, u64)>) -> (PathBuf, Wake) {
        let dir = std::env::temp_dir().join(format!("wake-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = Wake {
            limits: limits.ok_or_else(|| "no wake: not a whole number in /x/pace.conf".to_string()),
            ledger: dir.join("wake-pace/wakes"),
        };
        (dir, w)
    }

    const NOW: i64 = 100_000;
    const OK: &dyn Fn() -> bool = &|| true;

    #[test]
    fn a_batch_of_3_inside_the_settle_window_and_the_4th_refused() {
        // 2026-11-17: 22 at once
        let (dir, w) = wake("batch", Some((3, 5)));
        assert!(w.take_at("restore", "a", NOW, OK).unwrap());
        assert!(w.take_at("restore", "b", NOW, OK).unwrap());
        assert!(w.take_at("unpark", "c", NOW, OK).unwrap());
        assert_eq!(w.room_at(NOW, OK).unwrap(), 0);
        assert!(!w.take_at("restore", "d", NOW, OK).unwrap());
        let text = std::fs::read_to_string(&w.ledger).unwrap();
        assert_eq!(
            text,
            format!("{NOW}\trestore\ta\n{NOW}\trestore\tb\n{NOW}\tunpark\tc\n")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wake_older_than_the_window_no_longer_counts_and_the_ledger_drops_it() {
        let (dir, w) = wake("age", Some((3, 5)));
        std::fs::create_dir_all(w.ledger.parent().unwrap()).unwrap();
        std::fs::write(&w.ledger, format!("{}\trestore\told\n", NOW - 5 * 60 - 5)).unwrap();
        assert_eq!(w.room_at(NOW, OK).unwrap(), 3);
        assert!(w.take_at("restore", "new", NOW, OK).unwrap());
        let text = std::fs::read_to_string(&w.ledger).unwrap();
        assert!(!text.contains("old") && text.contains("new"), "{text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hold_leaves_no_room_whatever_the_batch_has_left() {
        let (dir, w) = wake("hold", Some((3, 5)));
        let hold: &dyn Fn() -> bool = &|| false;
        assert_eq!(w.room_at(NOW, hold).unwrap(), 0);
        assert!(!w.take_at("restore", "a", NOW, hold).unwrap());
        assert!(std::fs::read_to_string(&w.ledger)
            .unwrap_or_default()
            .is_empty());
        assert!(w.take_at("restore", "a", NOW, OK).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_number_wakes_nobody_and_names_the_conf() {
        let (dir, w) = wake("none", None);
        assert!(w.room_at(NOW, OK).unwrap_err().contains("/x/pace.conf"));
        assert!(
            w.take_at("restore", "a", NOW, OK).is_err(),
            "a fault, not a wait"
        );
        assert!(w.words().unwrap_err().contains("not a whole number"));
        assert!(!w.ledger.exists(), "a fault records nothing");
        assert_eq!((whole("1.5"), whole(""), whole("6")), (None, None, Some(6)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
