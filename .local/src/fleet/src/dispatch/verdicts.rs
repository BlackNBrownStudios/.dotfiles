//! The judge's inputs and outputs: the conf's schema held to the rows asked about, the names a
//! verdict's `capability` may take, the prompt's block of human-only acts, the verdict lines a reply
//! yields, the rows it left out, and the error line of a row it gave no verdict. Called from
//! verdicts.sh's `judge` and `judge_ask`.
//!
//! The fix tries a row has left (settle.sh's cmd_row_tries, the `row-tries` verb, plan P127).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! judge-schema --schema FILE --n N --rules JSON --caps JSON   the schema held to the call's rows (verdicts.sh)
//! judge-missing --got FILE < rows        each row (JSON lines) no verdict line of FILE names (verdicts.sh)
//! capability-names [CLASS...] < keys     the JSON array a verdict's `capability` is one of (verdicts.sh)
//! judge-acts --doc FILE                  the prompt's block of the human-only acts capabilities doc FILE lists, or nothing (verdicts.sh)
//! judge-rows --rows FILE --call ID --rules JSON --caps JSON --policy SIG < reply
//!                                        the verdict lines the judge's reply yields for the rows of FILE (verdicts.sh)
//! verdict-errors --reason R --call ID --policy SIG < rows   an error verdict line for each row (verdicts.sh)
//! auth-words-only --skip ERE --authpr ERE < text   exit 0 when the text names a tier-3 skip word and each it names is an auth word, else 1 (verdicts.sh)

use super::op::{self, json_of, lines, text_out, Ops};
use crate::call::{emit, need, Call};
use crate::clock;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::path::Path;

/// jq's `a + b` where `b` is an object: null is `b`, an object takes each key of `b`.
fn plus(a: Value, b: Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Null, b) => Ok(b),
        (Value::Obj(kv), Value::Obj(extra)) => {
            let mut a = Value::Obj(kv);
            for (k, v) in extra {
                a.put(&k, v);
            }
            Ok(a)
        }
        (a, _) => Err(format!("{} cannot be added to an object", a.to_json())),
    }
}

/// `path |= (. + extra)`: a missing step of the path is made, a step that is no object is an error.
fn extend(v: &mut Value, path: &[&str], extra: Value) -> Result<(), String> {
    let Some((key, rest)) = path.split_first() else {
        let old = std::mem::replace(v, Value::Null);
        *v = plus(old, extra)?;
        return Ok(());
    };
    match v {
        Value::Null => *v = Value::Obj(vec![]),
        Value::Obj(_) => {}
        other => return Err(format!("cannot index {} with {key:?}", other.to_json())),
    }
    if let Value::Obj(kv) = v {
        if !kv.iter().any(|(k, _)| k == key) {
            kv.push((key.to_string(), Value::Null));
        }
        let slot = kv.iter_mut().rev().find(|(k, _)| k == key).map(|(_, x)| x);
        return extend(slot.ok_or("no slot")?, rest, extra);
    }
    Ok(())
}

/// `.a.b.c` read where it may be missing: null for a null step, an error for a step that is no object.
fn dig<'a>(v: &'a Value, path: &[&str]) -> Result<&'a Value, String> {
    let mut cur = v;
    for key in path {
        match cur {
            Value::Null => return Ok(&Value::Null),
            Value::Obj(_) => cur = cur.at(key),
            other => return Err(format!("cannot index {} with {key:?}", other.to_json())),
        }
    }
    Ok(cur)
}

/// The schema `schema` held to `n` verdicts, each `rule` one of `rules` and each `capability` one of
/// `caps`.
pub fn schema(schema: &str, n: Value, rules: &Value, caps: Value) -> Result<String, String> {
    let mut v = json::parse(schema).ok_or("the schema is not one JSON value")?;
    let size = Value::obj(vec![("minItems", n.clone()), ("maxItems", n)]);
    extend(&mut v, &["properties", "verdicts"], size)?;
    if rules.len() > 0.0 {
        let e = Value::obj(vec![("enum", rules.clone())]);
        extend(
            &mut v,
            &["properties", "verdicts", "items", "properties", "rule"],
            e,
        )?;
    }
    let cap = [
        "properties",
        "verdicts",
        "items",
        "properties",
        "capability",
    ];
    if dig(&v, &cap)?.truthy() {
        extend(&mut v, &cap, Value::obj(vec![("enum", caps)]))?;
    }
    Ok(v.to_pretty())
}

