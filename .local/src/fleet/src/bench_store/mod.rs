//! The bench store (`~/.agent/bench/`) as its readers and its one-line writers use it: where it is,
//! its values, the open findings (findings.rs), the open-PR report (prs.rs) and a response to a finding. fleet-bench writes the facts; the shepherd and dispatch read
//! them here, so neither starts fleet-bench to learn one (coupling.conf: an actor runs no observer).

pub mod findings;
pub mod prs;

use fleet_base::env_set;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// bash's `now`, strict: `BENCH_NOW`, else the clock, and a `BENCH_NOW` that is no epoch is an error (the lenient read,
/// which takes the clock for one, is `bench::native::now`).
pub(crate) fn now() -> Result<i64, String> {
    match env_set("BENCH_NOW") {
        Some(v) => v.parse().map_err(|_| format!("BENCH_NOW is no epoch: {v}")),
        None => Ok(fleet_base::clock::now()),
    }
}

/// The bench dir, to read: `FLEET_BENCH_DIR`, else the bench store.
pub(crate) fn bench_dir() -> PathBuf {
    env_set("FLEET_BENCH_DIR").map_or_else(|| agent_core::store::path("bench"), PathBuf::from)
}

/// The bench dir, to write: the store's own writer check.
pub(crate) fn bench_write_dir() -> Result<PathBuf, String> {
    match env_set("FLEET_BENCH_DIR") {
        Some(d) => Ok(d.into()),
        None => agent_core::store_write_dir!("bench").map_err(|e| e.to_string()),
    }
}

/// The values of a store file; one that is missing or empty holds none.
pub(crate) fn stored(f: &Path) -> Result<Vec<Value>, String> {
    if std::fs::metadata(f).map_or(true, |m| m.len() == 0) {
        return Ok(Vec::new());
    }
    values(f)
}

/// What a `respond` may say it did.
pub const RESPONSE_ACTIONS: [&str; 5] = ["paged", "asked", "filed-row", "cancelled", "fixed"];

