//! pace.sh's depth 0 that reads a row or a number: the item classes that decide where a run may
//! start (cluster, lease, workflow scope, short), the load pace, and whether another source has room.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! item-tag TAG                           exit 0 when the item's `tags` name TAG (pace.sh: needs:lease, needs:workflow-scope)
//! cluster-item --projects LIST           exit 0 when the item's project is one of the words of LIST (pace.sh)
//! short-item                             exit 0 when the item is marked `short` (pace.sh)
//! over-pace --max M LOAD CORES [PEND]    exit 0 when LOAD plus PEND, per core, is over M (pace.sh)
//! other-room --harnesses F < rows        exit 0 when a source a harness of F spends has room in the `claude-acct room --json` rows (pace.sh)

use super::key_text;
use super::op::{item_is, verdict, Ops};
use crate::call::{need, Call};
use crate::json::{self, Value};

/// A number as awk's `-v` hands it to arithmetic: its value, 0 for a text that is none (`inf` and
/// `nan` are text to awk, so 0). Not awk's numeric-prefix read: the callers pass whole numbers.
fn num(s: &str) -> f64 {
    s.trim()
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
        .unwrap_or(0.0)
}

/// Whether `load` plus `pending`, over `cores`, is above `max` per core (`over_pace`). No cores is
/// no answer, as awk's division by zero stopped with a nonzero exit: never over.
pub fn over_pace(load: &str, cores: &str, pending: &str, max: &str) -> bool {
    let c = num(cores);
    c != 0.0 && (num(load) + num(pending)) / c > num(max)
}

/// Whether the item's `tags` (one space-separated string) name `tag`, as `[[ " $tags " == *" $tag "* ]]`
/// read them (needs:lease, needs:workflow-scope).
pub fn has_tag(it: &Value, tag: &str) -> bool {
    format!(" {} ", key_text(it, "tags")).contains(&format!(" {tag} "))
}

/// Whether the item's project is one of `projects` (a space-separated list; DISPATCH_CLUSTER_PROJECTS),
/// the work the cluster's state gates. Words split on any whitespace. An item with no project is none of
/// them (the bash matched an empty project against a list with a double space: a quirk, dropped).
pub fn cluster_item(it: &Value, projects: &str) -> bool {
    let p = key_text(it, "project");
    !p.is_empty() && projects.split_whitespace().any(|w| w == p)
}

/// Whether agent-queue marked the item `short`: in a class under its classes.json min_live.
pub fn short_item(it: &Value) -> bool {
    it.at("short") == &Value::Bool(true)
}