/// The JSON array a verdict's `capability` is one of: empty, then each distinct name of `keys`
/// (lines) and `classes`, in byte order.
pub fn capability_names(keys: &str, classes: &[String]) -> String {
    let mut names: Vec<&str> = keys
        .split('\n')
        .chain(classes.iter().map(String::as_str))
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_unstable();
    names.dedup();
    let all = std::iter::once("")
        .chain(names)
        .map(|n| Value::Str(n.to_string()))
        .collect();
    Value::Arr(all).to_json()
}

/// What names a row: `[.project, .owner, .key] | tostring`.
fn key(row: &Value) -> String {
    Value::Arr(vec![
        row.at("project").clone(),
        row.at("owner").clone(),
        row.at("key").clone(),
    ])
    .to_json()
}

/// Each of `rows` (a JSON stream) that no line of `got` (a JSON stream of verdicts) names, as compact lines.
pub fn missing(rows: &str, got: &str) -> Vec<String> {
    let seen: Vec<String> = json::values(got).iter().map(key).collect();
    json::values(rows)
        .iter()
        .filter(|r| !seen.contains(&key(r)))
        .map(Value::to_json)
        .collect()
}

/// A row: its project, lane and key, and the item whose own end a try leaves out ("" for none).
pub struct Row<'a> {
    pub project: &'a str,
    pub owner: &'a str,
    pub key: &'a str,
    pub item: &'a str,
}

/// `tries` less the row's failed verdicts since its last cleared one, never below 0; 0 when one of
/// those holds it. A failure the item's own end wrote is not a try. A line that is not a JSON object
/// is skipped.
pub fn row_tries(verdicts: &str, row: &Row, tries: i64) -> i64 {
    let is = |v: &Value, k: &str, want: &str| v.at(k).as_str() == Some(want);
    let mine: Vec<Value> = verdicts
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .filter(|v| {
            is(v, "project", row.project) && is(v, "owner", row.owner) && is(v, "key", row.key)
        })
        .filter(|v| is(v, "verdict", "failed") || is(v, "verdict", "cleared"))
        .collect();
    let after = mine
        .iter()
        .rposition(|v| is(v, "verdict", "cleared"))
        .map_or(0, |c| c + 1);
    let own_end = format!("queue item {} ended", row.item);
    let failed: Vec<&Value> = mine[after..]
        .iter()
        .filter(|v| is(v, "verdict", "failed"))
        .filter(|v| {
            row.item.is_empty() || !v.at("reason").as_str().unwrap_or("").starts_with(&own_end)
        })
        .collect();
    if failed
        .iter()
        .any(|v| matches!(v.at("hold"), Value::Bool(true)))
    {
        return 0;
    }
    (tries - failed.len() as i64).max(0)
}

/// What each line a judge call writes carries besides its row: when, under which policy, by which call.
pub struct Stamp<'a> {
    pub at: String,
    pub policy: &'a str,
    pub call: &'a str,
}

/// jq's `.[]` where an error is nothing: an array's items, an object's values.
fn elems(v: &Value) -> Vec<&Value> {
    match v {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, x)| x).collect(),
        _ => vec![],
    }
}

/// The error line of `row`: `{project, owner, key, verdict: "error", reason, at, policy, line, judge_call}`.
fn error(row: &Value, reason: &str, line: Value, s: &Stamp) -> String {
    let f = |k: &'static str| (k, row.at(k).clone());
    Value::obj(vec![
        f("project"),
        f("owner"),
        f("key"),
        ("verdict", Value::Str("error".into())),
        ("reason", Value::Str(reason.into())),
        ("at", Value::Str(s.at.clone())),
        ("policy", Value::Str(s.policy.into())),
        ("line", line),
        ("judge_call", Value::Str(s.call.into())),
    ])
    .to_json()
}

/// The error line of each of `rows` (a JSON stream) for `reason`. A row that is no object ends the
/// lines, as jq stopped on it.
pub fn errors(rows: &str, reason: &str, s: &Stamp) -> Vec<String> {
    json::values(rows)
        .iter()
        .map_while(|r| {
            matches!(r, Value::Obj(_)).then(|| error(r, reason, r.at("line").clone(), s))
        })
        .collect()
}

