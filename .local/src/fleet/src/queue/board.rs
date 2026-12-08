//! The board a gate reads: `notes board --json`, a row's tags, text and state, the state of the
//! rows an `#after/` gate names, and the follow-ups waiting in the outbox. The gate verb is gate.rs.

use super::hold;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How many folded rows a gate follows to the row that owns the work.
pub const DUP_HOPS: usize = 4; // mechanism: the bound of the fold chain a gate follows, as the bash AQ_GATE_DUP_HOPS was; notes-cli id_rows.rs keeps the same number

/// `notes [--profile P] board --json [--id K]...`, parsed; none when notes cannot say.
pub fn read(notes: &str, profile: &str, ids: &[String]) -> Option<Value> {
    let mut args: Vec<&str> = Vec::new();
    if !profile.is_empty() {
        args.extend(["--profile", profile]);
    }
    args.extend(["board", "--json"]);
    for id in ids {
        args.extend(["--id", id]);
    }
    let (rc, out) = hold::run(notes, &args, &[]);
    if rc != 0 || out.is_empty() {
        return None;
    }
    json::parse(&out)
}

/// The board's rows (jq's `.rows[]?`).
pub fn rows(board: &Value) -> &[Value] {
    board.get("rows").map_or(&[], Value::items)
}

/// A string field, empty for a missing or null one (jq's `.k // ""`).
pub fn field(v: &Value, k: &str) -> String {
    match v.get(k) {
        None | Some(Value::Null) => String::new(),
        Some(x) => x.text(),
    }
}

/// A row's tags as written: `.tags_cased`, else `.tags` (notes lower-cases `.tags` for grouping, but
/// a gate's value is data: an ask id keeps its case).
pub fn row_tags(row: &Value) -> Vec<String> {
    ["tags_cased", "tags"]
        .iter()
        .find_map(|k| {
            row.get(k)
                .filter(|v| !matches!(v, Value::Null | Value::Bool(false)))
        })
        .map(|v| v.items().iter().map(Value::text).collect())
        .unwrap_or_default()
}

/// A row that is still to do: open or being done.
pub fn is_open(row: &Value) -> bool {
    matches!(field(row, "state").as_str(), "open" | "doing")
}

/// The open rows that have an id.
pub fn open_rows(board: &Value) -> impl Iterator<Item = &Value> {
    rows(board).iter().filter(|r| is_open(r))
}

/// A row's text and detail lines on one line.
pub fn row_text(row: &Value) -> String {
    let mut parts = vec![field(row, "text")];
    parts.extend(
        row.get("details")
            .map(Value::items)
            .unwrap_or_default()
            .iter()
            .map(|d| match d {
                Value::Null => String::new(),
                d => d.text(),
            }),
    );
    parts.join(" ").replace(['\n', '\x1f'], " ")
}

/// What one row says of its id: open, dropped (its marker reads `dropped:`), `dup:<row>` when it was
/// folded into another row, else done.
fn row_state(row: &Value) -> String {
    if is_open(row) {
        return "open".into();
    }
    let marker = field(row, "marker");
    if marker.starts_with("dropped:") || marker.contains(" dropped:") {
        return "dropped".into();
    }
    match row.get("dup") {
        None | Some(Value::Null) => "done".into(),
        Some(d) => format!("dup:{}", d.text()),
    }
}

/// What every row with an id says, one answer an id: open if any row of it is, else done if any is,
/// else the first dup, else dropped (an id on a sheet and in a version note reads open, then done).
fn merge_states(board: &Value, into: &mut HashMap<String, String>) {
    let mut by_id: HashMap<String, Vec<String>> = HashMap::new();
    for r in rows(board) {
        if !matches!(r.get("id"), None | Some(Value::Null)) {
            by_id.entry(field(r, "id")).or_default().push(row_state(r));
        }
    }
    for (id, states) in by_id {
        let has = |w: &str| states.iter().any(|s| s == w);
        let st = if has("open") {
            "open".to_string()
        } else if has("done") {
            "done".to_string()
        } else {
            states
                .iter()
                .find(|s| s.starts_with("dup:"))
                .cloned()
                .unwrap_or_else(|| "dropped".into())
        };
        into.insert(id, st);
    }
}

