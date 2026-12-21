//! Codex's sessions, read-only from its rollout files (`DIR/YYYY/MM/DD/rollout-*.jsonl`): what a run
//! did; codex-rollout.jq reads the same files for why one ended. Field meanings: DREAMING.md "Session
//! outcomes" (private overlay), "Codex rows".
//!
//! Two rollout formats exist, one per run: the item format has a CommandExecution per command with its
//! exit code and output; the older one has exec_command calls and no exit code. Commands come from the
//! first if it has any. A fact a format lacks is null, never 0: tool_errors 0 would claim every command
//! passed. `metrics` has the shape a Claude transcript's read gives, so one row builder reads both.

use super::{claims, files, of_class, project, time_use, total, Command};
use crate::clock::jq_epoch;
use crate::ere::Ere;
use crate::json::{self, count, head, Value};
use crate::outcomes::unique;
use agent_core::transcript::{prs::pr_cmd, Commands};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The counts a subagent's rollout adds to its parent's `metrics.activity`.
const ADDED: [&str; 6] = [
    "tool_calls",
    "test_runs",
    "test_failures",
    "ci_polls",
    "api_messages",
    "tokens",
];
const MILLION: f64 = 1e6; // mechanism: prices are USD per million tokens
const TITLE_CHARS: usize = 120; // mechanism: one line of a table

/// One line per root session under `dir`. A rollout that is not whole JSON (one being written) gives
/// none until it is. A subagent's (session_meta source.subagent) adds to its parent and gets no line.
pub fn rows(dir: &Path, prices: &Value, commands: &Commands) -> Result<Vec<Value>, String> {
    let read = Reader::new(prices, commands);
    let logs = files(dir, &|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))?;
    Ok(roll_up(
        logs.iter().filter_map(|f| read.rollout(f)).collect(),
    ))
}

/// One rollout's line, and what only the roll-up needs of it.
struct Rollout {
    row: Value,
    parent: Option<String>,
    cwd: Value,
    unpriced: bool,
}

struct Reader<'a> {
    prices: &'a Value,
    commands: &'a Commands,
    commit: Ere,
    committed: Ere,
    account: Ere,
}