/// The verdict lines of a judge `reply` (a JSON stream of `{verdicts: [...]}`) for the candidate
/// `rows` (a JSON stream). A verdict is kept when its project, owner and key are strings naming a
/// candidate and its verdict is dispatch or skip; it takes the candidate's line and dsig, and keeps
/// a capability only when `caps` names it. One whose rule `rules` does not name is an error line.
/// A reply value that is no object, or rows that are not all objects, end the lines as jq did.
pub fn judged(reply: &str, rows: &str, rules: &Value, caps: &Value, s: &Stamp) -> Vec<String> {
    let mut cands = Vec::new();
    for r in json::stream(rows) {
        match r {
            Ok((r @ (Value::Obj(_) | Value::Null), _)) => cands.push(r),
            _ => return vec![],
        }
    }
    let cand = |k: &str| cands.iter().find(|c| key(c) == k);
    let (rules, caps) = (elems(rules), elems(caps));
    let mut out = Vec::new();
    for v in json::values(reply) {
        match v {
            Value::Null => continue,
            Value::Obj(_) => {}
            _ => break,
        }
        for x in elems(v.at("verdicts")) {
            let named = ["project", "owner", "key"]
                .iter()
                .all(|k| matches!(x.at(k), Value::Str(_)));
            let ruled = matches!(x.at("verdict").as_str(), Some("dispatch" | "skip"));
            if !(named && ruled) {
                continue;
            }
            if let Some(c) = cand(&key(x)) {
                out.push(verdict_line(x, c, &rules, &caps, s));
            }
        }
    }
    out
}

/// One kept verdict `x` on candidate `c`: its fields with the candidate's line and dsig, a
/// capability `caps` does not name recorded empty, or an error line when `rules` lacks its rule.
fn verdict_line(x: &Value, c: &Value, rules: &[&Value], caps: &[&Value], s: &Stamp) -> String {
    let empty = Value::Str(String::new());
    if !rules.contains(&x.at("rule")) {
        let why = format!(
            "rule {} is not in the policy",
            x.or("rule", &empty).to_json()
        );
        return error(x, &why, c.at("line").clone(), s);
    }
    let cap = Some(x.or("capability", &empty))
        .filter(|v| caps.contains(v))
        .unwrap_or(&empty);
    let f = |k: &'static str| (k, x.at(k).clone());
    Value::obj(vec![
        f("project"),
        f("owner"),
        f("key"),
        f("tier"),
        f("size"),
        f("area"),
        f("clear"),
        f("agent_only"),
        ("capability", cap.clone()),
        f("verdict"),
        f("rule"),
        f("reason"),
        ("at", Value::Str(s.at.clone())),
        ("policy", Value::Str(s.policy.into())),
        ("line", c.at("line").clone()),
        ("dsig", c.at("dsig").clone()),
        ("judge_call", Value::Str(s.call.into())),
    ])
    .to_json()
}

/// The prompt's block of human-only acts, `- key: act` each, or nothing when there are none.
pub fn acts_block(acts: &[(String, String)]) -> String {
    if acts.is_empty() {
        return String::new();
    }
    let list: Vec<String> = acts.iter().map(|(k, a)| format!("- {k}: {a}")).collect();
    format!(
        "\n\n## Human-only acts (capabilities.md)\n\n{}",
        list.join("\n")
    )
}

pub(crate) const OPS: &Ops = &[
    (
        "judge-schema",
        &["--schema", "--n", "--rules", "--caps"],
        0,
        judge_schema,
    ),
    ("judge-missing", &["--got"], 0, |c| {
        let got = c.read_file("verdicts", need(c, "--got")?)?;
        lines(missing(&c.stdin_text()?, &got))
    }),
    ("capability-names", &[], usize::MAX, |c| {
        emit(capability_names(&c.stdin_text()?, &c.words));
        Ok(0)
    }),
    ("judge-acts", &["--doc"], 0, |c| {
        let acts = agent_core::capabilities::acts(Path::new(need(c, "--doc")?));
        Ok(text_out(&acts_block(&acts)))
    }),
    (
        "judge-rows",
        &["--rows", "--call", "--rules", "--caps", "--policy"],
        0,
        judge_rows,
    ),
    (
        "verdict-errors",
        &["--reason", "--call", "--policy"],
        0,
        |c| lines(errors(&c.stdin_text()?, need(c, "--reason")?, &stamp(c)?)),
    ),
    ("auth-words-only", &["--skip", "--authpr"], 0, |c| {
        let (skip, authpr) = (need(c, "--skip")?, need(c, "--authpr")?);
        Ok(op::verdict(auth_words_only(&c.stdin_text()?, skip, authpr)))
    }),
];

