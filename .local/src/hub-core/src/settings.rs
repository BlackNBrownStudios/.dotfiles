//! The settings layer for the hub: every registry setting with its value in force and where it came
//! from (`settings --json`, which is `agent-core settings get`'s own answer, so the value shown is the value
//! claude-acct and dispatch use), and the one way to set or end an override from a page (`settings
//! set` and `settings end` are the only writers). This module checks what a request may carry against
//! the setting's registry type and bounds before it reaches their argv, and words the burn
//! allowance in force once for Costs > Limits on the hub TUI and agent-web. The settings page itself
//! (every key, its schedule and history) is `settings_page`. Spare and allowed points come from
//! claude-acct's textfile through `burn::Fleet`, so no formula is repeated here.

use std::borrow::Cow;

use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::burn::{Allowance as Named, Burn};
use crate::display::Shown;
use crate::session_actions::{argv as argv_of, Runner};

/// How far over the sustainable rate the fleet may burn, in percent: the setting Costs > Limits
/// shows and Settings > Fleet sets.
pub const ALLOWANCE_KEY: &str = "pace.BURN_OVER_PCT";

/// What the allowance loosens, said once under the section.
pub const NOTE: &str =
    "Loosens only committed: pace, reserve, 5-hour and capped still refuse on their own.";

/// The CLI the page runs.
const CLI: &str = "settings";

/// The one switch for "a person approves before work moves" (`who: human`, `off` by default). Every
/// view that shows the flow says when it is `on`; the stop itself is another reader's.
pub const HUMAN_IN_LOOP_KEY: &str = "human.in_loop";

/// Whether `human.in_loop` is `on` (`settings get`, the value in force). A value that cannot be read
/// is not drawn as on: the switch stays unstated, as it is when off.
pub fn human_in_loop(runner: &dyn Runner) -> bool {
    runner
        .run(&argv_of(&[CLI, "get", HUMAN_IN_LOOP_KEY]))
        .is_ok_and(|v| v.trim() == "on")
}

/// One setting as `settings --json` lists it: its registry row plus the value in force.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub key: String,
    /// The registry group it is listed under.
    #[serde(rename = "group")]
    pub group_id: String,
    #[serde(deserialize_with = "crate::display::read::name_opt")]
    pub label: Option<Shown>,
    /// `int`, `float`, `bool`, `enum`, `list`, or `locked`: a safety switch shown with its `reason`
    /// and `file` and changed only by a PR, never set here.
    #[serde(rename = "type")]
    pub kind: String,
    /// The value in force, typed; null when it could not be read.
    pub value: Value,
    pub default: Value,
    /// `default`, `override`, `window` or `malformed`.
    pub source: String,
    pub until: Option<i64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub values: Option<Vec<String>>,
    pub scope: Option<String>,
    pub reader: Option<String>,
    #[serde(deserialize_with = "crate::display::read::note_lines_opt")]
    pub description: Option<Shown>,
    /// The longer text behind the one-line `description`, shown on hover and in the opened row.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub detail: Option<Shown>,
    /// Why its default is what it is: the comment block above its line in its conf (`settings why`).
    #[serde(deserialize_with = "crate::display::read::note_lines_opt")]
    pub why: Option<Shown>,
    /// Who may set it: `human` (the CLI refuses an agent session) or `any`; none on a locked row.
    pub who: Option<String>,
    /// The `rules.jsonl` id that says why it has its `who`, or why it is locked.
    #[serde(rename = "rule")]
    pub rule_id: Option<String>,
    /// A locked row's code, the file a PR changes to change it.
    pub file: Option<String>,
    /// Why a locked row is locked.
    #[serde(deserialize_with = "crate::display::read::note_lines_opt")]
    pub reason: Option<Shown>,
}

impl Setting {
    pub fn locked(&self) -> bool {
        self.kind == "locked"
    }
}