/// The values of an array or an object, jq's `.[]?`.
fn each(v: &Value) -> Vec<&Value> {
    match v {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

/// Whether a source some harness of the map spends (its `source`) has room in the `claude-acct room
/// --json` answer (`rows`): a source of the answer whose `room.ok` is true and whose name a harness
/// names. A map or an answer that does not parse has none.
pub fn other_room(rows: &Value, map: &Value) -> bool {
    let spent: Vec<&Value> = each(map.at("harnesses"))
        .into_iter()
        .map(|h| h.at("source"))
        .filter(|s| s.truthy())
        .collect();
    each(rows.at("sources")).into_iter().any(|s| {
        s.at("room").at("ok") == &Value::Bool(true) && spent.iter().any(|n| *n == s.at("name"))
    })
}

pub(crate) const OPS: &Ops = &[
    ("item-tag", &[], 1, |c| {
        let tag = c.word(0, "a tag")?;
        Ok(verdict(item_is(c, |it| has_tag(it, tag))?))
    }),
    ("cluster-item", &["--projects"], 0, |c| {
        let list = need(c, "--projects")?;
        Ok(verdict(item_is(c, |it| cluster_item(it, list))?))
    }),
    ("short-item", &[], 0, |c| {
        Ok(verdict(item_is(c, short_item)?))
    }),
    ("over-pace", &["--max"], 3, over_pace_op),
    ("other-room", &["--harnesses"], 0, other_room_op),
];

fn over_pace_op(c: &Call) -> Result<i32, String> {
    let (load, cores) = (c.word(0, "a load")?, c.word(1, "cores")?);
    let pending = c.words.get(2).map_or("0", String::as_str);
    Ok(verdict(over_pace(load, cores, pending, need(c, "--max")?)))
}

fn other_room_op(c: &Call) -> Result<i32, String> {
    // a map that cannot be read, or an empty answer, is no room, as `[ -r ] && [ -n ]` and jq -e read it
    let Ok(map) = std::fs::read_to_string(need(c, "--harnesses")?) else {
        return Ok(1);
    };
    let (map, rows) = (json::parse(map.trim()), json::parse(c.stdin_text()?.trim()));
    Ok(verdict(
        matches!((&rows, &map), (Some(r), Some(m)) if other_room(r, m)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn load_over_the_pace_per_core_counts_what_starts_will_add() {
        assert!(over_pace("9", "10", "0", "0.8"));
        assert!(over_pace("6", "10", "3", "0.8"));
        // NEGATIVE CONTROL: at the pace is not over it, and no pending reads as none
        assert!(!over_pace("8", "10", "0", "0.8"));
        assert!(!over_pace("8", "10", "", "0.8"));
        assert!(!over_pace("3", "10", "3", "0.8"));
        // a text that is no number reads 0, as awk's -v did; no cores is never over
        assert!(!over_pace("-", "10", "0", "0.8"));
        assert!(!over_pace("9", "0", "0", "0.8"));
        assert!(!over_pace("inf", "10", "0", "0.8"));
        assert!(!over_pace("nan", "10", "0", "0.8"));
    }

    #[test]
    fn a_tag_is_a_whole_word_of_the_items_tags() {
        let it = v(r#"{"tags":"sprint needs:lease #size/m"}"#);
        assert!(has_tag(&it, "needs:lease"));
        assert!(has_tag(&it, "sprint"));
        assert!(has_tag(&it, "#size/m"));
        // NEGATIVE CONTROL: a longer tag, a prefix, no tags and a tags that is no string name none
        assert!(!has_tag(&it, "needs:lea"));
        assert!(!has_tag(&it, "needs:workflow-scope"));
        assert!(!has_tag(&it, ""));
        assert!(!has_tag(&v(r#"{"tags":"needs:lease-2"}"#), "needs:lease"));
        assert!(!has_tag(&v(r#"{"tags":null}"#), "needs:lease"));
        assert!(!has_tag(&v(r#"{"tags":["needs:lease"]}"#), "needs:lease"));
        assert!(!has_tag(&Value::Null, "needs:lease"));
    }

    #[test]
    fn a_cluster_item_is_one_of_a_listed_project() {
        let it = v(r#"{"project":"home-k3s"}"#);
        assert!(cluster_item(&it, "home-k3s other"));
        assert!(cluster_item(&it, "other home-k3s"));
        assert!(cluster_item(&it, "other\thome-k3s\nx"));
        // NEGATIVE CONTROL: a part of a name, an empty list and an item with no project are none
        assert!(!cluster_item(&it, "home-k3s-lab"));
        assert!(!cluster_item(&it, "k3s"));
        assert!(!cluster_item(&it, ""));
        assert!(!cluster_item(&v(r#"{"task":"x"}"#), ""));
        assert!(!cluster_item(&v(r#"{"project":""}"#), "a  b"));
    }

    #[test]
    fn short_is_the_flag_true_and_nothing_else() {
        assert!(short_item(&v(r#"{"short":true}"#)));
        // NEGATIVE CONTROL: false, absent, a truthy non-boolean and a null item
        assert!(!short_item(&v(r#"{"short":false}"#)));
        assert!(!short_item(&v(r#"{"slug":"a"}"#)));
        assert!(!short_item(&v(r#"{"short":"true"}"#)));
        assert!(!short_item(&Value::Null));
    }

    #[test]
    fn another_source_has_room_when_a_harness_spends_one_with_room() {
        let map = v(r#"{"harnesses":{"codex":{"source":"codex"},"go":{"source":"go"},"c":{}}}"#);
        let rows = v(
            r#"{"sources":[{"name":"go","room":{"ok":true}},{"name":"codex","room":{"ok":false}}]}"#,
        );
        assert!(other_room(&rows, &map));
        // a list of harnesses reads as well as an object of them
        assert!(other_room(&rows, &v(r#"{"harnesses":[{"source":"go"}]}"#)));
        // NEGATIVE CONTROL: a source with no room, one no harness spends, and a missing part
        let full = v(
            r#"{"sources":[{"name":"go","room":{"ok":false}},{"name":"other","room":{"ok":true}}]}"#,
        );
        assert!(!other_room(&full, &map));
        assert!(!other_room(&rows, &v(r#"{"harnesses":{"c":{}}}"#)));
        assert!(!other_room(&rows, &v(r#"{}"#)));
        assert!(!other_room(&v(r#"{"accounts":[]}"#), &map));
        assert!(!other_room(&v(r#"[]"#), &map));
        assert!(!other_room(
            &v(r#"{"sources":[{"room":{"ok":true}}]}"#),
            &v(r#"{"harnesses":{"x":{"source":null}}}"#)
        ));
    }
}
