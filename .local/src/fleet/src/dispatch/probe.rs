//! The readiness probe of the fleet's machines (plan P279): one ssh to each worker, all at once, for
//! what a pass places by: load, memory, sessions, its kit, its harnesses and its missing checkouts.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! probe-hosts --kept NAMES [--worker W] < rows   probe each inventory row, and print what fills the shell's HOST_* maps: a NUL-ended map, name and value each time (hosts.sh probe_hosts)

use super::op::Ops;
use crate::ask::sys::{run, Opt};
use crate::call::{need, Call};
use crate::hosts;
use crate::json::{self, Value};
use std::collections::BTreeMap;
use std::io::Write;

pub(crate) const OPS: &Ops = &[("probe-hosts", &["--kept", "--worker"], 0, probe_op)];

/// What a worker's own shell runs, `$0` the mode (`kept`, or `_` for a full probe) and `$@` the
/// harnesses to ask about. One line in single-quote-free sh: tests/fleet-agent-smoke.sh reads it here.
const PROBE: &str = r#"st=$(bash -c ". $HOME/.local/lib/agent-store.sh && store_root" 2>/dev/null); cut -d" " -f1 /proc/loadavg; nproc; command -v wt >/dev/null && test -n "$st" && test -f "$st/.sync/peer" && echo 1 || echo 0; awk '/^MemTotal:/ {t = $2} /^MemAvailable:/ {a = $2} END {print t ? int(a * 100 / t) : -1}' /proc/meminfo; test -n "$st" && test -e "$st/.sync/conflict" && echo 1 || echo 0; test -e "$HOME/.notes/.git" && echo 1 || echo 0; bash -c ". $HOME/.local/lib/cpu-temp.sh && read_tctl" 2>/dev/null || echo -; awk '/^btime/ {print $2}' /proc/stat 2>/dev/null || echo -; date +%s; echo mem; fleet-dispatch mem 2>/dev/null || :; echo kit; [ "$0" = kept ] || fleet-dispatch kit 2>/dev/null || :; echo missing; for d in $FLEET_PROBE_REPOS; do test -e "$d/.git" || echo "$d"; done; [ $# -eq 0 ] || { echo harnesses; fleet-dispatch harness-ready "$@" 2>/dev/null || :; }"#;

/// One machine to probe.
#[derive(Debug, PartialEq)]
struct Ask {
    name: String,
    /// Its kit and harnesses stand from an earlier probe of this kick, so neither is asked for: they are
    /// about 3 s of ssh a worker, and a kick probes up to KICK_ROUNDS times in a minute or two (ar-7539).
    kept: bool,
    harnesses: Vec<String>,
    /// The listed names that are no harness name.
    bad: String,
    repos: String,
}

/// A harness name as the roster may list it: `[a-z0-9][a-z0-9-]*`.
fn harness_name(s: &str) -> bool {
    super::sys::harness_word(s) && !s.starts_with('-')
}

fn repo_path(s: &str) -> bool {
    s.len() > 1 && s.starts_with('/') && !s.contains([' ', '|'])
}

impl Ask {
    /// The ask of one inventory row: a placed worker, or the lease holder's own (`holder`), whose
    /// fleet_place is only about taking a holder's items. With `worker`, that one alone, placed or not: a
    /// hand start asks the one it names.
    fn of(row: &Value, worker: Option<&str>, kept: &[&str]) -> Option<Ask> {
        let name = row.at("name").text();
        let is_true = |k: &str| *row.at(k) == Value::Bool(true);
        let wanted = match worker {
            Some(w) => name == w,
            None => is_true("place") || is_true("holder"),
        };
        if !wanted {
            return None;
        }
        let texts = |k: &str| row.at(k).items().iter().map(Value::text);
        let (listed, bad): (Vec<_>, Vec<_>) = texts("harnesses").partition(|h| harness_name(h));
        let repos: Vec<_> = texts("repos").filter(|r| repo_path(r)).collect();
        let kept = kept.contains(&name.as_str());
        Some(Ask {
            name,
            kept,
            harnesses: if kept { vec![] } else { listed },
            bad: bad.join(", ").replace('\n', "?"),
            repos: repos.join(" "),
        })
    }

    /// The probe's output on that machine; None when it did not answer.
    fn answer(&self, host_run: &str) -> Option<String> {
        let repos = format!("FLEET_PROBE_REPOS={}", self.repos);
        let mode = if self.kept { "kept" } else { "_" };
        let mut argv = vec![host_run, &self.name, "env", &repos, "sh", "-c", PROBE, mode];
        argv.extend(self.harnesses.iter().map(String::as_str));
        let r = run(&argv, &Opt::quiet());
        r.ok().then_some(r.out)
    }