/// `^[a-z-]+ [^ ]+ @[0-9]+$`: a finding's fact, `<rule> <scope> @<episode>`.
fn is_fact(s: &str) -> bool {
    let p: Vec<&str> = s.split(' ').collect();
    matches!(p[..], [rule, scope, ep]
        if !rule.is_empty()
            && rule.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            && !scope.is_empty()
            && ep.strip_prefix('@').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// Whether a response may be written: a finding's fact, a named actor and a known action.
pub fn is_response(fact: &str, actor: &str, action: &str) -> bool {
    is_fact(fact) && !actor.is_empty() && RESPONSE_ACTIONS.contains(&action)
}

/// Append to `dir`'s responses.jsonl who did what about one finding episode, and when.
pub fn respond_in(
    dir: &Path,
    epoch: i64,
    fact: &str,
    actor: &str,
    action: &str,
    rf: &str,
) -> Result<(), String> {
    if !is_response(fact, actor, action) {
        return Err(format!("no response to a finding: {fact} {actor} {action}"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let s = |t: &str| Value::Str(t.into());
    let row = Value::obj(vec![
        ("epoch", Value::Num(epoch as f64)),
        ("fact", s(fact)),
        ("actor", s(actor)),
        ("action", s(action)),
        ("ref", s(rf)),
    ]);
    agent_core::files::append(&dir.join("responses.jsonl"), &(row.to_json() + "\n"))
        .map_err(|e| format!("responses.jsonl: {e}"))
}

/// `respond_in` on the bench store, now.
pub fn respond(fact: &str, actor: &str, action: &str, rf: &str) -> Result<(), String> {
    respond_in(&bench_write_dir()?, now()?, fact, actor, action, rf)
}

/// Every JSON value in `f` (jq's `--slurpfile`); a file jq could not read fails it.
pub fn values(f: &Path) -> Result<Vec<Value>, String> {
    values_with(f, |v| v)
}

/// `values` with `each` applied to each value as it is read, so a reader that keeps a few fields
/// never holds the whole of every row.
pub fn values_with(f: &Path, each: impl FnMut(Value) -> Value) -> Result<Vec<Value>, String> {
    values_in_with(&crate::outcomes::read(f)?, &f.display().to_string(), each)
}

/// Every JSON value in `text`, read from `name`; one that is not JSON fails it.
pub fn values_in(text: &str, name: &str) -> Result<Vec<Value>, String> {
    values_in_with(text, name, |v| v)
}

fn values_in_with(
    text: &str,
    name: &str,
    mut each: impl FnMut(Value) -> Value,
) -> Result<Vec<Value>, String> {
    json::stream(text)
        .map(|r| {
            r.map(|(v, _)| each(v))
                .map_err(|_| format!("{name}: not JSON"))
        })
        .collect()
}

/// core.sh's kv_json: jq's `from_entries` over the `key=value` lines, the text after a second `=` dropped;
/// a value jq's `tonumber` refuses is null, and a repeated key keeps its place and takes the last.
pub(crate) fn kv_json(text: &str) -> Value {
    let mut out = Value::Obj(Vec::new());
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let mut f = line.split('=');
        let key = f.next().unwrap_or_default();
        let v = f.next().and_then(json::tonumber).unwrap_or(Value::Null);
        out.put(key, v);
    }
    out
}

/// The bars of the kpi-thresholds file `file`, its one home: each bare `name=value` line (a name of
/// a-z, 0-9 and _), comments and anything else left out; nothing for an unreadable file.
pub(crate) fn bars(file: &Path) -> String {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let named = |k: &str| {
        !k.is_empty()
            && k.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    text.split('\n')
        .filter(|l| l.split_once('=').is_some_and(|(k, _)| named(k)))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_the_named_lines_as_written() {
        let dir = std::env::temp_dir().join(format!("vals-bars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("kpi-thresholds");
        std::fs::write(
            &f,
            "# a=1 comment\ncost_per_pr_max=4.0\nBad=2\n=3\nno_value\nfinding_x_max=5\n",
        )
        .unwrap();
        assert_eq!(bars(&f), "cost_per_pr_max=4.0\nfinding_x_max=5\n");
        assert_eq!(bars(&dir.join("none")), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kv_json_matches_jq() {
        let got = kv_json("a=1\n\nb=x\nc\na=2.50\nd=3=4\ne=\n");
        assert_eq!(
            got.to_pretty(),
            "{\n  \"a\": 2.50,\n  \"b\": null,\n  \"c\": null,\n  \"d\": 3,\n  \"e\": null\n}"
        );
        assert_eq!(kv_json("").to_pretty(), "{}");
    }

    #[test]
    fn a_fact_is_rule_scope_and_episode() {
        assert!(is_fact("starved pool:old @1793"));
        assert!(is_fact("host-overload razer @0"));
        for bad in [
            "",
            "starved pool:old",
            "Starved p @1",
            "starved p @",
            "starved p @1x",
            "starved  @1",
            "a b @1 c",
        ] {
            assert!(!is_fact(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_response_is_one_line_in_key_order_and_a_bad_one_is_refused() {
        let s = fleet_base::test_util::Scratch::new("bench-store-respond");
        let fact = "stale-board agent-runtime @1766";
        respond_in(&s.0, 1766170000, fact, "human", "fixed", "").unwrap();
        assert!(respond_in(&s.0, 1, "no fact", "human", "fixed", "").is_err());
        assert!(respond_in(&s.0, 1, fact, "human", "shrugged", "").is_err());
        assert_eq!(
            std::fs::read_to_string(s.0.join("responses.jsonl")).unwrap(),
            "{\"epoch\":1766170000,\"fact\":\"stale-board agent-runtime @1766\",\"actor\":\"human\",\"action\":\"fixed\",\"ref\":\"\"}\n"
        );
    }
}
