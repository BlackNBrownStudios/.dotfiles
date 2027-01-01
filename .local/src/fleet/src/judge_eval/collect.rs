//! Every source the scoring reads, read once per run however many windows it scores. The reads are
//! independent, so they run side by side; what each one leaves unread is scored as empty and named
//! in `Sources::unread`, which a KPI's reason leads with. A read the scoring cannot stand without
//! (where a lane's calls are made, this machine's calls, the prompts, a lease holder's calls) fails
//! the run by name instead: scored without it, a lane reads quietly wrong.

use super::score::Sources;
use super::{calls_of, calls_where_here, every_node, lane_shas, Confs, TOOL};
use fleet_base::json::{tsv_escape, Value};
use fleet_base::said::say;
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
    let v = fleet_base::env_set(var).unwrap_or_else(|| default.to_string());
    v.split_whitespace().map(str::to_string).collect()
}

/// The command that runs one command on another machine: JUDGE_EVAL_PEER_RUN (a test's stub), else
/// fleet-host-run. A lease holder and a peer run only `judge-eval calls`, which reads no other
/// machine, so a read never recurses.
fn hop_cmd() -> Vec<String> {
    cmd_words("JUDGE_EVAL_PEER_RUN", &fleet_store::hosts::host_run())
}

/// The findings record's one reader (`review-findings`): its reviewers are the review-fixed lanes,
/// and `label` scores them. JUDGE_EVAL_REVIEW_CMD is one executable path: an override with
/// arguments goes in a wrapper script.
fn review_cmd() -> String {
    fleet_base::env_set("JUDGE_EVAL_REVIEW_CMD").unwrap_or_else(|| {
        fleet_base::checkout::local()
            .map(|l| l.join("bin/review-findings").display().to_string())
            .unwrap_or_else(|_| "review-findings".into())
    })
}

/// A finished command: its exit code (None when it did not start or ended on a signal), its stdout
/// and its stderr.
struct Ran {
    rc: Option<i32>,
    out: String,
    err: String,
}

fn run(words: &[String], env: &[(&str, &str)]) -> Ran {
    let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let mut c = Command::new(words.first().map_or("", String::as_str));
    c.args(words.iter().skip(1))
        .envs(env.iter().copied())
        .stdin(Stdio::null());
    let (rc, out, err) = match fleet_base::output(&mut c) {
        Ok(o) => (o.status.code(), lossy(&o.stdout), lossy(&o.stderr)),
        Err(e) => (None, String::new(), format!("{}: {e}", words.join(" "))),
    };
    Ran { rc, out, err }
}

/// The first line of a text, what a reason quotes of a failure.
fn first(text: &str) -> String {
    text.lines().next().unwrap_or("").to_string()
}

