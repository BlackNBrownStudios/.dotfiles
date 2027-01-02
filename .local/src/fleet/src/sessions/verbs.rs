//! fleet-sessions' verbs, all served in process over one Conf (conf.rs): the views of the state
//! document (views.rs), the shepherd ledger and the labels (shepherd marks.rs), and the passes (driver/).
//! `store` is the pass's own child and the single reads the tests call (cli.rs).

use super::driver::{self, Mode};
use super::views::{self, Shown};
use super::{cli, close as chain, conf::Conf, gone_coordinators, held};
use crate::shepherd::marks::{Ledger, Live, Refused};
use agent_core::seglog;
use fleet_base::clock::now;
use std::io::Write;
use std::process::{Command, Stdio};

/// What `fleet-sessions --help` prints.
const SYNOPSIS: &str = include_str!("usage.txt");
const VERBS: &str = "--fresh|--json|--write|mark|escalate|label|tick|explain|close|stages|gone-coordinators|gate-run";
/// A call no verb takes.
const EX_USAGE: i32 = 2; // mechanism: the usage exit the ledger verbs refuse with too

pub fn main(args: &[String]) -> i32 {
    let verb = args.first().map_or("", String::as_str);
    let words = args.get(1..).unwrap_or(&[]);
    if verb == "store" {
        return cli::run(words);
    }
    // A verb's --help is the usage, before the verb reads its arguments: `escalate --help` died on an
    // unset word in escalate (ar-9604). stages passes it on to fleet-stages.py, which has its own.
    let help = |w: &str| matches!(w, "-h" | "--help");
    if help(verb) || (verb != "stages" && words.first().is_some_and(|w| help(w))) {
        print!("{SYNOPSIS}");
        return 0;
    }
    // gate-run reads no conf: it only marks a run (waits.rs marked_run).
    if verb == "gate-run" {
        return gate_run(words);
    }
    // Nor does gone-coordinators: a setting it never uses would exit 1 here, its "a coordinator is gone".
    if verb == "gone-coordinators" {
        return shown(&gone_coordinators::probe(now()));
    }
    // --fresh runs the pass whatever it is before: the table, --json or --write.
    let (verb, words) = match (verb, words.first()) {
        ("--fresh", Some(v)) => (v.as_str(), &words[1..]),
        _ => (verb, words),
    };
    let op: fn(&Conf, &[String]) -> i32 = match verb {
        "" => |c, _| list(c),
        "--fresh" => |c, _| pass(c, "", Mode::Rows),
        "--json" => |c, _| pass(c, "", Mode::Json),
        "--write" => |c, _| pass(c, "", Mode::Write),
        "tick" => |c, _| pass(c, "", Mode::Tick),
        "explain" => |c, w| {
            let who = w.first().map_or("", String::as_str);
            shown(&views::explain(&c.state, who, now()))
        },
        "close" => close,
        "stages" => stages,
        "mark" => mark,
        "escalate" => |c, w| as_holder(c, "escalate", w),
        "label" => |c, w| ledger(c, "label", w),
        v => {
            eprintln!("fleet-sessions: unknown verb: {v} ({VERBS})");
            return EX_USAGE;
        }
    };
    match Conf::load() {
        Ok(conf) => op(&conf, words),
        Err(rc) => rc,
    }
}

/// A view's lines on their streams, and its exit code.
fn shown(s: &Shown) -> i32 {
    for l in &s.err {
        eprintln!("{l}");
    }
    if !s.out.is_empty() {
        fleet_base::call::emit(s.out.join("\n"));
    }
    s.code
}

/// A call's exit code, or 2 once why it was refused is said.
fn said(done: Result<i32, String>) -> i32 {
    done.unwrap_or_else(|why| {
        eprintln!("{why}");
        EX_USAGE
    })
}

fn pass(conf: &Conf, close_self: &str, mode: Mode) -> i32 {
    driver::run(&conf.driver(close_self), mode).unwrap_or_else(|why| {
        eprintln!("fleet-sessions: {why}");
        1
    })
}

