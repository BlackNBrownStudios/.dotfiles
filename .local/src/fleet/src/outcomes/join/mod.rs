//! The due rows joined to the queue: items, class, system, harness and the PRs each is credited with.

use super::{doc, pr, pr_ref, print, stdin_rows, unique, words};
use crate::call::{need, Call};
use crate::dispatch::{ladder, sys};
use crate::ere::Ere;
use crate::json::Value;
use agent_core::forge::remote::store_host_read;
use std::path::Path;

#[cfg(test)]
mod tests;

/// The harnesses whose rows a store other than a Claude transcript gives.
const HEADLESS: [&str; 3] = ["opencode", "codex", "agy"];
/// The launcher of a gateway harness: Claude Code against the gateway.
const GATEWAY: &str = "claude-lazer";

/// `harness-of QUEUE`: stdin's rows, one with no harness given one.
pub fn harness_op(c: &Call) -> Result<i32, String> {
    let queue = doc(c, 0, "QUEUE")?;
    let names = Harnesses::load();
    let mut rows = stdin_rows(c)?;
    for r in &mut rows {
        if !r.at("harness").truthy() {
            let h = names.of(r, entry(&queue, r));
            r.put("harness", Value::Str(h));
        }
    }
    print(&rows);
    Ok(0)
}

/// `queue-join QUEUE ROADMAP --map FILE`: stdin's due rows joined, `FILE` the project map.
pub fn queue_op(c: &Call) -> Result<i32, String> {
    let queue = doc(c, 0, "QUEUE")?;
    let roadmap = doc(c, 1, "ROADMAP")?;
    let keys = StoreKeys::load(Path::new(need(c, "--map")?))?;
    let names = Harnesses::load();
    let mut rows = stdin_rows(c)?;
    for r in &mut rows {
        let i = entry(&queue, r).clone();
        join(r, &i, &roadmap, &keys, &names);
    }
    print(&rows);
    Ok(0)
}

fn entry<'a>(queue: &'a Value, row: &Value) -> &'a Value {
    queue.at(row.at("session_id").as_str().unwrap_or_default())
}

/// A queue ref names no host (agent-land writes `<owner>/<repo>#<N>` for a Forgejo PR too), so one in a
/// repo the project map keeps on Forgejo is keyed `host/owner/repo`, as the PR store holds it.
struct StoreKeys {
    host: String,
    mapped: Vec<String>,
}

impl StoreKeys {
    /// A missing map maps nothing; one that cannot be read is refused.
    fn load(map: &Path) -> Result<StoreKeys, String> {
        let unread = || format!("{} is no project map", map.display());
        let host = store_host_read(map).ok_or_else(unread)?;
        if host.is_empty() {
            return Ok(StoreKeys {
                host,
                mapped: vec![],
            });
        }
        let text = std::fs::read_to_string(map).map_err(|e| format!("{}: {e}", map.display()))?;
        let doc = crate::json::parse(&text).ok_or_else(unread)?;
        Ok(StoreKeys::of(host, &doc))
    }

    fn of(host: String, map: &Value) -> StoreKeys {
        let trackers: &[(String, Value)] = match map.at("trackers") {
            Value::Obj(kv) => kv,
            _ => &[],
        };
        let mapped = trackers
            .iter()
            .filter_map(|(_, t)| t.at("forgejo").as_str())
            .map(|slug| format!("{host}/{slug}").to_lowercase())
            .collect();
        StoreKeys { host, mapped }
    }

    fn key(&self, repo: &str) -> String {
        let hosted = format!("{}/{repo}", self.host);
        let named = repo.matches('/').count() == 1 && self.mapped.contains(&hosted.to_lowercase());
        if named {
            hosted
        } else {
            repo.to_string()
        }
    }
}

/// The harness map and the config dir a transcript sits under.
struct Harnesses {
    map: Value,
    account: Ere,
}

impl Harnesses {
    fn load() -> Harnesses {
        let file = sys::var("SO_HARNESSES").unwrap_or_else(sys::harnesses);
        Harnesses::new(ladder::harness_map(&file))
    }

    fn new(map: Value) -> Harnesses {
        Harnesses {
            map,
            account: Ere::new(r"/\.(claude[^/]*)/projects/"),
        }
    }

