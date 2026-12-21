//! agy's runs, read-only from the log agent-agy kept of each (`agy_<n>.jsonl`, named by the run id
//! fleet-dispatch's item claims).

use super::{files, of_class, project, time_use, Command};
use crate::ere::Ere;
use crate::json::{self, count, tonumber, Value};
use agent_core::transcript::Commands;
use std::path::Path;

/// The tools that write a file.
const EDITS: [&str; 6] = [
    "write_file",
    "edit_file",
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "sed_file",
];
/// agy's model ids end in the effort they run at.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// One line per run logged in `dir`; none for a missing dir. A log that cannot be read, or that holds
/// no init event, gives none.
pub fn rows(dir: &Path, commands: &Commands) -> Result<Vec<Value>, String> {
    let exit = Ere::new("Command exited with code (-?[0-9]+)");
    let logs = files(dir, &|n| n.starts_with("agy_") && n.ends_with(".jsonl"))?;
    Ok(logs
        .iter()
        .filter(|f| f.parent() == Some(dir))
        .filter_map(|f| row(f, commands, &exit))
        .collect())
}

/// Tokens are the result's usage; agy counts the cached part inside input, so input here is what was
/// not cached, as the codex rows read. agy reports no cost and AI Pro publishes no token price, so
/// cost_usd is null (86 real streams carry no cost, price or credit key). A failed command is a DONE
/// step whose output says `Command exited with code N`, a tool the stream ends in state ERROR is a
/// tool error too, and an agent_response in ERROR an API error; a command with no code (a background
/// one) is neither. A sandboxed run reaches no forge, so prs is empty: its PR comes from the item.
fn row(file: &Path, commands: &Commands, exit: &Ere) -> Option<Value> {
    let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    let events: Vec<Value> = text.lines().filter_map(json::parse).collect();
    let named = |k: &'static str| {
        events
            .iter()
            .filter(move |e| e.at("event").as_str() == Some(k))
    };
    let init = named("init").next()?.at("init");
    let result = named("result")
        .next_back()
        .map_or(&Value::Null, |e| e.at("result"));
    let start = named("start").next().and_then(|e| e.at("at").as_f64());
    let end = named("exit").next_back().and_then(|e| e.at("at").as_f64());

    let in_state = |state: &str, kind: &str| -> Vec<&Value> {
        let is = |s: &&Value, k: &str, v: &str| s.at(k).as_str() == Some(v);
        let steps = events.iter().map(|e| e.at("step_update"));
        steps
            .filter(|s| is(s, "state", state) && is(s, "step_type", kind))
            .collect()
    };
    let tools = in_state("DONE", "tool");
    let bad_tools = in_state("ERROR", "tool").len();
    let tool = |s: &Value| s.at("tool_name").as_str().unwrap_or_default().to_string();
    let cmds: Vec<Command> = tools
        .iter()
        .filter(|s| tool(s) == "run_command")
        .map(|s| {
            let info = s.at("tool_info");
            let text = info.at("parameters").at("CommandLine").as_str();
            let out = info.at("output").as_str().unwrap_or_default();
            let code = tonumber(&exit.group(out, 1)).and_then(|n| n.as_f64());
            Command {
                class: commands.class(text.unwrap_or_default(), None),
                text: String::new(),
                out: String::new(),
                exit: code,
            }
        })
        .collect();

    let used = result.at("usage");
    let or_zero = |k: &str| used.at(k).f();
    let tokens = match used {
        Value::Null => Value::Null,
        u => Value::obj(vec![
            (
                "input",
                u.at("input_tokens").as_f64().map_or(Value::Null, |n| {
                    Value::Num(n - or_zero("cache_read_tokens"))
                }),
            ),
            (
                "output",
                Value::Num(or_zero("output_tokens") + or_zero("thinking_tokens")),
            ),
            ("cacheCreation", count(0)),
            ("cacheRead", Value::Num(or_zero("cache_read_tokens"))),
            ("total", u.at("total_tokens").clone()),
        ]),
    };
    let model = init.at("model");
    let effort = model
        .as_str()
        .and_then(|m| m.rsplit_once('-'))
        .filter(|(_, e)| EFFORTS.contains(e))
        .map_or(Value::Null, |(_, e)| Value::Str(e.to_string()));
    let mtime = {
        use std::os::unix::fs::MetadataExt;
        file.metadata().ok()?.mtime() as f64
    };
    let took = match (start, end) {
        (Some(a), Some(b)) => b - a,
        _ => result.at("duration_seconds").f().floor(),
    };
    let edits = tools.iter().filter(|s| EDITS.contains(&tool(s).as_str()));
    let failed = cmds.iter().filter(|c| c.failed()).count();
    let metrics = Value::obj(vec![
        ("prs", Value::Arr(vec![])),
        (
            "hard_errors",
            Value::obj(vec![
                (
                    "api_error",
                    count(in_state("ERROR", "agent_response").len()),
                ),
                ("denied", Value::Null),
                ("tool_errors", count(failed + bad_tools)),
            ]),
        ),
        (
            "activity",
            Value::obj(vec![
                ("tool_calls", count(tools.len() + bad_tools)),
                ("test_runs", count(of_class(&cmds, "test").count())),
                (
                    "test_failures",
                    count(of_class(&cmds, "test").filter(|c| c.failed()).count()),
                ),
                ("ci_polls", count(of_class(&cmds, "gate").count())),
                (
                    "api_messages",
                    count(in_state("DONE", "agent_response").len()),
                ),
                ("tokens", used.at("total_tokens").clone()),
                ("tokens_after_last_edit", Value::Null),
                ("compactions", Value::Null),
            ]),
        ),
        ("time_use", time_use(Value::Null)),
    ]);
    Some(Value::obj(vec![
        (
            "session_id",
            Value::Str(file.file_stem()?.to_string_lossy().into_owned()),
        ),
        ("harness", Value::Str("agy".into())),
        ("title", Value::Str(String::new())),
        ("updated", Value::Num(end.unwrap_or(mtime))),
        ("duration_s", Value::Num(took)),
        ("edits", count(edits.count())),
        ("cost_usd", Value::Null),
        (
            "models",
            Value::Arr(
                Some(model.clone())
                    .filter(Value::truthy)
                    .into_iter()
                    .collect(),
            ),
        ),
        ("effort", effort),
        ("tokens", tokens),
        ("metrics", metrics),
        ("prs", Value::Arr(vec![])),
        ("project", project(init.at("cwd"))),
    ]))
}
