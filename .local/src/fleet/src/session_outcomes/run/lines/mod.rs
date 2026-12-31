//! One outcome line per due session.

use super::credit::Credit;
use super::rework::CANDIDATE_DAYS;
use crate::outcome_rows::{account_dir, DAY};
use crate::session_outcomes::inputs::prs::merged_epoch;
use fleet_base::clock::utc_z;
use fleet_base::ere::Ere;
use fleet_base::json::{self, count, text, Value};
use std::collections::HashMap;

/// The project of a runner's session, and of a cloud session whose PRs name none.
const RUNNER: &str = "_runner";
const UNSCOPED: &str = "_unscoped";

/// What a line says beyond its due row, its transcript's metrics and its time use.
pub struct Facts {
    pub now: i64,
    /// `{repo: {number: PR}}` of the PRs the due sessions name, and the repos the store does not hold.
    pub index: Value,
    pub gone: Vec<String>,
    /// `{repo: {commit: [fix]}}`, a repo with no clone absent.
    pub rework: Value,
    pub credit: Credit,
    pub bench: HashMap<String, Value>,
    /// `{agent, cost_usd}` of each session that is a runner's.
    pub agents: HashMap<String, Value>,
    account: Ere,
}

/// jq's `v // null`.
fn or_null(v: &Value) -> Value {
    or(v, Value::Null)
}

fn or(v: &Value, alt: Value) -> Value {
    if v.truthy() {
        v.clone()
    } else {
        alt
    }
}

fn list(v: &Value) -> Value {
    or(v, Value::Arr(vec![]))
}

fn state(pr: &Value, is: &str) -> bool {
    pr.at("state").as_str() == Some(is)
}

