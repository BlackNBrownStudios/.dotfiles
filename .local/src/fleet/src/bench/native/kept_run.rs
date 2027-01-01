//! fleet-bench's kept reads: kpi, rules and ledger, plain or `--json`, answered from the last run of
//! the same verb and options. Each re-reads every outcome, the register's measures or the ledger's
//! sources, 1 to 2 minutes on the lease holder at load 30 (2026-12-08, ar-7988), while what they count
//! moves by the hour.
//!
//! Only the plain and `--json` reads are kept: every other option (`--check`, `--at`, `--trend`,
//! `--scenarios` ...) is a probe or a past time and runs now. `--live` runs the read now and keeps it.
//! A run that fails keeps nothing, so the next read runs again. Off the lease holder a BENCH_HOP_VERBS
//! read is the holder's answer instead ([`hop`]). `kept-step` refreshes one kept read in the
//! foreground ([`step_verb`]).

use super::io;
use super::{conf, kpi_run, ledger_run, reads, rules_run};
use agent_core::files::{self, Mode};
use fleet_base::kept::Tool;
use fleet_store::hosts;
use std::fs::{self, File};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// A kept read younger than this is the answer, with no refresh.
const FRESH_S: i64 = 600; // mechanism: the fleet-bench runner's cadence

/// kept-step refreshes a kept read this old, or never kept, one a sample pass.
const KEEP_S: i64 = 21600; // mechanism: six reads at one a 10-min pass all refresh within an hour, so missed passes still leave each under BENCH_KEPT_MAX_S

/// Seconds ssh to the holder may take to connect.
const HOP_CONNECT_S: &str = "3"; // mechanism: measured: a refused key answered in 0.53 s, 2026-12-16 (ar-10106); 3 s leaves 2 s of the 5 s for the holder's kept answer

/// The read made now, run in this process so its stdout can be kept.
const READ: Tool = Tool::new("fleet-bench-read", read_main);

/// `<verb> [option...]` read now, with its status: what a kept answer is the last run of.
fn read_main(args: &[String]) -> i32 {
    let (verb, rest) = match args.split_first() {
        Some((v, r)) => (v.as_str(), r),
        None => return 2,
    };
    let json = match rest {
        [] => false,
        [o] if o == "--json" => true,
        _ if verb == "kpi" => return kpi_run::kpi_read(rest),
        [o, ..] => {
            io::say(&format!("{verb}: unknown option {o}"));
            return 2;
        }
    };
    match verb {
        "kpi" => kpi_run::kpi_read(rest),
        "ledger" => ledger_run::print_counts(json),
        "rules" => rules_run::read(if json { "--json" } else { "" }),
        _ => {
            io::say(&format!("kept: {verb} is no kept verb"));
            2
        }
    }
}

/// The kept reads' settings.
struct Kept {
    dir: PathBuf,
    max_s: i64,
    wait_s: u64,
    hop: Vec<String>,
    verbs: Vec<String>,
}

impl Kept {
    fn from_conf() -> Kept {
        Kept {
            dir: PathBuf::from(conf::get("BENCH_KEPT_DIR")),
            max_s: conf::whole("BENCH_KEPT_MAX_S").unwrap_or(0),
            wait_s: conf::whole("BENCH_KEPT_WAIT_S").map_or(0, |w| w.max(0) as u64),
            hop: io::words(&conf::get("BENCH_HOP_VERBS")),
            verbs: io::words(&conf::get("BENCH_KEPT_VERBS")),
        }
    }

    /// `<dir>/<verb>[_json].out`.
    fn file(&self, verb: &str, json: bool) -> PathBuf {
        self.dir
            .join(format!("{verb}{}.out", if json { "_json" } else { "" }))
    }

    /// Whether reads are kept at all: none with BENCH_KEPT_MAX_S 0 (tests) or no dir to keep them in.
    fn on(&self) -> bool {
        self.max_s != 0 && fs::create_dir_all(&self.dir).is_ok()
    }
}

/// `p` with `.<tail>` after its name.
fn with(p: &Path, tail: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(format!(".{tail}"));
    PathBuf::from(s)
}

/// Its age in seconds; none when it is missing or dated ahead of now (no age to trust).
fn age_s(p: &Path) -> Option<i64> {
    let m = fs::metadata(p).and_then(|m| m.modified()).ok()?;
    let now = SystemTime::now();
    now.duration_since(m).ok().map(|d| d.as_secs() as i64)
}

/// The lock file beside a kept read, open; none when it cannot be made.
fn lock_file(f: &Path) -> Option<File> {
    File::create(with(f, "lock")).ok()
}

