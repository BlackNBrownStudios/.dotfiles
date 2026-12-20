//! What the last pass held (headroom.sh's `headroom_now` reads both): the runnable items its
//! PASS_HELD record counts by gate id and cause, and the count `pick_item` would start.

use crate::json::{self, Value};

/// `pass-held`: the last record of each runnable item in PASS_HELD (`<slug>\t<gate id>[\t<cause>]`
/// lines, `rec`), counted by gate id and cause as `[{kind, cause, n}]` in jq's order of
/// `[kind, cause]`. An item since started or gone is not in `items`, so its record is not
/// counted; a record with no cause, or an empty one, is counted under its gate id.
pub fn pass_held(rec: &str, items: &[Value]) -> Value {
    let runnable: Vec<&str> = items.iter().filter_map(|i| i.at("slug").as_str()).collect();
    let mut last: Vec<(&str, &str, &str)> = Vec::new();
    for line in rec.split('\n') {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 2 || !runnable.contains(&f[0]) {
            continue;
        }
        let cause = f.get(2).copied().filter(|c| !c.is_empty()).unwrap_or(f[1]);
        match last.iter_mut().find(|r| r.0 == f[0]) {
            Some(r) => *r = (f[0], f[1], cause),
            None => last.push((f[0], f[1], cause)),
        }
    }
    let key =
        |r: &(&str, &str, &str)| Value::Arr(vec![Value::Str(r.1.into()), Value::Str(r.2.into())]);
    Value::Arr(
        json::group_by(last, key)
            .into_iter()
            .map(|g| {
                Value::obj(vec![
                    ("kind", Value::Str(g[0].1.into())),
                    ("cause", Value::Str(g[0].2.into())),
                    ("n", json::count(g.len())),
                ])
            })
            .collect(),
    )
}

/// `could-start`: the room (`slots`) over the runnable items the last pass did not hold (`held`,
/// pass_held's answer; one that does not read holds none), never under 0.
pub fn could_start(slots: i64, runnable: i64, held: Option<&Value>) -> i64 {
    let held: f64 = held.map_or(0.0, |h| h.items().iter().map(|r| r.at("n").f()).sum());
    slots.min(runnable - held as i64).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(slugs: &[&str]) -> Vec<Value> {
        slugs
            .iter()
            .map(|s| json::parse(&format!("{{\"slug\":\"{s}\"}}")).unwrap())
            .collect()
    }

    #[test]
    fn the_last_record_of_each_runnable_item_counts_by_gate_id_and_cause() {
        let rec = "a\tpace\tpace\nb\tcluster\tinfra\na\tcluster\tinfra\nc\tmachine\ngone\tpace\tx\n\nd\tunits\t\n";
        let got = pass_held(rec, &items(&["a", "b", "c", "d"]));
        assert_eq!(
            got.to_json(),
            r#"[{"kind":"cluster","cause":"infra","n":2},{"kind":"machine","cause":"machine","n":1},{"kind":"units","cause":"units","n":1}]"#
        );
        // NEGATIVE CONTROL: an item no longer runnable is not counted, nor is a line with one field.
        assert_eq!(
            pass_held("gone\tpace\nlone\n", &items(&["a"])).to_json(),
            "[]"
        );
        assert_eq!(pass_held("", &[]).to_json(), "[]");
    }

    #[test]
    fn could_start_is_the_room_over_the_items_not_held_and_never_negative() {
        let held =
            json::parse(r#"[{"kind":"pace","cause":"pace","n":3},{"kind":"x","cause":"x","n":2}]"#)
                .unwrap();
        assert_eq!(could_start(4, 10, Some(&held)), 4);
        assert_eq!(could_start(9, 10, Some(&held)), 5);
        assert_eq!(could_start(9, 4, Some(&held)), 0);
        assert_eq!(could_start(-2, 10, None), 0);
        // NEGATIVE CONTROL: a record that does not read holds none.
        assert_eq!(could_start(9, 6, None), 6);
    }
}