impl<'a> Reader<'a> {
    fn new(prices: &'a Value, commands: &'a Commands) -> Reader<'a> {
        Reader {
            prices,
            commands,
            commit: Ere::new("(^|[\n;&|(])\\s*(\\w+=\\S*\\s+)*git\\s+(-C\\s+\\S+\\s+)?commit\\b"),
            committed: Ere::new("^\\[[^]\n]+ [0-9a-f]{7,}\\][^\n]*\n\\s*([0-9]+) files? changed"),
            account: Ere::new(r"/(\.codex[^/]*)/sessions/"),
        }
    }

    fn rollout(&self, file: &Path) -> Option<Rollout> {
        let text = String::from_utf8(std::fs::read(file).ok()?).ok()?;
        let records = json::slurp(&text, "rollout").ok()?;
        self.read(&records, &file.to_string_lossy())
    }

    fn read(&self, records: &[Value], file: &str) -> Option<Rollout> {
        let log = Log(records);
        let meta = log.payloads("session_meta").next()?;
        let id = Some(meta.at("id")).filter(|i| i.truthy())?;
        let times = log.times()?;
        let first = times.iter().copied().reduce(f64::min)?;
        let last = times.iter().copied().reduce(f64::max)?;
        let cmds = self.commands_of(&log);
        let exits = cmds.iter().any(|c| c.exit.is_some());

        let used = log.tokens().map(|i| i.at("total_token_usage"));
        let used = used.filter(|u| u.truthy()).last();
        let turns = || log.payloads("turn_context");
        let models = turns().map(|t| t.at("model")).filter(|m| m.truthy());
        let models = unique(models.cloned().collect());
        let cost = used.and_then(|u| self.cost(u, &models));
        let effort = turns().find_map(|t| {
            let set = t.at("collaboration_mode").at("settings");
            let all = [t.at("effort"), set.at("reasoning_effort")];
            all.into_iter().find(|e| e.truthy())
        });

        // git's own count of the files each commit printed; a run that never committed falls back to
        // its patched files, and one with neither is null, not 0, since Codex also edits through shell.
        let changed: HashSet<&str> = log
            .items("FileChange")
            .filter_map(|i| match i.at("changes") {
                Value::Obj(kv) => Some(kv.iter().map(|(k, _)| k.as_str())),
                _ => None,
            })
            .flatten()
            .collect();
        let patches = match changed.len() {
            0 => log
                .payloads("response_item")
                .filter(|r| r.at("name").as_str() == Some("apply_patch"))
                .count(),
            n => n,
        };
        let committed: Vec<f64> = cmds
            .iter()
            .filter(|c| c.text.contains("commit") && self.commit.is_match(&c.text))
            .filter_map(|c| self.committed.group(&c.out, 1).parse().ok())
            .collect();
        let edits = match (committed.is_empty(), patches) {
            (false, _) => Value::Num(committed.iter().sum()),
            (true, 0) => Value::Null,
            (true, n) => count(n),
        };

        let errors: Vec<&Value> = log
            .events("task_complete")
            .map(|e| e.at("error"))
            .filter(|e| **e != Value::Null)
            .collect();
        let error = match errors.last().map(|e| e.at("codex_error_info")) {
            Some(Value::Obj(kv)) => kv
                .iter()
                .map(|(k, _)| k)
                .min()
                .map_or(Value::Null, |k| Value::Str(k.clone())),
            e => e.cloned().unwrap_or(Value::Null),
        };
        let failed = |of: &mut dyn Iterator<Item = &Command>| match exits {
            true => count(of.filter(|c| c.failed()).count()),
            false => Value::Null,
        };
        let answers: HashSet<String> = log
            .payloads("token_usage_record")
            .map(|p| p.at("response_id"))
            .filter(|i| i.truthy())
            .map(Value::to_json)
            .collect();
        let sum = |u: &Value| Value::Num(u.at("input_tokens").f() + u.at("output_tokens").f());
        let cached = |u: &Value| u.at("cached_input_tokens").f();
        let worked = log.worked_secs(last)?;
        let metrics = Value::obj(vec![
            ("prs", Value::Arr(vec![])),
            (
                "hard_errors",
                Value::obj(vec![
                    ("api_error", count(errors.len())),
                    ("denied", Value::Null),
                    ("tool_errors", failed(&mut cmds.iter())),
                ]),
            ),
            (
                "activity",
                Value::obj(vec![
                    ("tool_calls", count(cmds.len() + patches)),
                    ("test_runs", count(of_class(&cmds, "test").count())),
                    ("test_failures", failed(&mut of_class(&cmds, "test"))),
                    ("ci_polls", count(of_class(&cmds, "gate").count())),
                    (
                        "api_messages",
                        match answers.len() {
                            0 => Value::Null,
                            n => count(n),
                        },
                    ),
                    ("tokens", used.map_or(Value::Null, sum)),
                    ("tokens_after_last_edit", Value::Null),
                    ("compactions", Value::Null),
                ]),
            ),
            (
                "time_use",
                time_use(worked.map_or(Value::Null, |s| Value::Num((s / 60.0).floor()))),
            ),
        ]);
        let tokens = used.map_or(Value::Null, |u| {
            Value::obj(vec![
                ("input", Value::Num(u.at("input_tokens").f() - cached(u))),
                ("output", u.at("output_tokens").clone()),
                (
                    "cacheCreation",
                    Value::Num(u.at("cache_write_input_tokens").f()),
                ),
                ("cacheRead", Value::Num(cached(u))),
                ("total", sum(u)),
            ])
        });
        let peak = log
            .tokens()
            .filter_map(|i| i.at("last_token_usage").at("input_tokens").as_f64())
            .reduce(f64::max);
        let account = self.account.group(file, 1);
        let parent = meta.at("source").at("subagent").at("thread_spawn");
        let printed = cmds.into_iter().filter(|c| pr_cmd(&c.text)).map(|c| c.out);
        let row = Value::obj(vec![
            ("session_id", id.clone()),
            ("harness", Value::Str("codex".into())),
            ("title", Value::Str(log.title())),
            ("updated", Value::Num(last.floor())),
            ("duration_s", Value::Num((last - first).floor())),
            ("edits", edits),
            ("effort", effort.cloned().unwrap_or(Value::Null)),
            ("error", error),
            ("rollout", Value::Str(file.to_string())),
            (
                "account",
                match account.is_empty() {
                    true => Value::Null,
                    false => Value::Str(account),
                },
            ),
            (
                "cost_by_model",
                cost.map_or(Value::Null, |c| {
                    Value::Obj(vec![(models[0].text(), Value::Num(c))])
                }),
            ),
            ("models", Value::Arr(models)),
            ("tokens", tokens),
            ("peak_context", peak.map_or(Value::Null, Value::Num)),
            ("metrics", metrics),
            ("prs", claims(printed)),
        ]);
        Some(Rollout {
            row,
            parent: parent.at("parent_thread_id").as_str().map(str::to_string),
            cwd: meta.at("cwd").clone(),
            unpriced: used.is_some() && cost.is_none(),
        })
    }

    /// A ChatGPT plan bills no dollars, so a cost is an estimate: tokens times the model's price in
    /// the harness map (USD per million tokens, {input, cached_input, output}). A rollout is priced
    /// only when it ran one model with all three rates and no cache writes (OpenAI bills none), since
    /// the token total is not split by model. OpenAI's input counts the cached part.
    fn cost(&self, used: &Value, models: &[Value]) -> Option<f64> {
        let [model] = models else { return None };
        if used.at("cache_write_input_tokens").f() != 0.0 {
            return None;
        }
        let price = self.prices.at(model.as_str()?);
        let rate = |k: &str| price.at(k).as_f64();
        let (input, cached, output) = (rate("input")?, rate("cached_input")?, rate("output")?);
        let hit = used.at("cached_input_tokens").f();
        let usd = (used.at("input_tokens").f() - hit) * input
            + hit * cached
            + used.at("output_tokens").f() * output;
        Some((usd / MILLION * MILLION).round() / MILLION)
    }

    fn commands_of(&self, log: &Log) -> Vec<Command> {
        let command = |text: String, out: String, exit: Option<f64>| Command {
            class: self.commands.class(&text, None),
            text,
            out,
            exit,
        };
        let or_empty = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let ran: Vec<Command> = log
            .items("CommandExecution")
            .map(|i| {
                command(
                    shell_cmd(i.at("command")),
                    or_empty(i.at("aggregated_output")),
                    i.at("exit_code").as_f64(),
                )
            })
            .collect();
        if !ran.is_empty() {
            return ran;
        }
        let answered: HashMap<&str, String> = log
            .payloads("response_item")
            .filter(|r| {
                let kind = r.at("type").as_str();
                matches!(
                    kind,
                    Some("function_call_output" | "custom_tool_call_output")
                )
            })
            .filter_map(|r| Some((r.at("call_id").as_str()?, r.at("output").text())))
            .collect();
        let calls = |kind: &'static str, name: &'static str| {
            log.payloads("response_item").filter(move |r| {
                r.at("type").as_str() == Some(kind) && r.at("name").as_str() == Some(name)
            })
        };
        let out = |r: &Value| {
            let id = r.at("call_id").as_str().unwrap_or_default();
            answered.get(id).cloned().unwrap_or_default()
        };
        let functions = calls("function_call", "exec_command").filter_map(|r| {
            let args = json::parse(r.at("arguments").as_str()?)?;
            Some(command(or_empty(args.at("cmd")), out(r), None))
        });
        let customs = calls("custom_tool_call", "exec")
            .map(|r| command(or_empty(r.at("input")), out(r), None));
        functions.chain(customs).collect()
    }
}

