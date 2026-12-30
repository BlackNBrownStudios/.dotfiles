//! Why a queue item's run ended (its `end_reason`), read from its harness's own record by the
//! classifier the harness map or its run type names: a Codex rollout (codex-rollout.jq), an opencode
//! session (opencode-session.jq), an agy run's log (agy-result.jq) or a Claude transcript
//! (crate::claude_end), the one classifier for each. The verbs `item-end` and `record-end`
//! are native (src/bin/fleet-dispatch.rs); reap and the trainee settle reach it by the store op.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! item-end --harnesses F --run-types F --claude-projects G --codex-sessions D --codex-jq F --oc-db F --oc-jq F --agy-runs D --agy-jq F [--me HOST] < item   the item's end_reason, or nothing (core.sh)

use super::ladder::{harness_launcher, harness_map, harness_run_dbs, item_rollout};
use super::op::{item, text_out, Ops};
use super::sys::{self, EndPaths, TOOL};
use crate::runtypes::RunTypes;
use crate::session_outcomes::headless::opencode;
use agent_core::paths::readable;
use fleet_base::call::{need, say, Call};
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// item_end: why the item's run ended, None for a harness that names no classifier or a run whose
/// record cannot be found: no evidence is not a reason (reap's failed closes then record
/// `stopped`). The item's `sessions:` hold the ids its run claimed, the newest last; the launcher's
/// timeout tells a timeout from a cut. A run on a fleet worker (`host:` other than `me`) left its
/// record there, so the worker classifies it; one that does not answer gives nothing. A Codex run in
/// which codex named no thread has `end_reason: refused` from agent-codex (record_thread), which a
/// start clears, so it is this run's end on any host, ahead of an older thread's rollout (ar-9391).
pub fn item_end(it: &Value, p: &EndPaths, me: &str) -> Option<String> {
    let agent = match it.at("agent") {
        a if a.truthy() => super::shell_text(a),
        _ => "claude".to_string(),
    };
    let host = super::key_text(it, "host");
    let host = if host == me { String::new() } else { host };
    let map = harness_map(&p.harnesses);
    let classifier = classifier(&map, &p.run_types, &agent)?;
    if classifier == "codex" && super::key_text(it, "end_reason") == "refused" {
        return Some("refused".to_string());
    }
    let ids = session_ids(it);
    if !host.is_empty() {
        return remote(&host, &agent, &ids);
    }
    let t = timeout_s(&map, &agent);
    match classifier.as_str() {
        "opencode" => oc_end(&ids, &t, p, &map),
        "agy" => agy_end(&ids, &t, p),
        "claude" => claude_end(&ids, &p.claude_projects),
        "codex" => {
            let (_, f) = item_rollout(
                it,
                harness_launcher(&p.harnesses, &agent),
                Path::new(&p.codex_sessions),
            )?;
            let f = f.display().to_string();
            jq_end(
                &[
                    "jq",
                    "-rs",
                    "--argjson",
                    "timeout_s",
                    &t,
                    "-f",
                    &p.codex_jq,
                    &f,
                ],
                None,
            )
        }
        _ => None,
    }
}

/// harness_end_classifier: the harness's `end_classifier` in the map (codex, opencode, agy or
/// claude), else its run type's. The map's claude entry states only its ready and capabilities
/// (ar-6693), so claude's classifier is its profile's; reading the map alone gave every Claude reap no
/// end_reason from 2026-11-30 to 2026-12-08. None when neither names one.
fn classifier(map: &Value, run_types: &str, h: &str) -> Option<String> {
    let c = map.at("harnesses").at(h).at("end_classifier");
    if c.truthy() {
        return Some(c.text());
    }
    RunTypes::load(run_types).ok()?.end_classifier(h)
}

/// The ids in `sessions:`, newest first: jq's `split(" ") | reverse`, each part then bash's words.
/// A `sessions` that is no string has none.
fn session_ids(it: &Value) -> Vec<String> {
    match it.at("sessions") {
        Value::Str(s) => s
            .split(' ')
            .rev()
            .flat_map(str::split_whitespace)
            .map(String::from)
            .collect(),
        _ => vec![],
    }
}

