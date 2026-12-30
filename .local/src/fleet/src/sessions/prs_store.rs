//! A repo's PR-store list read as a pass needs it: the rows `prs_for` prints and the files the
//! PR-queue reads take (prs.rs), plus the cells over a session's own PRs. Each read is the jq the
//! bash ran, so an item of a type jq would refuse fails the read as jq did.

use crate::ere::Ere;
use crate::json::{self, Value};

/// The labels and train branch prefix a fill sorts open PRs by; an empty one skips its file.
pub struct Labels<'a> {
    pub train: &'a str,
    pub queue: &'a str,
    pub urgent: &'a str,
    pub slot: &'a str,
}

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

/// One `prs_for` row: `branch number state ci head red draft`, tab-separated (draft: `true` for a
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

/// `(.labels // []) | index($l) != null`: an array holds it as an item, a string as a substring.
fn has_label(pr: &Value, l: &str) -> Result<bool, String> {
    match pr.at("labels") {
        Value::Null | Value::Bool(false) => Ok(false),
        Value::Arr(a) => Ok(a.iter().any(|x| x.as_str() == Some(l))),
        Value::Str(s) => Ok(s.contains(l)),
        other => Err(format!("cannot index {}", other.to_json())),
    }
}

/// jq's `[scan("#([0-9]+)")[0]]`: the number of every `#N` in `title`.
fn refs(title: &str) -> Vec<&str> {
    let re = Ere::new("#([0-9]+)");
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(c) = re.captures(&title[at..]) {
        let (Some((_, end)), Some((s, e))) = (c[0], c[1]) else {
            break;
        };
        out.push(&title[at + s..at + e]);
        at += end.max(1);
    }
    out
}

/// The open trains: `number TAB head TAB member numbers` of each open PR whose branch starts
/// with the train prefix, the members read from its title.
fn trains(vals: &[Value], prefix: &str) -> Result<Vec<String>, String> {
    let (empty, dash) = (Value::Str(String::new()), Value::Str("-".into()));
    let mut out = Vec::new();
    for pr in vals.iter().flat_map(open) {
        let b = pr
            .or("branch", &empty)
            .as_str()
            .ok_or("startswith on a non-string")?;
        if !b.starts_with(prefix) {
            continue;
        }
        let title = pr
            .or("title", &empty)
            .as_str()
            .ok_or("scan on a non-string")?;
        out.push(format!(
            "{}\t{}\t{}",
            json::tsv_cell(pr.at("number"))?,
            json::tsv_cell(pr.or("head_sha", &dash))?,
            json::tsv_escape(&refs(title).join(" "))
        ));
    }
    Ok(out)
}

/// The open PRs carrying the queue label, urgent first, then by number, within each store value.
fn queued(vals: &[Value], l: &Labels) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for v in vals {
        let mut keyed = Vec::new();
        for pr in open(v) {
            if has_label(pr, l.queue)? {
                let urgent = !l.urgent.is_empty() && has_label(pr, l.urgent)?;
                let key = Value::Arr(vec![Value::Bool(!urgent), pr.at("number").clone()]);
                keyed.push((key, pr.at("number").text()));
            }
        }
        out.extend(
            json::sort_by(keyed, |(k, _)| k.clone())
                .into_iter()
                .map(|(_, n)| n),
        );
    }
    Ok(out)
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