type Fields = Vec<(&'static str, Value)>;

/// What became of the session's PRs, null when there is nothing to count in: no transcript, and no PR
/// another record names.
fn became(row: &Value, m: &Value, prs: Vec<Value>) -> Fields {
    let blank =
        *m == Value::Null && row.at("harness").as_str() != Some("opencode") && prs.is_empty();
    let counted = |of: &dyn Fn(&Value) -> bool| match blank {
        true => Value::Null,
        false => count(prs.iter().filter(|p| of(p)).count()),
    };
    // settled only once every merged PR was measured, so a failed read is retried inside the band
    let measured = |p: &Value| !state(p, "MERGED") || *p.at("rework") != Value::Null;
    let settled = row.at("rework_settled").truthy() && prs.iter().all(measured);
    let counts = [
        ("landed", list(row.at("landed"))),
        ("prs_merged", counted(&|p| state(p, "MERGED"))),
        ("prs_open", counted(&|p| state(p, "OPEN"))),
        ("prs_closed_unmerged", counted(&|p| state(p, "CLOSED"))),
        ("reverted_7d", counted(&|p| p.at("reverted").truthy())),
        ("rework", rework(&prs)),
        ("rework_settled", Value::Bool(settled)),
    ];
    let all = match blank {
        true => Value::Null,
        false => Value::Arr(prs),
    };
    [("prs", all)].into_iter().chain(counts).collect()
}

/// What the transcript's structure shows the session did.
fn did(m: &Value, runner: bool) -> Fields {
    let corrections = match runner {
        true => Value::Null,
        false => or_null(m.at("corrections")),
    };
    let hits = match or_null(m.at("lesson_hits")) {
        h if h.entries().is_empty() => Value::Null,
        h => h,
    };
    vec![
        ("board_done", or_null(m.at("board_done"))),
        ("corrections", corrections),
        ("hard_errors", or_null(m.at("hard_errors"))),
        ("plan_gate", or_null(m.at("plan_gate"))),
        ("guards", or_null(m.at("guards"))),
        ("lesson_hits", hits),
        ("activity", or_null(m.at("activity"))),
        ("uses", or_null(m.at("uses"))),
        ("subagent_runs", or_null(m.at("subagent_runs"))),
    ]
}

impl Facts {
    pub fn new(now: i64, index: Value, gone: Vec<String>, rework: Value, credit: Credit) -> Facts {
        Facts {
            now,
            index,
            gone,
            rework,
            credit,
            bench: HashMap::new(),
            agents: HashMap::new(),
            account: account_dir(),
        }
    }

    /// `row`'s line, `m` its transcript's metrics (null when there was none to read).
    pub fn line(&self, row: &Value, m: &Value, time_use: &Value) -> Result<Value, String> {
        let sid = row.at("session_id").text();
        let unbuilt = || format!("could not build the line for {sid}");
        let updated = row.at("updated").as_f64().ok_or_else(unbuilt)?;
        // with the transcript gone, the name its last row had says it was headless
        let was_runner = *m == Value::Null && row.at("prior_agent").truthy();
        let runner = m.at("entrypoint").as_str() == Some("sdk-cli") || was_runner;
        let mut claims = json::unique([m.at("prs").items(), row.at("prs").items()].concat());
        claims.retain(|c| !self.gone.contains(&c.at("repo").text()));
        let prs: Result<Vec<Value>, String> = claims.iter().map(|c| self.pr(c)).collect();
        let prs = prs.map_err(|_| unbuilt())?;
        let project = self.project(row, runner, &prs);
        let mut projects = vec![project.clone()];
        projects.extend(prs.iter().map(|p| p.at("project").clone()));
        projects.retain(Value::truthy);
        projects.extend(row.at("item_projects").items().iter().cloned());
        let none = &Value::Null;
        let call = self.agents.get(&sid).filter(|_| runner).unwrap_or(none);
        let title = or(row.at("title"), or(row.at("first_prompt"), text("")));
        let peak = || match row.at("peak_context") {
            Value::Null => Value::Null,
            v => Value::obj(vec![("peak_context", v.clone())]),
        };
        let delivery = self.bench.get(&sid).cloned().unwrap_or_else(peak);
        let who = vec![
            ("session_id", row.at("session_id").clone()),
            ("project", project),
            ("projects", Value::Arr(json::unique(projects))),
            ("runner", Value::Bool(runner)),
            ("harness", row.at("harness").clone()),
            ("provider", row.at("provider").clone()),
            ("items", list(row.at("items"))),
            ("class", or_null(row.at("class"))),
            ("system", or_null(row.at("system"))),
            ("agent", or_null(call.at("agent"))),
            ("title", title),
            ("updated", Value::Str(utc_z(updated as i64))),
            ("updated_epoch", row.at("updated").clone()),
            ("observed", Value::Str(utc_z(self.now))),
            ("final", row.at("final").clone()),
            ("transcript", Value::Bool(*m != Value::Null)),
        ];
        let read = vec![("time_use", time_use.clone()), ("delivery", delivery)];
        let parts = [
            who,
            self.spent(row, m, call),
            became(row, m, prs),
            did(m, runner),
            read,
        ];
        Ok(Value::obj(parts.concat()))
    }

    /// What the session cost and ran on. A runner's `call` prices the row the usage store did not; a
    /// Claude row's effort is its transcript's.
    fn spent(&self, row: &Value, m: &Value, call: &Value) -> Fields {
        let priced = row.at("cost_usd").truthy();
        let from_call = !priced && call.at("cost_usd").truthy();
        let src = match from_call {
            true => text("harness"),
            false => Value::Null,
        };
        vec![
            ("edits", row.at("edits").clone()),
            (
                "cost_usd",
                or(row.at("cost_usd"), or_null(call.at("cost_usd"))),
            ),
            ("cost_by_model", or_null(row.at("cost_by_model"))),
            ("cost_src", or(row.at("cost_src"), src)),
            ("models", or_null(row.at("models"))),
            ("account", self.account(row)),
            ("effort", or(row.at("effort"), or_null(m.at("effort")))),
            ("effort_mixed", m.at("effort_mixed").clone()),
            ("error", or_null(row.at("error"))),
            ("tokens_total", or_null(row.dig(&["tokens", "total"]))),
            ("duration_s", or_null(row.at("duration_s"))),
        ]
    }

    /// One PR of a line: what the store holds of it, UNKNOWN when it holds nothing, and the fixes that
    /// rewrote its lines when it merged in a repo that was measured.
    fn pr(&self, claim: &Value) -> Result<Value, String> {
        let (repo, number) = (claim.at("repo").text(), claim.at("number").text());
        let held = self.index.at(&repo).at(&number);
        let (state, reverted) = match held.truthy() {
            true => (held.at("state").clone(), held.at("reverted").clone()),
            false => (text("UNKNOWN"), Value::Bool(false)),
        };
        let project = self.credit.prs.get(&format!("{repo}#{number}"));
        let mut out = Value::obj(vec![
            ("repo", claim.at("repo").clone()),
            ("number", claim.at("number").clone()),
            ("state", state),
            ("merged_at", held.at("merged_at").clone()),
            ("reverted", reverted),
            ("project", project.map_or(Value::Null, |p| text(p))),
        ]);
        let (of, commit) = (self.rework.at(&repo), held.at("merge_oid"));
        if let (Some(at), true, true) = (merged_epoch(held)?, of.truthy(), commit.truthy()) {
            let fixes = of.at(&commit.text()).items();
            let soon = |f: &Value| f.at("days").f() <= CANDIDATE_DAYS;
            let seen = (self.now - at).div_euclid(DAY);
            let measured = Value::obj(vec![
                ("seen_days", Value::Num(seen as f64)),
                ("candidate", Value::Bool(fixes.iter().any(soon))),
                (
                    "verified",
                    Value::Bool(fixes.iter().any(|f| f.at("named").truthy())),
                ),
                ("fixes", Value::Arr(fixes.to_vec())),
            ]);
            out.put("rework", measured);
        }
        Ok(out)
    }

    /// A cloud session has no project of its own: the one its attributed PRs most often name, a tie going
    /// to the one with more PRs overall, where an unattributed (open, or no clone) PR counts for the
    /// project of its repo.
    fn project(&self, row: &Value, runner: bool, prs: &[Value]) -> Value {
        if runner {
            return text(RUNNER);
        }
        if row.at("harness").as_str() != Some("claude-cloud") {
            return row.at("project").clone();
        }
        let of = |p: &Value| match p.at("project") {
            Value::Null => {
                let repo = self.credit.repos.get(&p.at("repo").text())?;
                Some((repo.clone(), false))
            }
            own => Some((own.text(), true)),
        };
        let votes: Vec<(String, bool)> = prs.iter().filter_map(of).collect();
        json::group_by(votes, |(p, _)| text(p))
            .into_iter()
            .max_by_key(|g| (g.iter().filter(|(_, own)| *own).count(), g.len()))
            .map_or_else(|| text(UNSCOPED), |g| text(&g[0].0))
    }

    /// The account the row names, else the config dir its transcript sits under.
    fn account(&self, row: &Value) -> Value {
        let at = row.at("transcript").as_str().unwrap_or_default();
        let dir = self.account.group(at, 1);
        let read = match dir.is_empty() {
            true => Value::Null,
            false => Value::Str(dir),
        };
        or(row.at("account"), read)
    }
}

/// How many of a session's PRs were measured, and how many of those a fix rewrote.
fn rework(prs: &[Value]) -> Value {
    let all: Vec<&Value> = prs.iter().map(|p| p.at("rework")).collect();
    let of = |key: &str| count(all.iter().filter(|r| r.at(key).truthy()).count());
    match all.iter().filter(|r| r.truthy()).count() {
        0 => Value::Null,
        n => Value::obj(vec![
            ("measured", count(n)),
            ("candidate_7d", of("candidate")),
            ("verified_30d", of("verified")),
        ]),
    }
}

#[cfg(test)]
mod tests;
