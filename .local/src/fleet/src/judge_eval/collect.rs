//! Every source the scoring reads, read once per run however many windows it scores. The reads are
//! independent, so they run side by side; what each one leaves unread is scored as empty and named
//! in `Sources::unread`, which a KPI's reason leads with. A read the scoring cannot stand without
//! (where a lane's calls are made, this machine's calls, the prompts, a lease holder's calls) fails
//! the run by name instead: scored without it, a lane reads quietly wrong.

use super::score::Sources;
use super::{calls_of, calls_where_here, every_node, lane_shas, Confs, TOOL};
use crate::call::say;
use crate::json::{tsv_escape, Value};
use std::collections::{HashMap, HashSet};
use std::process::{Command, Stdio};

/// Seconds a read of a lease holder's or a peer's calls waits over ssh (FLEET_SSH_DEADLINE) before
/// the run names it unread. measured: 0.9s for a hop to razer-laptop and its judge-eval start
/// (2026-12-18); agentctl list waits 20s on the same hop.
const HOST_READ_S: &str = "20";
/// Seconds before a review-findings label run that ignored its own budget is killed.
const REVIEW_LABEL_KILL_S: &str = "60";
/// The chain event actions the scoring reads; an `added` is kept only for a split (`#of/`) or a sweep row.
const KEPT_ACTIONS: [&str; 6] = ["filed", "planned", "edited", "dropped", "rehomed", "tagged"];

/// The words of a command an env var may override, the default when it is unset or empty.
fn cmd_words(var: &str, default: &str) -> Vec<String> {
    let v = crate::env_set(var).unwrap_or_else(|| default.to_string());
    v.split_whitespace().map(str::to_string).collect()
}

/// The command that runs one command on another machine: JUDGE_EVAL_PEER_RUN (a test's stub), else
/// fleet-host-run. A lease holder and a peer run only `judge-eval calls`, which reads no other
/// machine, so a read never recurses.
fn hop_cmd() -> Vec<String> {
    cmd_words("JUDGE_EVAL_PEER_RUN", &crate::hosts::host_run())
}

/// The findings record's one reader (`review-findings`): its reviewers are the review-fixed lanes,
/// and `label` scores them. JUDGE_EVAL_REVIEW_CMD is one executable path: an override with
/// arguments goes in a wrapper script.
fn review_cmd() -> String {
    crate::env_set("JUDGE_EVAL_REVIEW_CMD").unwrap_or_else(|| {
        crate::front::local()
            .map(|l| l.join("bin/review-findings").display().to_string())
            .unwrap_or_else(|_| "review-findings".into())
    })
}

/// A finished command: its stdout, its stderr, and its exit code (None when it did not start or
/// ended on a signal).
struct Ran {
    out: String,
    err: String,
    rc: Option<i32>,
}