/// The bare table from the state document, the one every view reads, so it costs no pass. A worker runs
/// no timer, and its own pass is blind (held::on_worker): only the lease holder's push helps.
fn list(conf: &Conf) -> i32 {
    let worker = held::on_worker(&conf.state);
    shown(&views::list_view(
        &conf.state,
        conf.stale_secs(),
        &conf.order,
        worker,
        now(),
    ))
}

/// `close [--json]`, the verdicts of the document `tick` wrote a minute ago; `close --self [SID]`, this
/// session's own: on a worker from the lease holder's document (held.rs), else this machine's tick
/// when that says now, else a fresh pass, so a PR that merged a minute ago counts.
fn close(conf: &Conf, words: &[String]) -> i32 {
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    if word(0) == "--judge" {
        return said(judge(conf, word(1)));
    }
    if word(0) != "--self" {
        let json = word(0) == "--json";
        return shown(&views::close_view(
            &conf.state,
            conf.stale_secs(),
            json,
            now(),
        ));
    }
    let who = Some(word(1)).filter(|w| !w.is_empty()).unwrap_or("self");
    let live = Live::read(&conf.panel);
    let me = match live.resolve(who) {
        Ok(me) => me,
        Err(Refused(_, why)) => {
            eprintln!("{why}");
            return EX_USAGE;
        }
    };
    if held::on_worker(&conf.state) {
        return shown(&held::close_self(conf, &me, &live.rows));
    }
    match held::ticked(conf, &me, &live.rows) {
        Some(now) => shown(&now),
        None => pass(conf, &me, Mode::Close),
    }
}

/// `close --judge [SID]`: each JSON row on stdin out with its `pct` and `close`, as SID asking about
/// itself when one is named. fleet-close-diff runs two versions' over the same rows, so a change to
/// what it reads or prints breaks a comparison across it. Text that stops being JSON exits 1, after
/// the rows before it.
fn judge(conf: &Conf, sid: &str) -> Result<i32, String> {
    let text = std::io::read_to_string(std::io::stdin()).map_err(|e| format!("stdin: {e}"))?;
    Ok(judged(&text, &conf.verdict(sid)?))
}

/// `judge` over the rows in `text`, its exit code.
fn judged(text: &str, cfg: &chain::Cfg) -> i32 {
    let (rows, failed) = chain::add_all(text, cfg);
    rows.iter().for_each(fleet_base::call::emit);
    failed.map_or(0, |why| {
        eprintln!("fleet-sessions: close --judge: {why}");
        1
    })
}

/// watch.log, every machine's lines in time order, replayed over a window by fleet-stages.py.
fn stages(conf: &Conf, words: &[String]) -> i32 {
    let log = match seglog::watch_log(&conf.ledger.dir).read() {
        Ok(text) => text,
        // The script's own help needs no log.
        Err(_) if words.iter().any(|w| matches!(w.as_str(), "-h" | "--help")) => String::new(),
        Err(e) => {
            eprintln!("fleet-sessions: stages: watch.log: {e}");
            return 1;
        }
    };
    let mut log = seglog::by_stamp(log.lines(), seglog::WATCH_STAMP).join("\n");
    log.push('\n');
    let mut cmd = Command::new("python3");
    cmd.arg(conf.local.join("lib/fleet-stages.py"))
        .arg("--log")
        .arg("/dev/stdin")
        .arg("--state")
        .arg(&conf.state)
        .args(words)
        .stdin(Stdio::piped());
    let ran = fleet_base::spawn(&mut cmd).and_then(|mut child| {
        if let Some(mut w) = child.stdin.take() {
            // One that stops before it reads the log (a bad argument) says why by its exit code.
            let _ = w.write_all(log.as_bytes());
        }
        child.wait()
    });
    match ran {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("fleet-sessions: stages: {e}");
            1
        }
    }
}

/// `mark <sid> <fact>`; a flag where the sid goes is refused, so a retired `mark --close` call
/// cannot record a nudge for a session named `--close`. The close claim is the shepherd's, in process.
fn mark(conf: &Conf, words: &[String]) -> i32 {
    if words.first().is_some_and(|w| w.starts_with('-')) {
        eprintln!("usage: fleet-sessions mark <sid> <fact>");
        return EX_USAGE;
    }
    as_holder(conf, "mark", words)
}