    fn launcher(&self, h: &str) -> String {
        match self.map.at("harnesses").at(h).at("launcher") {
            l if l.truthy() => l.text(),
            _ => h.to_string(),
        }
    }

    fn claude_run(&self, h: &str) -> bool {
        !HEADLESS.contains(&self.launcher(h).as_str())
    }

    /// The one harness rule, for `run` and `backfill-harness`: what the row says. The launcher records
    /// it: opencode, codex and agy rows carry theirs, and the Stop hook stores the session's
    /// AGENT_HARNESS, claude when unset. A row from before that record keeps the harness an earlier
    /// `run` gave the session, else takes the item's agent, except a gateway agent on a transcript
    /// under another account's config dir: a gateway run unsets CLAUDE_CONFIG_DIR, so it is always
    /// under ~/.claude. Only a Claude session reaches that fallback, so neither the prior harness nor
    /// the item's agent can make it an opencode or codex one: a session that worked an `agent: codex`
    /// item reads claude.
    fn of(&self, row: &Value, item: &Value) -> String {
        if row.at("harness").truthy() {
            return row.at("harness").text();
        }
        let prior = row.at("prior_harness");
        if prior.truthy() && self.claude_run(&prior.text()) {
            return prior.text();
        }
        let agent = item.at("agent").as_str().unwrap_or("claude");
        let own_dir = || {
            let named = row.at("account").as_str().map(str::to_string);
            let read = || {
                let tr = row.at("transcript").as_str().unwrap_or_default();
                Some(self.account.group(tr, 1)).filter(|a| !a.is_empty())
            };
            named.or_else(read).is_none_or(|a| a == "claude")
        };
        if !self.claude_run(agent) || (self.launcher(agent) == GATEWAY && !own_dir()) {
            return "claude".to_string();
        }
        agent.to_string()
    }
}

/// A text field that says something.
fn said(v: &Value) -> Option<Value> {
    (v.truthy() && !v.text().is_empty()).then(|| v.clone())
}

/// `r` with what the queue entry `i` and the roadmap say of it. `class` is the first item's row that
/// has a size or a kind (the item's own type stands in for a missing kind), `system` the first with
/// an area; with none, what the session's last row said. `landed` keeps the refs earlier rows were
/// observed with (`due-rows` reads it back).
fn join(r: &mut Value, i: &Value, roadmap: &Value, keys: &StoreKeys, names: &Harnesses) {
    let list = |v: &Value| Value::Arr(v.items().to_vec());
    let refs = i.at("refs").items();
    let row_of = |f: &Value| roadmap.at(f.at("row").as_str().unwrap_or_default());
    let class = refs.iter().find_map(|f| {
        let size = row_of(f).at("size").clone();
        let kind = said(row_of(f).at("kind")).or_else(|| said(f.at("type")));
        (size.truthy() || kind.is_some()).then(|| {
            let size = if size.truthy() { size } else { Value::Null };
            Value::obj(vec![("size", size), ("kind", kind.unwrap_or(Value::Null))])
        })
    });
    let system = refs.iter().find_map(|f| said(row_of(f).at("area")));
    let harness = names.of(r, i);
    let headless = HEADLESS.contains(&harness.as_str());
    let credited = [r.at("queue_landed").items(), i.at("landed").items()].concat();
    let landed = [r.at("prior_landed").items(), &credited].concat();
    let brief = if headless { words(i.at("pr")) } else { vec![] };
    let named = brief
        .into_iter()
        .chain(
            credited
                .iter()
                .filter_map(|v| Some(v.as_str()?.to_string())),
        )
        .filter_map(|c| pr_ref(&c).map(|(repo, n)| pr(&keys.key(repo), n)));
    let prs = r.at("prs").items().iter().cloned().chain(named).collect();

    let class = class.unwrap_or_else(|| r.at("prior_class").clone());
    let system = system.unwrap_or_else(|| r.at("prior_system").clone());
    r.put("items", list(i.at("items")));
    r.put("item_projects", list(i.at("iprojects")));
    r.put("class", class);
    r.put("system", system);
    r.put("harness", Value::Str(harness));
    r.put("landed", Value::Arr(unique(landed)));
    r.put("prs", Value::Arr(unique(prs)));
}
