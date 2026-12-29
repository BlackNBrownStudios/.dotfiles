//! opencode's sessions, read-only from its own DB, which already holds cost and tokens. `session_v2`
//! is the live table; `session` and `part` stopped being written at 2.1.4. Times are milliseconds. A
//! child session (a subagent) adds to its root and gets no line.

use super::{claims, plain_id, project, total};
use crate::ask::sys::{run, Opt};
use agent_core::transcript::prs::pr_cmd;
use fleet_base::json::{self, count, Value};
use std::collections::HashMap;

const TREE: &str =
    "WITH RECURSIVE tree(root, id) AS (SELECT id, id FROM session_v2 WHERE parent_id IS NULL
  UNION ALL SELECT tree.root, c.id FROM session_v2 c JOIN tree ON c.parent_id = tree.id)";
const SESSIONS: &str = "SELECT t.root AS session_id, r.directory, r.title, r.model, r.summary_files AS edits, r.time_created AS created_ms,
  max(s.time_updated) AS updated_ms, sum(s.cost) AS cost_usd,
  sum(s.tokens_input) AS input, sum(s.tokens_output) AS output, sum(s.tokens_reasoning) AS reasoning,
  sum(s.tokens_cache_read) AS cache_read, sum(s.tokens_cache_write) AS cache_write
  FROM tree t JOIN session_v2 r ON r.id = t.root JOIN session_v2 s ON s.id = t.id GROUP BY t.root";
const MESSAGES: &str = "SELECT t.root, m.data FROM tree t JOIN session_message m ON m.session_id = t.id
  WHERE m.type = 'assistant' AND (m.data LIKE '%gh pr %' OR (m.data LIKE '%/api/v1/repos/%' AND m.data LIKE '%/pulls%'))";

/// One line per root session of `db`. No DB is no rows; a schema it cannot read is an error.
pub fn rows(db: &str) -> Result<Vec<Value>, String> {
    if !std::path::Path::new(db).exists() {
        return Ok(vec![]);
    }
    let sessions = select(db, SESSIONS)?;
    let mut printed: HashMap<String, Vec<String>> = HashMap::new();
    for m in select(db, MESSAGES)? {
        let data = json::parse(&m.at("data").text()).ok_or("a message's data is not JSON")?;
        let outputs = data.at("content").items().iter().filter_map(pr_output);
        printed
            .entry(m.at("root").text())
            .or_default()
            .extend(outputs);
    }
    sessions
        .iter()
        .map(|s| {
            let out = printed.remove(&s.at("session_id").text());
            row(s, claims(out.unwrap_or_default()))
        })
        .collect()
}

/// One record of a session's conversation, as opencode wrote it.
#[derive(Debug, PartialEq)]
pub struct Message {
    /// `user`, `assistant`, or a record of opencode's own (`idle`, `compaction`).
    pub kind: String,
    pub at_ms: i64,
    /// Its JSON.
    pub data: String,
}

/// Session `id`'s records in `db`, oldest first; none for no DB or no such session. `id` goes
/// into the query as text, so one that is not a plain id is no session.
pub fn messages(db: &str, id: &str) -> Result<Vec<Message>, String> {
    if !plain_id(id) || !std::path::Path::new(db).exists() {
        return Ok(vec![]);
    }
    let query = format!(
        "SELECT type, time_created, data FROM session_message WHERE session_id = '{id}' ORDER BY seq"
    );
    let rows = select(db, &query)?;
    Ok(rows
        .iter()
        .map(|m| Message {
            kind: m.at("type").text(),
            at_ms: m.at("time_created").f() as i64,
            data: m.at("data").text(),
        })
        .collect())
}

/// How long sqlite waits out a writer's lock. measured: 52 of 1841 reads of a running lane's DB hit
/// one, the longest spell 45 ms (2026-12-22); with this wait none of 1841 did.
const BUSY: &str = ".timeout 5000";

fn select(db: &str, query: &str) -> Result<Vec<Value>, String> {
    let docs = json::slurp(&read(db, &format!("{TREE} {query}"))?, "sqlite3's answer")?;
    Ok(docs.iter().flat_map(Value::items).cloned().collect())
}

/// `query`'s rows in `db` as sqlite3's JSON text, empty for no row. The one read of an opencode DB:
/// it waits out a writer's lock, and one it cannot read is an error, never no rows.
pub fn read(db: &str, query: &str) -> Result<String, String> {
    let got = run(
        &["sqlite3", "-readonly", "-cmd", BUSY, "-json", db, query],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !got.ok() {
        return Err(match got.err.trim() {
            "" => format!("sqlite3 exited {}", got.code),
            e => e.to_string(),
        });
    }
    Ok(got.out)
}

/// What a finished PR call printed; None for any other part of a message.
fn pr_output(part: &Value) -> Option<String> {
    let state = part.at("state");
    let command = state.at("input").at("command").as_str()?;
    let done = part.at("type").as_str() == Some("tool")
        && part.at("name").as_str() == Some("bash")
        && state.at("status").as_str() == Some("completed");
    let texts = state.at("content").items().iter();
    let texts: Vec<&str> = texts.filter_map(|c| c.at("text").as_str()).collect();
    (done && pr_cmd(command)).then(|| texts.join("\n"))
}

/// `provider` is the session model's providerID: `litellm` and `go` reach the gateway
/// (GATEWAY_PROVIDERS in fleet/src/usage/fleet_cost.rs; a new one goes there too), and `lazer` went to Lazer
/// direct, which the gateway's lazer-pool never sees.
fn row(s: &Value, prs: Value) -> Result<Value, String> {
    let model = match s.at("model").as_str() {
        Some(m) => json::parse(m).ok_or("a session's model is not JSON")?,
        None => Value::Null,
    };
    let copy = |k: &str| s.at(k).clone();
    let updated = s.at("updated_ms").f();
    let secs = |ms: f64| count((ms / 1000.0).floor().max(0.0) as usize);
    let used = ["input", "output", "reasoning", "cache_read", "cache_write"].map(|k| s.at(k));
    let id = Some(model.at("id").clone()).filter(Value::truthy);
    Ok(Value::obj(vec![
        ("session_id", copy("session_id")),
        ("harness", Value::Str("opencode".into())),
        ("project", project(s.at("directory"))),
        ("title", copy("title")),
        ("updated", secs(updated)),
        ("duration_s", secs(updated - s.at("created_ms").f())),
        ("edits", copy("edits")),
        ("cost_usd", copy("cost_usd")),
        ("models", Value::Arr(id.into_iter().collect())),
        ("provider", model.at("providerID").clone()),
        (
            "tokens",
            Value::obj(vec![
                ("input", copy("input")),
                ("output", copy("output")),
                ("cacheCreation", copy("cache_write")),
                ("cacheRead", copy("cache_read")),
                ("total", total(used)),
            ]),
        ),
        ("prs", prs),
    ]))
}