/// A ledger write is the shepherd acting: only the pass holding its lease may (fleet-shepherd holds).
fn as_holder(conf: &Conf, op: &str, words: &[String]) -> i32 {
    match fleet_base::status(Command::new(conf.local.join("bin/fleet-shepherd")).arg("holds")) {
        Ok(s) if s.success() => ledger(conf, op, words),
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("fleet-sessions: fleet-shepherd holds: {e}");
            1
        }
    }
}

/// The ledger verb `op` (shepherd marks.rs, where each rule and its why live); a call missing its words says its
/// usage and exits 2.
pub(super) fn ledger(conf: &Conf, op: &str, words: &[String]) -> i32 {
    let l = conf.ledger();
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    if op == "label" {
        let live = Live::read(&conf.panel);
        return match l.label(word(0), words.get(1..).unwrap_or(&[]), &live) {
            Ok(labels) => {
                fleet_base::call::emit(labels);
                0
            }
            Err(why) => refused(why),
        };
    }
    let usage = match op {
        "mark-close" => "store mark-close <sid>",
        "mark-release" => "store mark-release <sid>",
        "mark" => "mark <sid> <fact>",
        "nudged" => "store nudged <sid> <fact>",
        "escalated" => "store escalated <sid> <fact>",
        _ => "escalate <sid> <fact>",
    };
    let (sid, fact) = (word(0), word(1));
    if sid.is_empty() || (fact.is_empty() && !matches!(op, "mark-close" | "mark-release")) {
        eprintln!("usage: fleet-sessions {usage}");
        return EX_USAGE;
    }
    if let Some(on) = recorded(&l, op, sid, fact) {
        return i32::from(!on);
    }
    let done = match op {
        "mark-close" => l.mark_close(sid, now()),
        "mark-release" => l.mark_release(sid, now()),
        "mark" => l.mark(sid, fact, now()),
        _ => match crate::bench_store::bench_write_dir() {
            Ok(bench) => l.escalate(sid, fact, &bench, now()).and_then(|()| {
                match crate::shepherd::marks::human_finding(sid, fact) {
                    Some(key) => crate::shepherd::capacity::file_row(key, &bench, now())
                        .map_err(|why| Refused(1, format!("fleet-sessions: {why}"))),
                    None => Ok(()),
                }
            }),
            Err(why) => Err(Refused(1, why)),
        },
    };
    done.map_or_else(refused, |()| 0)
}

/// Whether the ledger holds `fact` for `sid`, for the two verbs that only ask; None for one that writes.
fn recorded(l: &Ledger, op: &str, sid: &str, fact: &str) -> Option<bool> {
    match op {
        "nudged" => Some(l.nudged(sid, fact)),
        "escalated" => Some(l.escalated(sid, fact)),
        _ => None,
    }
}

/// True when `cap` is a non-zero timeout(1) duration (30m, 6h, 1d, 1.5h): timeout reads a zero one as no
/// limit, which would leave the mark trusted for ever.
fn cap_ok(cap: &str) -> bool {
    let num = cap.strip_suffix(&['s', 'm', 'h', 'd'][..]).unwrap_or(cap);
    let (whole, frac) = num.split_once('.').unwrap_or((num, "0"));
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && digits(frac) && num.bytes().any(|b| (b'1'..=b'9').contains(&b))
}

