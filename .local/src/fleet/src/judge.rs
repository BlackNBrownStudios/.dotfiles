//! What every judge lane shares: its criteria, levels and hard stops, the rule ids and floor names its
//! policy defines, ask-judge.conf's keys, a queue item's work level, the verdict derived from an ask
//! judge's reply, and the verdicts read back in one shape for Langfuse.
//!
//! A policy defines its rules as bullets that open with the id in parentheses, `- (gate) ...`,
//! and lists floor names under a `### <heading>` as `- \`name\`` bullets.

use fleet_base::json::{self, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The policy's criteria by what they do to an ask: a human one that holds sends it to the human, and so does
/// a needed one that fails. The first one met is the ask's `judge_rule`; takes-away leads, since
/// `agent-ask batch --take` reads that rule to leave such an ask to be answered by name.
pub const HUMAN_CRITERIA: &str =
    "takes-away knowledge external taste unclear-ask against-precedent fleet-scope ci-capacity";
pub const NEEDED_CRITERIA: &str = "reversible";
/// The impact levels, narrowest first: the judge picks one per decision. A human-stop rule is not a level:
/// the derive flags it apart as `human_only` (docs/priority.md, "Ask impact").
pub const LEVELS: &str = "self repo fleet";
/// The hard stops that are no criterion: the policy's other rules, `other`, which no type covers, and the
/// types that are the human's by nature or by their order (ci_capacity_ops).
const HARD_STOP_TYPES: &str = "gate grounded other product_taste human_fact human_physical_action credential_or_account ci_capacity_ops";

/// JUDGE_HARD_STOPS: what a DELAY_RULES row can never name, so no wait ever answers it. It covers every rule
/// the policy defines (a test below holds it to the policy), and is a constant
/// because a failed read of the policy must not open the door.
pub fn hard_stops() -> String {
    [HUMAN_CRITERIA, NEEDED_CRITERIA, HARD_STOP_TYPES].join(" ")
}

/// One of the lists above, as its words.
pub fn list_words(list: &str) -> Vec<String> {
    list.split_whitespace().map(str::to_string).collect()
}

/// The policy's rule ids, in its order; none for a policy that cannot be read.
pub fn rules(policy: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(policy).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (id, rest) = l.strip_prefix("- (")?.split_once(')')?;
            let mut c = id.chars();
            let ok = c.next().is_some_and(|f| f.is_ascii_lowercase())
                && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '-');
            (ok && rest.starts_with(' ')).then(|| id.to_string())
        })
        .collect()
}

/// The names the policy's `### <heading>` lists as `- \`name\``; none for no policy or one that
/// cannot be read.
pub fn floor(policy: &str, heading: &str) -> Vec<String> {
    if policy.is_empty() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(policy).unwrap_or_default();
    let head = format!("### {heading}");
    let mut on = false;
    let mut out = Vec::new();
    for l in text.lines() {
        if l == head {
            on = true;
            continue;
        }
        if l.starts_with('#') {
            on = false;
        }
        let name = l.strip_prefix("- `").and_then(|n| n.strip_suffix('`'));
        if let Some(n) = name.filter(|n| on && !n.is_empty() && !n.contains('`')) {
            out.push(n.to_string());
        }
    }
    out
}

/// The first name those headings list that `text` contains, any case.
pub fn floor_hit(policy: &str, text: &str, headings: &[&str]) -> Option<String> {
    let text = text.to_lowercase();
    headings
        .iter()
        .flat_map(|h| floor(policy, h))
        .find(|t| text.contains(&t.to_lowercase()))
}

/// AGENT_ASK_<key> when set (empty too), else ask-judge.conf's `<key>` when not empty, else
/// `default`. The conf's lines are read as it is sourced: quotes dropped, `$HOME` filled. A held script's variable
/// stands in for the environment's.
pub fn conf(key: &str, default: &str) -> String {
    let var = |k: &str| {
        #[cfg(test)]
        if let Some(v) = fleet_base::test_util::calls::var(k) {
            return Some(v);
        }
        std::env::var(k).ok()
    };
    conf_from(key, default, &var, &agent_core::session::home())
}

/// The ask policy `work_level` rates by: ask-judge.conf's PROMPT, else the one beside the tools in `bin`.
pub fn policy(bin: &str) -> String {
    conf(
        "PROMPT",
        &format!("{bin}/../../.config/agent-ask/policy.md"),
    )
}