/// One override or window not yet ended.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Row {
    pub key: String,
    pub value: Value,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub by: String,
    /// `in_force`, `upcoming` or `shadowed` (a standing override under a window).
    pub state: String,
}

/// `settings --json`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub now: i64,
    pub window_max_days: Option<u32>,
    /// Days after which a standing override is stale (`agent-core settings shell`'s `SETTINGS_STALE_DAYS`).
    pub stale_days: Option<u32>,
    pub settings: Vec<Setting>,
    pub schedule: Vec<Row>,
}

/// Read every setting. `settings` exits 1 when a value cannot be read yet still prints the list, so
/// that list is parsed; a start failure or any other exit is the error.
pub fn read(runner: &dyn Runner) -> Result<Settings, String> {
    read_argv(runner, argv_of(&[CLI, "--json"]))
}

fn read_argv(runner: &dyn Runner, argv: Vec<String>) -> Result<Settings, String> {
    let (code, out) = runner.output(&argv)?;
    if !matches!(code, 0 | 1) {
        return Err(format!("{CLI} exited {code}"));
    }
    serde_json::from_str(out.trim()).map_err(|e| {
        // An exit 1 with no list is `die`'s: its words are on stderr, which `output` drops, so
        // the same call through `run` brings them back.
        runner
            .run(&argv)
            .err()
            .unwrap_or_else(|| format!("{CLI} --json: {e}"))
    })
}

/// A value as the page words it: `400`, `0.07`, `true`, `a, b`, or `-` when it could not be read.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        v => v.to_string(),
    }
}

/// An epoch as `Tue 24 Nov 22:00`, local: a window runs up to a week, so the day is named.
pub fn at(epoch: i64) -> String {
    Local
        .timestamp_opt(epoch, 0)
        .single()
        .map_or("?".into(), |t| t.format("%a %d %b %H:%M").to_string())
}

/// A percent as the page words it: `400%`, or `-` when the value could not be read.
fn pct_text(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |v| format!("{v}%"))
}

/// `window to Tue 22:00`, `override` or `default`: where a value came from.
pub fn source_text(k: &Setting) -> String {
    match (k.source.as_str(), k.until) {
        ("window", Some(u)) => format!("window to {}", at(u)),
        ("" | "malformed", _) => "unreadable".into(),
        (s, _) => s.into(),
    }
}

/// A request to set a key: a standing override (no `until`) or a window.
#[derive(Clone, Debug, Default)]
pub struct Set {
    pub key: String,
    /// The value as the form sent it, checked against the key's type before it reaches the argv.
    pub to: String,
    /// `@<epoch>` or `YYYY-MM-DDTHH:MM` local, or empty for now.
    pub from: String,
    /// `@<epoch>` or `YYYY-MM-DDTHH:MM` local, or empty for a standing override.
    pub until: String,
}

/// A request to end a window (`from` is its start, as the schedule lists it) or, with no `from`,
/// the key's standing override.
#[derive(Clone, Debug, Default)]
pub struct End {
    pub key: String,
    pub from: Option<i64>,
}

/// A time as a form sends it: `@1795586400`, the epoch the browser worked out from its own clock
/// (the server's zone is not the browser's), or a local minute `2026-11-24T22:00`; nothing else
/// reaches `date -d`.
fn is_time(s: &str) -> bool {
    match s.strip_prefix('@') {
        Some(n) => (1..=11).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()),
        None => s.len() == 16 && NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").is_ok(),
    }
}

/// The setting `key` names: its registry row, or a runner's switch, which has no row
/// (`agent_core::settings::is_switch`). The CLI refuses the switch of a runner with no conf.
fn known<'a>(s: &'a Settings, key: &str) -> Result<Cow<'a, Setting>, String> {
    if let Some(k) = s.key(key) {
        return Ok(Cow::Borrowed(k));
    }
    if !agent_core::settings::is_switch(key) {
        return Err(format!("{key} is not a setting in the registry"));
    }
    Ok(Cow::Owned(Setting {
        key: key.into(),
        kind: "enum".into(),
        values: Some(agent_core::settings::SWITCH_VALUES.map(String::from).into()),
        ..Setting::default()
    }))
}

