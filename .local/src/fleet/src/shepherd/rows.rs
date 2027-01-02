//! The state document's session rows as the shepherd reads them: its predicates over a row (kept,
//! finished, close_nudge, needs_nudge, takeover_row ...), one home each, and the field forms a due
//! line and a ledger line print.

use agent_core::asks::none_its_own;
use fleet_base::json::{num, Value};

/// The state document's rows and its `vocab.finished` buckets.
pub struct Doc {
    pub doc: Value,
    pub fin: Vec<String>,
}

impl Doc {
    pub fn read(path: &std::path::Path) -> Option<Doc> {
        let doc = fleet_base::json::parse(&std::fs::read_to_string(path).ok()?)?;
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

    pub fn finished(&self, r: &Value) -> bool {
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

    /// `held`: a DONE or LANDED row the close flow keeps for work left here (`close.left`, set by
    /// fleet-sessions' unlanded, only-item and held steps), so it is nudged though its bucket reason
    /// names the plan, not the item that keeps it open (2026-11-19: agent-29 sat LANDED on its
    /// running item, never nudged).
    pub fn held(&self, r: &Value) -> bool {
        self.finished(r) && r.at("close").at("left").truthy()
    }

    /// `needs_nudge`: a NEEDS row not yet nudged for its fact, not the human's and not the close
    /// flow's, holding an ask its session filed, the session idle `needs_min` or more (idle time,
    /// not the ask's age). A dialog or plan approval holds no ask of its own; one carrying on past
    /// its ask is overdue's, which keys the same fact slot. A row whose every ask the human parked
    /// (parked_asks, ar-7872) waits on the human's later step: no nudge, nor one that waits on others'
    /// asks (`others_ask`).
    pub fn needs_nudge(&self, r: &Value, needs_min: i64) -> bool {
        let count = |k: &str| n(r.at(k)) as i64;
        s(r.at("bucket")) == "NEEDS"
            && !r.at("nudged").truthy()
            && !r.at("close_sent").truthy()
            && !kept(r)
            && self.close_nudge(r).is_none()
            && !s(r.at("reason")).ends_with("carrying on")
            && !none_its_own(count("asks"), count("parked_asks"), 0)
            && !others_ask(r)
            && n(r.at("own_asks")) > 0.0
            && s(r.at("activity")) == "idle"
            && n(r.at("idle_min")) >= needs_min as f64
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
pub fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// `kept`: the one definition of a session the human keeps (manual mode, or a `manual` or `stay`
/// label): the shepherd sends it no nudge and takes none over, fleet-bench samples it held.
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

/// `others_ask`: every ask the row waits on that the human has not parked was filed by a session outside its
/// item (outside_asks, ar-13235), which alone can drop or reroute it. A conflict of its own PR beside the ask is
/// still its own to fix.
fn others_ask(r: &Value) -> bool {
    let count = |k: &str| n(r.at(k)) as i64;
    count("outside_asks") > 0
        && none_its_own(count("asks"), count("parked_asks"), count("outside_asks"))
        && !s(r.at("reason")).contains("conflicts with its base branch")
}

/// `gateway_run`: a headless opencode eval, which no nudge reaches.
pub fn gateway_run(r: &Value) -> bool {
    s(r.at("harness")) == "opencode" && s(r.at("session_id")).starts_with("ses_eval")
}

/// `ask_wait`: a NEEDS row waiting on its own pending ask (fleet-sessions' reason `N pending
/// ask(s)`), keyed on the reason, not own_asks: a session held in a dialog can hold an ask too, and
/// the dialog is still the human's to hear about. The ask is the human's on the asks board, so the
/// shepherd escalates no such row and probes none for a limit (ar-2763).
pub fn ask_wait(r: &Value) -> bool {
    s(r.at("bucket")) == "NEEDS" && s(r.at("reason")).contains("pending ask")
}

/// `.x // ""` printed: empty for a missing, null or false value, else jq's `tostring`.
pub fn or_empty(v: &Value) -> String {
    or(v, "")
}

/// `(v // d) | tostring`.
pub fn or(v: &Value, d: &str) -> String {
    match v {
        Value::Null | Value::Bool(false) => d.to_string(),
        v => tostring(v),
    }
}

/// `ptag`: a row's tmux pane id as " [%37]" beside its target. The window index renumbers when an
/// earlier window closes, the pane id stays (2026-11-12), so a due line's key holds the pane.
pub fn ptag(r: &Value) -> String {
    match or_empty(r.at("pane")) {
        p if p.is_empty() => String::new(),
        p => format!(" [{p}]"),
    }
}

/// The pane form of a row's ref: `<target's head>/<pane>`, else its target.
pub fn say_ref(r: &Value) -> String {
    match or_empty(r.at("pane")) {
        p if p.is_empty() => s(r.at("target")).to_string(),
        p => format!("{}/{p}", s(r.at("target")).split('/').next().unwrap_or("")),
    }
}

/// `say_tail`: `; then: fleet-shepherd say <ref> ...` for a fleet worker's row (`host` set), ""
/// for this machine's: ListAgents lists no worker session, so a pass's SendMessage to one reached
/// nothing while its mark claimed the nudge (ar-3987).
pub fn say_tail(r: &Value) -> String {
    if or_empty(r.at("host")).is_empty() {
        String::new()
    } else {
        format!("; then: fleet-shepherd say {} \"<the nudge>\"", say_ref(r))
    }
}

/// `move_cmd`: the claude-acct move a limit line prints, without its --to. A worker's row moves
/// on the worker over fleet-host-run, aimed at <server>/<session>: its <host>@ target names no
/// tmux server here (ar-8762).
pub fn move_cmd(r: &Value) -> String {
    let t = s(r.at("target"));
    let host = or_empty(r.at("host"));
    if host.is_empty() {
        return format!("claude-acct move {t}");
    }
    let bare = match t.find('@') {
        Some(i) if !t[..i].contains('/') => &t[i + 1..],
        _ => t,
    };
    format!("fleet-host-run {host} claude-acct move {bare}")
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
            doc: fleet_base::json::parse(&text).unwrap(),
        }
    }

    fn row(t: &str) -> Value {
        fleet_base::json::parse(t).unwrap()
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

    #[test]
    fn the_due_line_forms_read_pane_host_and_target() {
        let w = row(r#"{"target":"razer@hub/lab-a:1","pane":"%7","host":"razer"}"#);
        assert_eq!(ptag(&w), " [%7]");
        assert_eq!(
            say_tail(&w),
            "; then: fleet-shepherd say razer@hub/%7 \"<the nudge>\""
        );
        assert_eq!(
            move_cmd(&w),
            "fleet-host-run razer claude-acct move hub/lab-a:1"
        );
        let h = row(r#"{"target":"hub/x:2","pane":""}"#);
        assert_eq!((ptag(&h), say_tail(&h)), (String::new(), String::new()));
        assert_eq!(move_cmd(&h), "claude-acct move hub/x:2");
        assert_eq!(say_ref(&h), "hub/x:2");
    }

    #[test]
    fn needs_nudge_wants_an_idle_unnudged_row_on_its_own_ask() {
        let d = doc("");
        let base = r#""bucket":"NEEDS","own_asks":1,"activity":"idle","idle_min":130"#;
        assert!(d.needs_nudge(&row(&format!("{{{base}}}")), 120));
        assert!(
            !d.needs_nudge(&row(&format!("{{{base}}}")), 140),
            "not idle long enough"
        );
        for extra in [
            r#""nudged":true"#,
            r#""reason":"1 pending ask, carrying on""#,
            r#""parked_asks":2,"asks":2"#,
            r#""labels":["stay"]"#,
            r#""outside_asks":1,"asks":1"#,
            r#""outside_asks":1,"parked_asks":1,"asks":2"#,
        ] {
            assert!(
                !d.needs_nudge(&row(&format!("{{{base},{extra}}}")), 120),
                "{extra}"
            );
        }
        // A conflicting own PR beside the ask is a fresh fact (not nudged yet): the row is due its nudge.
        let conflict = format!(
            r#"{{{base},"reason":"NEEDS 1 pending ask(s), PR #9 conflicts with its base branch","pr_state":"OPEN","conflicts":true}}"#
        );
        assert!(d.needs_nudge(&row(&conflict), 120));
        // Another session's ask beside one of its own, or beside its own PR's conflict, leaves it its nudge.
        for extra in [
            r#""outside_asks":1,"asks":2"#,
            r#""outside_asks":1,"asks":1,"reason":"1 pending ask(s), PR #9 conflicts with its base branch""#,
        ] {
            let r = row(&format!("{{{base},{extra}}}"));
            assert!(d.needs_nudge(&r, 120), "{extra}");
        }
        assert!(ask_wait(&row(&conflict)));
        assert!(ask_wait(&row(
            r#"{"bucket":"NEEDS","reason":"2 pending asks"}"#
        )));
        assert!(d.held(&row(r#"{"bucket":"DONE","close":{"left":"item"}}"#)));
        assert!(!d.held(&row(r#"{"bucket":"WORKING","close":{"left":"item"}}"#)));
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

    #[test]
    fn only_an_opencode_eval_is_a_gateway_run() {
        let run = |harness: &str, sid: &str| {
            let r = format!(r#"{{"harness":"{harness}","session_id":"{sid}"}}"#);
            gateway_run(&fleet_base::json::parse(&r).unwrap())
        };
        assert!(run("opencode", "ses_eval1"));
        assert!(!run("opencode", "ses_1"));
        assert!(!run("claude", "ses_eval1"));
    }
}
