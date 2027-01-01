//! The call ledger, `calls.jsonl`: one line per registered agent call. agentctl-run's harnesses
//! (run/harness) hand each print call's reply to [`record`]; the shepherd's passes, which run as interactive
//! sessions, write theirs with [`session`]. budget.rs sums these lines. Field names follow the
//! OTel GenAI conventions where one exists (gen_ai.*); `raw` keeps only the model's final text,
//! capped at RAW_MAX.

use fleet_base::json::{self, Value};
use fleet_base::var;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The most characters of a reply a call line keeps.
const RAW_MAX: usize = 4096; // limit(size): a call line stays one short jsonl row; no work waits on it

/// `AGENTCTL_CALLS`, else `${XDG_STATE_HOME:-~/.local/state}/agentctl/calls.jsonl`.
pub fn path() -> PathBuf {
    let set = var("AGENTCTL_CALLS");
    if !set.is_empty() {
        return PathBuf::from(set);
    }
    let state = var("XDG_STATE_HOME");
    let state = if state.is_empty() {
        agent_core::session::home().join(".local/state")
    } else {
        PathBuf::from(state)
    };
    state.join("agentctl/calls.jsonl")
}

/// The call log at `calls` and its rotations (`calls.jsonl.N`, the older ones gzipped), sorted by name;
/// none when its directory does not exist.
pub fn files(calls: &Path) -> Result<Vec<PathBuf>, String> {
    let (Some(dir), Some(base)) = (calls.parent(), calls.file_name().and_then(|b| b.to_str()))
    else {
        return Ok(Vec::new());
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| rotation(n, base)))
        .map(|e| e.path())
        .collect();
    files.sort();
    Ok(files)
}

/// Every line of the call log and its rotations, the gzipped ones read through `zcat -f`, and why
/// that is not all of them when one did not read; empty when there is no log.
pub fn text(calls: &Path) -> (String, Option<String>) {
    let files = match files(calls) {
        Ok(f) if f.is_empty() => return Default::default(),
        Ok(f) => f,
        Err(e) => return (String::new(), Some(e)),
    };
    let mut cmd = Command::new("zcat");
    cmd.arg("-f")
        .arg("--")
        .args(&files)
        .stdin(std::process::Stdio::null());
    match fleet_base::output(&mut cmd) {
        Ok(o) => {
            let said = String::from_utf8_lossy(&o.stderr);
            let why = said.lines().find(|l| !l.trim().is_empty());
            let why = (!o.status.success())
                .then(|| why.map_or_else(|| format!("zcat: {}", o.status), |l| l.trim().into()));
            (String::from_utf8_lossy(&o.stdout).into_owned(), why)
        }
        Err(e) => (String::new(), Some(format!("zcat: {e}"))),
    }
}