/// `(.harnesses[$h].timeout_min // 0) * 60` as a JSON number; 0 for a map that cannot say.
fn timeout_s(map: &Value, h: &str) -> String {
    match map.at("harnesses").at(h).at("timeout_min") {
        Value::Null | Value::Bool(false) => "0".to_string(),
        v => v.as_f64().map_or("0".to_string(), |m| json::num(m * 60.0)),
    }
}

/// The worker's own `fleet-dispatch item-end`, over fleet-host-run (the one ssh path); its first
/// line when that is one end reason's word, else nothing.
fn remote(host: &str, agent: &str, ids: &[String]) -> Option<String> {
    let bin = crate::hosts::host_run();
    // the ids in the order the item lists them, as the bash passed its words
    let mut words = vec![bin.as_str(), host, "fleet-dispatch", "item-end", agent];
    words.extend(ids.iter().rev().map(String::as_str));
    let r = sys::read(&words, None);
    if !r.ok() {
        // a stale or missing worker build exits 3 (front's skew check): said, never read as no answer
        sys::logline(&format!(
            "item-end on {host} exited {}: no end reason read",
            r.code
        ));
    }
    let first = r.out.lines().next()?;
    let word = !first.is_empty()
        && first
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-');
    word.then(|| first.to_string())
}

/// A classifier's jq run, its stderr dropped: what it printed, or None for nothing.
fn jq_end(words: &[&str], stdin: Option<&str>) -> Option<String> {
    let r = sys::read(words, stdin);
    (!r.out.is_empty()).then_some(r.out)
}

/// item_oc_end: the end of the newest opencode session the item claimed that an opencode.db holds:
/// the shared one, then each lane-sandboxed harness's own (ocfree's runs never reach the shared
/// one). The id goes into SQL, so only `ses_<alnum>` passes. A DB that cannot be read is logged
/// and passed over.
fn oc_end(ids: &[String], t: &str, p: &EndPaths, map: &Value) -> Option<String> {
    let dbs: Vec<String> = std::iter::once(p.oc_db.clone())
        .chain(harness_run_dbs(map))
        .collect();
    for id in ids.iter().filter(|id| {
        id.strip_prefix("ses_")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric()))
    }) {
        let sql = format!("SELECT type, time_created, time_updated, json_extract(data, '$.finish') AS finish,\n        json_extract(data, '$.error.type') AS etype FROM session_message WHERE session_id = '{id}' ORDER BY seq");
        for db in dbs.iter().filter(|d| readable(Path::new(d))) {
            let rows = match opencode::read(db, &sql) {
                Ok(rows) if rows.is_empty() => continue,
                Ok(rows) => rows,
                Err(e) => {
                    sys::logline(&format!("item-end: {id} unread from {db}: {e}"));
                    continue;
                }
            };
            let jq = ["jq", "-r", "--argjson", "timeout_s", t, "-f", &p.oc_jq];
            if let Some(why) = jq_end(&jq, Some(&rows)) {
                return Some(why);
            }
        }
    }
    None
}