/// [`conf`] with the environment read through `var` and `home` as HOME, so a test can give it the
/// lander's environment (ar-11556).
fn conf_from(
    key: &str,
    default: &str,
    var: &dyn Fn(&str) -> Option<String>,
    home: &Path,
) -> String {
    if let Some(v) = var(&format!("AGENT_ASK_{key}")) {
        return v;
    }
    let dir = var("AGENTCTL_CONF_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/agentctl/agents"));
    let text = std::fs::read_to_string(dir.join("ask-judge.conf")).unwrap_or_default();
    agent_core::conf::kv(&text, &[key], &home.to_string_lossy())
        .remove(key)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// The first line of `paths` holding `hit`, any case (`grep -iF -m1`).
fn line_with<'a>(paths: &'a str, hit: &str) -> &'a str {
    let hit = hit.to_lowercase();
    paths
        .lines()
        .find(|l| l.to_lowercase().contains(&hit))
        .unwrap_or("")
}

/// The ask ids a queue item carries out: `from: ask:<id>` and each `ask:<id>` tag (a tag's
/// `=...` cut), sorted and distinct.
fn item_asks(item: &str) -> Vec<String> {
    let Some(it) = json::parse(item) else {
        return Vec::new();
    };
    let from = it.at("from").as_str().unwrap_or("");
    let tags = it.at("tags").as_str().unwrap_or("");
    let mut ids: Vec<String> = from
        .strip_prefix("ask:")
        .map(str::to_string)
        .into_iter()
        .chain(tags.split(' ').filter_map(crate::queue::gatetag::ask_id))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// A queue item's work, its PR's changed `paths`, rated on the ask levels: `(level, evidence)`.
/// critical is what no judge ever decides: a path a "Judge authority" name matches, or an item
/// carrying out an ask the judge flagged human-only. fleet is a "Fleet floor" match, else repo.
/// None when the policy cannot be read or lists no Judge authority: a failed read must not open
/// the door.
pub fn work_level(policy: &str, asks: &Path, item: &str, paths: &str) -> Option<(String, String)> {
    if std::fs::File::open(policy).is_err() || floor(policy, "Judge authority").is_empty() {
        return None;
    }
    let paths = paths.trim_end_matches('\n');
    let pick = |level: &str, ev: String| Some((level.to_string(), ev));
    if let Some(hit) = floor_hit(policy, paths, &["Judge authority"]) {
        let ev = format!(
            "the diff touches {}, a Judge authority name in {policy}",
            line_with(paths, &hit)
        );
        return pick("critical", ev);
    }
    for id in item_asks(item) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(asks)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join(format!("{id}.md")))
            .filter(|f| f.is_file())
            .collect();
        files.sort();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            if !text.lines().any(|l| l == "judge_human_only: true") {
                continue;
            }
            let why = agent_core::line_value(&text, "judge_human_only_evidence").to_string();
            let ev = format!("it carries out ask {id}, which the judge flagged human-only: {why}");
            return pick("critical", ev);
        }
    }
    match floor_hit(policy, paths, &["Fleet floor"]) {
        Some(hit) => pick(
            "fleet",
            format!(
                "the diff touches {}, a Fleet floor name",
                line_with(paths, &hit)
            ),
        ),
        None => pick("repo", "no floor name in the diff".into()),
    }
}

/// `.met` of criterion `c` on decision `d`.
fn met<'a>(d: &'a Value, c: &str) -> &'a Value {
    d.at(c).at("met")
}

/// The reply is one the verdict schema allows: a type, and decisions each rating every
/// criterion met or not and an impact on the levels.
fn well_formed(v: &Value, all: &[String], levels: &[String]) -> bool {
    let typed = matches!(v.at("type"), Value::Str(t) if !t.is_empty());
    let ds = match v.at("decisions") {
        Value::Arr(a) if !a.is_empty() => a,
        _ => return false,
    };
    typed
        && ds.iter().all(|d| {
            matches!(d, Value::Obj(_))
                && all.iter().all(|c| matches!(met(d, c), Value::Bool(_)))
                && matches!(d.at("impact").at("level"), Value::Str(l) if levels.contains(l))
        })
}

/// The first value of `vs` that is not "" (jq's `[... | select(. != "")] | first // ""`): a null
/// or false first is "".
fn first_said(vs: impl Iterator<Item = Value>) -> Value {
    let empty = Value::Str(String::new());
    vs.into_iter()
        .find(|v| v != &empty)
        .filter(Value::truthy)
        .unwrap_or(empty)
}