/// Every value of a JSON text, the objects kept: jq's `-s '[.[] | objects]'`. Err when the text does
/// not parse whole.
fn objects(text: &str, what: &str) -> Result<Vec<Value>, String> {
    Ok(fleet_base::json::slurp(text, what)?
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
    use fleet_store::hosts::{agent_state, ssh_why, Cfg, SSH_LOST};
    let lost = r.rc == Some(SSH_LOST);
    let why = if lost {
        ssh_why(host, &r.err, &Cfg::from_env().group, agent_state).0
    } else {
        first(&r.err)
    };
    let rc = r.rc.map_or("none".to_string(), |c| c.to_string());
    if why.is_empty() {
        format!("no answer (exit {rc})")
    } else {
        why
    }
}

/// A host's `judge-eval calls <lanes>` over one hop, its calls when it answered with an array.
fn hop_calls(host: &str, lanes: &[String]) -> Result<Vec<Value>, String> {
    let words = [
        hop_cmd(),
        vec![host.into(), "judge-eval".into(), "calls".into()],
        lanes.to_vec(),
    ]
    .concat();
    let r = run(&words, &[("FLEET_SSH_DEADLINE", HOST_READ_S)]);
    match fleet_base::json::parse(r.out.trim()) {
        Some(Value::Arr(a)) => Ok(a),
        _ => Err(hop_why(host, &r)),
    }
}

/// A roster host name, the only kind of word a peer is read by.
fn host_name(h: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    !h.is_empty() && h.chars().all(ok)
}

/// The fleet peers' calls of the every-node lanes: a verdict judged on a peer names a call only the
/// peer has. `{read: [host], unread: {host: why}}` and the calls, each unread peer said.
fn peer_calls(every: &[String]) -> (Value, Vec<Value>) {
    let (mut read, mut unread, mut calls) = (Vec::new(), Vec::new(), Vec::new());
    let lanes = every.join(" ");
    // The roster: JUDGE_EVAL_PEERS (a command with its words, a test's stub), else `hosts::peers`.
    let hosts = match fleet_base::env_set("JUDGE_EVAL_PEERS") {
        _ if every.is_empty() => Ok(Vec::new()),
        Some(v) => {
            let r = run(&cmd_words("JUDGE_EVAL_PEERS", &v), &[]);
            let hosts = r.out.split_whitespace().map(str::to_string).collect();
            if r.rc == Some(0) {
                Ok(hosts)
            } else {
                Err(first(&r.err))
            }
        }
        None => {
            fleet_store::hosts::peers(&fleet_store::hosts::Cfg::from_env()).map_err(|e| first(&e))
        }
    };
    let hosts = hosts.unwrap_or_else(|e| {
        let why = format!("the fleet roster did not read ({e})");
        say(
            TOOL,
            &format!("{why}, so the calls of {lanes} are this machine's own"),
        );
        unread.push(("roster".to_string(), Value::Str(why)));
        Vec::new()
    });
    let hop = |h: &String| {
        (
            h.clone(),
            if host_name(h) {
                hop_calls(h, every)
            } else {
                Err("not a roster host name".into())
            },
        )
    };
    for (h, r) in in_parallel(&hosts, hop) {
        match r {
            Ok(c) => {
                read.push(Value::Str(h));
                calls.extend(c);
            }
            Err(why) => {
                say(TOOL, &format!("the calls of {lanes} on {h} could not be read ({why}), so the verdicts judged there read as under no prompt"));
                fleet_base::json::put_key(&mut unread, &h, Value::Str(why));
            }
        }
    }
    (
        Value::obj(vec![
            ("read", Value::Arr(read)),
            ("unread", Value::Obj(unread)),
        ]),
        calls,
    )
}

/// `f` on its own thread in `s`, saying through the caller's sink (`fleet_base::said`).
fn go<'scope, T: Send + 'scope>(
    s: &'scope std::thread::Scope<'scope, '_>,
    f: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    s.spawn(fleet_base::said::carried(f))
}

/// `f` of each item, each on its own thread, in the items' order.
fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|s| {
        let f = &f;
        let hops: Vec<_> = items.iter().map(|x| go(s, move || f(x))).collect();
        hops.into_iter()
            .map(|t| t.join().expect("a read does not panic"))
            .collect()
    })
}

/// `calls` with each of `more` whose id was not read already: a call is one line on one machine,
/// and the lease holder's read may carry it too. This machine's are taken as they are.
fn dedupe_into(calls: &mut Vec<Value>, more: Vec<Value>) {
    let id = |c: &Value| (!c.at("id").is_null()).then(|| c.at("id").text());
    let mut seen: HashSet<String> = calls.iter().filter_map(id).collect();
    for c in more {
        if id(&c).is_none_or(|i| seen.insert(i)) {
            calls.push(c);
        }
    }
}