/// A decimal as `settings` takes it: digits, at most one inner point, an optional leading minus.
fn plain(v: &str, whole: bool) -> bool {
    let d = v.strip_prefix('-').unwrap_or(v);
    let (int, frac) = d.split_once('.').map_or((d, None), |(a, b)| (a, Some(b)));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    // no leading zero, as settings_type_ok: bash arithmetic reads 08 as a bad octal
    digits(int) && (int == "0" || !int.starts_with('0')) && frac.is_none_or(|f| !whole && digits(f))
}

/// What `k`'s type takes, in the words `settings` uses (`settings_type_words`).
fn words(k: &Setting) -> String {
    let vs = || k.values.clone().unwrap_or_default().join(", ");
    match k.kind.as_str() {
        "int" => "a whole number".into(),
        "float" => "a number".into(),
        "bool" => "true or false".into(),
        "enum" => format!("one of {}", vs()),
        "list" if k.values.is_some() => format!("a comma-separated list of {}", vs()),
        "list" => "a comma-separated list".into(),
        "locked" => format!(
            "no value: it is locked and changes only by a PR to {}",
            k.file.as_deref().unwrap_or("its file")
        ),
        _ => "a value its registry row cannot type".into(),
    }
}

/// Why `value` is not a value of `k`'s type inside its bounds, or Ok. The CLI checks the same, and
/// its words come back when it refuses; this check keeps a bad body from reaching its argv at all.
fn check(k: &Setting, value: &str) -> Result<(), String> {
    let in_values = |v: &str| {
        k.values
            .as_ref()
            .is_some_and(|vs| vs.iter().any(|x| x == v))
    };
    let ok = match k.kind.as_str() {
        "int" => plain(value, true),
        "float" => plain(value, false),
        "bool" => matches!(value, "true" | "false"),
        "enum" => in_values(value),
        "list" => {
            !value.is_empty()
                && !value.contains(['|', '\n'])
                && (k.values.is_none() || value.split(',').all(in_values))
        }
        _ => false,
    };
    if !ok {
        return Err(format!("{} takes {}, not '{value}'", k.key, words(k)));
    }
    if let Ok(v) = value.parse::<f64>() {
        if let Some(min) = k.min.filter(|m| v < *m) {
            return Err(format!("{value} is under {}'s min of {min}", k.key));
        }
        if let Some(max) = k.max.filter(|m| v > *m) {
            return Err(format!("{value} is over {}'s max of {max}", k.key));
        }
    }
    Ok(())
}

/// The argv of `settings set`, after the key is a setting ([`known`]), the value of its type and
/// inside its bounds, and the times epochs or minutes. The CLI checks the rest (the end in the
/// future, the span, an overlap) and its words come back as the answer.
pub fn set_argv(s: &Settings, req: &Set) -> Result<Vec<String>, String> {
    check(&*known(s, &req.key)?, &req.to)?;
    for (what, t) in [("from", &req.from), ("until", &req.until)] {
        if !t.is_empty() && !is_time(t) {
            return Err(format!(
                "{what} is not a time like @1795586400 or 2026-11-24T22:00"
            ));
        }
    }
    if req.until.is_empty() && !req.from.is_empty() {
        return Err("a start needs an end: a standing override starts now".into());
    }
    let mut a = argv_of(&[CLI, "set", &req.key, &req.to]);
    if !req.from.is_empty() {
        a.extend(["--from".into(), req.from.clone()]);
    }
    if !req.until.is_empty() {
        a.extend(["--until".into(), req.until.clone()]);
    }
    Ok(a)
}

