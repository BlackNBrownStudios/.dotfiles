//! A target's deploy history: the GitHub Deployments the workflow that deploys it records, whose
//! environment is the target id, whose description is the version, whose ref is the commit it
//! shipped (`sha`) and whose payload may carry the store's build number (`build`).

use super::{txt, Run};
use crate::json::{self, str_or_null, text, Value};
use crate::release_state::scope;
use agent_core::forge::remote;

/// How many deployments a row keeps: what the opened row lists, and how far back prev can look.
const DEPLOY_HISTORY: &str = "10";
/// The bot a workflow's GITHUB_TOKEN records a Deployment as (GraphQL drops REST's `[bot]`).
const FLOW_CREATOR: &str = "github-actions";
/// One call per target. The REST list has no status on it, which would be one more call per row.
const DEPLOY_QUERY: &str = "query($owner: String!, $name: String!, $env: String!, $n: Int!) {
  repository(owner: $owner, name: $name) {
    deployments(environments: [$env], first: $n, orderBy: {field: CREATED_AT, direction: DESC}) {
      nodes { createdAt description commitOid payload ref { name } creator { login } latestStatus { state logUrl createdAt } }
    }
  }
}";

/// A channel with no history to show.
fn none(source: &str, error: &str) -> Value {
    Value::obj(vec![
        ("source", text(source)),
        ("error", str_or_null(error)),
        ("history", Value::Arr(vec![])),
        ("prev", Value::Null),
        ("last", Value::Null),
    ])
}

/// `{source, error, history, prev, last}` of the target. last is the newest finished one, whatever
/// its result; prev is the newest version that succeeded before the one now succeeded. Each entry
/// carries its creator's login and its provenance: its version's tag provenance, placed by the day
/// the Deployment was recorded when the version has no x.y.z, except that a flow version some other
/// creator recorded (a hand back-fill) is outside, since only the deploy workflow's bot records what
/// the flow shipped.
pub fn deploys(run: &Run, proj: &str, t: &Value) -> Value {
    if txt(t.at("implicit")) == "true" {
        return none("none", "");
    }
    let dir = scope::repo_path(&run.reg, proj);
    let url = if dir.is_empty() {
        None
    } else {
        remote::name_url(&dir)
    };
    let Some(url) = url.filter(|u| remote::url_host(u) == "github.com") else {
        return none("none", "");
    };
    let slug = remote::url_repo(&url);
    let (owner, name) = (
        slug.split('/').next().unwrap_or_default(),
        slug.rsplit('/').next().unwrap_or_default(),
    );
    let mut c = crate::release_state::tags::probe("gh");
    c.args(["api", "graphql", "-f"])
        .arg(format!("query={DEPLOY_QUERY}"))
        .arg("-f")
        .arg(format!("owner={owner}"))
        .arg("-f")
        .arg(format!("name={name}"))
        .arg("-f")
        .arg(format!("env={}", t.at("id").text()))
        .args(["-F", &format!("n={DEPLOY_HISTORY}")]);
    let (code, out) = crate::code_and_out(&mut c);
    if code != 0 {
        return none(&slug, "gh api failed");
    }
    let Some(mut d) = json::parse(&out).and_then(|a| read(&slug, &a)) else {
        return none(&slug, "unreadable answer");
    };
    let history: Vec<Value> = d
        .at("history")
        .items()
        .iter()
        .map(|h| {
            let mut h = h.clone();
            let p = provenance(run, proj, &h);
            h.put("provenance", text(p));
            drop_key(&mut h, "recorded");
            h
        })
        .collect();
    d.put("history", Value::Arr(history));
    let mut last = d.at("last").clone();
    drop_key(&mut last, "recorded");
    d.put("last", last);
    d
}

/// An entry's provenance: its version's, placed by the day it was recorded; outside for a flow
/// version some other creator recorded.
fn provenance(run: &Run, proj: &str, h: &Value) -> &'static str {
    let p = match h.at("version").as_str() {
        Some(v) if !v.is_empty() && !v.contains(['\t', '\n']) => {
            run.prov_value(proj, v, &h.at("recorded").text())
        }
        _ => "legacy",
    };
    let by = txt(h.at("creator"));
    let by = by.strip_suffix("[bot]").unwrap_or(&by);
    if p == "flow" && by != FLOW_CREATOR {
        "outside"
    } else {
        p
    }
}

fn drop_key(v: &mut Value, key: &str) {
    if let Value::Obj(kv) = v {
        kv.retain(|(k, _)| k != key);
    }
}

/// `{source, error: null, history, prev, last}` of a GraphQL answer, each entry still carrying
/// `recorded`; None for an answer of another shape (a date that does not parse, no node list).
pub fn read(slug: &str, answer: &Value) -> Option<Value> {
    let nodes = match answer.dig(&["data", "repository", "deployments", "nodes"]) {
        Value::Arr(n) => n,
        _ => return None,
    };
    let history = nodes.iter().map(entry).collect::<Option<Vec<_>>>()?;
    let ok: Vec<&Value> = history.iter().filter(|h| state(h) == "ok").collect();
    let first = ok.first().map(|h| h.at("version"));
    let prev = ok
        .iter()
        .find(|h| Some(h.at("version")) != first)
        .map_or(Value::Null, |h| h.at("version").clone());
    let last = history
        .iter()
        .find(|h| matches!(state(h), "ok" | "fail"))
        .cloned()
        .unwrap_or(Value::Null);
    Some(Value::obj(vec![
        ("source", text(slug)),
        ("error", Value::Null),
        ("history", Value::Arr(history)),
        ("prev", prev),
        ("last", last),
    ]))
}

