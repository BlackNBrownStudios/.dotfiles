//! The one-line record of a harvest decision (canary harvest, `canary_cmd::harvest_run`, plan P146).
//! The caller appends the line.

use fleet_base::json::Value;

/// One harvest decision about a merged PR, with `retry: true` when harvest_seen should try it again.
pub struct Harvest<'a> {
    pub epoch: Value,
    pub week: &'a str,
    pub id: &'a str,
    pub project: &'a str,
    pub pr: &'a str,
    pub kept: Value,
    pub why: &'a str,
    pub retry: bool,
}

pub fn harvest(h: Harvest) -> Value {
    let s = |t: &str| Value::Str(t.into());
    let mut r = Value::obj(vec![
        ("epoch", h.epoch),
        ("week", s(h.week)),
        ("id", s(h.id)),
        ("project", s(h.project)),
        ("pr", s(h.pr)),
        ("kept", h.kept),
        ("why", s(h.why)),
    ]);
    if h.retry {
        r.put("retry", Value::Bool(true));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn records_keep_jqs_key_order_and_the_retry_flag_only_when_set() {
        let n = || json::parse("1766170000").unwrap();
        let h = |retry| Harvest {
            epoch: n(),
            week: "2026w51",
            id: "c1",
            project: "p",
            pr: "#5",
            kept: Value::Bool(false),
            why: "w \"q\"",
            retry,
        };
        assert_eq!(
            harvest(h(false)).to_json(),
            r##"{"epoch":1766170000,"week":"2026w51","id":"c1","project":"p","pr":"#5","kept":false,"why":"w \"q\""}"##
        );
        assert!(harvest(h(true)).to_json().ends_with(r#","retry":true}"#));
    }
}