/// The argv of `settings end`: the key must be a setting ([`known`]), and a window to end must be one the
/// schedule lists by that start.
pub(crate) fn end_argv(s: &Settings, e: &End) -> Result<Vec<String>, String> {
    known(s, &e.key)?;
    let mut a = argv_of(&[CLI, "end", &e.key]);
    if let Some(from) = e.from {
        if !s
            .schedule
            .iter()
            .any(|r| r.key == e.key && r.from == Some(from) && r.until.is_some())
        {
            return Err(format!(
                "{} has no window that starts at {}",
                e.key,
                at(from)
            ));
        }
        a.push(format!("@{from}"));
    }
    Ok(a)
}

/// The burn allowance in force, what it lets through and when it changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Allowance {
    pub key: Cow<'static, str>,
    /// `300%`, or `-` when unreadable.
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub in_force: Shown,
    /// `default`, `override` or `window to Tue 22:00`.
    pub source: String,
    /// The default, None when it is the value in force (its source says `default` already).
    #[serde(default, deserialize_with = "crate::display::read::chip_opt")]
    pub default: Option<Shown>,
    /// `ok`, `warn` (burning over the sustainable rate, within the allowance) or `bad` (over the
    /// allowance): the one verdict both surfaces draw for the burn figure beside it.
    pub level: Cow<'static, str>,
    /// claude-acct's figures predate the value in force (`burn::Allowance::lagging`).
    pub lagging: bool,
    pub allowed: Option<f64>,
    pub sustain: Option<f64>,
    pub burn: Option<f64>,
    pub spare: Option<u32>,
    /// When claude-acct wrote the spare and allowed figures: they lag a change by its timer.
    pub as_of: Option<i64>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub note: Shown,
}

/// What a surface draws; `error` says so when `settings` could not be read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    pub allowance: Option<Allowance>,
}

fn level(allowed: Option<f64>, sustain: f64, burn: Option<f64>) -> &'static str {
    match burn {
        Some(b) if allowed.is_some_and(|a| b > a) => "bad",
        Some(b) if sustain > 0.0 && b > sustain => "warn",
        _ => "ok",
    }
}

impl Settings {
    fn key(&self, k: &str) -> Option<&Setting> {
        self.settings.iter().find(|x| x.key == k)
    }

    /// The headline's words for the allowance, None when the key is unreadable.
    pub fn named(&self) -> Option<Named> {
        let k = self.key(ALLOWANCE_KEY)?;
        let pct = k.value.as_f64()?;
        let source = match (k.source.as_str(), k.until) {
            ("window", Some(u)) => format!("to {}", at(u)),
            (s, _) => s.to_string(),
        };
        Some(Named {
            pct,
            source,
            lagging: false,
        })
    }
}