/// The kept output; on a terminal, how old it is on stderr (a reader of the JSON sees only it).
fn print(f: &Path, age: i64) {
    io::out(&fs::read_to_string(f).unwrap_or_default());
    if std::io::stderr().is_terminal() {
        let behind = if age < FRESH_S {
            ""
        } else {
            ", a fresh read runs behind"
        };
        let err = with(f, "err");
        let failed = if files::nonempty(&err) {
            format!(", the last refresh failed ({})", err.display())
        } else {
            String::new()
        };
        io::say(&format!(
            "kept {} min ago{behind}{failed}; --live reads now",
            age / 60
        ));
    }
}

/// `verb opts` as the read call takes them.
fn argv<'a>(verb: &'a str, opts: &'a [String]) -> Vec<&'a str> {
    std::iter::once(verb)
        .chain(opts.iter().map(String::as_str))
        .collect()
}

/// The read run now, its output kept in `f` when it exits 0, printed, and its status; its stderr
/// is written as it goes.
fn run_now(f: &Path, verb: &str, opts: &[String]) -> i32 {
    let r = READ.call(&argv(verb, opts)).run_shown();
    if r.rc == 0 {
        files::report_write(f, files::replace(f, &r.out));
        let _ = fs::remove_file(with(f, "err"));
    }
    io::out(&r.out);
    r.rc
}

/// The read run now and kept, its output only in the kept file. One that fails leaves its stderr
/// and output in `<f>.err`, which a read on a terminal names, and the next run that works removes it.
fn refresh(f: &Path, verb: &str, opts: &[String]) -> bool {
    let r = READ.call(&argv(verb, opts)).run();
    if r.rc == 0 {
        if !files::report_write(f, files::replace(f, &r.out)) {
            return false;
        }
        let _ = fs::remove_file(with(f, "err"));
        return true;
    }
    let err = with(f, "err");
    files::report_write(&err, files::replace(&err, r.err + &r.out));
    false
}