/// A command's text: the script of a `<shell> -lc <script>` argv, else its words.
fn shell_cmd(argv: &Value) -> String {
    let Value::Arr(words) = argv else {
        return argv.text();
    };
    let flag = |w: &str| {
        w.strip_prefix('-')
            .and_then(|f| f.strip_suffix('c'))
            .is_some_and(|f| f.bytes().all(|b| b.is_ascii_lowercase()))
    };
    if words.len() > 2 && words[1].as_str().is_some_and(flag) {
        return words[2].text();
    }
    let words: Vec<String> = words.iter().map(Value::text).collect();
    words.join(" ")
}

/// A rollout's records by kind.
struct Log<'a>(&'a [Value]);

impl<'a> Log<'a> {
    fn payloads(&self, kind: &'static str) -> impl Iterator<Item = &'a Value> + 'a {
        self.0
            .iter()
            .filter(move |r| r.at("type").as_str() == Some(kind))
            .map(|r| r.at("payload"))
    }

    fn events(&self, kind: &'static str) -> impl Iterator<Item = &'a Value> + 'a {
        self.payloads("event_msg")
            .filter(move |p| p.at("type").as_str() == Some(kind))
    }

    fn items(&self, kind: &'static str) -> impl Iterator<Item = &'a Value> + 'a {
        self.events("item_completed")
            .map(|p| p.at("item"))
            .filter(move |i| i.at("type").as_str() == Some(kind))
    }

    fn tokens(&self) -> impl Iterator<Item = &'a Value> + 'a {
        self.events("token_count").map(|p| p.at("info"))
    }

    /// Every record's epoch; None when one has a stamp that is no time.
    fn times(&self) -> Option<Vec<f64>> {
        let stamps = self.0.iter().map(|r| r.at("timestamp"));
        stamps.filter(|t| t.truthy()).map(epoch).collect()
    }

