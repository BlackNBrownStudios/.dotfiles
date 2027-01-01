//! The run-type profiles' one schema check: every profile has exactly the schema's fields, each enum
//! field a value the schema lists, each kind the fields it needs and none it forbids, every
//! `process_match` an ERE and every `item_match` a jq filter, no harness in two profiles and one default.
//! `fleet-dispatch store run-types-check` runs it (dispatch/profiles.rs), and CI holds the checked-in
//! file to it (`the_checked_in_file_passes`). Each fault is one line; none is a file a reader may use.

use crate::ask::sys::{run, Opt};
use fleet_base::ere::Ere;
use fleet_base::json::Value;

/// The fields whose value must be one the schema lists under the same key.
const ENUMS: [&str; 4] = ["kind", "liveness", "judged_by", "end_classifier"];
/// The ready probe's messages, each a non-empty string.
const PROBE_MESSAGES: [&str; 3] = ["tools_missing", "no_answer", "failed"];

/// The faults of the profile file at `file`, one a line; none for a file every reader may use.
pub fn check(file: &str) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return vec![format!("no profile file at {file}")];
    };
    let Some(doc) = fleet_base::json::parse(&text) else {
        return vec![format!("{file} is not valid JSON")];
    };
    faults(&doc)
}

/// [`check`] over a parsed file.
pub(crate) fn faults(doc: &Value) -> Vec<String> {
    let schema = doc.at("schema");
    let mut out = vec![];
    if schema.at("fields").items().is_empty() {
        out.push("schema.fields is empty".to_string());
    }
    let types = match doc.at("run_types") {
        Value::Obj(t) => t.as_slice(),
        Value::Null => &[],
        _ => return vec!["run_types is not an object of profiles".to_string()],
    };
    for (k, p) in types {
        if matches!(p, Value::Obj(_)) {
            out.extend(profile(schema, p).into_iter().map(|f| format!("{k}: {f}")));
        } else {
            out.push(format!("{k}: not an object"));
        }
    }
    out.extend(shared(types));
    out
}

/// The text of each item of a list that is a string; None for a non-list or any other item.
fn strings(v: &Value) -> Option<Vec<&str>> {
    match v {
        Value::Arr(a) => a.iter().map(Value::as_str).collect(),
        _ => None,
    }
}

fn is_message(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}

fn is_argv(v: &Value) -> bool {
    strings(v).is_some_and(|a| !a.is_empty())
}

/// The keys `want` names that `got` lacks (in `want`'s order), and the ones it has that `want` does not.
fn key_diff<'a>(want: &'a [Value], got: &'a Value) -> (Vec<&'a str>, Vec<&'a str>) {
    let want: Vec<&str> = want.iter().filter_map(Value::as_str).collect();
    let have: Vec<&str> = got.entries().iter().map(|(k, _)| k.as_str()).collect();
    let lacks = want.iter().filter(|w| !have.contains(w)).copied().collect();
    let mut extra: Vec<&str> = have.into_iter().filter(|h| !want.contains(h)).collect();
    extra.sort_unstable();
    extra.dedup();
    (lacks, extra)
}

/// One profile's faults, each without its run type's name.
fn profile(schema: &Value, p: &Value) -> Vec<String> {
    let (lacks, extra) = key_diff(schema.at("fields").items(), p);
    let mut out: Vec<String> = lacks.iter().map(|f| format!("missing field {f}")).collect();
    out.extend(
        extra
            .iter()
            .map(|f| format!("field {f} is not in the schema")),
    );
    for e in ENUMS {
        let v = p.at(e);
        let allowed = schema.at(e).items();
        if !v.is_null() && !allowed.contains(v) {
            let names: Vec<String> = allowed.iter().map(Value::text).collect();
            out.push(format!(
                "{e} {} is not one of {}",
                v.to_json(),
                names.join("|")
            ));
        }
    }
    out.extend(shape(p));
    out.extend(kind_rules(p));
    out.extend(process(p));
    out.extend(probe(schema, p.at("ready_probe")));
    out.extend(item_match(p));
    out
}

/// The types of the fields every kind shares.
fn shape(p: &Value) -> Vec<String> {
    let mut out = vec![];
    if !matches!(p.at("harnesses"), Value::Arr(_)) {
        out.push("harnesses is not a list".to_string());
    }
    if strings(p.at("outside_ends")).is_none() {
        out.push("outside_ends is not a list of end reasons".to_string());
    }
    if !matches!(p.at("default"), Value::Bool(_)) {
        out.push("default is not true or false".to_string());
    }
    if p.at("item_match").as_str().is_none() {
        out.push("item_match is not a string".to_string());
    }
    out
}