    /// Each map an answer fills for this machine, with its value.
    fn facts(&self, out: Option<&str>) -> Vec<(&'static str, String)> {
        let Some(out) = out else {
            return vec![("HOST_PROBE", "unreachable".into())];
        };
        let lines: Vec<&str> = out.trim_end_matches('\n').split('\n').collect();
        let mem = between(&lines, "mem", "kit");
        let mem = mem.iter().copied();
        let mem: Vec<&str> = mem
            .filter(|l| l.starts_with("mem ") || l.starts_with("s "))
            .collect();
        let mut facts = vec![
            ("HOST_PROBE", spaced(until(&lines, "mem"))),
            ("HOST_MEM", mem.join("\n")),
            (
                "HOST_MISSING",
                between(&lines, "missing", "harnesses").join("\n"),
            ),
        ];
        if !self.kept {
            let (ready, why) = self.ready(after(&lines, "harnesses"));
            facts.push(("HOST_KIT", spaced(between(&lines, "kit", "missing"))));
            facts.push(("HOST_HARN", ready));
            facts.push(("HOST_HARN_WHY", why));
        }
        facts
    }

    /// The harnesses the machine said it can run, and why each other listed one is not: a ready one is
    /// its bare name on a line, any other its `<name>: <why>`.
    fn ready(&self, answers: &[&str]) -> (String, String) {
        let (mut ready, mut why) = (vec![], vec![]);
        if !self.bad.is_empty() {
            let bad = &self.bad;
            why.push(format!(
                "{bad}: not a harness name ([a-z0-9-]), so its probe never asks"
            ));
        }
        for h in &self.harnesses {
            let said = format!("{h}: ");
            if answers.contains(&h.as_str()) {
                ready.push(h.as_str());
            } else if let Some(l) = answers.iter().find(|l| l.starts_with(&said)) {
                why.push(l.to_string());
            } else {
                why.push(format!("{said}no answer from its fleet-dispatch harness-ready (an older fleet-dispatch there)"));
            }
        }
        (ready.join(" "), why.join("; "))
    }
}