    /// How long its turns ran, an open one until `end`; None within for a log that starts no turn.
    fn worked_secs(&self, end: f64) -> Option<Option<f64>> {
        let (mut open, mut secs, mut any) = (None::<f64>, 0.0, false);
        for r in self.0 {
            if r.at("type").as_str() != Some("event_msg") {
                continue;
            }
            let starts = match r.at("payload").at("type").as_str() {
                Some("task_started") => true,
                Some("task_complete" | "turn_aborted") => false,
                _ => continue,
            };
            let at = epoch(r.at("timestamp"))?;
            secs += open.map_or(0.0, |from| at - from);
            open = starts.then_some(at);
            any |= starts;
        }
        secs += open.map_or(0.0, |from| end - from);
        Some(any.then_some(secs))
    }

    /// The first prompt's first line, or the next one when that only leads into it.
    fn title(&self) -> String {
        let item = self.items("UserMessage").next().map(|i| {
            let parts = i.at("content").items().iter();
            let parts: Vec<&str> = parts.filter_map(|c| c.at("text").as_str()).collect();
            parts.join("\n")
        });
        let typed = || {
            let mut said = self.events("user_message").map(|e| e.at("message"));
            said.find_map(|m| m.as_str().map(str::to_string))
        };
        let prompt = item.or_else(typed).unwrap_or_default();
        let mut said = prompt.split('\n').filter(|l| !l.trim().is_empty());
        let first = said.next().unwrap_or_default();
        let line = match first.ends_with(':') {
            true => said.next().unwrap_or(first),
            false => first,
        };
        head(line, TITLE_CHARS).to_string()
    }
}

fn epoch(stamp: &Value) -> Option<f64> {
    jq_epoch(stamp.as_str()?).map(|t| t as f64)
}

/// The root sessions, each with its subagents' work added.
fn roll_up(all: Vec<Rollout>) -> Vec<Value> {
    let mut roots: Vec<Rollout> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    let (mut children, id) = (Vec::new(), |r: &Rollout| r.row.at("session_id").text());
    for r in all {
        if r.parent.is_some() {
            children.push(r);
            continue;
        }
        match place.get(&id(&r)) {
            Some(at) => roots[*at] = r,
            None => {
                place.insert(id(&r), roots.len());
                roots.push(r);
            }
        }
    }
    for c in children {
        let parent = c.parent.as_deref().unwrap_or_default();
        if let Some(at) = place.get(parent) {
            add(&mut roots[*at], &c);
        }
    }
    roots.into_iter().map(finish).collect()
}

/// A subagent's rollout added to its parent's: edits, tokens, cost, models, PRs and metrics.
fn add(root: &mut Rollout, child: &Rollout) {
    root.unpriced |= child.unpriced;
    let (row, c) = (&mut root.row, &child.row);
    row.put("edits", total([row.at("edits"), c.at("edits")]));
    for k in ["tokens", "cost_by_model"] {
        row.put(k, add_each(row.at(k), c.at(k)));
    }
    for k in ["models", "prs"] {
        let both = [row.at(k).items(), c.at(k).items()].concat();
        row.put(k, Value::Arr(unique(both)));
    }
    let mut metrics = row.at("metrics").clone();
    for (part, keys) in [
        ("hard_errors", &["api_error", "tool_errors"][..]),
        ("activity", &ADDED[..]),
    ] {
        let mut p = metrics.at(part).clone();
        for k in keys {
            p.put(k, total([p.at(k), c.at("metrics").at(part).at(k)]));
        }
        metrics.put(part, p);
    }
    row.put("metrics", metrics);
    let updated = row.at("updated").f().max(c.at("updated").f());
    row.put("updated", Value::Num(updated));
}

/// `b`'s numbers added to `a`'s, key by key.
fn add_each(a: &Value, b: &Value) -> Value {
    let Value::Obj(more) = b else {
        return a.clone();
    };
    if *a == Value::Null {
        return b.clone();
    }
    let mut out = a.clone();
    for (k, v) in more {
        out.put(k, Value::Num(a.at(k).f() + v.f()));
    }
    out
}

/// A session with any unpriced rollout has no cost, never a partial figure.
fn finish(r: Rollout) -> Value {
    let mut row = r.row;
    if r.unpriced {
        row.put("cost_by_model", Value::Null);
    }
    let usd = match row.at("cost_by_model") {
        Value::Obj(kv) => Some(kv.iter().map(|(_, v)| v.f()).sum::<f64>()),
        _ => None,
    };
    let cost = usd.map(|u| Value::Num((u * MILLION).round() / MILLION));
    let src = cost.as_ref().map(|_| Value::Str("price".into()));
    row.put("project", project(&r.cwd));
    row.put("cost_usd", cost.unwrap_or(Value::Null));
    row.put("cost_src", src.unwrap_or(Value::Null));
    row
}