/// `number TAB slug` of each open PR's first `Item:` slug (the store's `items`).
fn items(vals: &[Value]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for pr in vals.iter().flat_map(open) {
        let first = match pr.at("items") {
            Value::Arr(a) if a.is_empty() => continue,
            Value::Arr(a) => &a[0],
            Value::Null | Value::Bool(false) => continue,
            v if !matches!(v, Value::Bool(_)) && v.len() == 0.0 => continue,
            v => return Err(format!("cannot index {} with 0", v.to_json())),
        };
        out.push(format!(
            "{}\t{}",
            json::tsv_cell(pr.at("number"))?,
            json::tsv_cell(first)?
        ));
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
/// trains, queued, slot, mq, items and bases, the first three skipped when their label is empty.
/// Err when the list is not the store's (then nothing is written); Ok carries the rows and the
/// files it could not read, by the name `fills::store_fill` reports them.
pub fn fill(key: &str, text: &str, l: &Labels) -> Result<(Vec<String>, Vec<&'static str>), String> {
    let vals = values(text)?;
    let mut rows = Vec::new();
    for v in &vals {
        for pr in each(v)? {
            rows.push(row(pr)?);
        }
    }
    let mut bad = Vec::new();
    if !l.train.is_empty() {
        bad.extend(land(key, "trains", trains(&vals, l.train), "trains"));
    }
    if !l.queue.is_empty() {
        bad.extend(land(key, "queued", queued(&vals, l), "labels"));
    }
    if !l.slot.is_empty() {
        bad.extend(land(
            key,
            "slot",
            numbers(&vals, |p| has_label(p, l.slot)),
            "labels",
        ));
    }
    let mq = numbers(&vals, |p| Ok(p.at("merge_queue") == &Value::Bool(true)));
    bad.extend(land(key, "mq", mq, "merge queue"));
    bad.extend(land(key, "items", items(&vals), "items"));
    bad.extend(land(key, "bases", merged_bases(&vals), "bases"));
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
    use crate::test_util::Scratch;

    const LABELS: Labels = Labels {
        train: "train/",
        queue: "queued",
        urgent: "urgent",
        slot: "slot",
    };

    fn read(s: &Scratch, ext: &str) -> String {
        std::fs::read_to_string(s.0.join(format!("k.{ext}"))).unwrap_or_else(|_| "absent".into())
    }

    #[test]
    fn a_list_fills_its_rows_and_every_file_beside_the_key() {
        let s = Scratch::new("prs-fill");
        let k = s.0.join("k").display().to_string();
        let list = r#"[
          {"branch":"train/1","number":30,"state":"OPEN","ci":"PASS","head_sha":"h30","red":"","draft":true,"title":"train: #7 and #8"},
          {"branch":"a","number":9,"state":"OPEN","ci":null,"red":"j1","draft":false,"labels":["queued"],"merge_queue":true,"items":["ar-9"]},
          {"number":7,"state":"OPEN","labels":["queued","urgent","slot"],"items":[]},
          {"branch":"b","number":5,"state":"MERGED","base":"main","labels":["queued"],"items":["ar-5"]}
        ]"#;
        let (rows, bad) = fill(&k, list, &LABELS).unwrap();
        assert_eq!(rows[0], "train/1\t30\tOPEN\tPASS\th30\t\ttrue");
        assert_eq!(rows[1], "a\t9\tOPEN\t\t-\tj1\tfalse");
        assert_eq!(
            rows[2], "-\t7\tOPEN\t\t-\t\t",
            "a missing branch and head read -"
        );
        assert!(bad.is_empty());
        assert_eq!(read(&s, "trains"), "30\th30\t7 8\n");
        assert_eq!(read(&s, "queued"), "7\n9\n", "urgent first, then by number");
        assert_eq!(read(&s, "slot"), "7\n");
        assert_eq!(read(&s, "mq"), "9\n");
        assert_eq!(read(&s, "bases"), "5\tmain\n", "merged PRs only");
        assert_eq!(
            read(&s, "items"),
            "9\tar-9\n",
            "open PRs only, an empty list none"
        );
    }

    #[test]
    fn a_list_jq_refuses_fails_whole_and_a_file_it_refuses_is_named_and_empty() {
        let s = Scratch::new("prs-fill-bad");
        let k = s.0.join("k").display().to_string();
        assert!(
            fill(&k, "[1]", &LABELS).is_err(),
            "an item that is no object"
        );
        assert!(
            fill(&k, "[{}] {", &LABELS).is_err(),
            "a value that is not JSON"
        );
        assert!(
            fill(&k, r#"[{"number":[1]}]"#, &LABELS).is_err(),
            "a cell @tsv refuses"
        );
        assert_eq!(read(&s, "mq"), "absent", "a failed list writes nothing");
        let skip = Labels {
            train: "",
            queue: "",
            urgent: "",
            slot: "",
        };
        let list = r#"[{"number":1,"state":"OPEN","items":"x"}]"#;
        let (rows, bad) = fill(&k, list, &skip).unwrap();
        assert_eq!((rows.len(), bad), (1, vec!["items"]));
        assert_eq!(read(&s, "items"), "");
        assert_eq!(
            read(&s, "trains"),
            "absent",
            "an empty label skips its file"
        );
        let (_, bad) = fill(&k, r#"[{"number":1,"state":"OPEN","labels":7}]"#, &LABELS).unwrap();
        assert_eq!(bad, vec!["labels", "labels"]);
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
