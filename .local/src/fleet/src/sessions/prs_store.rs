//! A repo's PR-store list read as a pass needs it: the rows `prs_for` prints and the files the
//! PR reads take (prs.rs), plus the cells over a session's own PRs. Each read is the jq the
//! bash ran, so an item of a type jq would refuse fails the read as jq did.

use fleet_base::json::{self, Value};

/// Every JSON value in `text`, or why one is not JSON.
pub(super) fn values(text: &str) -> Result<Vec<Value>, String> {
    json::stream(text)
        .map(|r| {
            r.map(|(v, _)| v)
                .map_err(|at| format!("not JSON at byte {at}"))
        })
        .collect()
}

/// jq's `.[]`: an array's items or an object's values; anything else cannot be iterated.
pub fn each(v: &Value) -> Result<Vec<&Value>, String> {
    match v {
        Value::Arr(a) => Ok(a.iter().collect()),
        Value::Obj(kv) => Ok(kv.iter().map(|(_, v)| v).collect()),
        other => Err(format!("cannot iterate over {}", other.to_json())),
    }
}

/// jq's `.key` on an item: null of null, the value of an object, an error of anything else.
pub fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(key)),
        other => Err(format!("cannot index {} with {key}", other.to_json())),
    }
}

/// One `prs_for` row: `branch number state ci head red draft base`, tab-separated (draft: `true` for a
/// draft PR, else `false` or empty).
fn row(pr: &Value) -> Result<String, String> {
    let dash = Value::Str("-".into());
    field(pr, "branch")?;
    let cells = [
        pr.or("branch", &dash),
        pr.at("number"),
        pr.at("state"),
        pr.at("ci"),
        pr.or("head_sha", &dash),
        pr.at("red"),
        pr.at("draft"),
        pr.at("base"),
    ];
    let cells: Result<Vec<String>, String> = cells.iter().map(|c| json::tsv_cell(c)).collect();
    Ok(cells?.join("\t"))
}

/// The open PRs of one store value (its items were read by `row`, so each is an object or null).
fn open(v: &Value) -> Vec<&Value> {
    each(v)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.at("state").as_str() == Some("OPEN"))
        .collect()
}

/// The number of each open PR `keep` holds for.
fn numbers(
    vals: &[Value],
    keep: impl Fn(&Value) -> Result<bool, String>,
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for pr in vals.iter().flat_map(open) {
        if keep(pr)? {
            out.push(pr.at("number").text());
        }
    }
    Ok(out)
}

/// `number TAB base` of each MERGED PR the store names a base for: the branch its merge landed on.
fn merged_bases(vals: &[Value]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for v in vals {
        for pr in each(v)? {
            if pr.at("state").as_str() != Some("MERGED") {
                continue;
            }
            if let Some(base) = pr.at("base").as_str().filter(|b| !b.is_empty()) {
                out.push(format!("{}\t{base}", json::tsv_cell(pr.at("number"))?));
            }
        }
    }
    Ok(out)
}

/// `number \t workflow file`, a line per red workflow of each open PR (the store's `red_workflows`).
fn red_workflows(vals: &[Value]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for pr in vals.iter().flat_map(open) {
        for wf in pr.at("red_workflows").items() {
            let (n, wf) = (json::tsv_cell(pr.at("number"))?, json::tsv_cell(wf)?);
            out.push(format!("{n}\t{wf}"));
        }
    }
    Ok(out)
}

/// Write `<key>.<ext>` with `lines`; on an error, an empty file and `what` to name unreadable.
fn land(
    key: &str,
    ext: &str,
    lines: Result<Vec<String>, String>,
    what: &'static str,
) -> Option<&'static str> {
    let path = format!("{key}.{ext}");
    let text: String = lines.as_ref().map_or(String::new(), |l| {
        l.iter().map(|x| format!("{x}\n")).collect()
    });
    let wrote = std::fs::write(&path, text).is_ok();
    (lines.is_err() || !wrote).then_some(what)
}

/// The rows of a repo's PR list (`text`, the store's JSON), with its files written beside `key`:
/// mq, bases and redwf. Err when the list is not the store's (then nothing is written); Ok carries the rows and the
/// files it could not read, by the name `fills::store_fill` reports them.
pub fn fill(key: &str, text: &str) -> Result<(Vec<String>, Vec<&'static str>), String> {
    let vals = values(text)?;
    let mut rows = Vec::new();
    for v in &vals {
        for pr in each(v)? {
            rows.push(row(pr)?);
        }
    }
    let mut bad = Vec::new();
    let mq = numbers(&vals, |p| Ok(p.at("merge_queue") == &Value::Bool(true)));
    bad.extend(land(key, "mq", mq, "merge queue"));
    bad.extend(land(key, "bases", merged_bases(&vals), "bases"));
    bad.extend(land(key, "redwf", red_workflows(&vals), "red workflows"));
    Ok((rows, bad))
}

