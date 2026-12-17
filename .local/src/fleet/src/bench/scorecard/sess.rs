//! The Bottlenecks session rows (waiting, stalled): the window's hours, and beside them a run's whole length
//! when it began before the window (ar-9480).

use super::*;

impl Bottleneck<'_> {
    /// `sess`: a session row with its three biggest sessions by the window's minutes `k`. A session whose
    /// unbroken run now (`now`) is longer, one that began before the window, also names that whole length,
    /// so a wait of days does not read as about the window (ar-9480).
    pub(super) fn sess(&self, key: &str, what: &str, k: &str, now: &str) -> Value {
        let mut top: Vec<&Value> = self
            .w
            .iter()
            .copied()
            .filter(|r| gt(r.at(k), 0.0))
            .collect();
        sort_desc(&mut top, |r| f(r.at(k)));
        top.truncate(3);
        let longer = |r: &Value| Some(f(r.at(now))).filter(|m| *m > f(r.at(k)));
        let detail: Vec<String> = (top.iter())
            .map(|r| {
                let h = format!("{} {}h", r.at("target").text(), num1(f(r.at(k)) / 60.0));
                match longer(r) {
                    Some(m) => format!("{h} ({}h unbroken)", num1(m / 60.0)),
                    None => h,
                }
            })
            .collect();
        let top = (top.iter())
            .map(|r| {
                Value::obj(vec![
                    ("target", r.at("target").clone()),
                    ("h", Value::Num(f(r.at(k)) / 60.0)),
                    ("now_h", Value::Num(f(r.at(now)) / 60.0)),
                ])
            })
            .collect();
        Value::obj(vec![
            ("key", s(key)),
            ("what", s(what)),
            ("h", Value::Num(tot(&self.w, &[k]) / 60.0)),
            ("unit", s("session-hours")),
            ("top", Value::Arr(top)),
            ("detail", s(&detail.join(", "))),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_that_began_before_the_window_names_its_whole_length_beside_the_windows_hours() {
        let v = |t: &str| json::parse(t).unwrap();
        let vs = |t: &str| {
            json::stream(t)
                .map(|r| r.unwrap().0)
                .collect::<Vec<Value>>()
        };
        let (null, w) = (
            v("null"),
            vs(
                r#"{"target":"s:9","waiting_min":1440,"waiting_now_min":1740}
    {"target":"s:8","waiting_min":60,"waiting_now_min":60}"#,
            ),
        );
        let b = Bottleneck {
            scope: "all",
            pool: &null,
            jobs: &null,
            top: &null,
            low: &null,
            w: w.iter().collect(),
            runs: Vec::new(),
        };
        let row = b.sess(
            "waiting",
            "Sessions waiting on you",
            "waiting_min",
            WAITING.0,
        );
        assert_eq!(row.at("detail").text(), "s:9 24h (29h unbroken), s:8 1h");
        assert_eq!(row.at("top").items()[0].at("now_h").f(), 29.0);
        assert_eq!(
            f(row.at("h")),
            25.0,
            "the row's hours stay the window's sum"
        );
    }
}