/// item_agy_end: the end of the newest agy run the item claimed whose log (agent-agy's,
/// AGY_RUNS/<id>.jsonl) is on disk. Only `agy_<digits>` passes: the id names a file.
fn agy_end(ids: &[String], t: &str, p: &EndPaths) -> Option<String> {
    ids.iter()
        .filter(|id| {
            id.strip_prefix("agy_")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|id| format!("{}/{id}.jsonl", p.agy_runs))
        .filter(|f| readable(Path::new(f)))
        .find_map(|f| {
            let jq = [
                "jq",
                "-rnR",
                "--argjson",
                "timeout_s",
                t,
                "-f",
                &p.agy_jq,
                &f,
            ];
            jq_end(&jq, None)
        })
}

/// item_claude_end: the end of the newest Claude session the item claimed whose transcript is on
/// disk (any account's): provider or limit when it ends on the CLI's own error line, cut for one with
/// an assistant message that stops mid-turn, stopped for one that ends any other way, as the other
/// classifiers say of a run that ended with no error; nothing when no transcript is found or the newest
/// has no assistant message.
/// The newest transcript found decides. Only an id of one word of [A-Za-z0-9_-] passes: it names a file.
fn claude_end(ids: &[String], projects: &str) -> Option<String> {
    let t = ids
        .iter()
        .filter(|id| crate::queue::asks::is_id(id))
        .find_map(|id| glob(&format!("{projects}/*/{id}.jsonl")).into_iter().next())?;
    let text = std::fs::read(&t).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    match crate::claude_end::claude_end(&text) {
        Some(e) => Some(e.reason.to_string()),
        None => text
            .contains("\"type\":\"assistant\"")
            .then(|| if mid_turn(&text) { "cut" } else { "stopped" }.to_string()),
    }
}

/// Whether the turn was still going where transcript `tx` stops: its last user or assistant record is
/// a tool's result, or an assistant record that stopped to call a tool, so something outside the model
/// ended the run. Record types and stop_reason only.
fn mid_turn(tx: &str) -> bool {
    tx.lines()
        .rev()
        .filter_map(json::parse)
        .find(|r| matches!(r.at("type").as_str(), Some("assistant" | "user")))
        .is_some_and(|r| {
            let m = r.at("message");
            if r.at("type").as_str() == Some("assistant") {
                return m.at("stop_reason").as_str() == Some("tool_use");
            }
            m.at("content")
                .items()
                .iter()
                .any(|c| c.at("type").as_str() == Some("tool_result"))
        })
}

/// `compgen -G pat` for a pattern whose only wildcard is `*`: the paths it names, sorted, a `*`
/// never matching a leading dot (bash's default, dotglob off).
fn glob(pat: &str) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::from(if pat.starts_with('/') { "/" } else { "" })];
    for part in pat.split('/').filter(|p| !p.is_empty()) {
        let mut next = vec![];
        for base in &found {
            if !part.contains('*') {
                let p = base.join(part);
                if p.symlink_metadata().is_ok() {
                    next.push(p);
                }
                continue;
            }
            let dir = if base.as_os_str().is_empty() {
                Path::new(".")
            } else {
                base
            };
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| star_match(part, n) && (part.starts_with('.') || !n.starts_with('.')))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|n| base.join(n)));
        }
        found = next;
    }
    found
}

/// `name` matches `pat`, each `*` any text (empty too), the rest literal.
fn star_match(pat: &str, name: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if parts.len() == 1 {
        return pat == name;
    }
    if name.len() < first.len() + last.len() || !name.starts_with(first) || !name.ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

fn print(why: Option<String>) -> i32 {
    why.map_or(0, |w| text_out(&w))
}

/// `fleet-dispatch item-end <harness> <session id>...`: why the run of that harness that claimed
/// those ids ended, as item_end reads it here (a worker answers its own runs this way). Exit 2
/// refuses a bad harness or id.
pub fn item_end_verb(args: &[String]) -> i32 {
    match end_of_words("item-end", args) {
        Ok(why) => print(why),
        Err(code) => code,
    }
}

fn end_of_words(verb: &str, args: &[String]) -> Result<Option<String>, i32> {
    let agent = args.first().map_or("", String::as_str);
    if !sys::harness_word(agent) {
        say(TOOL, &format!("{verb}: no harness"));
        return Err(2);
    }
    let ids = &args[1..];
    if let Some(id) = ids.iter().find(|id| !crate::queue::asks::is_id(id)) {
        say(TOOL, &format!("{verb}: {id} is not a session id"));
        return Err(2);
    }
    let it = Value::obj(vec![
        ("agent", Value::Str(agent.to_string())),
        ("sessions", Value::Str(ids.join(" "))),
    ]);
    Ok(item_end(&it, &EndPaths::from_env(), ""))
}

/// `fleet-dispatch record-end <slug> <harness> <session id>...`: item-end's answer written onto the
/// item as its `end_reason`, the one record of why its run ended; nothing found writes nothing.
pub fn record_end_verb(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        say(TOOL, "record-end: no item");
        return 2;
    };
    match end_of_words("item-end", &args[1..]) {
        Ok(Some(why)) => sys::queue_quiet(sys::queue(&["set", slug, &format!("end_reason={why}")])),
        Ok(None) => 0,
        Err(code) => code,
    }
}