fn until<'a>(lines: &'a [&'a str], mark: &str) -> &'a [&'a str] {
    let end = lines.iter().position(|l| *l == mark);
    &lines[..end.unwrap_or(lines.len())]
}

/// The lines past `mark`: none without it, as an older worker's answer has no such section.
fn after<'a>(lines: &'a [&'a str], mark: &str) -> &'a [&'a str] {
    let at = lines.iter().position(|l| *l == mark);
    at.map_or(&[], |i| &lines[i + 1..])
}

fn between<'a>(lines: &'a [&'a str], from: &str, to: &str) -> &'a [&'a str] {
    until(after(lines, from), to)
}

/// `tr '\n' ' '`: each line, then a space.
fn spaced(lines: &[&str]) -> String {
    lines.iter().map(|l| format!("{l} ")).collect()
}

/// Every machine's answer, asked at once: in turn, a kick's first probe took 13 s with two workers
/// (2026-12-07, ar-8066).
fn answers(asks: &[Ask]) -> Vec<Option<String>> {
    let host_run = hosts::host_run();
    std::thread::scope(|s| {
        let calls: Vec<_> = asks
            .iter()
            .map(|a| s.spawn(|| a.answer(&host_run)))
            .collect();
        let answer = |c: std::thread::ScopedJoinHandle<_>| c.join().unwrap_or(None);
        calls.into_iter().map(answer).collect()
    })
}

/// One worker's probe as the placement table holds it (`HOST_PROBE` is the `probe` map, and so on): a hand
/// start asks the one worker it names, placed or not (place.rs hand-host-why).
pub(crate) fn one(rows: &[Value], worker: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let asks: Vec<Ask> = rows
        .iter()
        .filter_map(|r| Ask::of(r, Some(worker), &[]))
        .collect();
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (a, answer) in asks.iter().zip(answers(&asks)) {
        for (map, value) in a.facts(answer.as_deref()) {
            let map = map.trim_start_matches("HOST_").to_lowercase();
            out.entry(map).or_default().insert(a.name.clone(), value);
        }
    }
    out
}

fn probe_op(c: &Call) -> Result<i32, String> {
    let kept: Vec<&str> = need(c, "--kept")?.split_whitespace().collect();
    let rows = json::values(&c.stdin_text()?);
    let ask = |r| Ask::of(r, c.flag("--worker"), &kept);
    let asks: Vec<Ask> = rows.iter().filter_map(ask).collect();
    let mut out = String::new();
    for (a, answer) in asks.iter().zip(answers(&asks)) {
        for (map, value) in a.facts(answer.as_deref()) {
            out += &format!("{map}\0{}\0{value}\0", a.name);
        }
    }
    let _ = std::io::stdout().write_all(out.as_bytes());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(row: &str, worker: Option<&str>, kept: &[&str]) -> Option<Ask> {
        Ask::of(&json::parse(row).unwrap(), worker, kept)
    }

    fn fact(facts: &[(&str, String)], map: &str) -> Option<String> {
        let f = facts.iter().find(|(m, _)| *m == map);
        f.map(|(_, v)| v.clone())
    }

    const ROW: &str = r#"{"name":"w","place":true,"harnesses":["nim","Bad|x","go"],"repos":["/r/a","/r b","rel"]}"#;

    #[test]
    fn a_pass_asks_placed_workers_and_the_holder_and_a_hand_start_the_one_it_names() {
        let off = r#"{"name":"w","place":false}"#;
        assert!(ask(ROW, None, &[]).is_some() && ask(off, Some("w"), &[]).is_some());
        assert!(ask(r#"{"name":"me","place":false,"holder":true}"#, None, &[]).is_some());
        // NEGATIVE CONTROL: not placed, and another worker's name
        assert!(ask(off, None, &[]).is_none() && ask(ROW, Some("v"), &[]).is_none());
    }

    #[test]
    fn an_ask_takes_the_harness_names_and_the_whole_paths_and_a_kept_one_asks_for_neither() {
        let a = ask(ROW, None, &["v"]).unwrap();
        assert_eq!(
            (a.harnesses.join(" "), a.bad.as_str(), a.repos.as_str()),
            ("nim go".into(), "Bad|x", "/r/a")
        );
        let k = ask(ROW, None, &["v", "w"]).unwrap();
        assert!(k.kept && k.harnesses.is_empty() && k.repos == "/r/a");
        assert!(!harness_name("-a") && !harness_name(""));
    }

    #[test]
    fn a_full_answer_fills_every_map() {
        let out = "0.5\n16\n1\nmem\nmem 1 2\ns 3 4\nnoise\nkit\nclaude\nsrt\nmissing\n/r/a\n/r/b\nharnesses\nnim\ngo: no key\n";
        let f = ask(ROW, None, &[]).unwrap().facts(Some(out));
        let get = |m| fact(&f, m).unwrap();
        assert_eq!(get("HOST_PROBE"), "0.5 16 1 ");
        assert_eq!(get("HOST_MEM"), "mem 1 2\ns 3 4");
        assert_eq!(get("HOST_KIT"), "claude srt ");
        assert_eq!(get("HOST_MISSING"), "/r/a\n/r/b");
        assert_eq!(get("HOST_HARN"), "nim");
        assert_eq!(
            get("HOST_HARN_WHY"),
            "Bad|x: not a harness name ([a-z0-9-]), so its probe never asks; go: no key"
        );
    }

    #[test]
    fn a_kept_answer_leaves_the_kit_and_harnesses_alone_and_no_answer_is_unreachable() {
        let k = ask(ROW, None, &["w"]).unwrap();
        let f = k.facts(Some("1\nmem\nkit\nmissing"));
        assert_eq!(
            (
                fact(&f, "HOST_PROBE").as_deref(),
                fact(&f, "HOST_MISSING").as_deref()
            ),
            (Some("1 "), Some(""))
        );
        assert!(["HOST_KIT", "HOST_HARN", "HOST_HARN_WHY"]
            .iter()
            .all(|m| fact(&f, m).is_none()));
        assert_eq!(k.facts(None), [("HOST_PROBE", "unreachable".to_string())]);
    }

    #[test]
    fn a_harness_an_older_worker_says_nothing_of_is_not_ready() {
        let a = ask(r#"{"name":"w","place":true,"harnesses":["go"]}"#, None, &[]).unwrap();
        let f = a.facts(Some("1\nmem\nkit\nmissing"));
        assert_eq!(fact(&f, "HOST_HARN").as_deref(), Some(""));
        assert!(fact(&f, "HOST_HARN_WHY")
            .unwrap()
            .starts_with("go: no answer from its"));
        // NEGATIVE CONTROL: a name that only opens another's line
        assert_eq!(a.ready(&["go-lite", "go-lite: x"]).0, "");
    }

    #[test]
    fn the_probe_is_one_line_of_sh_that_asks_a_kept_worker_for_no_kit() {
        assert!(
            !PROBE.contains('\n') && PROBE.contains(r#"[ "$0" = kept ] || fleet-dispatch kit"#)
        );
    }
}
