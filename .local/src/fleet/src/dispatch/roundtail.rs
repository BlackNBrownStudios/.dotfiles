//! The tail of a start round (kicklaunch.rs start_round_run): the store push that carries its worker starts to
//! origin, each worker's one pull of them, then the round's `round steps:` line and record. It runs on a thread of
//! its own beside the rounds after it, and the pass waits for every tail once, at its end (`Tails::wait`). Why: each
//! round waited out its own push and pull, 30% of a round's seconds, before the next one picked
//! (razer round-steps.jsonl 2026-12-31, 323 rounds, ar-13229).

use super::{startfresh, sys};
use fleet_base::json::Value;
use fleet_base::said::{carried, kept, say};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

/// ROUND_STEPS_KEEP: the round-steps lines kept, trimmed to this once it is 100 over.
const ROUND_STEPS_KEEP: usize = 2000; // mechanism: rounds of 2 or more starts only, a day or more of them, a file of some 600 KB

/// A round's phases the pass waits out after its pick, and its tail's, which the next round runs beside.
const HELD: [&str; 3] = ["push_before", "launches", "finish"];
const TAIL: [&str; 2] = ["push_after", "pull"];

/// ROUND_STEPS_LOG: one line a round of 2 or more starts, which `stats --kick` reads; local, not in the synced
/// store, since a kick writes one every round.
fn round_steps_log() -> PathBuf {
    PathBuf::from(format!("{}/round-steps.jsonl", sys::state()))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the pushes and tails of one process share.
#[derive(Default)]
pub struct Pushes {
    /// When the last push that confirmed began. Never held through a push, so what an earlier one already carried
    /// waits on none that runs.
    pushed: Mutex<Option<Instant>>,
    /// Held through a push, as store-sync's own lock is, so the pushes that wait on one are answered by the next.
    pushing: Mutex<()>,
    /// One steps record at a time: the log's cut rewrites the file.
    record: Mutex<()>,
}

/// What a push that had to carry everything written by some moment came to.
#[derive(Debug, PartialEq)]
enum Pushed {
    /// A push begun since then already confirmed.
    Carried,
    Confirmed,
    Unsure,
}

impl Pushes {
    /// Get what this store held at `since` to origin: by a confirmed push begun after it, else by running `push`.
    fn push_since(&self, since: Instant, push: impl FnOnce() -> bool) -> Pushed {
        let carried = || lock(&self.pushed).is_some_and(|begun| begun >= since);
        if carried() {
            return Pushed::Carried;
        }
        let _one = lock(&self.pushing);
        if carried() {
            return Pushed::Carried; // by the push this one waited on
        }
        let begun = Instant::now();
        if !push() {
            return Pushed::Unsure;
        }
        *lock(&self.pushed) = Some(begun);
        Pushed::Confirmed
    }
}

/// A thread beside the pass, answering what it said.
pub(super) type Beside = JoinHandle<Vec<String>>;

/// Run `f` beside the pass. It prints nothing itself: what it says is handed to `say_ended`. Why: the pass beside it
/// runs verbs with the process's stderr pointed at a file (kept.rs), and a line printed then is lost into it.
pub(super) fn beside(f: impl FnOnce() + Send + 'static) -> Beside {
    std::thread::spawn(move || {
        // A thread that panics is named by the panic hook; what it said before is handed over all the same.
        kept(|| catch_unwind(AssertUnwindSafe(f))).1
    })
}

/// Say what a thread beside the pass said, once it has ended.
pub(super) fn say_ended(lines: &[String]) {
    for line in lines {
        let (tool, msg) = line.split_once(": ").unwrap_or((sys::TOOL, line));
        say(tool, msg);
    }
}

/// The tails of this process's rounds that still run.
#[derive(Default)]
pub struct Tails {
    pub(super) sync: Arc<Pushes>,
    running: Vec<Beside>,
}

impl Tails {
    /// Run a round's tail beside what the pass does next; one with nothing to carry to a worker ends here.
    pub(super) fn start(&mut self, tail: RoundTail) {
        let sync = self.sync.clone();
        if tail.pull.is_empty() {
            tail.run(&sync);
        } else {
            self.running.push(beside(move || tail.run(&sync)));
        }
    }

    /// Wait for every tail and say what each said; whether there was one.
    pub(super) fn wait(&mut self) -> bool {
        let any = !self.running.is_empty();
        say_ended(&self.ended());
        any
    }

    /// What every tail said, in the order they began, once each has ended.
    fn ended(&mut self) -> Vec<String> {
        self.running
            .drain(..)
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    }
}

/// The ends that wait nowhere else, a pass a TERM stopped or one under a runners hold: no tail is cut off by
/// the process's exit.
impl Drop for Tails {
    fn drop(&mut self) {
        self.wait();
    }
}

/// One round once its launches are finished: what its tail carries, and what its steps line says.
pub(super) struct RoundTail {
    /// When the last of its starts was recorded here, so a push begun after carries them all.
    pub since: Instant,
    /// Its worker starts, by slug and by host.
    pub post: Vec<String>,
    pub pull: BTreeMap<String, Vec<String>>,
    /// Its starts: (slug, host or `local`, launch seconds), in pick order.
    pub launches: Vec<(String, String, u64)>,
    pub pick: u64,
    pub phases: BTreeMap<&'static str, u64>,
    pub nested: bool,
}

impl RoundTail {
    fn run(mut self, sync: &Pushes) {
        let t = Instant::now();
        if !self.pull.is_empty() {
            round_push(
                sync,
                self.since,
                "after their starts",
                &self.post.join(" "),
                "its worker's pull below reads each one",
            );
        }
        self.phases.insert("push_after", t.elapsed().as_secs());
        let t = Instant::now();
        let pulls = round_pull(&self.pull);
        self.phases.insert("pull", t.elapsed().as_secs());
        self.say_steps(&pulls, sync);
    }

    /// lib/queue.sh:366 `round_steps_say` -- one `round steps:` line for the round: its starts, each phase's
    /// seconds, the slowest launch with its item and host, the slowest worker pull, and each host's slowest launch
    /// and pull (ar-9010). Rounds of 2 or more starts are kept in ROUND_STEPS_LOG for `stats --kick`, a serve's
    /// flagged nested: its seconds are also inside the outer round's launches.
    fn say_steps(&self, pulls: &BTreeMap<String, u64>, sync: &Pushes) {
        let steps = Steps {
            launches: &self.launches,
            pulls,
            pick: self.pick,
            rs: &self.phases,
        };
        say(sys::TOOL, &format!("round steps: {}", steps.line()));
        if self.launches.len() >= 2 {
            let ts = fleet_base::clock::local_iso(fleet_base::clock::now());
            let line = steps.record(&ts, self.nested).to_json();
            let _one = lock(&sync.record);
            round_steps_record(&round_steps_log(), &line);
        }
    }
}

/// lib/queue.sh:474 `round_push` <when> <slugs> <then> -- the one store push of a round's worker starts on its
/// side <when> of their launches, saying its seconds, and when it did not confirm, that origin may not hold
/// them and <then>. Nothing is pushed or said when a push begun after `since` already carried them.
pub(super) fn round_push(sync: &Pushes, since: Instant, when: &str, slugs: &str, then: &str) {
    let t = Instant::now();
    let pushed = sync.push_since(since, startfresh::store_push);
    let s = t.elapsed().as_secs();
    let line = match pushed {
        Pushed::Carried => return,
        Pushed::Confirmed => format!("start: store push for {slugs} {when}: {s}s"),
        Pushed::Unsure => format!("start: store push for {slugs} {when} did not confirm (exit or timeout) in {s}s, so origin may not hold them yet; {then}"),
    };
    say(sys::TOOL, &line);
}

/// lib/queue.sh:483 `round_pull` -- each worker a round's starts went to pulls its store once for all of them,
/// the workers at once, each saying its seconds; answers them by host for the round's steps line.
fn round_pull(pull: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, u64> {
    std::thread::scope(|s| {
        let pulls: Vec<_> = pull
            .iter()
            .map(|(host, slugs)| {
                s.spawn(carried(move || {
                    let t = Instant::now();
                    let items: Vec<&str> = slugs.iter().map(String::as_str).collect();
                    startfresh::worker_pull(host, &items);
                    let secs = t.elapsed().as_secs();
                    let line = format!(
                        "start: store pull on {host} for {}: {secs}s",
                        items.join(" ")
                    );
                    say(sys::TOOL, &line);
                    (host.clone(), secs)
                }))
            })
            .collect();
        pulls.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// What one round's steps line and record read: its picks' launches and pulls, and its phase seconds, the
/// `HELD` ones the pass waited out and the tail's, which ran beside the next round.
struct Steps<'a> {
    /// The round's starts: (slug, host or `local`, launch seconds), in pick order.
    launches: &'a [(String, String, u64)],
    pulls: &'a BTreeMap<String, u64>,
    pick: u64,
    rs: &'a BTreeMap<&'static str, u64>,
}

impl Steps<'_> {
    fn phase(&self, p: &str) -> u64 {
        self.rs.get(p).copied().unwrap_or(0)
    }

    /// The seconds the round held the pass: its tail's are none of them.
    fn total(&self) -> u64 {
        self.pick + HELD.iter().map(|p| self.phase(p)).sum::<u64>()
    }

    /// The slowest launch, the first of a tie.
    fn slowest(&self) -> Option<(&str, &str, u64)> {
        self.launches
            .iter()
            .reduce(|a, b| if b.2 > a.2 { b } else { a })
            .map(|(i, h, s)| (i.as_str(), h.as_str(), *s))
    }

    /// Each host's slowest launch.
    fn by_host(&self) -> BTreeMap<&str, u64> {
        let mut hl: BTreeMap<&str, u64> = BTreeMap::new();
        for (_, h, s) in self.launches {
            let e = hl.entry(h).or_insert(*s);
            *e = (*e).max(*s);
        }
        hl
    }

    /// The `round steps:` line, as `kick steps:` is a kick's.
    fn line(&self) -> String {
        let mut line = format!(
            "{} starts, pick {}s, push before {}s, launches {}s",
            self.launches.len(),
            self.pick,
            self.phase("push_before"),
            self.phase("launches")
        );
        if let Some((slug, host, _)) = self.slowest() {
            line += &format!(" (slowest {slug} on {host})");
        }
        line += &format!(
            ", finish {}s; {}s in all; beside the next round: push after {}s, pull {}s",
            self.phase("finish"),
            self.total(),
            self.phase("push_after"),
            self.phase("pull")
        );
        if let Some((h, _)) = self
            .pulls
            .iter()
            .reduce(|a, b| if b.1 > a.1 { b } else { a })
        {
            line += &format!(" (slowest {h})");
        }
        let by: Vec<String> = self
            .by_host()
            .iter()
            .map(|(h, s)| format!("launch {h} {s}s"))
            .chain(self.pulls.iter().map(|(h, s)| format!("pull {h} {s}s")))
            .collect();
        if !by.is_empty() {
            line += &format!("; by host: {}", by.join(", "));
        }
        line
    }

    /// The record `stats --kick` reads: {ts, starts, secs, phases, nested, launch, pull, slowest}.
    fn record(&self, ts: &str, nested: bool) -> Value {
        let n = |s: u64| Value::Num(s as f64);
        let hosts =
            |m: Vec<(&str, u64)>| Value::obj(m.into_iter().map(|(h, s)| (h, n(s))).collect());
        let mut ph = vec![("pick", n(self.pick))];
        ph.extend(HELD.iter().chain(&TAIL).map(|p| (*p, n(self.phase(p)))));
        let (si, sh, ss) = self.slowest().unwrap_or(("", "", 0));
        Value::obj(vec![
            ("ts", Value::Str(ts.to_owned())),
            ("starts", n(self.launches.len() as u64)),
            ("secs", n(self.total())),
            ("phases", Value::obj(ph)),
            ("nested", Value::Bool(nested)),
            ("launch", hosts(self.by_host().into_iter().collect())),
            (
                "pull",
                hosts(self.pulls.iter().map(|(h, s)| (h.as_str(), *s)).collect()),
            ),
            (
                "slowest",
                Value::obj(vec![
                    ("item", Value::Str(si.to_owned())),
                    ("host", Value::Str(sh.to_owned())),
                    ("secs", n(ss)),
                ]),
            ),
        ])
    }
}

/// lib/queue.sh:401 `round_steps_record` -- append the round's line, cut to ROUND_STEPS_KEEP lines once it is 100
/// over; a failed write is no failure of the round.
fn round_steps_record(log: &Path, line: &str) {
    use std::io::Write;
    let appended = log
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)?;
            writeln!(f, "{line}")
        });
    if appended.is_err() {
        let at = log.display();
        say(
            sys::TOOL,
            &format!("round steps: cannot append to {at}, so stats --kick will not see this round"),
        );
        return;
    }
    let Ok(text) = std::fs::read_to_string(log) else {
        return;
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= ROUND_STEPS_KEEP + 100 {
        return;
    }
    let kept = lines[lines.len() - ROUND_STEPS_KEEP..].join("\n") + "\n";
    let _ = super::headroom::write_file(&log.to_string_lossy(), &kept);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_tail_runs_beside_what_follows_it_and_the_wait_sees_it_done() {
        let mut tails = Tails::default();
        assert!(!tails.wait()); // NEGATIVE CONTROL: no tail, no wait to name
        let (go, gate) = channel::<()>();
        let (done, ended) = channel();
        // The tail ends only once what follows it has run: a start that waited its tail out would never return.
        tails.running.push(beside(move || {
            gate.recv().unwrap();
            done.send(()).unwrap();
        }));
        assert!(ended.try_recv().is_err());
        go.send(()).unwrap();
        assert!(tails.wait());
        assert!(ended.try_recv().is_ok());
    }

    #[test]
    fn a_tail_prints_nothing_itself_and_hands_its_lines_to_the_wait_in_order() {
        let mut tails = Tails::default();
        tails.running.push(beside(|| {
            say("t", "one");
            std::thread::scope(|s| {
                s.spawn(carried(|| say("t", "its pull")));
            });
        }));
        tails.running.push(beside(|| {
            say("t", "two");
            panic!("a tail's own panic keeps what it said");
        }));
        assert_eq!(tails.ended(), ["t: one", "t: its pull", "t: two"]);
        assert!(tails.ended().is_empty()); // NEGATIVE CONTROL: each line is handed over once
    }

    #[test]
    fn a_dropped_pass_waits_for_its_tails() {
        let (done, ended) = channel();
        let mut tails = Tails::default();
        tails.running.push(beside(move || done.send(()).unwrap()));
        drop(tails);
        assert!(ended.try_recv().is_ok());
    }

    #[test]
    fn a_confirmed_push_carries_what_was_written_before_it_began_and_no_more() {
        let sync = Pushes::default();
        let read = Instant::now();
        // NEGATIVE CONTROL: a push that did not confirm carries nothing, so the next one runs
        assert_eq!(sync.push_since(read, || false), Pushed::Unsure);
        assert_eq!(sync.push_since(read, || true), Pushed::Confirmed);
        assert_eq!(
            sync.push_since(read, || panic!("pushed again")),
            Pushed::Carried
        );
        // NEGATIVE CONTROL: what was written once that push had begun needs one of its own
        let begun = lock(&sync.pushed).unwrap();
        let later = begun + std::time::Duration::from_nanos(1);
        assert_eq!(sync.push_since(later, || true), Pushed::Confirmed);
    }

    #[test]
    fn what_a_push_already_carried_waits_on_no_push_that_runs() {
        let sync = Pushes::default();
        let read = Instant::now();
        assert_eq!(sync.push_since(read, || true), Pushed::Confirmed);
        // The next push is still running: a check that waited on it would never return.
        let nested = || {
            assert_eq!(sync.push_since(read, || false), Pushed::Carried);
            true
        };
        assert_eq!(sync.push_since(Instant::now(), nested), Pushed::Confirmed);
    }

    #[test]
    fn the_steps_line_names_the_slowest_launch_and_pull_and_each_host() {
        let rs: BTreeMap<&'static str, u64> = [
            ("push_before", 2),
            ("launches", 30),
            ("finish", 1),
            ("push_after", 3),
            ("pull", 9),
        ]
        .into_iter()
        .collect();
        let pulls: BTreeMap<String, u64> = [("w1".to_string(), 9)].into_iter().collect();
        let launches = [("a", "local", 12), ("b", "w1", 30), ("c", "w1", 20)]
            .map(|(i, h, s)| (i.to_owned(), h.to_owned(), s));
        let steps = Steps {
            launches: &launches,
            pulls: &pulls,
            pick: 5,
            rs: &rs,
        };
        assert_eq!(
            steps.line(),
            "3 starts, pick 5s, push before 2s, launches 30s (slowest b on w1), finish 1s; 38s in all; beside the next round: push after 3s, pull 9s (slowest w1); by host: launch local 12s, launch w1 30s, pull w1 9s"
        );
        let rec = steps.record("2026-12-30T10:00:00+00:00", false).to_json();
        assert!(rec.starts_with(r#"{"ts":"2026-12-30T10:00:00+00:00","starts":3,"secs":38,"phases":{"pick":5,"push_before":2"#), "{rec}");
        assert!(rec.contains(r#""launch":{"local":12,"w1":30},"pull":{"w1":9},"slowest":{"item":"b","host":"w1","secs":30}"#), "{rec}");
        // NEGATIVE CONTROL: a round with no pull names no slowest pull
        let none = BTreeMap::new();
        let bare = Steps {
            pulls: &none,
            ..steps
        };
        assert!(!bare.line().contains("(slowest w1)"));
    }

    #[test]
    fn the_steps_log_is_cut_to_its_keep_once_it_is_100_over() {
        let dir = std::env::temp_dir().join(format!("roundtail-steps-{}", std::process::id()));
        let log = dir.join("round-steps.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        for k in 0..=ROUND_STEPS_KEEP + 100 {
            round_steps_record(&log, &format!("{{\"k\":{k}}}"));
        }
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), ROUND_STEPS_KEEP);
        assert_eq!(
            text.lines().last().unwrap(),
            format!("{{\"k\":{}}}", ROUND_STEPS_KEEP + 100)
        );
        // NEGATIVE CONTROL: a log under the mark keeps every line
        let short = dir.join("short.jsonl");
        round_steps_record(&short, "{}");
        assert_eq!(std::fs::read_to_string(&short).unwrap(), "{}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