/// One refresh of the kept read, detached so this read returns now (setsid: a caller's timeout or
/// pipe closing does not end it). None starts while one holds the lock: the check here costs one
/// lock, where the started fleet-bench would read every setting to find the same.
fn behind(f: &Path, verb: &str, opts: &[String]) {
    let free = lock_file(f).is_some_and(|l| l.try_lock().is_ok());
    let Ok(exe) = fleet_base::checkout::own_exe() else {
        return;
    };
    if free {
        let _ = fleet_base::output(
            Command::new("setsid")
                .arg("-f")
                .arg(exe)
                .args(argv(verb, opts))
                .env("BENCH_KEPT_BEHIND", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }
}

/// The read as the lease holder answers it, from its own kept result, with its status. One that
/// cannot reach the holder (ssh 255) is "unreadable: <why>" and 2, in under HOP_CONNECT_S: this
/// machine's own full read of what the holder's record holds ran 35 s to print nothing but nulls
/// (ar-10106). The line goes to stdout, as fleet-dispatch's holder hop does, but to stderr on
/// `--json`, where a reader parses stdout.
fn hop(holder: &str, verb: &str, args: &[String]) -> i32 {
    let out = fleet_base::output(
        Command::new(hosts::host_run())
            .args([holder, "env", "BENCH_HOLDER_HOP=1", "fleet-bench", verb])
            .args(args)
            .env("FLEET_SSH_TIMEOUT", HOP_CONNECT_S)
            .stdin(Stdio::null()),
    );
    let (rc, stdout, err) = match out {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (127, String::new(), e.to_string()),
    };
    io::out(&stdout);
    let err = err.trim_end_matches('\n');
    if rc != hosts::SSH_LOST {
        if !err.is_empty() {
            fleet_base::stream::err_line(err);
        }
        return rc;
    }
    let group = hosts::Cfg::from_env().group;
    let (why, _) = hosts::ssh_why(holder, err, &group, hosts::agent_state);
    // a failure with no ssh line may be the holder's own command exiting 255: keep what it wrote
    if hosts::ssh_cause(err, &group) == hosts::SshCause::Unknown && !err.is_empty() {
        fleet_base::stream::err_line(err);
    }
    let line = format!("unreadable: {verb} answers on the fleet lease holder, and {why} (rc 255)");
    if args.iter().any(|a| a == "--json") {
        io::say(&line);
    } else {
        io::out(&(line + "\n"));
    }
    2
}

/// `<verb> [options] [--live]`: what the read prints, and its status, from the kept answer when it
/// has one.
pub(super) fn kept(verb: &str, args: &[String]) -> i32 {
    kept_with(&Kept::from_conf(), verb, args)
}

fn kept_with(k: &Kept, verb: &str, args: &[String]) -> i32 {
    let live = args.iter().any(|a| a == "--live");
    let opts: Vec<String> = args.iter().filter(|a| *a != "--live").cloned().collect();
    let behind_run = fleet_base::env_set("BENCH_KEPT_BEHIND").is_some();
    // a read off the holder is the holder's to answer, unless this is already the holder's own hop
    if !behind_run
        && fleet_base::env_set("BENCH_HOLDER_HOP").is_none()
        && k.hop.iter().any(|v| v == verb)
        && opts.iter().all(|o| o == "--json")
    {
        if let Some(h) = reads::holder_remote() {
            return hop(&h, verb, args);
        }
    }
    let now = || read_main(&fleet_base::call::strs(&argv(verb, &opts)));
    let json = match opts.as_slice() {
        [] => false,
        [o] if o == "--json" => true,
        _ => return now(),
    };
    if !k.on() {
        return now();
    }
    let f = k.file(verb, json);
    let Some(lock) = lock_file(&f) else {
        return now();
    };
    // the refresh behind: one at a time, and none while a read runs now (it keeps the same file)
    if behind_run {
        if lock.try_lock().is_ok() {
            refresh(&f, verb, &opts);
        }
        return 0;
    }
    if !live {
        if let Some(a) = age_s(&f).filter(|a| *a < k.max_s) {
            print(&f, a);
            if a >= FRESH_S {
                behind(&f, verb, &opts);
            }
            return 0;
        }
    }
    // nothing kept or too old: run it now, but after a read already running, whose result may
    // serve; --live waits on none: it runs now, whatever runs behind
    let _held = if live {
        lock.try_lock().ok().map(|_| lock)
    } else {
        files::flock_within(lock, Mode::Exclusive, k.wait_s)
            .ok()
            .flatten()
    };
    if !live {
        if let Some(a) = age_s(&f).filter(|a| *a < FRESH_S) {
            print(&f, a);
            return 0;
        }
    }
    run_now(&f, verb, &opts)
}

/// Seconds since the newer of the kept read and its failed refresh; BENCH_KEPT_MAX_S when neither
/// has an age (never tried, or dated ahead of now): as due as a read can be.
fn tried(k: &Kept, f: &Path) -> i64 {
    match (age_s(f), age_s(&with(f, "err"))) {
        (Some(a), Some(e)) => a.min(e),
        (a, e) => a.or(e).unwrap_or(k.max_s),
    }
}

/// The kept read kept-step refreshes: the one tried longest ago, once that is KEEP_S or it was never
/// tried; none of a BENCH_HOP_VERBS verb off the lease holder.
fn pick(k: &Kept, holder: bool) -> Option<(&str, bool)> {
    let mut best: Option<(&str, bool, i64)> = None;
    for v in &k.verbs {
        if !holder && k.hop.contains(v) {
            continue;
        }
        for json in [false, true] {
            let t = tried(k, &k.file(v, json));
            if t >= KEEP_S && best.is_none_or(|(_, _, b)| t > b) {
                best = Some((v, json, t));
            }
        }
    }
    best.map(|(v, j, _)| (v, j))
}

/// `fleet-bench kept-step`: one kept read refreshed in the foreground, from the sample pass (every
/// 10 min, on the lease holder) and from dotfiles-autopull's pass, on every machine. Otherwise only a
/// read refreshes a read, so one made once a day found its file past BENCH_KEPT_MAX_S and ran now:
/// kpi 37 s, ledger 18 s on the holder (ar-10065), rules --json 18 s and ledger 8.5 s off it
/// (ar-10317). A BENCH_HOP_VERBS read is kept only on the lease holder: off it the read is the
/// holder's answer, and with no holder known a local one prints nulls (ar-10106). A failed refresh
/// counts as a try (its .err), so a read that keeps failing waits its turn and does not hold the
/// others. Not detached: the runner's unit ends with the pass and takes its processes with it. No
/// timeout of its own: its caller bounds it.
pub(super) fn step_verb(_args: &[String]) -> i32 {
    let k = Kept::from_conf();
    if k.on() {
        step(&k, hosts::lease_held());
    }
    0
}

fn step(k: &Kept, holder: bool) {
    let Some((verb, json)) = pick(k, holder) else {
        return;
    };
    let f = k.file(verb, json);
    let opts: Vec<String> = if json {
        vec!["--json".into()]
    } else {
        Vec::new()
    };
    let name = argv(verb, &opts).join(" ");
    // held to the end: the lock is what keeps a second refresh of this file from starting
    let lock = lock_file(&f);
    if !lock.as_ref().is_some_and(|l| l.try_lock().is_ok()) {
        io::say(&format!(
            "kept: {name} is being read now; it waits for the next pass"
        ));
        return;
    }
    if refresh(&f, verb, &opts) {
        io::say(&format!("kept: {name} refreshed"));
    } else {
        io::say(&format!(
            "kept: the {name} refresh failed ({}); the last read stays",
            with(&f, "err").display()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;
    use std::time::Duration;

    fn kept_in(dir: &Path) -> Kept {
        Kept {
            dir: dir.to_path_buf(),
            max_s: 86400,
            wait_s: 0,
            hop: vec!["kpi".into()],
            verbs: vec!["kpi".into(), "ledger".into(), "rules".into()],
        }
    }

    fn aged(p: &Path, body: &str, secs: u64) {
        fs::write(p, body).unwrap();
        let f = File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs))
            .unwrap();
    }

    fn a(w: &[&str]) -> Vec<String> {
        fleet_base::call::strs(w)
    }

    #[test]
    fn a_fresh_kept_read_is_the_answer_and_runs_nothing() {
        let s = Scratch::new("kept-fresh");
        let k = kept_in(&s.0);
        aged(&k.file("ledger", false), "a=1\n", 60);
        let sc = Script::new();
        assert_eq!(kept_with(&k, "ledger", &[]), 0);
        assert_eq!(sc.count("fleet-bench-read"), 0);
        assert_eq!(sc.count("setsid"), 0);
    }

    #[test]
    fn an_older_kept_read_answers_and_starts_one_refresh_behind() {
        let s = Scratch::new("kept-stale");
        let k = kept_in(&s.0);
        aged(&k.file("rules", true), "{}\n", 3600);
        let sc = Script::new();
        sc.ok("setsid", "");
        assert_eq!(kept_with(&k, "rules", &a(&["--json"])), 0);
        assert_eq!(sc.count("fleet-bench-read"), 0);
        assert_eq!(sc.count("setsid"), 1);
    }

    #[test]
    fn a_read_past_the_max_or_live_runs_now_and_keeps_only_a_success() {
        let s = Scratch::new("kept-old");
        let k = kept_in(&s.0);
        let f = k.file("ledger", false);
        aged(&f, "old\n", 90000);
        let sc = Script::new();
        // a rule's last reply repeats, so both are scripted before the first read
        sc.on("fleet-bench-read", 0, "new\n", "")
            .on("fleet-bench-read", 3, "half\n", "");
        assert_eq!(kept_with(&k, "ledger", &[]), 0);
        assert_eq!(fs::read_to_string(&f).unwrap(), "new\n");
        assert_eq!(kept_with(&k, "ledger", &a(&["--live"])), 3);
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "new\n",
            "a failed read keeps nothing"
        );
    }

    #[test]
    fn an_option_past_json_runs_now_and_keeps_nothing() {
        let s = Scratch::new("kept-probe");
        let k = kept_in(&s.0);
        assert_eq!(
            kept_with(&k, "kpi", &a(&["--trend"])),
            2,
            "the read's own usage"
        );
        assert!(fs::read_dir(&s.0).unwrap().next().is_none());
    }

    #[test]
    fn the_holders_read_off_it_is_the_holders_answer_and_a_lost_ssh_says_why() {
        let s = Scratch::new("kept-hop");
        let k = kept_in(&s.0);
        let sc = Script::new();
        sc.ok("fleet-lease", "holder-box\n");
        sc.on(
            "fleet-host-run",
            255,
            "",
            "ssh: connect to host holder-box port 22: Connection refused\n",
        );
        assert_eq!(kept_with(&k, "kpi", &a(&["--json"])), 2);
        assert!(sc
            .log()
            .iter()
            .any(|l| l.contains("env BENCH_HOLDER_HOP=1 fleet-bench kpi --json")));
        assert!(sc
            .said()
            .iter()
            .any(|l| l.contains("unreadable: kpi answers on the fleet lease holder, and holder-box did not answer ssh (rc 255)")));
    }

    #[test]
    fn kept_step_refreshes_the_read_tried_longest_ago_and_off_the_holder_skips_kpi() {
        let s = Scratch::new("kept-step");
        let k = kept_in(&s.0);
        for v in ["kpi", "ledger", "rules"] {
            for j in [false, true] {
                aged(&k.file(v, j), "x\n", 30000);
            }
        }
        aged(&k.file("rules", true), "x\n", 40000);
        aged(&k.file("kpi", false), "x\n", 50000);
        assert_eq!(pick(&k, true), Some(("kpi", false)));
        assert_eq!(pick(&k, false), Some(("rules", true)));
        aged(&with(&k.file("rules", true), "err"), "boom\n", 60);
        assert_eq!(
            pick(&k, false),
            Some(("ledger", false)),
            "a failed try counts"
        );
        let sc = Script::new();
        sc.on("fleet-bench-read", 1, "", "boom\n");
        step(&k, false);
        assert_eq!(
            fs::read_to_string(with(&k.file("ledger", false), "err")).unwrap(),
            "boom\n"
        );
        assert!(sc
            .said()
            .iter()
            .any(|l| l.contains("kept: the ledger refresh failed")));
    }

    #[test]
    fn nothing_kept_is_due_at_once_and_a_fresh_set_picks_none() {
        let s = Scratch::new("kept-due");
        let k = kept_in(&s.0);
        assert_eq!(tried(&k, &k.file("kpi", false)), 86400);
        for v in ["kpi", "ledger", "rules"] {
            for j in [false, true] {
                aged(&k.file(v, j), "x\n", 60);
            }
        }
        assert_eq!(pick(&k, true), None);
    }

    #[test]
    fn no_refresh_starts_behind_while_one_holds_the_lock() {
        let s = Scratch::new("kept-locked");
        let k = kept_in(&s.0);
        let f = k.file("ledger", false);
        aged(&f, "a=1\n", 3600);
        let held = lock_file(&f).unwrap();
        held.try_lock().unwrap();
        let sc = Script::new();
        assert_eq!(
            kept_with(&k, "ledger", &[]),
            0,
            "the kept read still answers"
        );
        assert_eq!(sc.count("setsid"), 0);
    }

    #[test]
    fn a_failed_refresh_leaves_its_output_in_err_and_the_next_that_works_removes_it() {
        let s = Scratch::new("kept-err");
        let k = kept_in(&s.0);
        let (f, err) = (
            k.file("ledger", false),
            with(&k.file("ledger", false), "err"),
        );
        let sc = Script::new();
        sc.on("fleet-bench-read", 3, "half\n", "broke\n");
        sc.on("fleet-bench-read", 0, "ok\n", "");
        assert!(!refresh(&f, "ledger", &[]));
        assert_eq!(fs::read_to_string(&err).unwrap(), "broke\nhalf\n");
        assert!(!f.exists(), "a failed refresh keeps nothing");
        assert!(refresh(&f, "ledger", &[]));
        assert_eq!(fs::read_to_string(&f).unwrap(), "ok\n");
        assert!(!err.exists());
    }

    #[test]
    fn live_runs_now_under_a_held_lock_and_a_read_dated_ahead_is_no_answer() {
        let s = Scratch::new("kept-live");
        let k = kept_in(&s.0);
        let f = k.file("ledger", false);
        fs::write(&f, "ahead\n").unwrap();
        File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        assert_eq!(age_s(&f), None);
        let held = lock_file(&f).unwrap();
        held.try_lock().unwrap();
        let sc = Script::new();
        sc.on("fleet-bench-read", 0, "now\n", "");
        sc.on("fleet-bench-read", 0, "again\n", "");
        assert_eq!(kept_with(&k, "ledger", &a(&["--live"])), 0);
        assert_eq!(fs::read_to_string(&f).unwrap(), "now\n");
        drop(held);
        File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        assert_eq!(
            kept_with(&k, "ledger", &[]),
            0,
            "a read dated ahead runs now"
        );
        assert_eq!(fs::read_to_string(&f).unwrap(), "again\n");
    }

    #[test]
    fn a_probe_the_holders_own_hop_and_a_verb_off_the_hop_list_read_here() {
        let s = Scratch::new("kept-here");
        let k = kept_in(&s.0);
        aged(&k.file("ledger", false), "a=1\n", 60);
        let sc = Script::new();
        sc.ok("fleet-lease", "holder-box\n");
        assert_eq!(kept_with(&k, "ledger", &[]), 0, "ledger is no hop verb");
        assert_eq!(
            kept_with(&k, "kpi", &a(&["--trend"])),
            2,
            "a probe reads here"
        );
        sc.env("BENCH_HOLDER_HOP", "1");
        aged(&k.file("kpi", true), "{}\n", 60);
        assert_eq!(
            kept_with(&k, "kpi", &a(&["--json"])),
            0,
            "the holder's own hop"
        );
        assert_eq!(sc.count("fleet-host-run"), 0);
    }

    #[test]
    fn a_read_is_named_by_its_verb_and_a_kept_one_has_no_options_past_json() {
        assert_eq!(read_main(&a(&["ledger", "--bogus"])), 2);
        assert_eq!(read_main(&a(&["nope"])), 2);
    }
}
