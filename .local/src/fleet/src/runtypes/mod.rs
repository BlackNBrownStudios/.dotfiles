//! The shared run-mode reader (`DISPATCH_RUN_TYPES`, run-types.json): a harness's run type, end
//! classifier and liveness witness, the mode an item is, the type a judge owns, and whether a mode
//! lists an end as outside the model. The schema's one check is [`check`]; fleet-dispatch's bash asks
//! both through `fleet-dispatch store` (dispatch/profiles.rs), and a file these readers cannot use is
//! refused here.

pub mod check;

use crate::ask::sys::{run, Opt};
use fleet_base::json::Value;

pub struct RunTypes {
    file: String,
    types: Vec<(String, Value)>,
}

impl RunTypes {
    pub fn load(file: &str) -> Result<RunTypes, String> {
        let bad = |why: &str| format!("run-types: {file} {why}");
        let text =
            std::fs::read_to_string(file).map_err(|e| bad(&format!("cannot be read: {e}")))?;
        RunTypes::parse(file, &text).ok_or_else(|| bad("has no run_types object of profiles"))
    }

    pub(crate) fn parse(file: &str, text: &str) -> Option<RunTypes> {
        let Value::Obj(types) = fleet_base::json::parse(text)?.at("run_types").clone() else {
            return None;
        };
        types
            .iter()
            .all(|(_, t)| matches!(t, Value::Obj(_)))
            .then(|| RunTypes {
                file: file.to_string(),
                types,
            })
    }

