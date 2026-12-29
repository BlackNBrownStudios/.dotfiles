//! agy's runs, read-only from the log agent-agy kept of each (`agy_<n>.jsonl`, named by the run id
//! fleet-dispatch's item claims).

use super::{files, of_class, project, Command, Did};
use agent_core::transcript::Commands;
use fleet_base::ere::Ere;
use fleet_base::json::{self, count, tonumber, Value};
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
    let exit = ExitCode::default();
    let logs = files(dir, &|n| n.starts_with("agy_") && n.ends_with(".jsonl"))?;
    Ok(logs
        .iter()
        .filter(|f| f.parent() == Some(dir))
        .filter_map(|f| row(f, commands, &exit))
        .collect())
}

/// Reads the code a `run_command` step's output says it exited with.
pub struct ExitCode(Ere);

impl Default for ExitCode {
    fn default() -> ExitCode {
        ExitCode(Ere::new("Command exited with code (-?[0-9]+)"))
    }
}

impl ExitCode {
    /// None for a command with no code (a background one).
    pub fn of(&self, out: &str) -> Option<f64> {
        tonumber(&self.0.group(out, 1)).and_then(|n| n.as_f64())
    }
}

/// A failed command is a DONE step whose output says `Command exited with code N`, a tool the stream
/// ends in state ERROR is a tool error too, and an agent_response in ERROR an API error; a command
/// with no code (a background one) is neither. agy reports no cost and AI Pro publishes no token
/// price, so cost_usd is null (86 real streams carry no cost, price or credit key). A sandboxed run
/// reaches no forge, so prs is empty: its PR comes from the item.
fn row(file: &Path, commands: &Commands, exit: &ExitCode) -> Option<Value> {
    let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    let log = Log(text.lines().filter_map(json::parse).collect());
    let init = log.named("init").next()?.at("init");
    let result = log.named("result").next_back();
    let result = result.map_or(&Value::Null, |e| e.at("result"));
    let used = result.at("usage");

    let tools = log.steps("DONE", "tool");
    let bad_tools = log.steps("ERROR", "tool").len();
    let cmds: Vec<Command> = tools
        .iter()
        .filter(|s| tool(s) == "run_command")
        .map(|s| command(s.at("tool_info"), commands, exit))
        .collect();
    let failed = cmds.iter().filter(|c| c.failed()).count();
    let failed_tests = of_class(&cmds, "test").filter(|c| c.failed()).count();
    let metrics = Did {
        api_errors: count(log.steps("ERROR", "agent_response").len()),
        tool_errors: count(failed + bad_tools),
        tool_calls: count(tools.len() + bad_tools),
        test_failures: count(failed_tests),
        messages: count(log.steps("DONE", "agent_response").len()),
        tokens: used.at("total_tokens").clone(),
        work_min: Value::Null,
    }
    .metrics(&cmds);

    let end = log.named("exit").next_back();
    let end = end.and_then(|e| e.at("at").as_f64());
    let start = log.named("start").next().and_then(|e| e.at("at").as_f64());
    let took = match (start, end) {
        (Some(a), Some(b)) => b - a,
        _ => result.at("duration_seconds").f().floor(),
    };
    let edits = tools.iter().filter(|s| EDITS.contains(&tool(s))).count();
    let model = Some(init.at("model").clone()).filter(Value::truthy);
    let id = file.file_stem()?.to_string_lossy().into_owned();
    Some(Value::obj(vec![
        ("session_id", Value::Str(id)),
        ("harness", Value::Str("agy".into())),
        ("title", Value::Str(String::new())),
        ("updated", Value::Num(end.unwrap_or(mtime(file)?))),
        ("duration_s", Value::Num(took)),
        ("edits", count(edits)),
        ("cost_usd", Value::Null),
        ("effort", effort(init.at("model"))),
        ("models", Value::Arr(model.into_iter().collect())),
        ("tokens", tokens(used)),
        ("metrics", metrics),
        ("prs", Value::Arr(vec![])),
        ("project", project(init.at("cwd"))),
    ]))
}

/// A run's events.
struct Log(Vec<Value>);

impl Log {
    fn named(&self, event: &'static str) -> impl DoubleEndedIterator<Item = &Value> {
        let is = move |e: &&Value| e.at("event").as_str() == Some(event);
        self.0.iter().filter(is)
    }

    /// The steps of `kind` that reached `state`.
    fn steps(&self, state: &str, kind: &str) -> Vec<&Value> {
        let steps = self.0.iter().map(|e| e.at("step_update"));
        steps
            .filter(|s| s.at("state").as_str() == Some(state))
            .filter(|s| s.at("step_type").as_str() == Some(kind))
            .collect()
    }
}

fn tool(step: &Value) -> &str {
    step.at("tool_name").as_str().unwrap_or_default()
}

fn command(info: &Value, commands: &Commands, exit: &ExitCode) -> Command {
    let text = info.at("parameters").at("CommandLine").as_str();
    let out = info.at("output").as_str().unwrap_or_default();
    Command {
        class: commands.class(text.unwrap_or_default(), None),
        exit: exit.of(out),
    }
}

/// The result's usage. agy counts the cached part inside input, so input here is what was not cached,
/// as the codex rows read.
fn tokens(used: &Value) -> Value {
    if *used == Value::Null {
        return Value::Null;
    }
    let cached = used.at("cache_read_tokens").f();
    let input = used.at("input_tokens").as_f64();
    let output = used.at("output_tokens").f() + used.at("thinking_tokens").f();
    Value::obj(vec![
        (
            "input",
            input.map_or(Value::Null, |n| Value::Num(n - cached)),
        ),
        ("output", Value::Num(output)),
        ("cacheCreation", count(0)),
        ("cacheRead", Value::Num(cached)),
        ("total", used.at("total_tokens").clone()),
    ])
}

fn effort(model: &Value) -> Value {
    let named = model.as_str().and_then(|m| m.rsplit_once('-'));
    let named = named.filter(|(_, e)| EFFORTS.contains(e));
    named.map_or(Value::Null, |(_, e)| Value::Str(e.to_string()))
}

fn mtime(file: &Path) -> Option<f64> {
    use std::os::unix::fs::MetadataExt;
    Some(file.metadata().ok()?.mtime() as f64)
}
