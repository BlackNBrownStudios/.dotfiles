//! The cap on how many commands `System` has alive at once (`limit_children`), split from
//! `session_actions.rs` for its size.

use std::process::Output;
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{Fail, Failure};

/// How many commands `System` has running, capped once by `limit_children`.
pub(super) static CHILDREN: OnceLock<Arc<Slots>> = OnceLock::new();

/// agent-web calls this once at start: from then on at most `max` commands `System` started are
/// alive at once, server-wide. A command past `answer_within` is left running and keeps its slot
/// until it ends, so reads retried under load wait for one instead of starting another beside it:
/// unbounded, every timed-out read, refresh and warm step ran on behind the next, and agent-web
/// reached 77 processes and 3.1 GB until systemd-oomd killed it (2026-12-28, ar-11780). A command
/// that gets no slot within its limit is not run, and says so; one that never ends gives its slot
/// back after `CHILD_HOLD`.
pub fn limit_children(max: usize) {
    let _ = CHILDREN.set(Slots::new(max, CHILD_HOLD));
}

/// How long a command past its limit keeps its slot. Over 6 times the slowest read seen under load
/// (agent-queue's list, about 50 s on 2026-12-06, see `RUN_MAX`), so only a command that will not end
/// loses it, and 8 hung ones free their slots within 10 minutes instead of never.
// limit(load): a hung command's hold on the others; it runs on, unkilled
const CHILD_HOLD: Duration = Duration::from_secs(600);

/// A count of live children, at most `max`, each held at most `hold` past its answer.
pub(super) struct Slots {
    max: usize,
    hold: Duration,
    running: Mutex<usize>,
    freed: Condvar,
}

/// One child's place in `Slots`, given back when it drops: after the child is reaped.
pub(super) struct Slot(Arc<Slots>);

impl Slots {
    pub(super) fn new(max: usize, hold: Duration) -> Arc<Self> {
        Arc::new(Self {
            max: max.max(1),
            hold,
            running: Mutex::new(0),
            freed: Condvar::new(),
        })
    }