/// The decision of the widest impact level in `levels` order, the last of them on a tie (jq's
/// max_by); null with no decision.
fn widest<'a>(ds: &'a [Value], levels: &[String]) -> &'a Value {
    let rank = |d: &Value| {
        let l = d.at("impact").at("level").as_str().unwrap_or("");
        levels.iter().position(|x| x == l)
    };
    ds.iter()
        .fold(None::<&Value>, |best, d| match best {
            Some(b) if rank(d) < rank(b) => Some(b),
            _ => Some(d),
        })
        .unwrap_or(&Value::Null)
}

/// The human criteria that flag an ask `human_only` when met, beside a `reversible` not met: its
/// harm reaches someone who was not asked, outside the fleet or in the work that loses something.
const HUMAN_ONLY: [&str; 2] = ["external", "takes-away"];

/// The human criterion an undoable ask's recommendation may go against (`past_said`, `past_yields`):
/// what they decided before. The answer is listed for them to reverse (`ask::list::past_rulings`).
pub const PAST_RULING: &str = "against-precedent";

/// The first evidence said for a `HUMAN_ONLY` criterion met or a `reversible` not met, over the
/// decisions.
fn human_only_said(ds: &[Value]) -> Value {
    first_said(ds.iter().flat_map(|d| {
        let stops = HUMAN_ONLY
            .iter()
            .filter(|c| met(d, c).truthy())
            .map(|c| d.at(c).at("evidence").clone());
        let rev =
            (!met(d, "reversible").truthy()).then(|| d.at("reversible").at("evidence").clone());
        stops.chain(rev)
    }))
}

/// The evidence for the rule `by` over the decisions: each one that decides it (a human criterion
/// met, a needed one missing); with no rule, every decision's `grounded` evidence.
fn rule_said(ds: &[Value], by: Option<&String>, is_human: impl Fn(&str) -> bool) -> Value {
    first_said(
        ds.iter()
            .filter(|d| match by {
                None => true,
                Some(b) => met(d, b) == &Value::Bool(is_human(b)),
            })
            .map(|d| {
                d.at(by.map_or("grounded", String::as_str))
                    .at("evidence")
                    .clone()
            }),
    )
}

/// Every quote that shows the act goes against what the human decided before, when `only` that
/// stands in its way; "" otherwise, and when one decision meets it with no quote.
fn past_said(ds: &[Value], only: bool) -> String {
    let said: Vec<&str> = ds
        .iter()
        .filter(|d| only && met(d, PAST_RULING).truthy())
        .map(|d| d.at(PAST_RULING).at("evidence").as_str().unwrap_or(""))
        .collect();
    if said.contains(&"") {
        return String::new();
    }
    said.join("; ")
}

/// An ask-judge reply (verdict.schema.json) as its verdict: `rule`, what decides it (the human
/// criterion met, or the needed one missing; else the ask's type), `answerable`, `type`, the
/// criteria that held (`met`), `evidence`, `level` and `level_evidence` (the widest impact),
/// `human_only` and its evidence, and `reason`, `answer` and `settled_by`. A bundle counts its
/// worst item. None for any reply the schema does not allow, so a criterion left out can never
/// read as answerable. The first JSON value of `reply` that is one is taken.
pub fn derive(reply: &str) -> Option<Value> {
    let human = list_words(HUMAN_CRITERIA);
    let needed = list_words(NEEDED_CRITERIA);
    let levels = list_words(LEVELS);
    let all: Vec<String> = [&human[..], &needed[..], &["grounded".to_string()]].concat();
    let v = json::values(reply)
        .into_iter()
        .find(|v| well_formed(v, &all, &levels))?;
    let ds = v.at("decisions").items();
    let is_human = |c: &str| human.iter().any(|h| h == c);
    let holds = |c: &str| {
        if is_human(c) {
            ds.iter().any(|d| met(d, c).truthy())
        } else {
            ds.iter().all(|d| met(d, c).truthy())
        }
    };
    let by = human
        .iter()
        .find(|c| holds(c))
        .or_else(|| needed.iter().find(|c| !holds(c)));
    let top = widest(ds, &levels);
    let human_only = HUMAN_ONLY.iter().any(|c| holds(c)) || !holds("reversible");
    let past_only =
        human.iter().all(|c| c == PAST_RULING || !holds(c)) && needed.iter().all(|c| holds(c));
    let evidence = rule_said(ds, by, is_human);
    let human_only_evidence = if human_only {
        human_only_said(ds)
    } else {
        Value::Str(String::new())
    };
    let empty = Value::Str(String::new());
    let s = |x: &str| Value::Str(x.to_string());
    let met_all: Vec<&str> = all
        .iter()
        .filter(|c| holds(c))
        .map(String::as_str)
        .collect();
    Some(Value::obj(vec![
        ("rule", by.map_or_else(|| v.at("type").clone(), |b| s(b))),
        ("answerable", Value::Bool(by.is_none())),
        ("past_said", s(&past_said(ds, past_only))),
        ("type", v.at("type").clone()),
        ("met", s(&met_all.join(" "))),
        ("evidence", evidence),
        ("level", top.at("impact").at("level").clone()),
        (
            "level_evidence",
            top.at("impact").or("evidence", &empty).clone(),
        ),
        ("human_only", Value::Bool(human_only)),
        ("human_only_evidence", human_only_evidence),
        ("reason", v.or("reason", &empty).clone()),
        ("answer", v.or("answer", &empty).clone()),
        ("settled_by", v.or("settled_by", &empty).clone()),
    ]))
}