/// What `notes board --json --id` finds for each of `ids`, and for the row a dup-closed one was
/// folded into, up to `DUP_HOPS` reads. An id it does not find gets no entry. None when the board
/// cannot be read.
pub fn rows_state(notes: &str, ids: &[String]) -> Option<HashMap<String, String>> {
    let mut rs = HashMap::new();
    let mut more: Vec<String> = Vec::new();
    for i in ids {
        let k = i.rsplit(':').next().unwrap_or(i);
        if !k.is_empty() && !more.iter().any(|m| m == k) {
            more.push(k.to_string());
        }
    }
    for _ in 0..DUP_HOPS {
        if more.is_empty() {
            break;
        }
        merge_states(&read(notes, "", &more)?, &mut rs);
        more = Vec::new();
        for d in rs.values().filter_map(|s| s.strip_prefix("dup:")) {
            if !d.is_empty() && !rs.contains_key(d) && !more.iter().any(|m| m == d) {
                more.push(d.to_string());
            }
        }
    }
    Some(rs)
}

/// plan_phase_task: a brief that names a plan file that exists ("Phase N of the plan <path>:").
pub fn plan_phase_task(brief: &str) -> bool {
    hold::phase_brief(brief).is_some_and(|p| Path::new(p).is_file())
}

/// Each `after/` tag an open row carries whose brief is no plan phase's, or whose type is check (it
/// measures what is live): the gate never clears one as stacked.
pub fn nophase(board: &Value) -> HashSet<String> {
    let mut out = HashSet::new();
    for r in open_rows(board) {
        let (brief, ty) = (row_text(r), field(r, "type"));
        if ty != "check" && plan_phase_task(&brief) {
            continue;
        }
        out.extend(row_tags(r).into_iter().filter(|t| t.starts_with("after/")));
    }
    out
}

/// The `#from/<writer>` of every line waiting in the outbox or a project's inbox, lower-cased: the
/// writer is the queue item a session's follow-up came from.
pub fn outbox_writers(board: &Value) -> HashSet<String> {
    let mut out = HashSet::new();
    let lines = board.get("inbox").and_then(|i| i.get("lines"));
    for l in lines.map(Value::items).unwrap_or_default() {
        let raw = field(l, "raw").to_ascii_lowercase();
        for (i, _) in raw.match_indices("#from/") {
            let before = &raw[..i];
            if !(before.is_empty()
                || before.ends_with(|c: char| c.is_ascii_whitespace() || c == '\x0b'))
            {
                continue;
            }
            let rest = &raw[i + 6..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
                .unwrap_or(rest.len());
            let w = rest[..end].trim_end_matches(['.', '-']);
            if end > 0 {
                out.insert(w.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn an_id_reads_open_then_done_then_dup_then_dropped() {
        let b = board(
            r#"{"rows":[
            {"id":"a","state":"done"},{"id":"a","state":"open"},
            {"id":"b","state":"done","marker":"x dropped:why"},{"id":"b","state":"done"},
            {"id":"c","state":"done","dup":"b"},{"id":"c","state":"done","marker":"dropped:z"},
            {"id":"d","state":"done","marker":"dropped:z"},{"id":null,"state":"open"}]}"#,
        );
        let mut m = HashMap::new();
        merge_states(&b, &mut m);
        let got = |k: &str| m.get(k).map(String::as_str);
        assert_eq!(got("a"), Some("open"));
        assert_eq!(got("b"), Some("done"));
        assert_eq!(got("c"), Some("dup:b"));
        assert_eq!(got("d"), Some("dropped"));
        assert_eq!(m.len(), 4, "a row with no id is none");
    }

    #[test]
    fn tags_read_as_written_and_a_row_text_is_one_line() {
        let r = board(
            r#"{"tags":["x"],"tags_cased":["Ask/kxL6vp"],"text":"a\nb","details":["c",null]}"#,
        );
        assert_eq!(row_tags(&r), ["Ask/kxL6vp"]);
        assert_eq!(row_tags(&board(r#"{"tags":["x"]}"#)), ["x"]);
        assert_eq!(row_text(&r), "a b c ");
    }

    #[test]
    fn the_outbox_writers_are_the_from_tags_of_the_inbox_lines() {
        let b = board(
            r##"{"inbox":{"lines":[{"raw":"do it #from/Ar-12. now"},{"raw":"x#from/no #FROM/b-"},{"raw":null}]}}"##,
        );
        let w = outbox_writers(&b);
        let mut got: Vec<_> = w.iter().map(String::as_str).collect();
        got.sort();
        assert_eq!(
            got,
            ["ar-12", "b"],
            "a tag glued to a word is none; a trailing . or - is cut"
        );
    }
}