/// `{ask id: the one option its answer names}`, for each answered ask with options: the option
/// itself, one with a note, or free text typed in a session. The rest carry no label.
fn picks(asks: &[Value]) -> HashMap<String, String> {
    let mut rows = String::new();
    for a in asks
        .iter()
        .filter(|a| !a.str_at("answer").is_empty() && !a.str_at("options").is_empty())
    {
        let answer = a.str_at("answer").replace(['\t', '\n'], " ");
        let cells =
            [a.at("id").text(), a.str_at("options").to_string(), answer].map(|c| tsv_escape(&c));
        rows += &format!("{}\n", cells.join("\t"));
    }
    let pick = |l: &str| {
        l.split_once('\t')
            .map(|(id, o)| (id.to_string(), o.to_string()))
    };
    crate::ask::cli::picks(&rows)
        .lines()
        .filter_map(pick)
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

/// `var`'s command (else `default`) run: whether it exited 0, and its stdout.
fn ok_run(var: &str, default: &str) -> (bool, String) {
    let r = run(&cmd_words(var, default), &[]);
    (r.rc == Some(0), r.out)
}

/// This machine's calls of the lanes `here`.
fn my_calls(here: &[String]) -> Result<Vec<Value>, String> {
    let log = crate::calls::path();
    let (text, bad_read) = crate::rotated::text(&log);
    if let Some(why) = bad_read {
        return Err(format!("the call log does not read whole: {why}"));
    }
    let (v, bad) = calls_of(&text, here);
    if bad > 0 {
        let log = log.display();
        say(
            TOOL,
            &format!("{bad} lines of {log}* are not JSON objects, so they were skipped"),
        );
    }
    Ok(v.items().to_vec())
}

fn read_verdicts() -> Result<Vec<Value>, String> {
    let p = fleet_store::dispatch_conf::verdicts_file();
    let text = match fleet_store::dispatch_conf::verdicts_read(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    objects(&text, "verdicts")
}

/// The queue items that came off a board row.
fn read_queue() -> (bool, Result<Vec<Value>, String>) {
    let (ok, out) = ok_run(
        "JUDGE_EVAL_QUEUE_CMD",
        "agent-queue list --json --state all",
    );
    let rows = objects(&out, "the queue").map(|v| {
        v.into_iter()
            .filter(|q| q.str_at("from").starts_with("board:") || !q.at("row").is_null())
            .collect()
    });
    (ok, rows)
}

/// The review lanes' verdict rows, labelled already: label keeps to its own budget, the timeout is
/// the backstop if it hangs anyway. A killed run leaves no rows.
fn review_labels() -> Option<Vec<Value>> {
    let words = [
        "timeout",
        "-k",
        "5",
        REVIEW_LABEL_KILL_S,
        &review_cmd(),
        "label",
    ];
    let r = run(&words.map(str::to_string), &[]);
    match (r.rc, fleet_base::json::parse(r.out.trim())) {
        (Some(0), Some(Value::Arr(a))) => Some(a),
        _ => None,
    }
}

type Rows = Result<Vec<Value>, String>;

/// Every read `collect` makes, each on its own thread, as they came back.
struct Reads {
    here: Vec<String>,
    asks: Vec<Value>,
    holds: Vec<(String, String, Vec<String>, Rows)>,
    mine: Rows,
    peers: (Value, Vec<Value>),
    verdicts: Rows,
    queue: (bool, Rows),
    chain: (bool, Rows),
    reviews: Option<Option<Vec<Value>>>,
    shas: Result<Value, String>,
}

/// `h` joined; a read that panicked is an Err naming it.
fn joined<T>(h: std::thread::ScopedJoinHandle<'_, T>, what: &str) -> Result<T, String> {
    h.join().map_err(|_| format!("the {what} read panicked"))
}

fn reads(confs: &Confs, want: &[String], src: &[(String, String)]) -> Result<Reads, String> {
    let lanes = want.join(" ");
    let unreadable =
        |e: String| format!("could not read which machines make the calls of {lanes}: {e}");
    let held = calls_where_here(confs, want).map_err(unreadable)?;
    let every = every_node(confs, want).map_err(unreadable)?;
    let held_lanes: HashSet<&String> = held.iter().flat_map(|(_, _, l)| l).collect();
    let here: Vec<String> = src
        .iter()
        .map(|(l, _)| l.clone())
        .filter(|l| !held_lanes.contains(l))
        .collect();
    let reviewed = want
        .iter()
        .any(|w| src.iter().any(|(l, s)| l == w && s == "review-fixed"));
    std::thread::scope(|s| {
        let judged = |a: &Value| a.at("judge").truthy() && a.at("judge").as_str() != Some("");
        let asks = go(s, move || {
            crate::judge::ask_docs(&agent_core::asks::root())
                .into_iter()
                .filter(judged)
                .collect::<Vec<_>>()
        });
        let holds = go(s, || {
            in_parallel(&held, |(h, l, ls)| {
                (h.clone(), l.clone(), ls.clone(), hop_calls(h, ls))
            })
        });
        let mine = go(s, || my_calls(&here));
        let peers = go(s, || peer_calls(&every));
        let verdicts = go(s, read_verdicts);
        let queue = go(s, read_queue);
        // The notes ingest record: what became of each row a runner wrote (its 7 days are all it
        // keeps, KEEP_DAYS in notes-cli ingest.rs).
        let chain = go(s, || {
            let (ok, out) = ok_run("JUDGE_EVAL_INGEST_CMD", "notes log --json --days 7");
            (ok, ingest(&out))
        });
        let reviews = reviewed.then(|| go(s, review_labels));
        // {lane: [each sha its PROMPT files have now]}, of the lanes this run scores: another lane's
        // conf that cannot be read costs it nothing.
        let shas = go(s, || lane_shas(confs, want));
        Ok(Reads {
            reviews: reviews.map(|t| joined(t, "review")).transpose()?,
            asks: joined(asks, "ask")?,
            holds: joined(holds, "holder")?,
            mine: joined(mine, "call")?,
            peers: joined(peers, "peer")?,
            verdicts: joined(verdicts, "verdicts")?,
            queue: joined(queue, "queue")?,
            chain: joined(chain, "chain")?,
            shas: joined(shas, "prompt")?,
            here: here.clone(),
        })
    })
}

/// Every source the scoring of `want` reads, `src` the registry. Err names the read the run cannot
/// stand without.
pub(crate) fn collect(
    confs: &Confs,
    want: &[String],
    src: &[(String, String)],
) -> Result<Sources, String> {
    let r = reads(confs, want, src)?;
    let here_list: String = r.here.iter().map(|l| format!(" {l}")).collect();
    let mut calls = r
        .mine
        .map_err(|e| format!("could not read this machine's calls of{here_list} ({e})"))?;
    let shas = r
        .shas
        .map_err(|e| format!("could not read the lane prompts ({e})"))?;
    // A holder whose calls did not come back is a refusal naming it, never 0 calls: the lanes'
    // verdicts would read as out of scope (dispatch-judge off the holder, ar-10405).
    for (h, l, ls, c) in r.holds {
        let ls = ls.join(" ");
        let c = c.map_err(|why| format!("the calls of {ls} are on {h}, which holds the {l} lease, and could not be read there ({why}): run judge-eval on {h}"))?;
        say(
            TOOL,
            &format!("the calls of {ls} are read on {h}, which holds the {l} lease"),
        );
        calls.extend(c);
    }
    let ((peers, peer), (qok, queue), (cok, events)) = (r.peers, r.queue, r.chain);
    dedupe_into(&mut calls, peer);
    let reviews = r.reviews;
    let unread = [
        (r.verdicts.is_ok(), "verdicts"),
        (qok && queue.is_ok(), "queue"),
        (cok && events.is_ok(), "chain events"),
        (
            reviews.as_ref().is_none_or(Option::is_some),
            "review labels",
        ),
    ];
    Ok(Sources {
        picks: picks(&r.asks),
        asks: r.asks,
        calls,
        verdicts: r.verdicts.unwrap_or_default(),
        queue: queue.unwrap_or_default(),
        ingest: events.unwrap_or_default(),
        reviews: reviews.flatten().unwrap_or_default(),
        shas,
        peers,
        unread: unread
            .iter()
            .filter(|u| !u.0)
            .map(|u| u.1.to_string())
            .collect(),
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