/// Every ask file under `<root>/<project>/` as one object of its `key: value` fields, the first
/// line of a key winning; in path order. A file with no field is `null`, as jq's `add` of none;
/// an empty one is left out.
pub fn ask_docs(root: &Path) -> Vec<Value> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.path().is_dir())
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|f| {
            let text = std::fs::read_to_string(f).ok().filter(|t| !t.is_empty())?;
            let mut doc = Value::Obj(Vec::new());
            for l in text.lines().collect::<Vec<_>>().into_iter().rev() {
                let Some((k, v)) = l.split_once(": ") else {
                    continue;
                };
                if !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                    doc.put(k, Value::Str(v.to_string()));
                }
            }
            Some(if matches!(&doc, Value::Obj(kv) if kv.is_empty()) {
                Value::Null
            } else {
                doc
            })
        })
        .collect()
}

fn called(v: &Value) -> bool {
    v.at("judge_call").len() > 0.0
}

/// Every verdict that names its call: {agent, subject, project, value, rule, reason, level, judge_call,
/// at}. The level is the ask's judge_level, or the dispatch verdict's tier ("tier 2"), empty when none
/// was recorded. Err when the dispatch verdicts do not read.
pub fn verdicts(asks: &Path, verdicts: &Path) -> Result<Vec<Value>, String> {
    let text = crate::dispatch_conf::verdicts_read(verdicts)?;
    let empty = Value::Str(String::new());
    let s = |x: String| Value::Str(x);
    let mut out: Vec<Value> = ask_docs(asks)
        .iter()
        .filter(|d| called(d))
        .map(|d| {
            let judge = d.at("judge").as_str().unwrap_or("");
            Value::obj(vec![
                ("agent", s("ask-judge".into())),
                ("subject", d.at("id").clone()),
                ("project", d.at("project").clone()),
                ("value", s(judge.split(':').next().unwrap_or("").into())),
                ("rule", d.or("judge_rule", &empty).clone()),
                ("reason", d.or("judge_reason", &empty).clone()),
                ("level", d.or("judge_level", &empty).clone()),
                ("judge_call", d.at("judge_call").clone()),
                ("at", d.at("judged_at").clone()),
            ])
        })
        .collect();
    out.extend(json::values(&text).iter().filter(|v| called(v)).map(|v| {
        let tier = v.or("tier", &empty);
        let level = if tier == &empty {
            String::new()
        } else {
            format!("tier {}", tier.text())
        };
        Value::obj(vec![
            ("agent", s("dispatch-judge".into())),
            (
                "subject",
                s(format!(
                    "{}/{}/{}",
                    v.at("project").text(),
                    v.at("owner").text(),
                    v.at("key").text()
                )),
            ),
            ("project", v.at("project").clone()),
            ("value", v.at("verdict").clone()),
            ("rule", v.or("rule", &empty).clone()),
            ("reason", v.or("reason", &empty).clone()),
            ("level", s(level)),
            ("judge_call", v.at("judge_call").clone()),
            ("at", v.at("at").clone()),
        ])
    }));
    Ok(out)
}

/// Each call id's session id, the last line of an id winning; a call with none, and a torn line, is left out.
fn call_sessions(calls: &str) -> HashMap<String, Value> {
    let sid = |c: Value| {
        let s = c.at("session_id");
        let id = c.at("id").as_str().filter(|_| s.truthy())?;
        Some((id.to_string(), s.clone()))
    };
    calls
        .lines()
        .filter_map(json::parse)
        .filter_map(sid)
        .collect()
}