fn run(words: &[String], env: &[(&str, &str)]) -> Ran {
    let Some((cmd, args)) = words.split_first() else {
        return Ran {
            out: String::new(),
            err: "no command".into(),
            rc: None,
        };
    };
    let mut c = Command::new(cmd);
    c.args(args).stdin(Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    match crate::output(&mut c) {
        Ok(o) => Ran {
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
            rc: o.status.code(),
        },
        Err(e) => Ran {
            out: String::new(),
            err: format!("{cmd}: {e}"),
            rc: None,
        },
    }
}

/// Every value of a JSON text, the objects kept: jq's `-s '[.[] | objects]'`. Err when the text does
/// not parse whole.
fn objects(text: &str, what: &str) -> Result<Vec<Value>, String> {
    Ok(crate::json::slurp(text, what)?
        .into_iter()
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect())
}

/// The scored lanes, the registry: every runner conf that names a SCORE, and every reviewer in the
/// findings record, scored review-fixed (a conf of the same name wins). `(lane, SCORE)` in byte
/// order. A conf whose SCORE cannot be read is said and left out.
pub(crate) fn registry(confs: &Confs) -> Vec<(String, String)> {
    let mut by: HashMap<String, String> = HashMap::new();
    let lanes = run(&[review_cmd(), "lanes".into()], &[]);
    if lanes.rc == Some(0) {
        for l in lanes.out.lines().filter(|l| !l.is_empty()) {
            by.insert(l.to_string(), "review-fixed".into());
        }
    }
    for lane in confs.lanes() {
        match confs.score(&lane) {
            Ok(s) if !s.is_empty() => {
                by.insert(lane, s);
            }
            Ok(_) => {}
            Err(e) => say(TOOL, &format!("{e}, so {lane} is not scored")),
        }
    }
    let mut out: Vec<(String, String)> = by.into_iter().collect();
    out.sort();
    out
}

/// Why a read on `host` came back empty: ssh's own failure (exit 255) named by its one reader, any
/// other the host's own first line.
fn hop_why(host: &str, r: &Ran) -> String {
    let why = if r.rc == Some(crate::hosts::SSH_LOST) {
        let cfg = crate::hosts::Cfg::from_env();
        crate::hosts::ssh_why(host, &r.err, &cfg.group, crate::hosts::agent_state).0
    } else {
        r.err.lines().next().unwrap_or("").to_string()
    };
    if why.is_empty() {
        format!(
            "no answer (exit {})",
            r.rc.map_or("none".to_string(), |c| c.to_string())
        )
    } else {
        why
    }
}

/// A host's `judge-eval calls <lanes>` over one hop, its calls when it answered with an array.
fn hop_calls(host: &str, lanes: &[String]) -> Result<Vec<Value>, String> {
    let mut words = hop_cmd();
    words.push(host.to_string());
    words.push("judge-eval".into());
    words.push("calls".into());
    words.extend(lanes.iter().cloned());
    let r = run(&words, &[("FLEET_SSH_DEADLINE", HOST_READ_S)]);
    match crate::json::parse(r.out.trim()) {
        Some(Value::Arr(a)) => Ok(a),
        _ => Err(hop_why(host, &r)),
    }
}

/// A roster host name, the only kind of word a peer is read by.
fn host_name(h: &str) -> bool {
    !h.is_empty()
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The fleet peers' calls of the every-node lanes: a verdict judged on a peer names a call only the
/// peer has. `{read: [host], unread: {host: why}}` and the calls, each unread peer said.
fn peer_calls(every: &[String]) -> (Value, Vec<Value>) {
    let mut read = Vec::new();
    let mut unread: Vec<(String, Value)> = Vec::new();
    let mut calls = Vec::new();
    if every.is_empty() {
        return (peers_value(read, unread), calls);
    }
    let lanes = every.join(" ");
    // The roster: JUDGE_EVAL_PEERS (a command with its words, a test's stub), else fleet_peers.
    let hosts: Result<Vec<String>, String> = match crate::env_set("JUDGE_EVAL_PEERS") {
        Some(v) => {
            let words: Vec<String> = v.split_whitespace().map(str::to_string).collect();
            let r = run(&words, &[]);
            match r.rc {
                Some(0) => Ok(r.out.split_whitespace().map(str::to_string).collect()),
                _ => Err(r.err.lines().next().unwrap_or("").to_string()),
            }
        }
        None => crate::hosts::peers(&crate::hosts::Cfg::from_env())
            .map_err(|e| e.lines().next().unwrap_or("").to_string()),
    };
    let hosts = match hosts {
        Ok(h) => h,
        Err(e) => {
            let why = format!("the fleet roster did not read ({e})");
            say(
                TOOL,
                &format!("{why}, so the calls of {lanes} are this machine's own"),
            );
            unread.push(("roster".into(), Value::Str(why)));
            Vec::new()
        }
    };
    let answers: Vec<(String, Result<Vec<Value>, String>)> = std::thread::scope(|s| {
        let hops: Vec<_> = hosts
            .iter()
            .map(|h| {
                s.spawn(move || {
                    let r = if host_name(h) {
                        hop_calls(h, every)
                    } else {
                        Err("not a roster host name".to_string())
                    };
                    (h.clone(), r)
                })
            })
            .collect();
        hops.into_iter()
            .map(|t| t.join().expect("a peer read does not panic"))
            .collect()
    });
    for (h, r) in answers {
        match r {
            Ok(c) => {
                read.push(Value::Str(h));
                calls.extend(c);
            }
            Err(why) => {
                say(
                    TOOL,
                    &format!("the calls of {lanes} on {h} could not be read ({why}), so the verdicts judged there read as under no prompt"),
                );
                crate::json::put_key(&mut unread, &h, Value::Str(why));
            }
        }
    }
    (peers_value(read, unread), calls)
}

fn peers_value(read: Vec<Value>, unread: Vec<(String, Value)>) -> Value {
    Value::obj(vec![
        ("read", Value::Arr(read)),
        ("unread", Value::Obj(unread)),
    ])
}

/// `calls` with each of `more` whose id was not read already: a call is one line on one machine,
/// and the lease holder's read may carry it too. This machine's are taken as they are.
fn dedupe_into(calls: &mut Vec<Value>, more: Vec<Value>) {
    let mut seen: HashSet<String> = calls
        .iter()
        .filter(|c| !c.at("id").is_null())
        .map(|c| c.at("id").text())
        .collect();
    for c in more {
        if c.at("id").is_null() || seen.insert(c.at("id").text()) {
            calls.push(c);
        }
    }
}

/// `{ask id: the one option its answer names}`, for each answered ask with options: the option
/// itself, one with a note, or free text typed in a session. The rest carry no label.
fn picks(asks: &[Value]) -> HashMap<String, String> {
    let rows: String = asks
        .iter()
        .filter(|a| !a.str_at("answer").is_empty() && !a.str_at("options").is_empty())
        .map(|a| {
            let answer = a.str_at("answer").replace(['\t', '\n'], " ");
            format!(
                "{}\t{}\t{}\n",
                tsv_escape(&a.at("id").text()),
                tsv_escape(a.str_at("options")),
                tsv_escape(&answer)
            )
        })
        .collect();
    crate::ask::cli::picks(&rows)
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(id, o)| (id.to_string(), o.to_string()))
        .collect()
}

/// The chain events the scoring reads, each with only the fields it reads.
fn ingest(text: &str) -> Result<Vec<Value>, String> {
    let keep = |v: &Value| {
        let a = v.str_at("action");
        let t = v.str_at("text");
        !v.at("id").is_null()
            && (KEPT_ACTIONS.contains(&a)
                || (a == "added" && (t.contains("#of/") || super::score::sweep_quote(t))))
    };
    Ok(objects(text, "the chain events")?
        .into_iter()
        .filter(keep)
        .map(|v| v.fields(&["ts", "action", "id", "by", "from", "to", "text", "why"]))
        .collect())
}

/// Every source the scoring of `want` reads, `src` the registry. Err names the read the run cannot
/// stand without.
pub(crate) fn collect(
    confs: &Confs,
    want: &[String],
    src: &[(String, String)],
) -> Result<Sources, String> {
    let lanes = want.join(" ");
    let unreadable =
        |e: String| format!("could not read which machines make the calls of {lanes}: {e}");
    let held = calls_where_here(confs, want).map_err(unreadable)?;
    let every = every_node(confs, want).map_err(unreadable)?;
    let held_lanes: HashSet<&str> = held
        .iter()
        .flat_map(|(_, _, l)| l.iter().map(String::as_str))
        .collect();
    let here: Vec<String> = src
        .iter()
        .map(|(l, _)| l.clone())
        .filter(|l| !held_lanes.contains(l.as_str()))
        .collect();
    let reviewed = want
        .iter()
        .any(|w| src.iter().any(|(l, s)| l == w && s == "review-fixed"));
    let dispatch = agent_core::store::dispatch_dir();

    let mut unread = Vec::new();
    let got = std::thread::scope(|s| {
        let asks = s.spawn(|| {
            crate::judge::ask_docs(&agent_core::asks::root())
                .into_iter()
                .filter(|a| a.at("judge").truthy() && a.at("judge").as_str() != Some(""))
                .collect::<Vec<Value>>()
        });
        let holds: Vec<_> = held
            .iter()
            .map(|(h, l, ls)| s.spawn(move || (h, l, ls, hop_calls(h, ls))))
            .collect();
        let mine = s.spawn(|| {
            let log = crate::calls::path();
            let (text, bad_read) = crate::calls::text(&log);
            if let Some(why) = bad_read {
                return Err(format!("the call log does not read whole: {why}"));
            }
            let (v, bad) = calls_of(&text, &here);
            if bad > 0 {
                say(
                    TOOL,
                    &format!(
                        "{bad} lines of {}* are not JSON objects, so they were skipped",
                        log.display()
                    ),
                );
            }
            Ok(v.items().to_vec())
        });
        let peers = s.spawn(|| peer_calls(&every));
        let verdicts = s.spawn(|| {
            let p = dispatch.join("verdicts.jsonl");
            if !p.exists() {
                return Ok(Vec::new());
            }
            std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|t| objects(&t, "verdicts"))
        });
        let queue = s.spawn(|| {
            let r = run(
                &cmd_words(
                    "JUDGE_EVAL_QUEUE_CMD",
                    "agent-queue list --json --state all",
                ),
                &[],
            );
            let rows = objects(&r.out, "the queue").map(|v| {
                v.into_iter()
                    .filter(|q| q.str_at("from").starts_with("board:") || !q.at("row").is_null())
                    .collect::<Vec<Value>>()
            });
            (r.rc == Some(0), rows)
        });
        // The notes ingest record: what became of each row a runner wrote (its 7 days are all it
        // keeps, KEEP_DAYS in notes-cli ingest.rs).
        let chain = s.spawn(|| {
            let r = run(
                &cmd_words("JUDGE_EVAL_INGEST_CMD", "notes log --json --days 7"),
                &[],
            );
            (r.rc == Some(0), ingest(&r.out))
        });
        // The review lanes' verdict rows, labelled already: label keeps to its own budget, the
        // timeout is the backstop if it hangs anyway. A killed run leaves no rows.
        let reviews = reviewed.then(|| {
            s.spawn(|| {
                let words = [
                    "timeout",
                    "-k",
                    "5",
                    REVIEW_LABEL_KILL_S,
                    &review_cmd(),
                    "label",
                ]
                .map(str::to_string);
                let r = run(&words, &[]);
                match (r.rc, crate::json::parse(r.out.trim())) {
                    (Some(0), Some(Value::Arr(a))) => Some(a),
                    _ => None,
                }
            })
        });
        // {lane: [each sha its PROMPT files have now]}, of the lanes this run scores: another lane's
        // conf that cannot be read costs it nothing.
        let shas = s.spawn(|| lane_shas(confs, want));
        let join = |what: &str| format!("the {what} read panicked");
        (
            asks.join().map_err(|_| join("ask")),
            holds
                .into_iter()
                .map(|t| t.join().map_err(|_| join("holder")))
                .collect::<Vec<_>>(),
            mine.join().map_err(|_| join("call")),
            peers.join().map_err(|_| join("peer")),
            verdicts.join().map_err(|_| join("verdicts")),
            queue.join().map_err(|_| join("queue")),
            chain.join().map_err(|_| join("chain")),
            reviews.map(|t| t.join().map_err(|_| join("review"))),
            shas.join().map_err(|_| join("prompt")),
        )
    });
    let (asks, holds, mine, peers, verdicts, queue, chain, reviews, shas) = got;
    let here_list: String = here.iter().map(|l| format!(" {l}")).collect();
    let mut calls =
        mine?.map_err(|e| format!("could not read this machine's calls of{here_list} ({e})"))?;
    let shas = shas?.map_err(|e| format!("could not read the lane prompts ({e})"))?;
    // A holder whose calls did not come back is a refusal naming it, never 0 calls: the lanes'
    // verdicts would read as out of scope (dispatch-judge off the holder, ar-10405).
    for t in holds {
        let (h, l, ls, r) = t?;
        let ls = ls.join(" ");
        match r {
            Ok(c) => {
                say(TOOL, &format!("the calls of {ls} are read on {h}, which holds the {l} lease"));
                calls.extend(c);
            }
            Err(why) => {
                return Err(format!(
                    "the calls of {ls} are on {h}, which holds the {l} lease, and could not be read there ({why}): run judge-eval on {h}"
                ))
            }
        }
    }
    let (peers, peer) = peers?;
    dedupe_into(&mut calls, peer);
    let verdicts = verdicts?.unwrap_or_else(|_| {
        unread.push("verdicts".to_string());
        Vec::new()
    });
    let (ok, rows) = queue?;
    if !ok || rows.is_err() {
        unread.push("queue".to_string());
    }
    let queue = rows.unwrap_or_default();
    let (ok, events) = chain?;
    if !ok || events.is_err() {
        unread.push("chain events".to_string());
    }
    let reviews = match reviews {
        None => Vec::new(),
        Some(r) => r?.unwrap_or_else(|| {
            unread.push("review labels".to_string());
            Vec::new()
        }),
    };
    let asks = asks?;
    Ok(Sources {
        picks: picks(&asks),
        asks,
        calls,
        verdicts,
        queue,
        ingest: events.unwrap_or_default(),
        reviews,
        shas,
        peers,
        unread,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str) -> Value {
        Value::obj(vec![("id", Value::Str(id.into()))])
    }

    #[test]
    fn a_peer_call_joins_unless_its_id_was_read_already() {
        let mut calls = vec![call("a"), call("a"), Value::obj(vec![])];
        dedupe_into(
            &mut calls,
            vec![call("a"), call("b"), call("b"), Value::obj(vec![])],
        );
        let ids: Vec<String> = calls.iter().map(|c| c.at("id").text()).collect();
        // this machine's two a's stand as they are; the peer's a and second b do not join
        assert_eq!(ids, ["a", "a", "null", "b", "null"]);
    }

    #[test]
    fn only_a_roster_name_is_read() {
        assert!(host_name("razer-laptop.lan_1"));
        assert!(!host_name("a;rm"));
        assert!(!host_name(""));
    }

    #[test]
    fn the_chain_events_keep_the_scored_actions_and_a_split_or_sweep_add() {
        let text = [
            r#"{"id":"r1","action":"filed","ts":"t","extra":1}"#,
            r#"{"id":"r2","action":"added","text":"x #of/r1"}"#,
            r#"{"id":"r3","action":"added","text":"row; asked 12-01 \"q\""}"#,
            r#"{"id":"r4","action":"added","text":"plain"}"#,
            r#"{"action":"filed"}"#,
            r#"[1]"#,
        ]
        .join("\n");
        let ev = ingest(&text).unwrap();
        let ids: Vec<String> = ev.iter().map(|v| v.at("id").text()).collect();
        assert_eq!(ids, ["r1", "r2", "r3"]);
        assert_eq!(
            ev[0].at("extra"),
            &Value::Null,
            "only the read fields are kept"
        );
        assert!(
            ingest("{nope").is_err(),
            "a log that does not parse is unread, not empty"
        );
    }
}
