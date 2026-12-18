//! The feed's chain into Prometheus, probed link by link, so a missing dispatch summary names the
//! link that broke instead of the publisher every time (ar-10348): the query's `probe` counts,
//! read by `nofeed_says` for `Verdict::from_series`.

use crate::prom::Series;

/// Each link of the feed's chain into Prometheus as a count, 0 when the link is down, so a missing
/// summary names the link that broke (ar-10348): `mqtt`, the series mqtt2prom exports; `fresh`, the
/// agents topics that changed in 20 min (`cc:agents_topic_live`'s own expression); `live`, that
/// rule's series. Content, so a renamed series is one edit here.
pub(super) const PROBES: &[(&str, &str)] = &[
    ("mqtt", "count(mqtt_message_total)"),
    (
        "fresh",
        "count(changes(mqtt_message_total{topic=~\"agents_.+\"}[20m]) > 0)",
    ),
    ("live", "count(cc:agents_topic_live)"),
];

/// The probe `id`'s count from the query's answer; None when the answer carries none.
fn probe(series: &[Series], id: &str) -> Option<f64> {
    series
        .iter()
        .find(|s| s.label("probe") == id && s.label("__name__").is_empty())
        .and_then(|s| s.value)
}

/// Why the feed carries no dispatch summary, as the first `PROBES` link that reads 0: its words
/// and the key whose Do fixes it. With every link up, the lease holder sent none.
pub(super) fn nofeed_says(series: &[Series]) -> (String, &'static str) {
    let down = |id| probe(series, id) == Some(0.0);
    let (why, key) = if down("mqtt") {
        ("Prometheus holds no mqtt_* series", "noexporter")
    } else if down("fresh") {
        ("no agents topic reached Prometheus in 20 min", "nofeed")
    } else if down("live") {
        (
            "Prometheus records no cc:agents_topic_live, so its rule is not loaded",
            "norule",
        )
    } else {
        ("no host sent summary_dispatch in 20 min", "nofeed")
    };
    (format!("No dispatch numbers on the feed: {why}"), key)
}

#[cfg(test)]
mod tests {
    use super::super::{Level, Verdict};
    use super::*;
    use std::collections::BTreeMap;

    /// The query's answer with only the probes: no topic carries a dispatch summary.
    fn probes(kv: &[(&str, f64)]) -> Vec<Series> {
        kv.iter()
            .map(|(id, v)| Series {
                labels: BTreeMap::from([("probe".to_string(), id.to_string())]),
                value: Some(*v),
                points: vec![],
            })
            .collect()
    }

    /// 2026-12-18 00:50: Prometheus held no mqtt_* series while agent-mqtt-publish sent 381
    /// messages, and the line sent the reader to the healthy publisher. The verdict now names the
    /// exporter, with its Do.
    #[test]
    fn no_mqtt_series_names_the_exporter_not_the_publisher() {
        let v = Verdict::from_series(&probes(&[("mqtt", 0.0), ("fresh", 0.0), ("live", 0.0)]), 0);
        let l = &v.exceptions[0];
        assert_eq!(
            l.text.full(),
            "No dispatch numbers on the feed: Prometheus holds no mqtt_* series"
        );
        assert!(l.act.full().contains("kubectl -n mqtt2prom"), "{l:?}");
        assert!(!l.act.full().contains("agent-mqtt-publish"), "{l:?}");
        assert_eq!(l.level, Level::Warn);
    }

    #[test]
    fn the_first_link_down_wins_and_with_none_down_the_holder_sent_no_summary() {
        let says = |kv: &[(&str, f64)]| nofeed_says(&probes(kv));
        let (t, k) = says(&[("mqtt", 900.0), ("fresh", 0.0), ("live", 0.0)]);
        assert_eq!(
            (t.as_str(), k),
            (
                "No dispatch numbers on the feed: no agents topic reached Prometheus in 20 min",
                "nofeed"
            )
        );
        let (t, k) = says(&[("mqtt", 900.0), ("fresh", 40.0), ("live", 0.0)]);
        assert!(t.contains("no cc:agents_topic_live"), "{t}");
        assert_eq!(k, "norule");
        // NEGATIVE CONTROL: every link up, or no probe in the answer, is the publisher's.
        for kv in [&[("mqtt", 900.0), ("fresh", 40.0), ("live", 40.0)][..], &[]] {
            let (t, k) = says(kv);
            assert!(
                t.ends_with("no host sent summary_dispatch in 20 min"),
                "{t}"
            );
            assert_eq!(k, "nofeed");
        }
    }
}