    fn kind<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a (String, Value)> + 'a {
        self.types
            .iter()
            .filter(move |(_, t)| t.at("kind").as_str() == Some(k))
    }

    /// The harness type that lists `h`, the default type for none; None for one no profile takes.
    pub fn harness_type(&self, h: &str) -> Option<&Value> {
        self.harness_entry(h).map(|(_, t)| t)
    }

    fn harness_entry(&self, h: &str) -> Option<&(String, Value)> {
        self.kind("harness").find(|(_, t)| {
            if h.is_empty() {
                t.at("default").truthy()
            } else {
                t.at("harnesses")
                    .items()
                    .iter()
                    .any(|x| x.as_str() == Some(h))
            }
        })
    }

    /// The type that watches a run of `agent`: its own, else its launcher's (a map entry like
    /// lazer-reserve, launched by claude-lazer, behaves as the launcher's profile).
    fn watch_type(&self, agent: &str, launcher: &str) -> Option<&Value> {
        self.watch_entry(agent, launcher).map(|(_, t)| t)
    }

    /// The name of [`Self::watch_type`]'s profile: the run type a log line names a run by.
    pub fn watch_type_name(&self, agent: &str, launcher: &str) -> Option<&str> {
        self.watch_entry(agent, launcher).map(|(k, _)| k.as_str())
    }

    fn watch_entry(&self, agent: &str, launcher: &str) -> Option<&(String, Value)> {
        self.harness_entry(agent).or_else(|| {
            (!launcher.is_empty())
                .then(|| self.harness_entry(launcher))
                .flatten()
        })
    }

    /// run_liveness: the witness a run of `agent` is judged gone by (`panel`, `process`, `none`);
    /// `none` for an agent no profile takes.
    pub fn liveness(&self, agent: &str, launcher: &str) -> String {
        self.watch_type(agent, launcher)
            .and_then(|t| t.at("liveness").as_str())
            .unwrap_or("none")
            .to_string()
    }

    /// The pgrep pattern of the processes a live run of `agent` leaves; None for a type with none.
    pub fn process_match(&self, agent: &str, launcher: &str) -> Option<String> {
        self.watch_type(agent, launcher)
            .and_then(|t| t.at("process_match").as_str())
            .filter(|p| !p.is_empty())
            .map(str::to_string)
    }

    /// run_type_end_classifier: the `end_classifier` of the harness type that lists `h` (the
    /// default type for none), as text; None for `none` or a harness no profile takes.
    pub fn end_classifier(&self, h: &str) -> Option<String> {
        let c = match self.harness_type(h)?.at("end_classifier") {
            Value::Str(s) => s.clone(),
            Value::Null => "null".to_string(),
            v => v.to_json(),
        };
        (c != "none").then_some(c)
    }

    /// The first mode whose `item_match` filter jq finds true of the item, in
    /// file order; None for an item that is no mode's. The filter runs in parentheses, the position
    /// check::check compiled it in.
    pub fn item_mode(&self, item: &str) -> Option<&str> {
        let it = format!("{item}\n");
        self.kind("mode")
            .find(|(k, _)| {
                let f = self.mode_filter(k);
                let o = Opt {
                    stdin: Some(&it),
                    ..Opt::silent()
                };
                run(&["jq", "-e", &f], &o).ok()
            })
            .map(|(k, _)| k.as_str())
    }

    /// The item is a mode's and that mode lists `end` in `outside_ends`.
    pub fn item_outside_end(&self, item: &str, end: &str) -> bool {
        let Some(k) = self.item_mode(item) else {
            return false;
        };
        let end = if end.is_empty() { "none" } else { end };
        self.outside_ends(k).contains(&end)
    }

    /// A run type's `outside_ends`: the ends that say nothing about its model.
    pub fn outside_ends(&self, run_type: &str) -> Vec<&str> {
        let t = self.types.iter().find(|(k, _)| k == run_type);
        t.map(|(_, t)| {
            t.at("outside_ends")
                .items()
                .iter()
                .filter_map(Value::as_str)
                .collect()
        })
        .unwrap_or_default()
    }

    /// The first run type whose `judged_by` is `judge`.
    pub fn by_judge(&self, judge: &str) -> Option<&str> {
        let mut types = self.types.iter();
        types
            .find(|(_, t)| t.at("judged_by").as_str() == Some(judge))
            .map(|(k, _)| k.as_str())
    }

    /// Evaluate a named mode independently of profile ordering. The expression is profile data,
    /// so jq remains its interpreter; Rust owns lookup and every caller uses this reader.
    /// A missing mode fails when evaluated, preserving empty streams and empty selections.
    pub fn mode_filter(&self, mode: &str) -> String {
        self.kind("mode")
            .find(|(k, _)| k == mode)
            .map(|(_, t)| format!("({})", t.at("item_match").text()))
            .unwrap_or_else(|| {
                let message = Value::Str(format!("run-types: no mode {mode}")).to_json();
                format!("error({message})")
            })
    }

    /// Annotate the input stream without buffering the queue in memory.
    pub fn annotate(&self, mode: &str) -> Result<i32, String> {
        let filter = format!(". + {{canary: {}}}", self.mode_filter(mode));
        fleet_base::status(std::process::Command::new("jq").args(["-c", &filter]))
            .map(|s| s.code().unwrap_or(1))
            .map_err(|e| format!("run-types: jq: {e}"))
    }

    /// Matching indices of one array, evaluated in one process. A bad filter fails the read.
    pub fn mode_indices(&self, mode: &str, items: &Value) -> Result<Value, String> {
        let filter = format!(
            "[to_entries[] | select(.value | {}) | .key]",
            self.mode_filter(mode)
        );
        let input = items.to_json();
        let answer = run(
            &["jq", "-c", &filter],
            &Opt {
                stdin: Some(&input),
                ..Opt::default()
            },
        );
        if !answer.ok() {
            return Err(format!(
                "run-types: {mode} match failed (exit {})",
                answer.code
            ));
        }
        fleet_base::json::parse(answer.out.trim())
            .ok_or_else(|| "run-types: jq returned no JSON".into())
    }

    pub fn file(&self) -> &str {
        &self.file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RT: &str = r#"{"run_types":{
      "claude":{"kind":"harness","default":true,"harnesses":["claude","lazer"],"end_classifier":"claude","liveness":"panel","process_match":""},
      "cloud":{"kind":"harness","default":false,"harnesses":["claude-cloud"],"end_classifier":"none","liveness":"none","process_match":""},
      "codex":{"kind":"harness","default":false,"harnesses":["codex"],"end_classifier":"codex","liveness":"process","process_match":"agent-codex (run|resume)"},
      "canary":{"kind":"mode","item_match":"(.from // \"\") == \"canary\"","outside_ends":["limit","cut"]},
      "trainee":{"kind":"mode","item_match":"(.trainee // \"\") != \"\"","outside_ends":["refused"]}}}"#;

    #[test]
    fn a_harness_takes_its_types_classifier_and_none_is_none() {
        let rt = RunTypes::parse("rt", RT).unwrap();
        assert_eq!(rt.end_classifier("lazer").as_deref(), Some("claude"));
        assert_eq!(rt.end_classifier("").as_deref(), Some("claude"));
        assert_eq!(rt.end_classifier("codex").as_deref(), Some("codex"));
        // NEGATIVE CONTROL: a type that says none, and a harness no profile takes
        assert_eq!(rt.end_classifier("claude-cloud"), None);
        assert_eq!(rt.end_classifier("ocfree"), None);
    }

    #[test]
    fn a_run_is_watched_as_its_own_type_or_its_launchers() {
        let rt = RunTypes::parse("rt", RT).unwrap();
        assert_eq!(rt.liveness("lazer", "lazer"), "panel");
        assert_eq!(rt.liveness("", ""), "panel");
        assert_eq!(rt.liveness("gotrain", "codex"), "process");
        assert_eq!(rt.liveness("claude-cloud", "claude-cloud"), "none");
        assert_eq!(
            rt.process_match("gotrain", "codex").as_deref(),
            Some("agent-codex (run|resume)")
        );
        // NEGATIVE CONTROL: a type watched by no process, and a harness no profile takes
        assert_eq!(rt.process_match("claude", "claude"), None);
        assert_eq!(rt.liveness("nobody-h", ""), "none");
        assert_eq!(rt.process_match("nobody-h", ""), None);
    }

    #[test]
    fn a_judge_names_its_run_type_and_one_no_profile_names_has_none() {
        let judged = RT.replace(
            r#""trainee":{"#,
            r#""trainee":{"judged_by":"trainee-review","#,
        );
        let rt = RunTypes::parse("rt", &judged).unwrap();
        assert_eq!(rt.by_judge("trainee-review"), Some("trainee"));
        assert_eq!(rt.by_judge("other"), None);
    }

    #[test]
    fn modes_use_profile_expressions_independently_of_file_order() {
        let rt = RunTypes::parse("rt", RT).unwrap();
        let items =
            fleet_base::json::parse(r#"[{"from":"canary","trainee":"yes"},{"trainee":"yes"},{}]"#)
                .unwrap();
        assert_eq!(rt.mode_indices("canary", &items).unwrap().to_json(), "[0]");
        assert_eq!(
            rt.mode_indices("trainee", &items).unwrap().to_json(),
            "[0,1]"
        );
        assert_eq!(
            rt.item_mode(r#"{"from":"canary","trainee":"yes"}"#),
            Some("canary")
        );
        assert!(rt.mode_indices("unknown", &items).is_err());
        assert_eq!(
            rt.mode_indices("unknown", &Value::Arr(vec![]))
                .unwrap()
                .to_json(),
            "[]"
        );
        let changed = RT.replace(r#"(.from // \"\") == \"canary\""#, "false");
        let changed = RunTypes::parse("changed", &changed).unwrap();
        assert_eq!(
            changed.mode_indices("canary", &items).unwrap().to_json(),
            "[]"
        );
    }

    #[test]
    fn invalid_mode_expressions_fail_instead_of_counting_zero() {
        let rt = RunTypes::parse(
            "rt",
            r#"{"run_types":{"bad":{"kind":"mode","item_match":"error(\"broken\")"}}}"#,
        )
        .unwrap();
        assert!(rt
            .mode_indices("bad", &Value::Arr(vec![Value::Null]))
            .is_err());
    }

    #[test]
    fn a_file_with_no_profiles_is_refused() {
        assert!(RunTypes::parse("rt", r#"{"run_types":{"a":{"kind":"mode"}}}"#).is_some());
        // NEGATIVE CONTROL
        assert!(RunTypes::parse("rt", r#"{"run_types":[]}"#).is_none());
        assert!(RunTypes::parse("rt", r#"{"run_types":{"a":3}}"#).is_none());
        assert!(RunTypes::parse("rt", "not json").is_none());
    }
}
