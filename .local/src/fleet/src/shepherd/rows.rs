//! The state document's session rows as the samples read them: the shepherd's predicates over a
//! row (kept, finished, close_nudge, takeover_row ...), one home each with its jq form in the entry
//! for the bash that still reads them (check.sh, pass.sh), and the field forms a ledger line keeps.

use crate::json::{num, Value};

/// The state document's rows and its `vocab.finished` buckets.
pub struct Doc {
    pub doc: Value,
    pub fin: Vec<String>,
}

impl Doc {
    pub fn read(path: &std::path::Path) -> Option<Doc> {
        let doc = crate::json::parse(&std::fs::read_to_string(path).ok()?)?;
        let fin = doc
            .at("vocab")
            .at("finished")
            .items()
            .iter()
            .map(Value::text)
            .collect();
        Some(Doc { doc, fin })
    }

    pub fn sessions(&self) -> &[Value] {
        self.doc.at("sessions").items()
    }

    fn finished(&self, r: &Value) -> bool {
        let b = r.at("bucket");
        self.fin
            .iter()
            .any(|f| matches!(b, Value::Str(s) if s == f))
    }

    /// `close_nudge`: the close a row is due, `None` when it is none or was sent.
    pub fn close_nudge(&self, r: &Value) -> Option<&'static str> {
        if r.at("close_sent").truthy() || s(r.at("close").at("verdict")) != "now" {
            return None;
        }
        let b = s(r.at("bucket"));
        if b == "PARKED" {
            Some("PARKED")
        } else if n(r.at("own_asks")) > 0.0 {
            Some("CLOSE")
        } else if b == "CHAT" {
            Some("CHAT")
        } else if self.finished(r) || b == "STALLED" {
            Some("DONE")
        } else {
            None
        }
    }

    /// `takeover_row`: a STALLED row the takeover step reads, nudged or a headless run, kept by
    /// nothing and due no close.
    pub fn takeover_row(&self, r: &Value) -> bool {
        s(r.at("bucket")) == "STALLED"
            && !r.at("blind").truthy()
            && (r.at("nudged").truthy() || gateway_run(r))
            && !kept(r)
            && !r.at("in_plan_mode").truthy()
            && n(r.at("own_asks")) == 0.0
            && self.close_nudge(r).is_none()
            && !close_refused(r)
    }
}

/// `.x // ""` as a string: empty for a missing, null or false value and for any non-string.
pub fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// `.x // 0` as a number.
fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// kept.jq: a session the human keeps (manual mode, or a `manual` or `stay` label).
pub fn kept(r: &Value) -> bool {
    matches!(r.at("in_manual_mode"), Value::Bool(true))
        || r.at("labels")
            .items()
            .iter()
            .any(|l| matches!(l.as_str(), Some("manual" | "stay")))
}

/// `close_refused`: a close was typed, is still due, and the row is not working on it.
pub fn close_refused(r: &Value) -> bool {
    r.at("close_sent").truthy()
        && s(r.at("close").at("verdict")) == "now"
        && !matches!(r.at("bucket").as_str(), Some("WORKING"))
}

/// `gateway_run`: a headless opencode eval, which no nudge reaches.
pub fn gateway_run(r: &Value) -> bool {
    s(r.at("harness")) == "opencode" && s(r.at("session_id")).starts_with("ses_eval")
}

/// A field a ledger line keys on: a non-empty string with no tab or newline.
pub fn clean(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|t| !t.is_empty() && !t.contains(['\t', '\n']))
}

/// jq's `tostring`: a string as is, anything else as JSON.
pub fn tostring(v: &Value) -> String {
    match v {
        Value::Str(t) => t.clone(),
        Value::Num(_) | Value::Lit(..) => num(v.as_f64().unwrap_or(0.0)),
        other => other.to_json(),
    }
}

/// A row's fact as a ledger line keeps it: `(.fact // "-") | tostring`, tabs and newlines as
/// spaces, written as jq's `@tsv` writes a field, so a line from before the port still matches.
pub fn fact(r: &Value) -> String {
    let f = match r.at("fact") {
        Value::Null | Value::Bool(false) => "-".to_string(),
        v => tostring(v),
    };
    tsv(&f.replace(['\t', '\n'], " "))
}

