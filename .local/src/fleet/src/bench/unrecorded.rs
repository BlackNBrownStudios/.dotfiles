//! unrecorded_model_share, a KPI read off the models report (`store parity-kpi` carries it
//! beside each pair's parity gap): how much of the window ran on a model nothing recorded.

use super::kpi::round_to;
use crate::json::Value;

/// unrecorded_model_share: the `unrecorded` pairing's done and returned items, canaries apart,
/// over every pairing's: an item a model ran whose model no start or add stamped and no session
/// outcome row names. 7d reads the models window `j` and 28d the 28-day report `wide` (null when
/// it is unread or empty); n is the 7d window's. An empty 7d window gives no key, so the row reads `-`.
pub fn unrecorded_share(j: &Value, wide: &Value) -> Value {
    let share = |j: &Value| {
        let models = j.at("models").items();
        let n = |r: &Value| {
            ["done", "returned"]
                .iter()
                .map(|k| r.at(k).as_f64().unwrap_or(0.0))
                .sum::<f64>()
        };
        let all: f64 = models.iter().map(n).sum();
        let lost: f64 = models
            .iter()
            .filter(|r| r.at("model").as_str() == Some("unrecorded"))
            .map(n)
            .sum();
        (all != 0.0).then(|| (lost / all, all))
    };
    let Some((s7, all)) = share(j) else {
        return Value::Obj(Vec::new());
    };
    Value::Obj(vec![(
        "unrecorded_model_share".into(),
        Value::Obj(vec![
            ("7d".into(), round_to(s7, 3)),
            (
                "28d".into(),
                share(wide).map_or(Value::Null, |(s, _)| round_to(s, 3)),
            ),
            ("n".into(), Value::Num(all)),
        ]),
    )])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn the_unrecorded_share_is_its_rows_done_and_returned_over_every_rows_per_window() {
        let v = |s: &str| json::parse(s).unwrap();
        // 7d: opus 1 done, unrecorded 2 done and 1 returned -> 3 of 4. 28d: 1 of 4.
        let d7 = v(
            r#"{"models":[{"model":"opus","done":1},{"model":"unrecorded","done":2,"returned":1}]}"#,
        );
        let d28 =
            v(r#"{"models":[{"model":"opus","done":3},{"model":"unrecorded","returned":1}]}"#);
        assert_eq!(
            unrecorded_share(&d7, &d28).to_json(),
            r#"{"unrecorded_model_share":{"7d":0.75,"28d":0.25,"n":4}}"#
        );
        // an unread 28d report reads 28d null; an empty 7d window gives no key
        assert_eq!(
            unrecorded_share(&d7, &Value::Null).to_json(),
            r#"{"unrecorded_model_share":{"7d":0.75,"28d":null,"n":4}}"#
        );
        assert_eq!(
            unrecorded_share(&v(r#"{"models":[]}"#), &d28).to_json(),
            "{}"
        );
    }
}