/// A verdict's score metadata: subject, project, rule, judge call, and its level when it has one.
fn score_meta(v: &Value) -> Value {
    let mut meta = Value::obj(vec![
        ("subject", v.at("subject").clone()),
        ("project", v.at("project").clone()),
        ("rule", v.at("rule").clone()),
        ("judge_call", v.at("judge_call").clone()),
    ]);
    let empty = Value::Str(String::new());
    let level = v.or("level", &empty);
    if level != &empty {
        meta.put("level", level.clone());
    }
    meta
}

/// One Langfuse score-create event per verdict judged after `mark` and since `since` whose call in `calls` has a session id: a CATEGORICAL score named for the agent, valued
/// with its call, its comment the rule and reason, its level in metadata when it has one (a score
/// takes no tags), on the session its call ran as. The score id is the verdict's, so a resend
/// overwrites it. The timestamp is UTC, since an ask's judged_at has a basic offset that
/// Langfuse's datetime check rejects. Beside each event is its epoch, for the caller's mark.
pub fn langfuse_events(
    calls: &str,
    since: i64,
    mark: i64,
    verdicts: &[Value],
) -> Vec<(i64, Value)> {
    let sid = call_sessions(calls);
    let s = |x: String| Value::Str(x);
    verdicts
        .iter()
        .filter_map(|v| {
            let e = v.at("at").as_str().and_then(fleet_base::clock::epoch)?;
            let call = v.at("judge_call").text();
            let session = sid.get(&call)?;
            if e <= mark || e < since {
                return None;
            }
            let subject = v.at("subject").text();
            let meta = score_meta(v);
            Some((
                e,
                Value::obj(vec![
                    ("id", s(format!("jv:{call}:{subject}:{e}"))),
                    ("type", s("score-create".into())),
                    ("timestamp", s(fleet_base::clock::utc_z(e))),
                    (
                        "body",
                        Value::obj(vec![
                            ("id", s(format!("jv:{call}:{subject}"))),
                            ("sessionId", session.clone()),
                            ("name", v.at("agent").clone()),
                            ("value", v.at("value").clone()),
                            ("dataType", s("CATEGORICAL".into())),
                            (
                                "comment",
                                s(format!(
                                    "{}: {}",
                                    v.at("rule").text(),
                                    v.at("reason").text()
                                )),
                            ),
                            ("metadata", meta),
                        ]),
                    ),
                ]),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("judge-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const POLICY: &str = "# p\n- (gate) a rule\n- (Bad) no\n- (fleet-scope) x\n- (x)y\n\n### Judge authority\n- `capabilities.rs`\n- `Policy.md`\n### Fleet floor\n- `fleet-dispatch`\n## other\n- `not-a-floor`\n";

    /// The lander's environment: no AGENT_ASK_PROMPT, so PROMPT comes from ask-judge.conf as
    /// razer's sets it (`"$HOME/..."`, quoted), under HOME or AGENTCTL_CONF_DIR, and the validate
    /// gate's work_level reads that policy (ar-11556).
    #[test]
    fn the_lander_env_reads_prompt_from_the_conf() {
        let home = tmp("lander");
        let policy = home.join(".config/agent-ask/policy.md");
        std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
        std::fs::write(&policy, POLICY).unwrap();
        let agents = home.join(".config/agentctl/agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(
            agents.join("ask-judge.conf"),
            "# the judge\nPROMPT=\"$HOME/.config/agent-ask/policy.md\"\n",
        )
        .unwrap();
        let want = policy.to_str().unwrap();
        let none = |_: &str| -> Option<String> { None };
        assert_eq!(conf_from("PROMPT", "dflt", &none, &home), want);
        let dir = agents.to_string_lossy().into_owned();
        let named = move |k: &str| (k == "AGENTCTL_CONF_DIR").then(|| dir.clone());
        assert_eq!(
            conf_from("PROMPT", "dflt", &named, Path::new("/nowhere")),
            "/nowhere/.config/agent-ask/policy.md"
        );
        assert_eq!(
            conf_from("PROMPT", "dflt", &none, Path::new("/nowhere")),
            "dflt"
        );
        let asks = home.join("asks");
        let (l, _) = work_level(want, &asks, "{}", "a.sh").expect("the policy reads");
        assert_eq!(l, "repo");
    }

    /// The shipped policy, its verdict schema and the lists above name the same criteria and types, and
    /// every rule id is a hard stop, so no DELAY_RULES row can name one.
    #[test]
    fn the_policy_the_schema_and_the_lists_agree() {
        let conf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.config/agent-ask");
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        let policy = conf.join("policy.md");
        let ids = rules(&policy);
        assert!(!ids.is_empty(), "the policy defines no rule");
        let schema = std::fs::read_to_string(conf.join("verdict.schema.json")).unwrap();
        let schema = json::parse(&schema).unwrap();
        let props = schema.at("properties");
        let criteria: Vec<String> = props
            .dig(&["decisions", "items", "properties"])
            .entries()
            .iter()
            .map(|(k, _)| k.clone())
            .filter(|k| !["decision", "impact"].contains(&k.as_str()))
            .collect();
        let criteria = sorted(criteria);
        let no_gate = ids.iter().filter(|r| *r != "gate").cloned().collect();
        assert_eq!(sorted(no_gate), criteria);
        let listed = format!("{HUMAN_CRITERIA} {NEEDED_CRITERIA} grounded");
        assert_eq!(sorted(list_words(&listed)), criteria);

        // the type bullets of `## Types`, `- `name`: ...`
        let types = |text: &str| -> Vec<String> {
            let named = |l: &str| Some(l.strip_prefix("- `")?.split_once("`: ")?.0.to_string());
            let lines = text.lines().skip_while(|l| *l != "## Types").skip(1);
            let section = lines.take_while(|l| !l.starts_with("## "));
            sorted(section.filter_map(named).collect())
        };
        let text = std::fs::read_to_string(&policy).unwrap();
        let known = props.dig(&["type", "enum"]).items();
        let known = known.iter().filter_map(Value::as_str);
        let known: Vec<String> = known.map(str::to_string).collect();
        let known = sorted(known);
        assert!(known.len() >= 13);
        assert_eq!(types(&text), known);
        // NEGATIVE CONTROL: a type dropped from the policy no longer matches the schema
        assert_ne!(types(&text.replace("- `ship_deploy`: ", "- ")), known);

        let stops = list_words(&hard_stops());
        for id in ids.iter().chain(&list_words(HARD_STOP_TYPES)) {
            assert!(stops.contains(id), "{id} is no hard stop");
        }
        for t in list_words(HARD_STOP_TYPES) {
            let rule = t == "gate" || t == "grounded";
            assert!(rule || known.contains(&t), "{t} is no type");
        }
    }

    #[test]
    fn rules_and_floors_read_the_policy() {
        let d = tmp("policy");
        let p = d.join("policy.md");
        std::fs::write(&p, POLICY).unwrap();
        let ps = p.to_str().unwrap();
        assert_eq!(rules(&p), ["gate", "fleet-scope"]);
        assert_eq!(
            floor(ps, "Judge authority"),
            ["capabilities.rs", "Policy.md"]
        );
        assert_eq!(floor(ps, "Fleet floor"), ["fleet-dispatch"]);
        assert!(floor("", "Fleet floor").is_empty());
        assert!(floor(d.join("gone").to_str().unwrap(), "Fleet floor").is_empty());
        assert_eq!(
            floor_hit(
                ps,
                "edit POLICY.MD now",
                &["Fleet floor", "Judge authority"]
            )
            .as_deref(),
            Some("Policy.md")
        );
        assert_eq!(floor_hit(ps, "nothing", &["Judge authority"]), None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_work_level_is_critical_fleet_or_repo() {
        let d = tmp("level");
        let p = d.join("policy.md");
        std::fs::write(&p, POLICY).unwrap();
        let ps = p.to_str().unwrap();
        let asks = d.join("asks");
        std::fs::create_dir_all(asks.join("demo")).unwrap();
        std::fs::write(
            asks.join("demo/abc.md"),
            "id: abc\njudge_human_only: true\njudge_human_only_evidence: it ships\n",
        )
        .unwrap();
        let lv = |item: &str, paths: &str| work_level(ps, &asks, item, paths);
        let (l, e) = lv("{}", "a\nagent-core/src/capabilities.rs\n").unwrap();
        assert_eq!(l, "critical");
        assert!(e.contains("touches agent-core/src/capabilities.rs, a Judge authority name in"));
        let (l, e) = lv(r#"{"tags":"x ask:abc=b"}"#, "a.sh").unwrap();
        assert_eq!(
            (l.as_str(), e.as_str()),
            (
                "critical",
                "it carries out ask abc, which the judge flagged human-only: it ships"
            )
        );
        let (l, _) = lv(r#"{"from":"ask:zzz"}"#, "src/fleet-dispatch/x").unwrap();
        assert_eq!(l, "fleet");
        let (l, e) = lv("not json", "a.sh").unwrap();
        assert_eq!(
            (l.as_str(), e.as_str()),
            ("repo", "no floor name in the diff")
        );
        assert!(work_level(d.join("gone").to_str().unwrap(), &asks, "{}", "a").is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    fn decision(level: &str, external: bool, reversible: bool) -> String {
        let crit: Vec<String> = [
            "knowledge",
            "taste",
            "unclear-ask",
            "against-precedent",
            "fleet-scope",
            "ci-capacity",
            "takes-away",
            "grounded",
        ]
        .iter()
        .map(|c| {
            format!(
                "\"{c}\":{{\"met\":{},\"evidence\":\"{c} ev\"}}",
                *c == "grounded"
            )
        })
        .collect();
        format!(
            "{{{},\"external\":{{\"met\":{external},\"evidence\":\"ext ev\"}},\"reversible\":{{\"met\":{reversible},\"evidence\":\"rev ev\"}},\"impact\":{{\"level\":\"{level}\",\"evidence\":\"{level} ev\"}}}}",
            crit.join(",")
        )
    }

    #[test]
    fn a_reply_derives_its_rule_level_and_human_only_flag() {
        let ok = format!(
            "{{\"type\":\"session_status\",\"decisions\":[{},{}],\"reason\":\"r\"}}",
            decision("repo", false, true),
            decision("self", false, true)
        );
        let v = derive(&ok).unwrap();
        assert_eq!(
            v.to_json(),
            r#"{"rule":"session_status","answerable":true,"past_said":"","type":"session_status","met":"reversible grounded","evidence":"grounded ev","level":"repo","level_evidence":"repo ev","human_only":false,"human_only_evidence":"","reason":"r","answer":"","settled_by":""}"#
        );
        let ext = format!(
            "{{\"type\":\"t\",\"decisions\":[{},{}]}}",
            decision("self", false, true),
            decision("fleet", true, false)
        );
        let v = derive(&ext).unwrap();
        assert_eq!(v.at("rule").text(), "external");
        assert_eq!(v.at("answerable"), &Value::Bool(false));
        assert_eq!(v.at("evidence").text(), "ext ev");
        assert_eq!(v.at("level").text(), "fleet");
        assert_eq!(v.at("human_only_evidence").text(), "ext ev");
        // a loss to other work is human-only too, though a revert would undo it (p11Rae)
        let cut = ok.replacen(
            "\"takes-away\":{\"met\":false",
            "\"takes-away\":{\"met\":true",
            1,
        );
        let v = derive(&cut).unwrap();
        assert_eq!(v.at("rule").text(), "takes-away");
        assert_eq!(v.at("answerable"), &Value::Bool(false));
        assert_eq!(v.at("human_only"), &Value::Bool(true));
        assert_eq!(v.at("human_only_evidence").text(), "takes-away ev");
        assert!(derive("{\"type\":\"t\",\"decisions\":[]}").is_none());
        assert!(derive("not json").is_none());
        let missing = ok.replace("\"taste\":{\"met\":false", "\"taste\":{\"met\":null");
        assert!(derive(&missing).is_none());
    }

    // ar-10173 (fleet-scope), ar-11485 (ci-capacity), p11Rae (takes-away)
    #[test]
    fn every_human_criterion_and_an_irreversible_act_names_the_rule_however_safe_the_type() {
        let one = |d: &str| format!("{{\"type\":\"ship_deploy\",\"decisions\":[{d}]}}");
        let clear = decision("self", false, true);
        for c in ["fleet-scope", "ci-capacity", "takes-away"] {
            assert!(list_words(HUMAN_CRITERIA).iter().any(|w| w == c), "{c}");
        }
        for c in list_words(HUMAN_CRITERIA) {
            let set = clear.replacen(
                &format!("\"{c}\":{{\"met\":false"),
                &format!("\"{c}\":{{\"met\":true"),
                1,
            );
            assert_ne!(set, clear, "{c}");
            let v = derive(&one(&set)).unwrap();
            assert_eq!(v.at("rule").text(), c);
            assert_eq!(v.at("answerable"), &Value::Bool(false), "{c}");
            if c == "external" {
                assert_eq!(v.at("human_only"), &Value::Bool(true));
            }
        }
        let irreversible = decision("self", false, false);
        let bundle = format!("{clear},{irreversible}");
        for d in [&irreversible, &bundle] {
            let v = derive(&one(d)).unwrap();
            assert_eq!(v.at("rule").text(), "reversible");
            assert_eq!(v.at("answerable"), &Value::Bool(false));
            assert_eq!(v.at("human_only"), &Value::Bool(true));
        }
        // grounded is noted, never a stop
        let ungrounded = clear.replacen(
            "\"grounded\":{\"met\":true",
            "\"grounded\":{\"met\":false",
            1,
        );
        let v = derive(&one(&ungrounded)).unwrap();
        assert_eq!(v.at("rule").text(), "ship_deploy");
        assert_eq!(v.at("answerable"), &Value::Bool(true));
        assert_eq!(v.at("met").text(), "reversible");
        // no type, no impact, or a level the judge may not give: no verdict
        assert!(derive(&one(&clear).replace("\"type\":\"ship_deploy\",", "")).is_none());
        assert!(derive(&one(&clear.replace("\"impact\"", "\"other\""))).is_none());
        assert!(derive(&one(&decision("critical", false, true))).is_none());
    }

    #[test]
    fn only_a_past_decision_alone_on_an_undoable_act_is_past_only() {
        let one = |d: &str| format!("{{\"type\":\"ship_deploy\",\"decisions\":[{d}]}}");
        let (clear, irreversible) = (
            decision("self", false, true),
            decision("self", false, false),
        );
        let met = |d: &str, c: &str| {
            d.replacen(
                &format!("\"{c}\":{{\"met\":false"),
                &format!("\"{c}\":{{\"met\":true"),
                1,
            )
        };
        let said = |d: &str| derive(&one(d)).unwrap().at("past_said").text();
        let past_only = |d: &str| !said(d).is_empty();
        let past = met(&clear, PAST_RULING);
        let (quote, second) = (
            "against-precedent ev",
            past.replace("against-precedent ev", "P4"),
        );
        assert_eq!(
            said(&format!("{past},{clear},{second}")),
            format!("{quote}; P4")
        );
        // one quote missing leaves the whole ask the human's
        assert!(!past_only(&format!("{past},{}", past.replace(quote, ""))));
        assert!(past_only(&past) && !past_only(&clear));
        assert!(!past_only(&met(&irreversible, PAST_RULING)));
        for c in list_words(HUMAN_CRITERIA) {
            if c != PAST_RULING {
                assert!(!past_only(&met(&past, &c)), "{c}");
                assert!(!past_only(&format!("{past},{}", met(&clear, &c))), "{c}");
            }
        }
    }

    #[test]
    fn ask_docs_keep_a_keys_first_line_and_verdicts_need_a_call() {
        let d = tmp("docs");
        std::fs::create_dir_all(d.join("p")).unwrap();
        std::fs::write(d.join("p/b.md"), "id: b\nproject: p\njudge: answer:x\njudge_call: c1\njudge_call: c2\njudged_at: 2026-12-07T13:00:05-0800\nBad: no\n").unwrap();
        std::fs::write(d.join("p/a.md"), "nothing here\n").unwrap();
        std::fs::write(d.join("top.md"), "id: top\n").unwrap();
        let docs = ask_docs(&d);
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0], Value::Null);
        assert_eq!(docs[1].at("judge_call").text(), "c1");
        let vf = d.join("verdicts.jsonl");
        std::fs::write(&vf, "{\"project\":\"q\",\"owner\":\"agent\",\"key\":\"k\",\"verdict\":\"go\",\"tier\":2,\"judge_call\":\"c3\",\"at\":\"2026-12-07T21:00:06Z\"}\n{\"judge_call\":\"\"}\n").unwrap();
        // one that does not read is an Err, never the asks' verdicts alone
        std::fs::create_dir(d.join("torn.jsonl")).unwrap();
        assert!(verdicts(&d, &d.join("torn.jsonl")).is_err());
        let vs = verdicts(&d, &vf).unwrap();
        assert_eq!(vs.len(), 2);
        assert_eq!(
            vs[0].to_json(),
            r#"{"agent":"ask-judge","subject":"b","project":"p","value":"answer","rule":"","reason":"","level":"","judge_call":"c1","at":"2026-12-07T13:00:05-0800"}"#
        );
        assert!(vs[1].at("subject").text() == "q/agent/k" && vs[1].at("level").text() == "tier 2");
        let calls = "{torn\n{\"id\":\"c1\",\"session_id\":\"s1\"}\n{\"id\":\"c3\"}\n";
        let ev = langfuse_events(calls, 0, 0, &vs);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(
            (ev[0].0, ev[0].1.to_json().as_str()),
            (
                1796677205,
                r#"{"id":"jv:c1:b:1796677205","type":"score-create","timestamp":"2026-12-07T21:00:05Z","body":{"id":"jv:c1:b","sessionId":"s1","name":"ask-judge","value":"answer","dataType":"CATEGORICAL","comment":": ","metadata":{"subject":"b","project":"p","rule":"","judge_call":"c1"}}}"#
            )
        );
        assert!(langfuse_events(calls, 0, i64::MAX, &vs).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