/// The allowance view from one read and the Burn section it sits beside.
pub fn view(s: Result<Settings, String>, burn: &Burn) -> View {
    let s = match s {
        Ok(s) => s,
        Err(error) => {
            return View {
                error: Some(Shown::note(&error)),
                ..View::default()
            }
        }
    };
    let f = &burn.fleet;
    let allowance = s.key(ALLOWANCE_KEY).map(|k| Allowance {
        key: ALLOWANCE_KEY.into(),
        in_force: Shown::chip(&pct_text(&k.value)),
        source: source_text(k),
        default: (k.source != "default").then(|| Shown::chip(&pct_text(&k.default))),
        level: level(f.allowed, f.sustain, burn.stale.is_none().then_some(f.burn)).into(),
        lagging: burn.allowance.as_ref().is_some_and(|a| a.lagging),
        allowed: f.allowed,
        sustain: (f.sustain > 0.0).then_some(f.sustain),
        burn: burn.stale.is_none().then_some(f.burn),
        spare: f.spare,
        as_of: f.as_of,
        note: Shown::note(NOTE),
    });
    View {
        error: None,
        allowance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_in_loop_reads_the_value_in_force_and_only_on_is_on() {
        struct Says(Result<String, String>);
        impl Runner for Says {
            fn run(&self, argv: &[String]) -> Result<String, String> {
                assert_eq!(argv, ["settings", "get", "human.in_loop"]);
                self.0.clone()
            }
        }
        assert!(human_in_loop(&Says(Ok("on\n".into()))));
        assert!(!human_in_loop(&Says(Ok("off\n".into()))));
        assert!(!human_in_loop(&Says(Err("settings exited 1".into()))));
    }

    const JSON: &str = r#"{"now":1795516600,"window_max_days":7,"overrides":"/x",
        "settings":[
          {"key":"pace.PACE_SLACK_PCT","group":"pace","type":"int","value":5,"default":5,"source":"default","until":null,"min":0,"max":50},
          {"key":"dispatch.MAX_LOAD","group":"dispatch","type":"float","value":0.07,"default":0.07,"source":"default","until":null,"min":0,"max":1},
          {"key":"pace.BURN_OVER_PCT","group":"pace","type":"int","value":300,"default":400,"source":"window","until":1795586400,"min":0,"max":1000},
          {"key":"runner.shepherd.ENABLED","group":"runner","type":"bool","value":true,"default":true,"source":"default"},
          {"key":"dispatch.MODE","group":"dispatch","type":"enum","value":"run","default":"run","source":"default","values":["run","hold"]},
          {"key":"hook.release-guard.MODE","group":"hook","type":"locked","value":null,"default":null,"source":"locked","rule":"hook-release-guard","file":".claude/hooks/release-guard.py","reason":"A pushed tag cannot be taken back."}],
        "schedule":[
          {"key":"pace.BURN_OVER_PCT","value":300,"from":1795516000,"until":1795586400,"by":"agent-web","state":"in_force"},
          {"key":"pace.BURN_OVER_PCT","value":200,"from":1795700000,"until":1795800000,"by":"hand","state":"upcoming"}]}"#;

    fn conf() -> Settings {
        serde_json::from_str(JSON).unwrap()
    }

    fn set_of(key: &str, value: &str, from: &str, until: &str) -> Set {
        Set {
            key: key.into(),
            to: value.into(),
            from: from.into(),
            until: until.into(),
        }
    }

    const B: &str = "pace.BURN_OVER_PCT";

    #[test]
    fn a_window_and_a_standing_override_become_the_cli_argv() {
        let c = conf();
        let w = set_argv(&c, &set_of(B, "300", "", "2026-11-24T22:00")).unwrap();
        assert_eq!(
            w,
            ["settings", "set", B, "300", "--until", "2026-11-24T22:00"]
        );
        let w = set_argv(
            &c,
            &set_of(
                "dispatch.MAX_LOAD",
                "0.5",
                "2026-11-24T09:00",
                "2026-11-24T18:00",
            ),
        )
        .unwrap();
        assert_eq!(w.len(), 8);
        let s = set_argv(&c, &set_of(B, "200", "", "")).unwrap();
        assert_eq!(s, ["settings", "set", B, "200"]);
    }

    #[test]
    fn a_locked_key_takes_no_value_and_its_end_is_left_to_the_cli_which_refuses_and_logs_it() {
        let c = conf();
        let k = "hook.release-guard.MODE";
        assert_eq!(
            set_argv(&c, &set_of(k, "off", "", "")).unwrap_err(),
            "hook.release-guard.MODE takes no value: it is locked and changes only by a PR to .claude/hooks/release-guard.py, not 'off'"
        );
        let end = End {
            key: k.into(),
            from: None,
        };
        assert_eq!(end_argv(&c, &end).unwrap(), ["settings", "end", k]);
        // negative control: a settable key in the same registry still builds its argv
        assert!(set_argv(&c, &set_of("dispatch.MODE", "hold", "", "")).is_ok());
    }

    #[test]
    fn a_time_may_be_the_epoch_the_browser_worked_out_from_its_own_clock() {
        let c = conf();
        let w = set_argv(&c, &set_of(B, "300", "@1795516000", "@1795586400")).unwrap();
        assert_eq!(w[4..], ["--from", "@1795516000", "--until", "@1795586400"]);
        for bad in ["@", "@-5", "@12x", "@123456789012", "@ 5"] {
            assert!(set_argv(&c, &set_of(B, "300", "", bad)).is_err(), "{bad}");
        }
    }

    /// `settings --json` that dies with no list: exit 1, its words on stderr only.
    struct Dies;

    impl Runner for Dies {
        fn run(&self, _: &[String]) -> Result<String, String> {
            Err("settings: cannot read the settings registry /x".into())
        }
        fn output(&self, _: &[String]) -> Result<(i32, String), String> {
            Ok((1, String::new()))
        }
    }

    #[test]
    fn a_read_that_dies_with_no_list_says_what_the_cli_said() {
        assert_eq!(
            read(&Dies).unwrap_err(),
            "settings: cannot read the settings registry /x"
        );
    }

    #[test]
    fn the_allowance_level_is_one_verdict_over_the_allowed_and_sustainable_rates() {
        assert_eq!(level(Some(5.5), 1.37, Some(4.5)), "warn");
        assert_eq!(level(Some(4.0), 1.37, Some(4.5)), "bad");
        assert_eq!(level(Some(5.5), 1.37, Some(1.0)), "ok");
        assert_eq!(
            level(None, 1.37, Some(4.5)),
            "warn",
            "no allowed figure: the sustainable line"
        );
        assert_eq!(
            level(Some(4.0), 1.37, None),
            "ok",
            "a stale textfile has no burn to judge"
        );
    }

    #[test]
    fn a_value_of_each_type_inside_its_bounds_reaches_argv() {
        let c = conf();
        for (k, v) in [
            ("pace.PACE_SLACK_PCT", "0"),
            ("pace.PACE_SLACK_PCT", "50"),
            ("dispatch.MAX_LOAD", "0.25"),
            ("runner.shepherd.ENABLED", "false"),
            ("dispatch.MODE", "hold"),
        ] {
            assert!(set_argv(&c, &set_of(k, v, "", "")).is_ok(), "{k} {v}");
        }
    }

    #[test]
    fn a_runners_switch_with_no_row_is_set_and_ended_and_takes_only_yes_or_no() {
        let c = conf();
        let k = "runner.dream.ENABLED";
        assert_eq!(
            set_argv(&c, &set_of(k, "no", "", "")).unwrap(),
            ["settings", "set", k, "no"]
        );
        let end = End {
            key: k.into(),
            from: None,
        };
        assert_eq!(end_argv(&c, &end).unwrap(), ["settings", "end", k]);
        assert!(set_argv(&c, &set_of(k, "off", "", ""))
            .unwrap_err()
            .contains("takes one of yes, no"));
        for bad in ["runner..ENABLED", "runner.a/b.ENABLED", "runner.dream.NOPE"] {
            assert!(set_argv(&c, &set_of(bad, "no", "", ""))
                .unwrap_err()
                .contains("not a setting"));
        }
    }

    #[test]
    fn a_bad_key_value_or_time_never_reaches_argv() {
        let c = conf();
        for (s, why) in [
            (set_of("NOPE", "5", "", ""), "not a setting"),
            (set_of("BURN_OVER_PCT", "5", "", ""), "not a setting"),
            (set_of("--until", "5", "", ""), "not a setting"),
            (set_of(B, "1001", "", ""), "over pace.BURN_OVER_PCT's max"),
            (set_of(B, "-1", "", ""), "under pace.BURN_OVER_PCT's min"),
            (set_of(B, "1.5", "", ""), "takes a whole number"),
            (set_of(B, "1e3", "", ""), "takes a whole number"),
            (set_of(B, "010", "", ""), "takes a whole number"),
            (set_of(B, "", "", ""), "takes a whole number"),
            (
                set_of("dispatch.MAX_LOAD", "1.2.3", "", ""),
                "takes a number",
            ),
            (set_of("dispatch.MAX_LOAD", ".5", "", ""), "takes a number"),
            (
                set_of("runner.shepherd.ENABLED", "yes", "", ""),
                "takes true or false",
            ),
            (
                set_of("dispatch.MODE", "off", "", ""),
                "takes one of run, hold",
            ),
            (
                set_of(B, "300", "", "tomorrow 22:00"),
                "until is not a time",
            ),
            (
                set_of(B, "300", "-x", "2026-11-24T22:00"),
                "from is not a time",
            ),
            (set_of(B, "300", "2026-11-24T09:00", ""), "needs an end"),
            (
                set_of(B, "300", "", "2026-13-24T22:00"),
                "until is not a time",
            ),
        ] {
            let e = set_argv(&c, &s).unwrap_err();
            assert!(e.contains(why), "{s:?}: {e}");
        }
    }

    #[test]
    fn an_end_names_a_window_the_schedule_lists_or_the_standing_override() {
        let c = conf();
        let e = |key: &str, from| End {
            key: key.into(),
            from,
        };
        assert_eq!(
            end_argv(&c, &e(B, Some(1795516000))).unwrap(),
            ["settings", "end", B, "@1795516000"]
        );
        assert_eq!(end_argv(&c, &e(B, None)).unwrap(), ["settings", "end", B]);
        assert!(end_argv(&c, &e(B, Some(5)))
            .unwrap_err()
            .contains("no window that starts"));
        assert!(end_argv(&c, &e("NOPE", None))
            .unwrap_err()
            .contains("not a setting"));
    }

    #[test]
    fn the_view_words_the_allowance_in_force_and_what_it_lets_through() {
        let mut burn = Burn::default();
        burn.fleet.burn = 5.1;
        burn.fleet.sustain = 2.1;
        burn.fleet.allowed = Some(6.3);
        burn.fleet.spare = Some(3);
        let v = view(Ok(conf()), &burn);
        crate::assert_reads_back(&v);
        let a = v.allowance.unwrap();
        assert_eq!(
            (a.in_force.text(), a.default.as_ref().map(Shown::text)),
            ("300%", Some("400%"))
        );
        assert_eq!(a.source, format!("window to {}", at(1795586400)));
        assert_eq!((&*a.level, a.lagging), ("warn", false));
        assert_eq!((a.allowed, a.spare), (Some(6.3), Some(3)));
    }

    #[test]
    fn a_default_in_force_names_the_default_as_its_source() {
        let c: Settings = serde_json::from_str(
            r#"{"settings":[{"key":"pace.BURN_OVER_PCT","group":"pace","type":"int","value":400,"default":400,"source":"default","max":1000}]}"#,
        )
        .unwrap();
        let a = view(Ok(c.clone()), &Burn::default()).allowance.unwrap();
        assert_eq!(a.source, "default");
        // Its source says default, so the default is not said a second time ("400% (default)").
        assert_eq!(a.default, None);
        let n = c.named().unwrap();
        assert_eq!((n.pct, n.source.as_str()), (400.0, "default"));
    }

    #[test]
    fn an_unreadable_value_reads_as_a_dash_and_unreadable() {
        let c: Settings = serde_json::from_str(
            r#"{"settings":[{"key":"pace.BURN_OVER_PCT","group":"pace","type":"int","value":null,"default":400,"source":"malformed"}]}"#,
        )
        .unwrap();
        let a = view(Ok(c.clone()), &Burn::default()).allowance.unwrap();
        assert_eq!((a.in_force.text(), a.source.as_str()), ("-", "unreadable"));
        assert!(c.named().is_none());
    }

    #[test]
    fn a_failed_read_is_the_views_error_and_never_an_empty_all_clear() {
        let v = view(Err("settings: boom".into()), &Burn::default());
        assert_eq!(v.error.as_ref().map(Shown::text), Some("settings: boom"));
        assert!(v.allowance.is_none());
    }

    #[test]
    fn the_window_to_a_time_is_in_the_headline_words() {
        let n = conf().named().unwrap();
        assert_eq!(n.pct, 300.0);
        assert_eq!(n.source, format!("to {}", at(1795586400)));
    }
}
