//! `hub-figure fleet_pulse`: what both fleet bars (`.config/waybar/fleet_pulse.sh` and the sketchybar
//! fleet plugin) read before they judge the fleet, so neither keeps a copy of a setting or the roster.
//!
//! The roster lives in one place: the fleet_pulse group in home-config ansible/inventory.yml.
//! scripts/hosts/render-fleet-pulse.py renders it to {roster, display} and fleet-exporter serves that at
//! $GATUS_BASE/roster, so a machine joins every bar with one inventory edit. It is fetched over HTTP,
//! not read from a checkout, because a work laptop has no home-config; at most once per
//! FLEET_ROSTER_TTL_MIN minutes, failed or not, and the last good copy is kept for when a fetch fails
//! or serves an empty roster.
//!
//! Prints four lines: GATUS_BASE, the stale window in seconds (FLEET_STALE_AFTER), the roster (the
//! names counted for health, space-separated) and the display tokens (`<name>=<label>`,
//! `~<name>=<label>`, `@<group>=<label>`). Each setting is what sourcing the machine-local
//! ~/.config/fleet-pulse/env over the environment leaves (the endpoint stays out of this public
//! repo; [`settings`]), else its default here. Exits 1, with the last two lines empty, when no roster was ever fetched.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use agent_core::files::{replace, touch};
use fleet_base::json::{self, Value};

use super::age_of;

/// content: the endpoint when neither the env file nor the environment names one
const GATUS_DEFAULT: &str = "https://status.example.com";
/// content: seconds a heartbeat stays fresh in both fleet bars
const STALE_AFTER_DEFAULT: &str = "180";
/// Minutes a fetched roster is used before it is fetched again (FLEET_ROSTER_TTL_MIN overrides it).
const TTL_MIN_DEFAULT: u64 = 10; // mechanism: the roster changes only on an inventory edit and render
/// The env file's keys this figure reads.
const KEYS: [&str; 3] = ["GATUS_BASE", "FLEET_STALE_AFTER", "FLEET_ROSTER_TTL_MIN"];
/// mechanism: seconds one roster fetch may take
const FETCH_TIMEOUT_S: &str = "4";

/// The fleet_pulse figure's entry.
pub fn run() -> i32 {
    let home = agent_core::session::home();
    let env = fs::read_to_string(home.join(".config/fleet-pulse/env")).unwrap_or_default();
    let set = settings(&env, &fleet_base::env_set);
    let setting = |k: &str| set.get(k).filter(|v| !v.is_empty()).cloned();
    let base = setting("GATUS_BASE").unwrap_or_else(|| GATUS_DEFAULT.into());
    let stale = setting("FLEET_STALE_AFTER").unwrap_or_else(|| STALE_AFTER_DEFAULT.into());
    let ttl_min = setting("FLEET_ROSTER_TTL_MIN")
        .and_then(|t| t.parse().ok())
        .unwrap_or(TTL_MIN_DEFAULT);
    let dir = agent_core::paths::cache_home().join("fleet-pulse");
    let cache = dir.join("roster.json");
    // Its mtime is the last failed fetch, so a failure waits a TTL too.
    let failed = dir.join("roster.failed");
    let ttl = (ttl_min * 60) as i64;
    let young = |p: &Path| age_of(p).is_some_and(|a| a < ttl);
    if !young(&cache) && !young(&failed) {
        let fetched = fetch(&base).filter(|t| roster_of(t).is_some());
        let _ = fs::create_dir_all(&dir);
        match fetched {
            Some(t) if replace(&cache, &t).is_ok() => {
                let _ = fs::remove_file(&failed);
            }
            _ => {
                touch(&failed);
            }
        }
    }
    let kept = fs::read_to_string(&cache).unwrap_or_default();
    let (roster, display) = roster_of(&kept).unwrap_or_default();
    println!("{base}\n{stale}\n{roster}\n{display}");
    i32::from(roster.is_empty())
}