/// The name a call is recorded (and budgeted) under: AGENTCTL_AGENT, else AGENTCTL_NAME; empty
/// for a hand run. `var` reads a variable of the call's environment.
pub fn name(var: impl Fn(&str) -> String) -> String {
    [var("AGENTCTL_AGENT"), var("AGENTCTL_NAME")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

/// A fresh call id: 12 hex digits from /dev/urandom, the form every caller's id takes.
pub fn new_id() -> String {
    let mut b = [0u8; 6];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut b);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `line` appended to the ledger under its flock, the directory made first. A write that fails
/// is said; the call it records has already run.
pub fn append(line: &str) {
    let p = path();
    if let Err(e) = append_locked(&p, line) {
        eprintln!("calls: cannot append to {}: {e}", p.display());
    }
}

/// `line` appended to `path` under the file's flock, its directory made first.
pub(crate) fn append_locked(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.lock()?;
    (&f).write_all(format!("{line}\n").as_bytes())
}

/// The reply's text, as a plain run prints it, and the result object the line reads (`{}` when
/// the reply is not one): `.structured_output // .result` for claude, the first choice's content
/// for an OpenAI completion, a claude error result's `errors` joined `; `, else the raw reply.
pub fn reply(out: &str) -> (String, Value) {
    let out = out.trim_end_matches('\n');
    let raw = || (out.to_string(), Value::Obj(vec![]));
    let Some(v) = json::parse(out).filter(|v| matches!(v, Value::Obj(_))) else {
        return raw();
    };
    let has = |k: &str| v.get(k).is_some();
    let text = if has("result") || has("structured_output") {
        v.or("structured_output", v.at("result")).clone()
    } else if has("choices") || has("error") {
        match v.at("choices") {
            Value::Arr(a) => match a.first().map(|c| c.at("message")) {
                Some(m @ (Value::Obj(_) | Value::Null)) => {
                    m.or("content", &Value::Str(String::new())).clone()
                }
                None => Value::Str(String::new()),
                Some(_) => return raw(),
            },
            Value::Null => Value::Str(String::new()),
            _ => return raw(),
        }
    } else if v.at("type") == &Value::Str("result".into()) {
        let errs = match v.at("errors") {
            Value::Null | Value::Bool(false) => vec![],
            Value::Arr(a) => a.iter().map(Value::text).collect(),
            _ => return raw(),
        };
        Value::Str(errs.join("; "))
    } else {
        return raw();
    };
    // jq -e: a null or false text is no text, and the reply goes out as it came.
    if !text.truthy() {
        return raw();
    }
    (text.text().trim_end_matches('\n').to_string(), v)
}

/// The object with every null or empty-string field dropped (`with_entries(select(...))`).
fn kept(kv: Vec<(&str, Value)>) -> Value {
    Value::obj(
        kv.into_iter()
            .filter(|(_, v)| !matches!(v, Value::Null) && v != &Value::Str(String::new()))
            .collect(),
    )
}

fn s(x: String) -> Value {
    Value::Str(x)
}

/// The first `n` characters of `t`.
pub(crate) fn chars(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

/// What a print call's line names it by, each empty when the call has none.
#[derive(Default)]
pub struct Made {
    pub id: String,
    /// The call's [`name`].
    pub agent: String,
    pub role: String,
    pub harness: String,
    /// The claude-acct account it spent.
    pub account: String,
    /// The sandbox profile it ran under.
    pub sandbox: String,
    /// The model asked for.
    pub model: String,
    pub prompt: String,
    pub prompt_sha: String,
}

/// A print call's line: what it is named by, how long it took, its exit and its result object `r`
/// with `text` (from [`reply`]).
pub fn print_line(made: Made, ms: i64, rc: i32, r: &Value, text: &str) -> String {
    let usage = r.at("usage");
    kept(vec![
        ("id", s(made.id)),
        ("agent", s(made.agent)),
        ("role", s(made.role)),
        ("harness", s(made.harness)),
        ("account", s(made.account)),
        ("sandbox", s(made.sandbox)),
        (
            "at",
            s(fleet_base::clock::local_is(fleet_base::clock::now())),
        ),
        ("duration_ms", Value::Num(ms as f64)),
        ("exit", Value::Num(rc as f64)),
        ("gen_ai.request.model", s(made.model)),
        ("gen_ai.response.model", response_model(r)),
        ("prompt", s(made.prompt)),
        ("prompt_sha", s(made.prompt_sha)),
        ("session_id", r.at("session_id").clone()),
        ("subtype", r.at("subtype").clone()),
        ("is_error", is_error(r)),
        (
            "gen_ai.usage.input_tokens",
            usage.or("input_tokens", usage.at("prompt_tokens")).clone(),
        ),
        (
            "gen_ai.usage.output_tokens",
            usage
                .or("output_tokens", usage.at("completion_tokens"))
                .clone(),
        ),
        (
            "cache_read_tokens",
            usage.at("cache_read_input_tokens").clone(),
        ),
        (
            "cache_write_tokens",
            usage.at("cache_creation_input_tokens").clone(),
        ),
        ("cost_usd", r.at("total_cost_usd").clone()),
        ("raw", s(chars(text, RAW_MAX))),
    ])
    .to_json()
}

/// The model the reply names: the first of its `modelUsage` keys, else its `model`.
fn response_model(r: &Value) -> Value {
    match r.at("modelUsage") {
        Value::Obj(kv) => kv
            .iter()
            .map(|(k, _)| k.as_str())
            .min()
            .map(|k| s(k.into())),
        _ => None,
    }
    .unwrap_or_else(|| r.at("model").clone())
}

/// The reply's `is_error`, else true when it carries an `error`, else null.
fn is_error(r: &Value) -> Value {
    if r.get("is_error").is_some() {
        r.at("is_error").clone()
    } else if r.get("error").is_some() {
        Value::Bool(true)
    } else {
        Value::Null
    }
}

/// A print call's reply printed, its line appended, and the exit the call ends
/// with: exit-codes.sh's EX_CAPPED for one that stopped at its per-call cap, else `rc`.
pub fn record(made: Made, ms: i64, rc: i32, out: &str) -> (String, i32) {
    let (text, r) = reply(out);
    append(&print_line(made, ms, rc, &r, &text));
    let capped = r.at("subtype") == &Value::Str("error_max_budget_usd".into());
    let rc = if capped {
        agent_core::shlib::exit_code("EX_CAPPED")
    } else {
        rc
    };
    (text, rc)
}

/// The line for a call that ran as an interactive session, so has no print result: `usage` is
/// `agent-usage session <id> --json`, its measured cost; the model is the one that spent the most.
/// None for a session with no cost (never a $0 line) or a usage that is not an object.
pub fn session_line(name: &str, at: i64, ms: i64, usage: &Value) -> Option<String> {
    if !matches!(usage, Value::Obj(_)) || usage.at("cost_usd").as_f64().unwrap_or(0.0) <= 0.0 {
        return None;
    }
    // max_by keeps the last of equal costs, as jq's does.
    let model = match usage.at("cost_by_model") {
        Value::Obj(kv) => kv
            .iter()
            .fold(None::<&(String, Value)>, |best, e| match best {
                Some(b) if json::cmp(&e.1, &b.1).is_lt() => Some(b),
                _ => Some(e),
            })
            .map_or(Value::Null, |(k, _)| s(k.clone())),
        _ => Value::Null,
    };
    let sid = usage.at("session_id");
    let id = sid.as_str().map_or(Value::Null, |x| s(chars(x, 12)));
    let tok = usage.at("tokens");
    Some(
        kept(vec![
            ("id", id),
            ("agent", s(name.into())),
            ("harness", s("claude".into())),
            ("at", s(fleet_base::clock::local_is(at))),
            ("duration_ms", Value::Num(ms as f64)),
            ("exit", Value::Num(0.0)),
            ("gen_ai.request.model", model.clone()),
            ("gen_ai.response.model", model),
            ("session_id", sid.clone()),
            ("is_error", Value::Bool(false)),
            ("gen_ai.usage.input_tokens", tok.at("input").clone()),
            ("gen_ai.usage.output_tokens", tok.at("output").clone()),
            ("cache_read_tokens", tok.at("cacheRead").clone()),
            ("cache_write_tokens", tok.at("cacheCreation").clone()),
            ("cost_usd", usage.at("cost_usd").clone()),
            ("cost_by_model", usage.at("cost_by_model").clone()),
            ("usage_source", usage.at("usage_source").clone()),
        ])
        .to_json(),
    )
}

/// A session's line appended ; nothing for one [`session_line`] skips.
pub fn session(name: &str, at: i64, ms: i64, usage: &Value) {
    if let Some(line) = session_line(name, at, ms, usage) {
        append(&line);
    }
}

/// `base` itself or a rotation logrotate made of it (`.N`, `.N.gz`): a copy left beside it is not.
fn rotation(name: &str, base: &str) -> bool {
    let number = |r: &str| {
        let n = r.strip_suffix(".gz").unwrap_or(r);
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    };
    name.strip_prefix(base)
        .is_some_and(|r| r.is_empty() || r.strip_prefix('.').is_some_and(number))
}

/// The model that served a call: what answered, else what was asked for.
pub fn model(call: &Value) -> &Value {
    call.or("gen_ai.response.model", call.at("gen_ai.request.model"))
}

/// Who made each call of the ledger, and for what: `agent`, `harness`, `at`, `session_id`,
/// `cost_usd` and `model`. A torn line is skipped. With them, why they are not all of them.
pub fn made(ledger: &Path) -> (Vec<Value>, Option<String>) {
    let (text, why) = text(ledger);
    let made = text.lines().filter_map(json::parse).map(cut).collect();
    (made, why)
}

fn cut(call: Value) -> Value {
    let mut kv: Vec<(&str, Value)> = ["agent", "harness", "at", "session_id", "cost_usd"]
        .map(|k| (k, call.at(k).clone()))
        .to_vec();
    kv.push(("model", model(&call).clone()));
    Value::obj(kv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rotation_is_numbered_and_a_copy_is_not_one() {
        let base = "calls.jsonl";
        let of = |n: &str| rotation(n, base);
        assert!(of("calls.jsonl") && of("calls.jsonl.1") && of("calls.jsonl.12.gz"));
        assert!(!of("calls.jsonl.bak") && !of("calls.jsonl~") && !of("calls.jsonl.gz"));
    }

    #[test]
    fn a_reply_reads_as_each_harness_writes_it() {
        assert_eq!(reply("{\"result\":\"hi\"}\n").0, "hi");
        assert_eq!(
            reply("{\"result\":\"x\",\"structured_output\":{\"a\":1}}").0,
            "{\"a\":1}"
        );
        let openai = "{\"choices\":[{\"message\":{\"content\":\"yo\"}}]}";
        assert_eq!(reply(openai).0, "yo");
        assert_eq!(reply("{\"error\":{\"m\":1}}").0, "");
        let capped = "{\"type\":\"result\",\"subtype\":\"error_max_budget_usd\",\"errors\":[\"a\",{\"b\":2}]}";
        let (t, r) = reply(capped);
        assert_eq!(t, "a; {\"b\":2}");
        assert_eq!(r.at("subtype").text(), "error_max_budget_usd");
    }

    #[test]
    fn a_reply_that_is_no_result_goes_out_as_it_came() {
        for raw in ["crashed\n", "[1]", "{\"other\":1}", "{\"result\":null}", ""] {
            let (t, r) = reply(raw);
            assert_eq!(t, raw.trim_end_matches('\n'), "{raw}");
            assert_eq!(r.to_json(), "{}", "{raw}");
        }
    }

    #[test]
    fn a_print_line_names_the_call_by_what_it_is_given() {
        let made = Made {
            id: "ab".into(),
            agent: "judge".into(),
            role: "observe".into(),
            harness: "raw".into(),
            account: "default".into(),
            model: "m-1".into(),
            prompt_sha: "f00".into(),
            ..Made::default()
        };
        let line = json::parse(&print_line(made, 5, 0, &Value::Obj(vec![]), "hi")).unwrap();
        for (k, v) in [
            ("id", "ab"),
            ("agent", "judge"),
            ("role", "observe"),
            ("harness", "raw"),
            ("account", "default"),
            ("gen_ai.request.model", "m-1"),
            ("prompt_sha", "f00"),
            ("raw", "hi"),
        ] {
            assert_eq!(line.str_at(k), v, "{k}");
        }
        assert!(line.get("sandbox").is_none() && line.get("prompt").is_none());
    }

    #[test]
    fn a_session_line_takes_the_costliest_model_and_drops_empty_fields() {
        let u = json::parse(
            r#"{"session_id":"abcdefabcdef1234","cost_usd":1.5,"cost_by_model":{"m-a":1,"m-b":1,"m-c":0.5},"tokens":{"input":3},"usage_source":"x"}"#,
        )
        .unwrap();
        let line = json::parse(&session_line("shep", 0, 10, &u).unwrap()).unwrap();
        assert_eq!(line.at("id").text(), "abcdefabcdef");
        assert_eq!(line.at("gen_ai.request.model").text(), "m-b");
        assert_eq!(line.at("gen_ai.usage.input_tokens").text(), "3");
        assert!(line.get("gen_ai.usage.output_tokens").is_none());
        let free = json::parse(r#"{"cost_usd":0}"#).unwrap();
        assert!(session_line("shep", 0, 1, &free).is_none());
    }

    #[test]
    fn a_log_that_does_not_read_whole_says_why_with_what_it_has() {
        let t = fleet_base::test_util::Scratch::new("calls-text");
        let log = t.0.join("calls.jsonl");
        // negative control: no log, no directory and a plain log are each whole
        assert_eq!(text(&log), (String::new(), None));
        assert_eq!(text(&t.0.join("gone/calls.jsonl")), (String::new(), None));
        fleet_base::test_util::write(&log, "{\"id\":\"a\"}\n");
        assert_eq!(text(&log), ("{\"id\":\"a\"}\n".into(), None));
        // a rotation cut off inside its gzip header
        std::fs::write(t.0.join("calls.jsonl.2.gz"), [0x1f, 0x8b, 8, 0, 0]).unwrap();
        let (got, why) = text(&log);
        assert_eq!(got, "{\"id\":\"a\"}\n");
        assert!(why.is_some_and(|w| w.contains("calls.jsonl.2.gz")));
    }

    #[test]
    fn an_id_is_twelve_hex_digits() {
        let id = new_id();
        assert_eq!(id.len(), 12);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