/// What each kind needs and forbids: a harness type names harnesses and no filter, a mode a filter
/// and no harness, an agent-run type neither; only a harness type may be the default.
fn kind_rules(p: &Value) -> Vec<String> {
    let kind = p.at("kind").as_str().unwrap_or("");
    let harnesses = match p.at("harnesses") {
        Value::Arr(a) => Some(a.len()),
        _ => None,
    };
    let filter = p.at("item_match").as_str().unwrap_or("");
    let mut out = vec![];
    let mut say = |bad: bool, why: &str| {
        if bad {
            out.push(why.to_string());
        }
    };
    say(
        kind == "harness" && harnesses == Some(0),
        "a harness type names no harness",
    );
    say(
        kind == "harness" && !filter.is_empty(),
        "a harness type has no item_match",
    );
    say(
        kind == "mode" && harnesses.is_some_and(|n| n > 0),
        "a mode names no harness",
    );
    say(
        kind == "mode" && filter.is_empty(),
        "a mode needs an item_match",
    );
    say(
        kind == "agent-run" && (!filter.is_empty() || harnesses.is_some_and(|n| n > 0)),
        "an agent-run type has no harnesses or item_match",
    );
    say(
        p.at("default") == &Value::Bool(true) && kind != "harness",
        "the default profile must be a harness type",
    );
    out
}

/// Only process liveness has a `process_match`, and it is an ERE (pgrep reads it as one and exits 2
/// on a bad one, which a reader takes as cannot-tell).
fn process(p: &Value) -> Vec<String> {
    let Some(m) = p.at("process_match").as_str() else {
        return vec!["process_match is not a string".to_string()];
    };
    let by_process = p.at("liveness").as_str() == Some("process");
    if by_process && m.is_empty() {
        vec!["process liveness needs a process_match".to_string()]
    } else if !by_process && !m.is_empty() {
        vec!["only process liveness has a process_match".to_string()]
    } else if !m.is_empty() && !Ere::new(m).ok() {
        vec![format!("process_match is not an extended regex: {m}")]
    } else {
        vec![]
    }
}

/// A ready probe: null, or every one of the schema's keys with its type (harness-ready in
/// dispatch/ready.rs runs it).
fn probe(schema: &Value, r: &Value) -> Vec<String> {
    match r {
        Value::Null => return vec![],
        Value::Obj(_) => {}
        _ => return vec!["ready_probe is not null or an object".to_string()],
    }
    let (lacks, extra) = key_diff(schema.at("ready_probe_keys").items(), r);
    let mut out: Vec<String> = lacks
        .iter()
        .map(|f| format!("ready_probe lacks {f}"))
        .collect();
    out.extend(
        extra
            .iter()
            .map(|f| format!("ready_probe has an extra {f}")),
    );
    if strings(r.at("tools")).is_none() {
        out.push("ready_probe.tools is not a list of commands".to_string());
    }
    if !is_argv(r.at("cmd")) {
        out.push("ready_probe.cmd is not a non-empty argv".to_string());
    }
    if !matches!(r.at("timeout"), Value::Num(_) | Value::Lit(..)) || r.at("timeout").f() <= 0.0 {
        out.push("ready_probe.timeout is not a positive number of seconds".to_string());
    }
    if !matches!(r.at("sandboxed"), Value::Bool(_)) {
        out.push("ready_probe.sandboxed is not true or false".to_string());
    }
    for m in PROBE_MESSAGES {
        if !is_message(r.at(m)) {
            out.push(format!("ready_probe.{m} is not a message"));
        }
    }
    out.extend(models(r.at("models")));
    out
}

/// The probe's model list: null, or {cmd: a non-empty argv, unknown: a message} (ar-7425).
fn models(m: &Value) -> Vec<String> {
    let why = match m {
        Value::Null => return vec![],
        Value::Obj(_) if !is_argv(m.at("cmd")) => "ready_probe.models.cmd is not a non-empty argv",
        Value::Obj(_) if !is_message(m.at("unknown")) => {
            "ready_probe.models.unknown is not a message"
        }
        Value::Obj(_) => return vec![],
        _ => "ready_probe.models is not null or an object",
    };
    vec![why.to_string()]
}