/// jq's `@tsv` escaping of one field.
pub fn tsv(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for ch in t.chars() {
        match ch {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

/// The idle minutes of a row, `(.idle_min // 0) | floor`.
pub fn idle(r: &Value) -> i64 {
    n(r.at("idle_min")).floor() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(rows: &str) -> Doc {
        let text = format!(r#"{{"vocab":{{"finished":["DONE","LANDED"]}},"sessions":[{rows}]}}"#);
        Doc {
            fin: vec!["DONE".into(), "LANDED".into()],
            doc: crate::json::parse(&text).unwrap(),
        }
    }

    fn row(t: &str) -> Value {
        crate::json::parse(t).unwrap()
    }

    #[test]
    fn kept_reads_manual_mode_and_its_two_labels() {
        assert!(kept(&row(r#"{"in_manual_mode":true}"#)));
        assert!(kept(&row(r#"{"labels":["x","stay"]}"#)));
        assert!(kept(&row(r#"{"labels":["manual"]}"#)));
        assert!(!kept(&row(
            r#"{"in_manual_mode":"yes","labels":["other"]}"#
        )));
    }

    #[test]
    fn close_nudge_names_the_close_a_row_is_due() {
        let d = doc("");
        let due = |extra: &str| {
            d.close_nudge(&row(&format!(r#"{{"close":{{"verdict":"now"}}{extra}}}"#)))
        };
        assert_eq!(due(r#","bucket":"PARKED""#), Some("PARKED"));
        assert_eq!(due(r#","bucket":"CHAT","own_asks":1"#), Some("CLOSE"));
        assert_eq!(due(r#","bucket":"CHAT""#), Some("CHAT"));
        assert_eq!(due(r#","bucket":"LANDED""#), Some("DONE"));
        assert_eq!(due(r#","bucket":"STALLED""#), Some("DONE"));
        assert_eq!(due(r#","bucket":"WORKING""#), None);
        assert_eq!(due(r#","bucket":"PARKED","close_sent":true"#), None);
        assert_eq!(
            d.close_nudge(&row(r#"{"bucket":"PARKED","close":{"verdict":"keep"}}"#)),
            None
        );
    }

    #[test]
    fn close_refused_is_a_sent_close_still_due_on_a_row_not_working() {
        assert!(close_refused(&row(
            r#"{"close_sent":true,"close":{"verdict":"now"},"bucket":"CHAT"}"#
        )));
        assert!(close_refused(&row(
            r#"{"close_sent":true,"close":{"verdict":"now"}}"#
        )));
        assert!(!close_refused(&row(
            r#"{"close_sent":true,"close":{"verdict":"now"},"bucket":"WORKING"}"#
        )));
        assert!(!close_refused(&row(
            r#"{"close":{"verdict":"now"},"bucket":"CHAT"}"#
        )));
    }

    #[test]
    fn takeover_row_wants_a_nudged_or_headless_stalled_row_nothing_keeps() {
        let d = doc("");
        let base = r#""bucket":"STALLED","close":{"verdict":"keep"}"#;
        let t = |extra: &str| d.takeover_row(&row(&format!("{{{base}{extra}}}")));
        assert!(t(r#","nudged":true"#));
        assert!(t(r#","harness":"opencode","session_id":"ses_eval1""#));
        assert!(!t(""), "neither nudged nor headless");
        assert!(!t(r#","nudged":true,"blind":true"#));
        assert!(!t(r#","nudged":true,"labels":["stay"]"#));
        assert!(!t(r#","nudged":true,"in_plan_mode":true"#));
        assert!(!t(r#","nudged":true,"own_asks":2"#));
        assert!(
            t(r#","nudged":true,"close_sent":true"#),
            "a sent close no longer due holds nothing"
        );
        assert!(
            !d.takeover_row(&row(
                r#"{"bucket":"STALLED","nudged":true,"close":{"verdict":"now"}}"#
            )),
            "a close is due"
        );
        assert!(!d.takeover_row(&row(r#"{"bucket":"WORKING","nudged":true}"#)));
    }

    // The fixture's axes: every bucket, close, sent and asks value crossed, and a keep and a run
    // value turned through by row number.
    const BUCKETS: [&str; 8] = [
        "",
        r#","bucket":null"#,
        r#","bucket":"DONE""#,
        r#","bucket":"LANDED""#,
        r#","bucket":"STALLED""#,
        r#","bucket":"CHAT""#,
        r#","bucket":"PARKED""#,
        r#","bucket":"WORKING""#,
    ];
    const CLOSES: [&str; 4] = [
        "",
        r#","close":{"verdict":"now"}"#,
        r#","close":{"verdict":"keep"}"#,
        r#","close":{}"#,
    ];
    const SENTS: [&str; 4] = [
        "",
        r#","close_sent":true"#,
        r#","close_sent":false"#,
        r#","close_sent":null"#,
    ];
    const ASKS: [&str; 4] = [
        "",
        r#","own_asks":0"#,
        r#","own_asks":2"#,
        r#","own_asks":null"#,
    ];
    const KEEPS: [&str; 7] = [
        "",
        r#","in_manual_mode":true"#,
        r#","in_manual_mode":"yes""#,
        r#","labels":["stay"]"#,
        r#","labels":["x","manual"]"#,
        r#","labels":["other"]"#,
        r#","labels":null"#,
    ];
    const RUNS: [&str; 5] = [
        "",
        r#","harness":"opencode","session_id":"ses_eval9""#,
        r#","harness":"opencode","session_id":"ses_other""#,
        r#","harness":"claude","session_id":"ses_eval9""#,
        r#","harness":"opencode""#,
    ];

    fn fixture_rows() -> Vec<String> {
        let mut rows = Vec::new();
        for b in BUCKETS {
            for c in CLOSES {
                for t in SENTS {
                    for a in ASKS {
                        let i = rows.len();
                        let (k, g) = (KEEPS[i % KEEPS.len()], RUNS[i % RUNS.len()]);
                        rows.push(format!(r#"{{"i":{i}{b}{c}{t}{a}{k}{g}}}"#));
                    }
                }
            }
        }
        rows
    }

    /// The jq the bash reads: the entry's FIN_JQ, CLOSE_NUDGE_JQ and GATEWAY_RUN_JQ, and kept.jq.
    fn bash_predicates() -> String {
        let entry = include_str!("../../../fleet-shepherd/fleet-shepherd");
        // A single-quoted bash value runs to the next quote: jq text with none in it.
        let var = |name: &str| {
            let head = format!("\n{name}='");
            let at = entry
                .find(&head)
                .unwrap_or_else(|| panic!("{name} left the entry"))
                + head.len();
            let len = entry[at..].find('\'').unwrap();
            entry[at..at + len].to_string()
        };
        let kept_jq: Vec<&str> = include_str!("../../../../lib/kept.jq")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect();
        format!(
            "{} {} {} {}",
            var("FIN_JQ"),
            var("CLOSE_NUDGE_JQ"),
            kept_jq.join("\n"),
            var("GATEWAY_RUN_JQ")
        )
    }

    /// Each row's `[finished, close_nudge, kept, gateway_run]` as the bash's jq reads it.
    fn jq_answers(rows: &[String]) -> Vec<String> {
        use std::io::Write;
        let text = format!(
            r#"{{"vocab":{{"finished":["DONE","LANDED"]}},"sessions":[{}]}}"#,
            rows.join(",")
        );
        let prog = format!(
            "{} .sessions[] | [finished, close_nudge, kept, gateway_run] | @json",
            bash_predicates()
        );
        let mut jq = crate::spawn(
            std::process::Command::new("jq")
                .args(["-r", &prog])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped()),
        )
        .expect("jq runs");
        jq.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        let out = jq.wait_with_output().unwrap();
        assert!(out.status.success(), "jq failed on the fixture");
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    /// finished, close_nudge, kept and gateway_run keep a jq form that check.sh and pass.sh read
    /// until P22 moves those libs here and deletes it. Every fixture row must read the same from both.
    #[test]
    fn the_predicates_agree_with_the_jq_the_bash_still_reads() {
        let rows = fixture_rows();
        let want = jq_answers(&rows);
        let d = doc(&rows.join(","));
        assert_eq!(want.len(), d.sessions().len());
        for (r, want) in d.sessions().iter().zip(want) {
            let nudge = d
                .close_nudge(r)
                .map_or("null".to_string(), |n| format!("\"{n}\""));
            let got = format!("[{},{nudge},{},{}]", d.finished(r), kept(r), gateway_run(r));
            assert_eq!(got, want, "row {}", r.to_json());
        }
    }

    #[test]
    fn a_fact_is_written_as_its_ledger_line_keeps_it() {
        assert_eq!(fact(&row(r#"{"fact":"a\tb\nc"}"#)), "a b c");
        assert_eq!(fact(&row(r#"{}"#)), "-");
        assert_eq!(fact(&row(r#"{"fact":7}"#)), "7");
        assert_eq!(fact(&row(r#"{"fact":"x\\y"}"#)), "x\\\\y");
        assert_eq!(clean(&row(r#""a\tb""#)), None);
        assert_eq!(clean(&row(r#""""#)), None);
        assert_eq!(clean(&row(r#""ok""#)), Some("ok"));
    }
}