/// `gate-run <cap> <command...>`: mark a background shell as the long test run a PR's gate asks for (a
/// restore drill over ssh, a soak, a 6h fsck; home-config #2710) that no time-use.conf line names, so the
/// row reads it as the open job `marked` (waits.rs marked_run) and WORKING past FLEET_SHELL_STALE_MIN, never as
/// a queue gate. The command runs under `timeout <cap>` as a child, never by exec, so this argv stays in
/// /proc for the whole run and a marked shell cannot outlive its cap. Exit: the command's status, 124 at the
/// cap (timeout's), 2 usage.
fn gate_run(words: &[String]) -> i32 {
    let Some((cap, cmd)) = words.split_first().filter(|(_, c)| !c.is_empty()) else {
        eprintln!("usage: fleet-sessions gate-run <cap> <command> [args...]");
        return EX_USAGE;
    };
    if !cap_ok(cap) {
        eprintln!(
            "fleet-sessions gate-run: cap '{cap}' is not a non-zero timeout duration (30m, 6h, 1d)"
        );
        return EX_USAGE;
    }
    match fleet_base::status(Command::new("timeout").arg(cap).args(cmd)) {
        Ok(s) => {
            use std::os::unix::process::ExitStatusExt;
            s.code()
                .or_else(|| s.signal().map(|n| 128 + n))
                .unwrap_or(1)
        }
        Err(e) => {
            eprintln!("fleet-sessions: gate-run: timeout: {e}");
            127
        }
    }
}

fn refused(Refused(code, why): Refused) -> i32 {
    if !why.is_empty() {
        eprintln!("{why}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::Value;

    #[test]
    fn a_verbs_help_is_the_usage_and_an_unknown_verb_is_refused() {
        let run = |a: &[&str]| main(&fleet_base::call::strs(a));
        for a in [
            &["--help"][..],
            &["-h"],
            &["escalate", "--help"],
            &["tick", "-h"],
        ] {
            assert_eq!(run(a), 0, "{a:?}");
        }
        assert_eq!(run(&["nope"]), EX_USAGE);
        assert_eq!(run(&["--fresh", "nope"]), EX_USAGE);
        // the shepherd's ledger checks are in process (marks.rs): no verb for them, and no flag as a sid
        assert_eq!(run(&["nudged", "s", "f"]), EX_USAGE);
        assert!(["30m", "6h", "1d", "1.5h", "90", "0.5s", "10"]
            .iter()
            .all(|c| cap_ok(c)));
        assert!(
            !["0m", "0.0", "0", "soon", "", "m", "1.", ".5", "1x", "-1m", "1.5.2"]
                .iter()
                .any(|c| cap_ok(c))
        );
        assert_eq!(run(&["gate-run", "soon", "true"]), EX_USAGE);
        assert_eq!(run(&["gate-run", "1m"]), EX_USAGE);
        assert_eq!(run(&["gate-run"]), EX_USAGE);
        for v in VERBS.split('|') {
            assert!(SYNOPSIS.contains(&format!("fleet-sessions {v}")), "{v}");
        }
    }

    /// fleet-close-diff compares two versions over the same rows, so a stream cut short must fail.
    #[test]
    fn a_judged_stream_that_stops_being_json_exits_one() {
        let cfg = chain::Cfg {
            idle_close: Value::Num(60.0),
            chat_close_h: Value::Num(24.0),
            asker: String::new(),
        };
        let row = r#"{"bucket":"NIGHTLY"}"#;
        assert_eq!(judged(&format!("{row}\n{row}\n"), &cfg), 0);
        assert_eq!(judged(&format!("{row}\nnope\n"), &cfg), 1);
    }

    #[test]
    fn a_verb_that_asks_the_ledger_answers_from_its_own_key_and_a_write_is_no_question() {
        let s = fleet_base::test_util::Scratch::new("verbs-recorded");
        let at = |name: &str| s.0.join(name);
        let (closed, nudges, labels, state) =
            (at(".closed"), at("nudges.jsonl"), at("labels"), at("state"));
        let l = Ledger {
            dir: &s.0,
            closed: &closed,
            nudges: &nudges,
            labels: &labels,
            state: &state,
        };
        std::fs::write(at("s1"), "fact: STALLED a\nescalated: STALLED b\n").unwrap();
        let ask = |op: &str, fact: &str| recorded(&l, op, "s1", fact);
        assert_eq!(ask("nudged", "STALLED a"), Some(true));
        assert_eq!(ask("nudged", "STALLED b"), Some(false));
        assert_eq!(ask("escalated", "STALLED b"), Some(true));
        assert_eq!(ask("escalated", "STALLED a"), Some(false));
        for op in ["mark", "mark-close", "mark-release", "escalate"] {
            assert_eq!(ask(op, "STALLED a"), None, "{op}");
        }
    }
}