fn state(h: &Value) -> &str {
    h.at("state").as_str().unwrap_or_default()
}

/// jq's `if . == "" then null else . end`.
fn blank(v: &Value) -> Value {
    match v {
        Value::Str(s) if s.is_empty() => Value::Null,
        v => v.clone(),
    }
}

/// jq's `a // b`.
fn alt(a: Value, b: impl FnOnce() -> Value) -> Value {
    if a.truthy() {
        a
    } else {
        b()
    }
}

/// One node as a history entry; None where jq would fail on it.
fn entry(n: &Value) -> Option<Value> {
    let oid = n.at("commitOid");
    let version = alt(blank(n.at("description")), || {
        alt(n.dig(&["ref", "name"]).clone(), || match oid {
            Value::Str(s) => Value::Str(s.chars().take(8).collect()),
            _ => Value::Null,
        })
    });
    let st = alt(n.dig(&["latestStatus", "state"]).clone(), || {
        text("pending")
    });
    let st = match st.as_str()?.to_ascii_lowercase().as_str() {
        "success" => "ok".to_string(),
        "failure" | "error" => "fail".to_string(),
        s => s.to_string(),
    };
    let at = alt(n.dig(&["latestStatus", "createdAt"]).clone(), || {
        n.at("createdAt").clone()
    });
    let at = crate::clock::jq_epoch(at.as_str()?)?;
    let recorded = crate::clock::jq_epoch(n.at("createdAt").as_str()?)?;
    Some(Value::obj(vec![
        ("version", version),
        ("state", Value::Str(st)),
        ("at", Value::Num(at as f64)),
        ("recorded", Value::Num(recorded as f64)),
        ("url", blank(n.dig(&["latestStatus", "logUrl"]))),
        ("sha", blank(oid)),
        (
            "creator",
            alt(n.dig(&["creator", "login"]).clone(), || Value::Null),
        ),
        ("build", build(n.at("payload"))),
    ]))
}

/// The payload's `build`, as text. GraphQL returns the payload JSON-encoded twice, a string holding
/// a JSON string, so a string left after the first decode is decoded once more: decoded once, every
/// build read null and a Play row compared a versionCode with a versionName (ar-3379).
fn build(payload: &Value) -> Value {
    let Some(mut p) = payload.as_str().and_then(json::parse) else {
        return Value::Null;
    };
    if let Value::Str(s) = &p {
        match json::parse(s) {
            Some(q) => p = q,
            None => return Value::Null,
        }
    }
    match p.at("build") {
        _ if !matches!(p, Value::Obj(_)) => Value::Null,
        Value::Null => Value::Null,
        b => blank(&Value::Str(b.text())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(desc: &str, state: &str, at: &str, payload: &str) -> String {
        format!(
            r#"{{"createdAt":"{at}","description":"{desc}","commitOid":"0123456789abcdef","payload":{payload},"ref":{{"name":"main"}},"creator":{{"login":"github-actions"}},"latestStatus":{{"state":"{state}","logUrl":"","createdAt":"{at}"}}}}"#
        )
    }

    #[test]
    fn a_history_reads_prev_last_and_a_twice_encoded_build() {
        let n = [
            node(
                "v1.3.0",
                "PENDING",
                "2026-12-03T00:00:00Z",
                r#""\"{\\\"build\\\":42}\"""#,
            ),
            node(
                "v1.2.0",
                "SUCCESS",
                "2026-12-02T00:00:00Z",
                r#""{\"build\":\"41\"}""#,
            ),
            node("v1.2.0", "FAILURE", "2026-12-01T12:00:00Z", "null"),
            node("", "SUCCESS", "2026-12-01T00:00:00Z", r#""""#),
        ];
        let a = json::parse(&format!(
            r#"{{"data":{{"repository":{{"deployments":{{"nodes":[{}]}}}}}}}}"#,
            n.join(",")
        ))
        .unwrap();
        let d = read("o/r", &a).unwrap();
        let h = d.at("history").items();
        assert_eq!(h[0].at("build"), &text("42"));
        assert_eq!(h[0].at("state"), &text("pending"));
        assert_eq!(h[1].at("build"), &text("41"));
        assert_eq!(h[2].at("build"), &Value::Null);
        assert_eq!(
            h[3].at("version"),
            &text("main"),
            "a blank description reads the ref"
        );
        assert_eq!(d.at("prev"), &text("main"));
        assert_eq!(d.at("last").at("version"), &text("v1.2.0"));
        // NEGATIVE CONTROL: a date jq's fromdate refuses makes the whole answer unreadable
        let bad = json::parse(&format!(
            r#"{{"data":{{"repository":{{"deployments":{{"nodes":[{}]}}}}}}}}"#,
            node("v1", "SUCCESS", "yesterday", "null")
        ))
        .unwrap();
        assert!(read("o/r", &bad).is_none());
    }
}