/// One line per JSON value in `text`, each `cell` of it, as `jq -r` prints them: the lines before
/// a value it cannot read, then that error.
fn per_value(
    text: &str,
    cell: impl Fn(&Value) -> Result<String, String>,
) -> (Vec<String>, Option<String>) {
    let mut out = Vec::new();
    for r in json::stream(text) {
        match r
            .map_err(|at| format!("not JSON at byte {at}"))
            .and_then(|(v, _)| cell(&v))
        {
            Ok(line) => out.push(line),
            Err(e) => return (out, Some(e)),
        }
    }
    (out, None)
}

fn merged(v: &Value) -> Result<Vec<&Value>, String> {
    let mut out = Vec::new();
    for pr in each(v)? {
        if field(pr, "state")?.as_str() == Some("MERGED") {
            out.push(pr);
        }
    }
    Ok(out)
}

/// `#7,#9` for the merged PRs of a `session_prs` list, `-` for none (work_blockers' 23rd argument).
pub fn merged_prs(text: &str) -> (Vec<String>, Option<String>) {
    per_value(text, |v| {
        let n: Vec<String> = merged(v)?
            .iter()
            .map(|p| format!("#{}", p.at("number").text()))
            .collect();
        Ok(if n.is_empty() {
            "-".into()
        } else {
            n.join(",")
        })
    })
}

/// `<merged>/<total>` of a `session_prs` list, with a `?` while any state is unknown, `-` for none.
pub fn prs_cell(text: &str) -> (Vec<String>, Option<String>) {
    per_value(text, |v| {
        if !matches!(v, Value::Bool(_)) && v.len() == 0.0 {
            return Ok("-".into());
        }
        let all = each(v)?;
        let mut unknown = false;
        for pr in &all {
            unknown |= matches!(field(pr, "state")?, Value::Null);
        }
        let q = if unknown { "?" } else { "" };
        Ok(format!("{}/{}{q}", merged(v)?.len(), all.len()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    fn read(s: &Scratch, ext: &str) -> String {
        std::fs::read_to_string(s.0.join(format!("k.{ext}"))).unwrap_or_else(|_| "absent".into())
    }

    #[test]
    fn a_list_fills_its_rows_and_every_file_beside_the_key() {
        let s = Scratch::new("prs-fill");
        let k = s.0.join("k").display().to_string();
        let list = r#"[
          {"branch":"c","number":30,"state":"OPEN","ci":"PASS","head_sha":"h30","red":"","draft":true,"base":"a"},
          {"branch":"a","number":9,"state":"OPEN","ci":null,"red":"j1","draft":false,"merge_queue":true,"red_workflows":["a.yml","b.yml"]},
          {"number":7,"state":"OPEN"},
          {"branch":"b","number":5,"state":"MERGED","base":"main","red_workflows":["c.yml"]}
        ]"#;
        let (rows, bad) = fill(&k, list).unwrap();
        assert_eq!(rows[0], "c\t30\tOPEN\tPASS\th30\t\ttrue\ta");
        assert_eq!(rows[1], "a\t9\tOPEN\t\t-\tj1\tfalse\t");
        assert_eq!(
            rows[2], "-\t7\tOPEN\t\t-\t\t\t",
            "a missing branch and head read -"
        );
        assert!(bad.is_empty());
        assert_eq!(read(&s, "mq"), "9\n");
        assert_eq!(read(&s, "bases"), "5\tmain\n", "merged PRs only");
        assert_eq!(read(&s, "redwf"), "9\ta.yml\n9\tb.yml\n", "open PRs only");
    }

    #[test]
    fn a_list_jq_refuses_fails_whole_and_a_file_it_refuses_is_named_and_empty() {
        let s = Scratch::new("prs-fill-bad");
        let k = s.0.join("k").display().to_string();
        assert!(fill(&k, "[1]").is_err(), "an item that is no object");
        assert!(fill(&k, "[{}] {").is_err(), "a value that is not JSON");
        assert!(
            fill(&k, r#"[{"number":[1]}]"#).is_err(),
            "a cell @tsv refuses"
        );
        assert_eq!(read(&s, "mq"), "absent", "a failed list writes nothing");
    }

    #[test]
    fn the_session_cells_count_merged_and_unknown_prs() {
        let prs = r#"[{"number":7,"state":"MERGED"},{"number":9,"state":null},{"number":3,"state":"MERGED"}]"#;
        assert_eq!(merged_prs(prs), (vec!["#7,#3".to_string()], None));
        assert_eq!(merged_prs("[]").0, vec!["-"]);
        assert_eq!(prs_cell(prs), (vec!["2/3?".to_string()], None));
        assert_eq!(prs_cell(r#"[{"state":"OPEN"}]"#).0, vec!["0/1"]);
        // a closed PR counts in the total, never as merged (was a fleet_sessions_prs.bats test, ar-10985)
        let shut = r#"[{"state":"MERGED"},{"state":"OPEN"},{"state":"CLOSED"}]"#;
        assert_eq!(prs_cell(shut).0, vec!["1/3"]);
        assert_eq!(prs_cell("[]").0, vec!["-"]);
        assert!(
            prs_cell("true").1.is_some(),
            "jq has no length of a boolean"
        );
        assert!(merged_prs("[1]").1.is_some());
        assert_eq!(prs_cell("").0, Vec::<String>::new(), "no input, no line");
    }
}