/// The record paths item_end reads, from item-end's flags (provider-hold-scan takes the same).
pub(crate) fn end_paths(c: &Call) -> Result<EndPaths, String> {
    Ok(EndPaths {
        harnesses: need(c, "--harnesses")?.to_string(),
        run_types: need(c, "--run-types")?.to_string(),
        claude_projects: need(c, "--claude-projects")?.to_string(),
        codex_sessions: need(c, "--codex-sessions")?.to_string(),
        codex_jq: need(c, "--codex-jq")?.to_string(),
        oc_db: need(c, "--oc-db")?.to_string(),
        oc_jq: need(c, "--oc-jq")?.to_string(),
        agy_runs: need(c, "--agy-runs")?.to_string(),
        agy_jq: need(c, "--agy-jq")?.to_string(),
    })
}

fn item_end_op(c: &Call) -> Result<i32, String> {
    let p = end_paths(c)?;
    Ok(print(item_end(&item(c)?, &p, c.flag("--me").unwrap_or(""))))
}

/// The record paths item_end reads, as the bash passes them (core.sh end_store): item-end's and
/// provider-hold-scan's flags.
pub(crate) const ITEM_END_FLAGS: &[&str] = &[
    "--harnesses",
    "--run-types",
    "--claude-projects",
    "--codex-sessions",
    "--codex-jq",
    "--oc-db",
    "--oc-jq",
    "--agy-runs",
    "--agy-jq",
    "--me",
];