/// The settings as sourcing the env file leaves them, over the environment `env`: a `KEY=value`
/// line sets the key, and a `: "${KEY:=value}"` line (the file's own form, so a caller's override
/// wins) fills it only when it is unset or empty. Any other line is skipped.
fn settings(text: &str, env: &dyn Fn(&str) -> Option<String>) -> HashMap<String, String> {
    let mut set: HashMap<String, String> = KEYS
        .iter()
        .filter_map(|k| Some((k.to_string(), env(k)?)))
        .collect();
    for line in text.lines().map(str::trim) {
        if let Some(arg) = line.strip_prefix(": ") {
            let fill = agent_core::conf::unquote(arg.trim())
                .strip_prefix("${")
                .and_then(|a| a.strip_suffix('}'))
                .and_then(|a| a.split_once(":="));
            if let Some((k, v)) = fill.filter(|(k, _)| KEYS.contains(k)) {
                if set.get(k).is_none_or(|old| old.is_empty()) {
                    set.insert(k.into(), v.into());
                }
            }
            continue;
        }
        let known = |n: &str| set.get(n).cloned().or_else(|| env(n));
        for a in agent_core::conf::read(line, &known).set {
            if KEYS.contains(&a.key.as_str()) && a.unread.is_none() {
                set.insert(a.key, a.value);
            }
        }
    }
    set
}

/// One `GET $GATUS_BASE/roster`; None when it failed.
fn fetch(base: &str) -> Option<String> {
    let mut c = Command::new("curl");
    c.args(["-fsS", "-m", FETCH_TIMEOUT_S])
        .arg(format!("{}/roster", base.trim_end_matches('/')))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = fleet_base::output(&mut c).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The roster and display lines of a roster document, None unless its roster is a non-empty array.
fn roster_of(text: &str) -> Option<(String, String)> {
    let v = json::parse(text)?;
    let roster = v.get("roster")?;
    if roster.kind() != "array" || roster.items().is_empty() {
        return None;
    }
    let words = |v: &Value| {
        v.items()
            .iter()
            .map(Value::text)
            .collect::<Vec<_>>()
            .join(" ")
    };
    Some((words(roster), words(v.at("display"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roster_document_gives_its_two_lines() {
        let t = r#"{"roster":["razer","asus"],"display":["razer=R","~asus=A","@mac=M"]}"#;
        assert_eq!(
            roster_of(t),
            Some(("razer asus".into(), "razer=R ~asus=A @mac=M".into()))
        );
        assert_eq!(
            roster_of(r#"{"roster":["razer"]}"#),
            Some(("razer".into(), String::new()))
        );
    }

    #[test]
    fn the_env_file_fills_what_the_environment_leaves_and_a_plain_line_sets() {
        let none = |_: &str| None;
        let file = ": \"${GATUS_BASE:=http://file}\"\n# c\nFLEET_STALE_AFTER=600\nOTHER=1\n";
        let got = settings(file, &none);
        assert_eq!(
            got.get("GATUS_BASE").map(String::as_str),
            Some("http://file")
        );
        assert_eq!(
            got.get("FLEET_STALE_AFTER").map(String::as_str),
            Some("600")
        );
        assert_eq!(got.get("OTHER"), None);
        // The caller's environment wins over a `:=` fill, never over a plain assignment.
        let env = |k: &str| Some(format!("env-{k}"));
        let got = settings(file, &env);
        assert_eq!(
            got.get("GATUS_BASE").map(String::as_str),
            Some("env-GATUS_BASE")
        );
        assert_eq!(
            got.get("FLEET_STALE_AFTER").map(String::as_str),
            Some("600")
        );
        assert_eq!(
            got.get("FLEET_ROSTER_TTL_MIN").map(String::as_str),
            Some("env-FLEET_ROSTER_TTL_MIN")
        );
        // Negative control: no file and no environment set nothing, so the defaults apply.
        assert!(settings("", &none).is_empty());
    }

    #[test]
    fn an_empty_or_broken_roster_is_never_kept() {
        assert_eq!(roster_of(r#"{"roster":[],"display":["a=b"]}"#), None);
        assert_eq!(roster_of(r#"{"roster":"razer"}"#), None);
        assert_eq!(roster_of(r#"{"display":["a=b"]}"#), None);
        assert_eq!(roster_of("<html>502</html>"), None);
        assert_eq!(roster_of(""), None);
    }
}