/// A filter that does not compile is a profile that matches nothing, so it is checked here, not at
/// use, in the position a reader gives it: inside parentheses (RunTypes::mode_filter).
fn item_match(p: &Value) -> Vec<String> {
    let Some(m) = p.at("item_match").as_str().filter(|m| !m.is_empty()) else {
        return vec![];
    };
    let filter = format!("({m}) as $x | 0");
    if run(&["jq", "-n", &filter], &Opt::silent()).ok() {
        vec![]
    } else {
        vec![format!("item_match is not a jq filter: {m}")]
    }
}

/// The faults across profiles: a harness two claim, and a default count other than one.
fn shared(types: &[(String, Value)]) -> Vec<String> {
    let objs = types
        .iter()
        .map(|(_, p)| p)
        .filter(|p| matches!(p, Value::Obj(_)));
    let mut names: Vec<&str> = objs
        .clone()
        .flat_map(|p| p.at("harnesses").items().iter().filter_map(Value::as_str))
        .collect();
    names.sort_unstable();
    let mut out: Vec<String> = names
        .windows(2)
        .filter(|w| w[0] == w[1])
        .map(|w| w[0])
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|h| format!("harness {h} is in two profiles"))
        .collect();
    let defaults = objs
        .filter(|p| p.at("default") == &Value::Bool(true))
        .count();
    if defaults != 1 {
        out.push(format!("{defaults} default profiles, want 1"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real() -> Value {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/fleet-dispatch/run-types.json"
        );
        fleet_base::json::parse(&std::fs::read_to_string(file).unwrap()).unwrap()
    }

    /// The checked-in file with each `(path, json)` set, an empty json removing the key.
    fn with(edits: &[(&str, &str)]) -> Value {
        let mut doc = real();
        for (path, json) in edits {
            let (at, key) = path.rsplit_once('/').unwrap();
            let parent = at.split('/').fold(&mut doc, |v, k| {
                let Value::Obj(kv) = v else {
                    panic!("{path}: no object at {k}")
                };
                &mut kv.iter_mut().find(|(n, _)| n == k).unwrap().1
            });
            match *json {
                "" => parent.remove(key),
                j => parent.put(key, fleet_base::json::parse(j).unwrap()),
            }
        }
        doc
    }

    const NONE: [String; 0] = [];

    #[test]
    fn the_checked_in_file_passes() {
        assert_eq!(faults(&real()), NONE);
    }

    #[test]
    fn each_fault_names_its_profile_and_field() {
        for (path, json, want) in [
            ("codex/liveness", "", "codex: missing field liveness"),
            ("codex/default", "", "codex: missing field default"),
            (
                "canary/outside_ends",
                "",
                "canary: missing field outside_ends",
            ),
            (
                "codex/speed",
                "1",
                "codex: field speed is not in the schema",
            ),
            (
                "codex/judged_by",
                r#""vibes""#,
                r#"codex: judged_by "vibes" is not one of end_classifier|"#,
            ),
            (
                "codex/end_classifier",
                r#""vibes""#,
                r#"codex: end_classifier "vibes" is not one of claude|"#,
            ),
            (
                "codex/harnesses",
                r#""codex""#,
                "codex: harnesses is not a list",
            ),
            (
                "canary/outside_ends",
                r#""limit""#,
                "canary: outside_ends is not a list of end reasons",
            ),
            (
                "claude/kind",
                r#""mode""#,
                "claude: the default profile must be a harness type",
            ),
            (
                "canary/item_match",
                r#""""#,
                "canary: a mode needs an item_match",
            ),
            (
                "codex/item_match",
                r#"".agent""#,
                "codex: a harness type has no item_match",
            ),
            (
                "canary/item_match",
                r#""select(.from ==""#,
                "canary: item_match is not a jq filter",
            ),
            // It compiles alone, and closes the parentheses a reader puts it in.
            (
                "canary/item_match",
                r#""1; def g: 2""#,
                "canary: item_match is not a jq filter",
            ),
            (
                "nim/harnesses",
                r#"["nim","codex"]"#,
                "harness codex is in two profiles",
            ),
            ("claude/default", "false", "0 default profiles, want 1"),
            ("codex/default", "true", "2 default profiles, want 1"),
            (
                "codex/process_match",
                r#""""#,
                "codex: process liveness needs a process_match",
            ),
            (
                "codex/process_match",
                r#""a (run""#,
                "codex: process_match is not an extended regex",
            ),
            (
                "claude/process_match",
                r#""agent-x""#,
                "claude: only process liveness has a process_match",
            ),
            (
                "codex/ready_probe",
                r#""login""#,
                "codex: ready_probe is not null or an object",
            ),
            (
                "codex/ready_probe/timeout",
                "0",
                "codex: ready_probe.timeout is not a positive number of seconds",
            ),
            (
                "codex/ready_probe/models",
                "",
                "codex: ready_probe lacks models",
            ),
            ("agy/ready_probe/cmd", "", "agy: ready_probe lacks cmd"),
            (
                "agy/ready_probe/failed",
                r#""""#,
                "agy: ready_probe.failed is not a message",
            ),
            (
                "agy/ready_probe/models",
                r#""agy models""#,
                "agy: ready_probe.models is not null or an object",
            ),
            (
                "agy/ready_probe/models/cmd",
                "[]",
                "agy: ready_probe.models.cmd is not a non-empty argv",
            ),
            (
                "agy/ready_probe/models/unknown",
                r#""""#,
                "agy: ready_probe.models.unknown is not a message",
            ),
        ] {
            let f = faults(&with(&[(&format!("run_types/{path}"), json)]));
            assert!(
                f.iter().any(|l| l.starts_with(want)),
                "{path} {json}: {f:?}"
            );
        }
    }

    #[test]
    fn a_run_type_that_is_only_a_profile_and_an_escaped_filter_pass() {
        let harness = r#"{"kind":"harness","harnesses":["zeta-h"],"default":false,"item_match":"","liveness":"none","process_match":"","ready_probe":null,"judged_by":"end_classifier","end_classifier":"claude","outside_ends":[]}"#;
        let mode = r#"{"kind":"mode","harnesses":[],"default":false,"item_match":"(.wombat // \"\") != \"\"","liveness":"none","process_match":"","ready_probe":null,"judged_by":"pr","end_classifier":"none","outside_ends":["limit"]}"#;
        let doc = with(&[
            ("run_types/zeta", harness),
            ("run_types/wombat", mode),
            (
                "run_types/canary/item_match",
                r#""(.from // \"\") == \"can\\\\ary\"""#,
            ),
        ]);
        assert_eq!(faults(&doc), NONE);
        let rt = crate::runtypes::RunTypes::parse("rt", &doc.to_json()).unwrap();
        assert_eq!(rt.watch_type_name("zeta-h", ""), Some("zeta"));
    }

    #[test]
    fn a_missing_file_and_one_that_is_not_json_say_which() {
        let dir = fleet_base::test_util::Scratch::new("run-types-check");
        let none = dir.join("none.json").display().to_string();
        assert_eq!(check(&none), [format!("no profile file at {none}")]);
        let bad = dir.join("bad.json");
        std::fs::write(&bad, r#"{"run_types": "#).unwrap();
        let bad = bad.display().to_string();
        assert_eq!(check(&bad), [format!("{bad} is not valid JSON")]);
    }

    /// A run on the ladder that ended outside its model is queued again; a harness run's end is its own.
    #[test]
    fn the_checked_in_ends_are_end_reasons_and_only_the_ladder_modes_have_them() {
        let conf = include_str!("../../../../lib/end-reasons.conf");
        let reasons = agent_core::conf::kv(conf, &["END_REASONS"], "");
        let known: Vec<&str> = reasons["END_REASONS"].split_whitespace().collect();
        let doc = real();
        for (k, p) in doc.at("run_types").entries() {
            let ends = strings(p.at("outside_ends")).unwrap();
            for e in &ends {
                assert!(known.contains(e), "{k}: {e} is no END_REASONS value");
            }
            if p.at("kind").as_str() == Some("mode") {
                for e in ["refused", "limit", "provider", "cut", "handoff", "timeout"] {
                    assert!(ends.contains(&e), "{k} lacks {e}");
                }
                assert!(!ends.contains(&"stopped"), "{k}");
            } else {
                assert!(ends.is_empty(), "{k}: {ends:?}");
            }
        }
        // A trainee's diff is judged by its PR: no run type has a batch review for a judge.
        let judge = doc.dig(&["run_types", "trainee", "judged_by"]);
        assert_eq!(judge.as_str(), Some("pr"));
        let judges = strings(doc.dig(&["schema", "judged_by"])).unwrap();
        assert!(!judges.contains(&"trainee-review"));
    }

    #[test]
    fn the_checked_in_harnesses_are_watched_by_their_panel_their_process_or_nothing() {
        let rt = crate::runtypes::RunTypes::parse("rt", &real().to_json()).unwrap();
        for (h, want) in [
            ("claude", "panel"),
            ("claude-lazer", "panel"),
            ("lazer-reserve", "panel"),
            ("", "panel"),
            ("codex", "process"),
            ("opencode-go", "none"),
            ("claude-cloud", "none"),
        ] {
            assert_eq!(rt.liveness(h, ""), want, "{h}");
        }
    }
}