pub(crate) const OPS: &Ops = &[("item-end", ITEM_END_FLAGS, 0, item_end_op)];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_star_matches_any_text_and_the_rest_is_literal() {
        assert!(star_match(".claude*", ".claude") && star_match(".claude*", ".claude-bnb"));
        assert!(star_match("*", "x") && star_match("a*b*c", "abc") && star_match("a*b*c", "a1b2c"));
        // NEGATIVE CONTROL
        assert!(!star_match(".claude*", ".codex") && !star_match("a*b*c", "acb"));
        assert!(!star_match("ab*ba", "aba"));
    }

    #[test]
    fn the_glob_finds_every_accounts_transcript_sorted_and_skips_dot_names_for_a_bare_star() {
        let s = Scratch::new("runend-glob");
        for d in [
            ".claude-b/projects/-x",
            ".claude/projects/-y",
            ".claude/projects/.z",
        ] {
            std::fs::create_dir_all(s.0.join(d)).unwrap();
        }
        for f in [
            ".claude-b/projects/-x/s1.jsonl",
            ".claude/projects/-y/s1.jsonl",
            ".claude/projects/.z/s1.jsonl",
        ] {
            std::fs::write(s.0.join(f), "").unwrap();
        }
        let root = s.0.display().to_string();
        let got = glob(&format!("{root}/.claude*/projects/*/s1.jsonl"));
        let want: Vec<PathBuf> = [
            ".claude/projects/-y/s1.jsonl",
            ".claude-b/projects/-x/s1.jsonl",
        ]
        .iter()
        .map(|f| s.0.join(f))
        .collect();
        assert_eq!(got, want);
        // NEGATIVE CONTROL: an id no transcript has
        assert!(glob(&format!("{root}/.claude*/projects/*/s2.jsonl")).is_empty());
    }

    #[test]
    fn the_newest_claude_transcript_found_decides_its_end() {
        let s = Scratch::new("runend-claude");
        let d = s.0.join("projects/-g");
        std::fs::create_dir_all(&d).unwrap();
        let err = r#"{"type":"assistant","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}"#;
        let fine = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#;
        std::fs::write(d.join("old.jsonl"), format!("{err}\n")).unwrap();
        std::fs::write(d.join("new.jsonl"), format!("{fine}\n")).unwrap();
        std::fs::write(d.join("user.jsonl"), "{\"type\":\"user\"}\n").unwrap();
        let p = s.0.join("projects").display().to_string();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            claude_end(&ids(&["new", "old"]), &p).as_deref(),
            Some("stopped")
        );
        assert_eq!(
            claude_end(&ids(&["old", "new"]), &p).as_deref(),
            Some("provider")
        );
        assert_eq!(
            claude_end(&ids(&["gone", "old"]), &p).as_deref(),
            Some("provider")
        );
        // NEGATIVE CONTROL: no assistant message, no transcript, an id that is no file name
        assert_eq!(claude_end(&ids(&["user", "old"]), &p), None);
        assert_eq!(claude_end(&ids(&["gone"]), &p), None);
        assert_eq!(claude_end(&ids(&["../g/old"]), &p), None);
    }

    #[test]
    fn a_claude_transcript_that_stops_mid_turn_is_cut() {
        let s = Scratch::new("runend-cut");
        let d = s.0.join("projects/-g");
        std::fs::create_dir_all(&d).unwrap();
        let call = r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}}"#;
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#;
        let done = r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}"#;
        // the CLI's own records after the last message are no part of the turn
        let after = r#"{"type":"system","subtype":"turn_duration"}"#;
        let p = s.0.join("projects").display().to_string();
        let end = |id: &str, lines: &[&str]| {
            std::fs::write(d.join(format!("{id}.jsonl")), lines.join("\n")).unwrap();
            claude_end(&[id.to_string()], &p)
        };
        assert_eq!(
            end("result", &[call, result, after]).as_deref(),
            Some("cut")
        );
        assert_eq!(end("call", &[call, after]).as_deref(), Some("cut"));
        // a tail cut mid-write leaves a last line that is no JSON
        assert_eq!(
            end("partial", &[call, result, "{\"type\":\"assi"]).as_deref(),
            Some("cut")
        );
        // NEGATIVE CONTROL: a turn the model finished
        assert_eq!(
            end("done", &[call, result, done, after]).as_deref(),
            Some("stopped")
        );
        // NEGATIVE CONTROL: the CLI's notice for a background task it killed as the session closed
        let notice = r#"{"type":"user","origin":{"kind":"task-notification"},"message":{"content":"<task-notification><status>killed</status></task-notification>"}}"#;
        assert_eq!(end("closed", &[done, notice]).as_deref(), Some("stopped"));
    }

    #[test]
    fn sessions_read_newest_first_and_the_timeout_is_seconds() {
        let it = json::parse(r#"{"sessions":"a b  c"}"#).unwrap();
        assert_eq!(session_ids(&it), ["c", "b", "a"]);
        let map = json::parse(r#"{"harnesses":{"x":{"timeout_min":120},"y":{"timeout_min":"z"}}}"#)
            .unwrap();
        assert_eq!(timeout_s(&map, "x"), "7200");
        // NEGATIVE CONTROL: no sessions string, no timeout, a timeout that is no number
        assert!(session_ids(&json::parse(r#"{"sessions":3}"#).unwrap()).is_empty());
        assert_eq!(timeout_s(&map, "w"), "0");
        assert_eq!(timeout_s(&map, "y"), "0");
    }

    #[test]
    fn a_classifier_is_the_maps_then_the_run_types() {
        let s = Scratch::new("runend-class");
        let rt = s.0.join("rt.json");
        std::fs::write(&rt, r#"{"run_types":{"c":{"kind":"harness","default":true,"harnesses":["claude"],"end_classifier":"claude"}}}"#).unwrap();
        let rt = rt.display().to_string();
        let map = json::parse(r#"{"harnesses":{"codex":{"end_classifier":"codex"},"claude":{}}}"#)
            .unwrap();
        assert_eq!(classifier(&map, &rt, "codex").as_deref(), Some("codex"));
        assert_eq!(classifier(&map, &rt, "claude").as_deref(), Some("claude"));
        // NEGATIVE CONTROL: a harness neither names, and a run-types file that cannot be read
        assert_eq!(classifier(&map, &rt, "nobody"), None);
        assert_eq!(classifier(&map, "/nonexistent/rt.json", "claude"), None);
    }
}