/// auth_words_only: the text names a DISPATCH_T3_SKIP_WORDS word (`skip`, matched without case as
/// `grep -oiE` does, line by line) and every one it names is a DISPATCH_T3_AUTHPR word: login or
/// access-control work with no secret, key, prod, money or release word beside it. Either list
/// empty is no.
pub fn auth_words_only(text: &str, skip: &str, authpr: &str) -> bool {
    if skip.is_empty() || authpr.is_empty() {
        return false;
    }
    let (skip, auth) = (Ere::icase(skip), Ere::icase(authpr));
    let words: Vec<String> = text.lines().flat_map(|l| skip.each(l)).collect();
    !words.is_empty() && words.iter().all(|w| auth.is_match(w))
}

/// The stamp of a judge call's lines: now, and the call's `--policy` and `--call`.
fn stamp(c: &Call) -> Result<Stamp<'_>, String> {
    Ok(Stamp {
        at: clock::local_is(clock::now()),
        policy: need(c, "--policy")?,
        call: need(c, "--call")?,
    })
}

fn judge_rows(c: &Call) -> Result<i32, String> {
    let rows = c.read_file("rows", need(c, "--rows")?)?;
    lines(judged(
        &c.stdin_text()?,
        &rows,
        &json_of(c, "--rules")?,
        &json_of(c, "--caps")?,
        &stamp(c)?,
    ))
}