    /// A slot, waiting for one at most `within` (none: until one frees).
    fn take(self: &Arc<Self>, within: Option<Duration>) -> Option<Slot> {
        let full = |n: &mut usize| *n >= self.max;
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let mut running = match within {
            None => self
                .freed
                .wait_while(running, full)
                .unwrap_or_else(|e| e.into_inner()),
            Some(t) => {
                let (g, _) = self
                    .freed
                    .wait_timeout_while(running, t, full)
                    .unwrap_or_else(|e| e.into_inner());
                g
            }
        };
        if *running >= self.max {
            return None;
        }
        *running += 1;
        Some(Slot(Arc::clone(self)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
        *running -= 1;
        self.0.freed.notify_one();
    }
}

/// A place in `slots` for `cmd`, waited for within `limit`, and what is left of `limit` after the
/// wait. No slots: no place is needed. None free within `limit`: `cmd` is not run.
pub(super) fn place(
    slots: Option<&Arc<Slots>>,
    cmd: &str,
    limit: Option<Duration>,
) -> Result<(Option<Slot>, Option<Duration>), Failure> {
    let Some(slots) = slots else {
        return Ok((None, limit));
    };
    let asked = Instant::now();
    let slot = slots.take(limit).ok_or_else(|| {
        Failure::new(
            Fail::NotRun,
            format!(
                "{cmd}: not run: {} commands were still running after {} s; read again",
                slots.max,
                limit.unwrap_or_default().as_secs()
            ),
        )
    })?;
    Ok((Some(slot), limit.map(|l| l.saturating_sub(asked.elapsed()))))
}

/// The answer for `cmd`, still running at `limit`. It runs on and keeps its slot until it ends, or
/// for its slots' `hold` at most: then the slot is given back with a journal line naming it, so
/// commands that never end (a lock never got, a host that stopped answering) cannot hold every slot
/// for good. Nothing is killed (`answer_within`).
pub(super) fn left_running(
    cmd: &str,
    limit: Duration,
    slot: Option<Slot>,
    done: mpsc::Receiver<std::io::Result<Output>>,
) -> Failure {
    if let Some(slot) = slot {
        let cmd = cmd.to_owned();
        std::thread::spawn(move || {
            let hold = slot.0.hold;
            if done.recv_timeout(hold.saturating_sub(limit)).is_err() {
                eprintln!(
                    "hub-core: {cmd}: still running after {} s; its slot is given back",
                    hold.as_secs()
                );
            }
            drop(slot);
        });
    }
    Failure::new(
        Fail::TimedOut,
        format!(
            "{cmd}: no answer in {} s; it was left running, so read again for its result",
            limit.as_secs()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{argv, exec_capped};
    use super::*;

    #[test]
    fn a_command_past_its_limit_keeps_its_slot_until_it_ends_and_no_more_run_at_once() {
        let slots = Slots::new(2, Duration::from_secs(30));
        let limit = Some(Duration::from_millis(300));
        // Two left running at the limit fill both slots, so a third is not run.
        let slow = argv(&["sh", "-c", "sleep 2"]);
        for _ in 0..2 {
            let e = exec_capped(&slow, None, limit, None, Some(&slots)).unwrap_err();
            assert_eq!(e.kind, Fail::TimedOut, "{e:?}");
        }
        let quick = argv(&["sh", "-c", "echo ok"]);
        let e = exec_capped(&quick, None, limit, None, Some(&slots)).unwrap_err();
        assert_eq!(e.kind, Fail::NotRun, "{e:?}");
        assert!(e.words.contains("2 commands were still running"), "{e:?}");
        // Once they end, their slots are free again.
        let out = exec_capped(
            &quick,
            None,
            Some(Duration::from_secs(10)),
            None,
            Some(&slots),
        );
        assert_eq!(String::from_utf8_lossy(&out.unwrap().stdout), "ok\n");
        // Many at once never run more than the cap: each counts the live ones as it starts.
        let dir = std::env::temp_dir().join(format!("slots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let count = "d=$(mktemp -d -p \"$1\"); ls \"$1\" | wc -l; sleep 0.2; rmdir \"$d\"";
        let live = argv(&["sh", "-c", count, "sh", dir.to_str().unwrap()]);
        let seen: Vec<usize> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..6)
                .map(|_| {
                    s.spawn(|| {
                        let out = exec_capped(
                            &live,
                            None,
                            Some(Duration::from_secs(30)),
                            None,
                            Some(&slots),
                        );
                        String::from_utf8_lossy(&out.unwrap().stdout)
                            .trim()
                            .parse::<usize>()
                            .unwrap()
                    })
                })
                .collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen.iter().all(|n| (1..=2).contains(n)), "{seen:?}");
    }

    #[test]
    fn a_command_that_never_ends_gives_its_slot_back_after_the_hold() {
        let slots = Slots::new(1, Duration::from_millis(600));
        let limit = Some(Duration::from_millis(200));
        let hung = argv(&["sh", "-c", "sleep 5"]);
        let e = exec_capped(&hung, None, limit, None, Some(&slots)).unwrap_err();
        assert_eq!(e.kind, Fail::TimedOut, "{e:?}");
        // Held: the next command is not run. Past the hold: it runs while the hung one runs on.
        let quick = argv(&["sh", "-c", "echo ok"]);
        let e = exec_capped(&quick, None, limit, None, Some(&slots)).unwrap_err();
        assert_eq!(e.kind, Fail::NotRun, "{e:?}");
        let out = exec_capped(
            &quick,
            None,
            Some(Duration::from_secs(3)),
            None,
            Some(&slots),
        );
        assert_eq!(String::from_utf8_lossy(&out.unwrap().stdout), "ok\n");
    }
}
