//! The readiness probe of the fleet's machines (plan P279): one ssh to each worker, all at once, for
//! what a pass places by: load, memory, sessions, its kit, its harnesses and its missing checkouts.
//!
//! [`fill`] is the one probe of a pass: which machines, their answers, the cluster's bookings and each
//! machine's room, into place.rs's [`Table`], which the place ops and headroom read in process.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! probe-table < table   fill the table place_store hands it, and print it back in place_map's form (hosts.sh probe_hosts)

use super::op::Ops;
use super::place::{maps_text, Table};
use crate::ask::sys::{run, Opt};
use fleet_base::call::Call;
use fleet_base::json::Value;
use fleet_store::hosts;
use std::io::Write;

pub(crate) const OPS: &Ops = &[("probe-table", &[], 0, probe_op)];

/// What a worker's own shell runs, `$0` the mode (`kept`, or `_` for a full probe) and `$@` the
/// harnesses to ask about. One line in single-quote-free sh: tests/fleet-agent-smoke.sh reads it here.
const PROBE: &str = r#"st=$(bash -c ". $HOME/.local/lib/agent-store.sh && store_root" 2>/dev/null); cut -d" " -f1 /proc/loadavg; nproc; command -v wt >/dev/null && test -n "$st" && test -f "$st/.sync/peer" && echo 1 || echo 0; awk '/^MemTotal:/ {t = $2} /^MemAvailable:/ {a = $2} END {print t ? int(a * 100 / t) : -1}' /proc/meminfo; test -n "$st" && test -e "$st/.sync/conflict" && echo 1 || echo 0; test -e "$HOME/.notes/.git" && echo 1 || echo 0; bash -c ". $HOME/.local/lib/cpu-temp.sh && read_tctl" 2>/dev/null || echo -; awk '/^btime/ {print $2}' /proc/stat 2>/dev/null || echo -; date +%s; fleet-dispatch cpu-read 2>/dev/null || echo "- -"; echo mem; fleet-dispatch mem 2>/dev/null || :; echo kit; [ "$0" = kept ] || fleet-dispatch kit 2>/dev/null || :; echo missing; for d in $FLEET_PROBE_REPOS; do test -e "$d/.git" || echo "$d"; done; [ $# -eq 0 ] || { echo harnesses; fleet-dispatch harness-ready "$@" 2>/dev/null || :; }"#;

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
    /// The ask of one inventory row, which the caller chose ([`wanted`], or the one worker a hand start names).
    fn of(row: &Value, kept: &[&str]) -> Ask {
        let name = row.at("name").text();
        let texts = |k: &str| row.at(k).items().iter().map(Value::text);
        let (listed, bad): (Vec<_>, Vec<_>) = texts("harnesses").partition(|h| harness_name(h));
        let repos: Vec<_> = texts("repos").filter(|r| repo_path(r)).collect();
        let kept = kept.contains(&name.as_str());
        Ask {
            name,
            kept,
            harnesses: if kept { vec![] } else { listed },
            bad: bad.join(", ").replace('\n', "?"),
            repos: repos.join(" "),
        }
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

    /// Each map of the table an answer fills for this machine, with its value.
    fn facts(&self, out: Option<&str>) -> Vec<(&'static str, String)> {
        let Some(out) = out else {
            return vec![("probe", super::place::UNREACHABLE.into())];
        };
        let lines: Vec<&str> = out.trim_end_matches('\n').split('\n').collect();
        let mem = between(&lines, "mem", "kit");
        let mem = mem.iter().copied();
        let mem: Vec<&str> = mem
            .filter(|l| l.starts_with("mem ") || l.starts_with("s "))
            .collect();
        let mut facts = vec![
            ("probe", spaced(until(&lines, "mem"))),
            ("mem", mem.join("\n")),
            (
                "missing",
                between(&lines, "missing", "harnesses").join("\n"),
            ),
        ];
        if !self.kept {
            let (ready, why) = self.ready(after(&lines, "harnesses"));
            facts.push(("kit", spaced(between(&lines, "kit", "missing"))));
            facts.push(("harn", ready));
            facts.push(("harn_why", why));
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

/// A pass probes the placed workers and, while this machine holds the fleet lease, this machine's own row,
/// whose fleet_place is only about taking a holder's items. Off the lease this machine is another
/// holder's worker, so its own table has no row for it.
fn wanted(row: &Value, me: &str, holder: bool) -> bool {
    if row.str_at("name") == me {
        holder
    } else {
        *row.at("place") == Value::Bool(true)
    }
}

/// Each answer's facts into the table, by machine.
fn put(t: &mut Table, asks: &[Ask], answers: Vec<Option<String>>) {
    for (a, answer) in asks.iter().zip(answers) {
        for (map, value) in a.facts(answer.as_deref()) {
            let m = t.maps.entry(map.into()).or_default();
            m.insert(a.name.clone(), value);
        }
    }
}

/// One worker's probe into the table, placed or not: a hand start asks the one worker it names (place.rs hand-host-why).
pub(crate) fn one(t: &mut Table, worker: &str) {
    let asks: Vec<Ask> = t
        .roster
        .iter()
        .filter(|r| r.str_at("name") == worker)
        .map(|r| Ask::of(r, &[]))
        .collect();
    let answers = answers(&asks);
    put(t, &asks, answers);
}

/// A pass's probe of every machine it places on, all at once, into the table: the probe, memory, missing
/// checkouts and the starts since are read anew, and so are the kit and harnesses of each machine the table
/// holds no kit for (a kick's later rounds keep the first's, ar-7539), and the cluster's bookings when the table
/// holds none (a kick's first round reads them, two Prometheus queries). Then each machine's room, this one's from
/// its own memory, whether the roster lists it or not.
pub(crate) fn fill(t: &mut Table) {
    let holder = hosts::lease_held();
    fill_with(t, holder, answers, super::place::read_booked);
}

fn fill_with(
    t: &mut Table,
    holder: bool,
    ask: impl FnOnce(&[Ask]) -> Vec<Option<String>>,
    booked: impl FnOnce() -> String,
) {
    let kept: Vec<String> = t
        .maps
        .get("kit")
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    let asks: Vec<Ask> = t
        .roster
        .iter()
        .filter(|r| wanted(r, &t.me, holder))
        .map(|r| Ask::of(r, &kept))
        .collect();
    for m in ["probe", "mem", "missing", "taken", "room"] {
        t.maps.remove(m);
    }
    if t.var("booked").is_empty() {
        let b = booked();
        t.maps
            .entry("var".into())
            .or_default()
            .insert("booked".into(), b);
    }
    put(t, &asks, ask(&asks));
    let rooms = super::place::rooms(t, true);
    t.maps.insert("room".into(), rooms.into_iter().collect());
}

/// The maps a probe fills, and the bookings, in place_map's form for the shell's HOST_* maps.
const FILLED: [&str; 7] = ["probe", "mem", "missing", "kit", "harn", "harn_why", "room"];

fn probe_op(c: &Call) -> Result<i32, String> {
    let mut t = Table::load(c)?;
    fill(&mut t);
    let _ = std::io::stdout().write_all(filled_text(&t).as_bytes());
    Ok(0)
}

fn filled_text(t: &Table) -> String {
    let mut out = maps_text(&t.maps, &FILLED);
    out += &format!("var\0booked\0{}\0", t.var("booked"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::place::maps;
    use crate::dispatch::place::tests::table;

    #[test]
    fn every_verb_the_probe_runs_is_one_the_front_answers() {
        // A verb not in VERBS goes to the bash entry, which has none: cpu-read once did, and the
        // probe's busy fields stayed `- -` for good (ar-12384 /code-review).
        let called = PROBE
            .split("fleet-dispatch ")
            .skip(1)
            .map(|r| r.split([' ', ';']).next());
        for verb in called.flatten() {
            assert!(
                crate::dispatch::verbs::VERBS
                    .iter()
                    .any(|(n, _)| *n == verb),
                "the probe runs fleet-dispatch {verb}, which is no native verb"
            );
        }
    }
    use fleet_base::json;
    use std::collections::BTreeMap;

    fn ask(row: &str, kept: &[&str]) -> Ask {
        Ask::of(&json::parse(row).unwrap(), kept)
    }

    fn row(r: &str) -> Value {
        json::parse(r).unwrap()
    }

    fn fact(facts: &[(&str, String)], map: &str) -> Option<String> {
        let f = facts.iter().find(|(m, _)| *m == map);
        f.map(|(_, v)| v.clone())
    }

    const ROW: &str = r#"{"name":"w","place":true,"harnesses":["nim","Bad|x","go"],"repos":["/r/a","/r b","rel"]}"#;

    #[test]
    fn a_pass_asks_placed_workers_and_this_machine_only_while_it_holds_the_lease() {
        assert!(wanted(&row(ROW), "me", false));
        assert!(wanted(&row(r#"{"name":"me","place":false}"#), "me", true));
        // NEGATIVE CONTROL: a worker not placed, and this machine off the lease even when placed
        assert!(!wanted(&row(r#"{"name":"w","place":false}"#), "me", true));
        assert!(!wanted(&row(r#"{"name":"me","place":true}"#), "me", false));
    }

    #[test]
    fn an_ask_takes_the_harness_names_and_the_whole_paths_and_a_kept_one_asks_for_neither() {
        let a = ask(ROW, &["v"]);
        assert_eq!(
            (a.harnesses.join(" "), a.bad.as_str(), a.repos.as_str()),
            ("nim go".into(), "Bad|x", "/r/a")
        );
        let k = ask(ROW, &["v", "w"]);
        assert!(k.kept && k.harnesses.is_empty() && k.repos == "/r/a");
        assert!(!harness_name("-a") && !harness_name(""));
    }

    #[test]
    fn a_full_answer_fills_every_map() {
        let out = "0.5\n16\n1\nmem\nmem 1 2\ns 3 4\nnoise\nkit\nclaude\nsrt\nmissing\n/r/a\n/r/b\nharnesses\nnim\ngo: no key\n";
        let f = ask(ROW, &[]).facts(Some(out));
        let get = |m| fact(&f, m).unwrap();
        assert_eq!(get("probe"), "0.5 16 1 ");
        assert_eq!(get("mem"), "mem 1 2\ns 3 4");
        assert_eq!(get("kit"), "claude srt ");
        assert_eq!(get("missing"), "/r/a\n/r/b");
        assert_eq!(get("harn"), "nim");
        assert_eq!(
            get("harn_why"),
            "Bad|x: not a harness name ([a-z0-9-]), so its probe never asks; go: no key"
        );
    }

    #[test]
    fn a_kept_answer_leaves_the_kit_and_harnesses_alone_and_no_answer_is_unreachable() {
        let k = ask(ROW, &["w"]);
        let f = k.facts(Some("1\nmem\nkit\nmissing"));
        assert_eq!(
            (fact(&f, "probe").as_deref(), fact(&f, "missing").as_deref()),
            (Some("1 "), Some(""))
        );
        assert!(["kit", "harn", "harn_why"]
            .iter()
            .all(|m| fact(&f, m).is_none()));
        assert_eq!(k.facts(None), [("probe", "unreachable".to_string())]);
    }

    #[test]
    fn a_harness_an_older_worker_says_nothing_of_is_not_ready() {
        let a = ask(r#"{"name":"w","place":true,"harnesses":["go"]}"#, &[]);
        let f = a.facts(Some("1\nmem\nkit\nmissing"));
        assert_eq!(fact(&f, "harn").as_deref(), Some(""));
        assert!(fact(&f, "harn_why")
            .unwrap()
            .starts_with("go: no answer from its"));
        // NEGATIVE CONTROL: a name that only opens another's line
        assert_eq!(a.ready(&["go-lite", "go-lite: x"]).0, "");
    }

    /// The fixture table with its maps cleared, and an answer for each machine asked: w1 full, w2 none.
    fn filled(holder: bool, kept_kit: bool, booked: &str) -> (Table, Vec<String>) {
        let mut t = table();
        t.maps.clear();
        t.set("taken", "w1", "2");
        t.set("var", "units_free", "3");
        if kept_kit {
            t.set("kit", "w1", "claude ");
        }
        if !booked.is_empty() {
            t.set("var", "booked", booked);
        }
        let mut asked = vec![];
        let answer = |asks: &[Ask]| {
            asks.iter()
                .map(|a| {
                    asked.push(format!("{}{}", a.name, if a.kept { " kept" } else { "" }));
                    (a.name != "w2").then(|| {
                        "1.0 16 1 80 0 1 - 1 9\nmem\nkit\ncodex\nmissing\n/r/app".to_string()
                    })
                })
                .collect()
        };
        fill_with(&mut t, holder, answer, || "{}".into());
        (t, asked)
    }

    #[test]
    fn a_fill_probes_the_placed_workers_and_rooms_every_one_and_this_machine() {
        let (t, asked) = filled(false, false, "");
        assert_eq!(asked, ["w1", "w2"]);
        assert_eq!(t.get("probe", "w1"), Some("1.0 16 1 80 0 1 - 1 9 "));
        assert_eq!(
            (t.get("probe", "w2"), t.get("kit", "w1")),
            (Some("unreachable"), Some("codex "))
        );
        assert_eq!(
            (t.get("missing", "w1"), t.var("booked")),
            (Some("/r/app"), "{}")
        );
        assert_eq!(t.get("room", "w2"), Some("0 0 0 -"));
        assert!(t.get("room", "w1").is_some() && t.get("room", "here").is_some());
        // NEGATIVE CONTROL: this machine off the lease is not probed, and the starts since go
        assert!(t.get("probe", "here").is_none() && !t.maps.contains_key("taken"));
    }

    #[test]
    fn a_kick_keeps_a_kit_and_the_bookings_it_holds_and_the_lease_holder_probes_itself() {
        let (t, asked) = filled(true, true, r#"{"w1":{}}"#);
        assert_eq!(asked, ["here", "w1 kept", "w2"]);
        assert_eq!(
            (t.get("kit", "w1"), t.var("booked")),
            (Some("claude "), r#"{"w1":{}}"#)
        );
        assert_eq!(t.get("probe", "here"), Some("1.0 16 1 80 0 1 - 1 9 "));
        let text = filled_text(&t);
        assert!(
            text.contains("kit\0w1\0claude \0") && text.ends_with("var\0booked\0{\"w1\":{}}\0")
        );
        // NEGATIVE CONTROL: the entry's other vars are not handed back
        assert_eq!(maps(&text).get("var").map(BTreeMap::len), Some(1));
    }

    #[test]
    fn the_probe_is_one_line_of_sh_that_asks_a_kept_worker_for_no_kit() {
        assert!(
            !PROBE.contains('\n') && PROBE.contains(r#"[ "$0" = kept ] || fleet-dispatch kit"#)
        );
    }
}