fn judge_schema(c: &Call) -> Result<i32, String> {
    let schema_text = c.read_file("schema", need(c, "--schema")?)?;
    emit(schema(
        &schema_text,
        json_of(c, "--n")?,
        &json_of(c, "--rules")?,
        json_of(c, "--caps")?,
    )?);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    const SCHEMA: &str = r#"{"type":"object","properties":{"verdicts":{"type":"array","items":{"type":"object","properties":{"rule":{"type":"string"},"capability":{"type":"string"}}}}}}"#;

    #[test]
    fn the_schema_is_held_to_n_verdicts_and_the_names_of_the_rules_and_capabilities() {
        let got = j(&schema(SCHEMA, j("3"), &j(r#"["a","b (c)"]"#), j(r#"["","pay"]"#)).unwrap());
        let v = got.at("properties").at("verdicts");
        assert_eq!(v.at("minItems").to_json(), "3");
        assert_eq!(v.at("maxItems").to_json(), "3");
        let p = v.at("items").at("properties");
        assert_eq!(
            p.at("rule").to_json(),
            r#"{"type":"string","enum":["a","b (c)"]}"#
        );
        assert_eq!(p.at("capability").at("enum").to_json(), r#"["","pay"]"#);
        // keys keep the place they had; the new ones go last
        assert!(v.to_json().find("\"type\"") < v.to_json().find("minItems"));
    }

    #[test]
    fn no_rules_and_no_capability_property_leave_those_parts_alone() {
        let bare = r#"{"properties":{"verdicts":{"items":{"properties":{"rule":{}}}}}}"#;
        let got = j(&schema(bare, j("1"), &j("[]"), j(r#"[""]"#)).unwrap());
        let p = got
            .at("properties")
            .at("verdicts")
            .at("items")
            .at("properties");
        assert_eq!(p.to_json(), r#"{"rule":{}}"#);
        // NEGATIVE CONTROL: a schema with no verdicts at all still gets its size, as jq's += makes the path
        let none = j(&schema("{}", j("2"), &j("[]"), j("[]")).unwrap());
        assert_eq!(
            none.at("properties").at("verdicts").to_json(),
            r#"{"minItems":2,"maxItems":2}"#
        );
        // a step that is no object is refused
        assert!(schema(r#"{"properties":3}"#, j("1"), &j("[]"), j("[]")).is_err());
        assert!(schema("not json", j("1"), &j("[]"), j("[]")).is_err());
    }

    #[test]
    fn capability_names_are_empty_first_then_each_distinct_name_in_byte_order() {
        let classes = [
            "taste".to_string(),
            "pay".to_string(),
            "external".to_string(),
        ];
        assert_eq!(
            capability_names("physical\nexternal\n\nknowledge\n", &classes),
            r#"["","external","knowledge","pay","physical","taste"]"#
        );
        assert_eq!(capability_names("", &[]), r#"[""]"#);
    }

    #[test]
    fn missing_is_each_row_no_verdict_names() {
        let rows = "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"1\",\"line\":1}\n{\"project\":\"p\",\"owner\":\"o\",\"key\":\"2\"}\n";
        let got = "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"1\",\"verdict\":\"skip\"}\n";
        assert_eq!(
            missing(rows, got),
            vec![r#"{"project":"p","owner":"o","key":"2"}"#]
        );
        assert!(missing(
            rows,
            &format!(
                "{got}{}",
                "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"2\"}"
            )
        )
        .is_empty());
        // NEGATIVE CONTROL: with no verdicts every row is missing
        assert_eq!(missing(rows, "\n").len(), 2);
    }

    const ROW: Row = Row {
        project: "p",
        owner: "agent",
        key: "k1",
        item: "",
    };

    fn line(verdict: &str, extra: &str) -> String {
        format!("{{\"project\":\"p\",\"owner\":\"agent\",\"key\":\"k1\",\"verdict\":\"{verdict}\"{extra}}}\n")
    }

    #[test]
    fn tries_count_failures_since_the_last_clear() {
        let log = line("failed", "")
            + &line("cleared", "")
            + &line("failed", "")
            + "torn{\n"
            + &line("picked", "");
        assert_eq!(row_tries(&log, &ROW, 3), 2);
        let other = log.replace("\"k1\"", "\"k2\"");
        // NEGATIVE CONTROL: another row's verdicts spend none of this one's tries
        assert_eq!(row_tries(&other, &ROW, 3), 3);
        assert_eq!(row_tries(&(line("failed", "").repeat(5)), &ROW, 3), 0);
    }

    #[test]
    fn a_hold_spends_every_try_and_the_items_own_end_is_not_a_try() {
        assert_eq!(row_tries(&line("failed", ",\"hold\":true"), &ROW, 3), 0);
        let end = line("failed", ",\"reason\":\"queue item ar-1 ended failed\"");
        let it = Row {
            item: "ar-1",
            ..ROW
        };
        assert_eq!(row_tries(&end, &it, 3), 3);
        // NEGATIVE CONTROL: with no item named, that failure is a try
        assert_eq!(row_tries(&end, &ROW, 3), 2);
    }

    fn s() -> Stamp<'static> {
        Stamp {
            at: "2026-12-19T10:00:00-08:00".into(),
            policy: "sig",
            call: "c1",
        }
    }

    #[test]
    fn errors_name_each_row_with_its_line_and_the_stamp() {
        let rows = "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"a\",\"line\":\"L\",\"tier\":1}\n";
        assert_eq!(
            errors(rows, "the reply had no verdicts", &s()),
            vec![
                r#"{"project":"p","owner":"o","key":"a","verdict":"error","reason":"the reply had no verdicts","at":"2026-12-19T10:00:00-08:00","policy":"sig","line":"L","judge_call":"c1"}"#
            ]
        );
        // NEGATIVE CONTROL: no rows is no lines, and a row that is no object ends them
        assert!(errors("\n", "x", &s()).is_empty());
        assert_eq!(
            errors("{\"key\":\"a\"} 3 {\"key\":\"b\"}", "x", &s()).len(),
            1
        );
    }

    fn cand(k: &str) -> String {
        format!("{{\"project\":\"g\",\"owner\":\"h\",\"key\":\"{k}\",\"line\":\"L{k}\",\"dsig\":\"d{k}\"}}\n")
    }

    fn verdict(k: &str, extra: &str) -> String {
        format!("{{\"project\":\"g\",\"owner\":\"h\",\"key\":\"{k}\",\"verdict\":\"dispatch\",\"rule\":\"fits\"{extra}}}")
    }

    #[test]
    fn a_reply_yields_one_line_per_kept_verdict_with_its_rows_line_and_dsig() {
        let rows = format!("{}{}", cand("a"), cand("b"));
        let reply = format!(
            "{{\"verdicts\":[{},{}]}}",
            verdict("a", r#","tier":1,"capability":"pay","reason":"small""#),
            verdict("b", r#","capability":"nope""#)
        );
        let got = judged(&reply, &rows, &j(r#"["fits"]"#), &j(r#"["","pay"]"#), &s());
        assert_eq!(
            got,
            vec![
                r#"{"project":"g","owner":"h","key":"a","tier":1,"size":null,"area":null,"clear":null,"agent_only":null,"capability":"pay","verdict":"dispatch","rule":"fits","reason":"small","at":"2026-12-19T10:00:00-08:00","policy":"sig","line":"La","dsig":"da","judge_call":"c1"}"#,
                r#"{"project":"g","owner":"h","key":"b","tier":null,"size":null,"area":null,"clear":null,"agent_only":null,"capability":"","verdict":"dispatch","rule":"fits","reason":null,"at":"2026-12-19T10:00:00-08:00","policy":"sig","line":"Lb","dsig":"db","judge_call":"c1"}"#,
            ]
        );
    }

    #[test]
    fn a_verdict_off_the_rows_or_malformed_is_dropped_and_an_unknown_rule_is_an_error() {
        let rows = cand("a");
        let rules = j(r#"["fits"]"#);
        let caps = j(r#"[""]"#);
        let one = |v: &str| {
            judged(
                &format!("{{\"verdicts\":[{v}]}}"),
                &rows,
                &rules,
                &caps,
                &s(),
            )
        };
        assert!(one(&verdict("zz", "")).is_empty());
        assert!(
            one(r#"{"project":"g","owner":"h","key":"a","verdict":"maybe","rule":"fits"}"#)
                .is_empty()
        );
        assert!(
            one(r#"{"project":"g","owner":1,"key":"a","verdict":"skip","rule":"fits"}"#).is_empty()
        );
        assert!(one("3").is_empty());
        let vibes = one(r#"{"project":"g","owner":"h","key":"a","verdict":"skip","rule":"vibes"}"#);
        assert_eq!(
            vibes,
            vec![
                r#"{"project":"g","owner":"h","key":"a","verdict":"error","reason":"rule \"vibes\" is not in the policy","at":"2026-12-19T10:00:00-08:00","policy":"sig","line":"La","judge_call":"c1"}"#
            ]
        );
        let none = one(r#"{"project":"g","owner":"h","key":"a","verdict":"skip"}"#);
        assert!(none[0].contains(r#""reason":"rule \"\" is not in the policy""#));
        // NEGATIVE CONTROL: the same verdict with a known rule is kept
        assert!(one(&verdict("a", "")).len() == 1);
    }

    #[test]
    fn the_reply_stream_ends_where_jq_stopped() {
        let rows = cand("a");
        let (rules, caps) = (j(r#"["fits"]"#), j(r#"[""]"#));
        let v = verdict("a", "");
        // verdicts as an object's values, a null value passed by, text after a value ends the stream
        let reply = format!("null {{\"verdicts\":{{\"x\":{v}}}}} junk {{\"verdicts\":[{v}]}}");
        assert_eq!(judged(&reply, &rows, &rules, &caps, &s()).len(), 1);
        // a value that is no object ends it, as jq's `.verdicts` errors there
        let reply = format!("[1] {{\"verdicts\":[{v}]}}");
        assert!(judged(&reply, &rows, &rules, &caps, &s()).is_empty());
        // the marker-wrapped reply of old yields nothing
        assert!(judged(
            &format!("DISPATCH-VERDICTS-START\n{v}\n"),
            &rows,
            &rules,
            &caps,
            &s()
        )
        .is_empty());
        // NEGATIVE CONTROL: rows that are not all JSON objects keep nothing, as jq -s failed on them
        let reply = format!("{{\"verdicts\":[{v}]}}");
        assert!(judged(&reply, &format!("{rows}oops\n"), &rules, &caps, &s()).is_empty());
        assert_eq!(judged(&reply, &rows, &rules, &caps, &s()).len(), 1);
    }

    #[test]
    fn the_acts_block_lists_each_act_or_is_nothing() {
        let acts = vec![("store-credential".to_string(), "make a key".to_string())];
        assert_eq!(
            acts_block(&acts),
            "\n\n## Human-only acts (capabilities.md)\n\n- store-credential: make a key"
        );
        // NEGATIVE CONTROL: no acts, no block
        assert_eq!(acts_block(&[]), "");
    }

    #[test]
    fn auth_words_only_passes_auth_words_alone() {
        let (skip, auth) = ("auth|login|secret|prod", "^(auth|login)$");
        assert!(auth_words_only("fix the Login page\nauth flow", skip, auth));
        // NEGATIVE CONTROL: a secret beside the auth word, no skip word, an empty list
        assert!(!auth_words_only("login with the SECRET", skip, auth));
        assert!(!auth_words_only("tidy the docs", skip, auth));
        assert!(!auth_words_only("login", "", auth));
        assert!(!auth_words_only("login", skip, ""));
    }
}
