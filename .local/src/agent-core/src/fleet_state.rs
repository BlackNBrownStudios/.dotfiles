//! fleet-sessions' state document (`$FLEET_STATE_FILE`, schema in `docs/fleet-states.md`) as one
//! type, so a reader names what it needs of the document and none re-parses it by key. A session
//! row stays a `serde_json::Value`: each surface reads its own columns of it, and the schema owns
//! their names. A missing or unreadable file is `None`; a document without a part gives the
//! part's empty value, as every reader did before this type.
//! It also owns the document's freshness: the stale age in `state.conf` ([`stale_secs`]), the
//! check a reader runs before it trusts the rows ([`fresh`]) and the start-and-recheck loop a
//! writer's caller runs to get a newer one ([`refresh`]).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::vocab::Vocab;

/// The file with the stale age: FLEET_STATE_CONF, else `.config/fleet-sessions/state.conf` of the
/// checkout `local` (its `.local`) is in.
pub fn conf_path(local: &Path) -> PathBuf {
    crate::paths::env_path("FLEET_STATE_CONF").unwrap_or_else(|| {
        crate::settings::checkout(local).join(".config/fleet-sessions/state.conf")
    })
}

/// The state document, parsed. `Default` is the empty document (no sessions, no vocabulary).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FleetState {
    doc: Value,
}

impl FleetState {
    /// The document in `text`; `None` when it is not JSON.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text)
            .ok()
            .map(|doc| FleetState { doc })
    }

    /// The document at `path`; `None` when the file is missing, unreadable or not JSON.
    pub fn read(path: &Path) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    /// When the pass that wrote it started, epoch seconds; `None` for a document older than the field.
    pub fn generated_epoch(&self) -> Option<i64> {
        self.doc["generated_epoch"].as_i64()
    }

    /// The session rows; `None` when the document has no `sessions` array.
    pub fn sessions(&self) -> Option<&[Value]> {
        self.doc["sessions"].as_array().map(Vec::as_slice)
    }

    /// The workers that did not answer the pass, one line each (`host`, `why`).
    pub fn silent(&self) -> &[Value] {
        self.doc["silent"].as_array().map_or(&[], Vec::as_slice)
    }

    /// The bucket vocabulary the pass wrote; empty for a document without one.
    pub fn vocab(&self) -> Vocab {
        Vocab::from_state(&self.doc)
    }

    /// The raw document, for a reader of a field this type does not name yet.
    pub fn doc(&self) -> &Value {
        &self.doc
    }
}

/// The conf key that holds the stale age, in seconds.
pub const STALE_KEY: &str = "FLEET_STATE_STALE_SECS";

/// The stale age `conf` sets: the value of its first `FLEET_STATE_STALE_SECS=` line. `Err` with
/// the complaint when the conf is missing or the value is not a number, so a reader treats every
/// document as stale and says why, never a default age.
pub fn stale_secs(conf: &Path) -> Result<i64, String> {
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let prefix = format!("{STALE_KEY}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .filter(|v| crate::digits(v))
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| format!("{STALE_KEY} is not set to a number in {}", conf.display()))
}

/// A read stale age ([`stale_secs`]), or -1, every document stale, with the complaint on stderr.
pub fn stale_or_all(read: Result<i64, String>) -> i64 {
    read.unwrap_or_else(|e| {
        eprintln!("{e}");
        -1
    })
}

/// The document at `file` when it was written no more than `max` seconds before `now`; `Err` with
/// the complaint otherwise, naming `unit` as the thing to check. A missing file, a corrupt one and
/// one without `generated_epoch` each say which they are, so the reader fixes the right thing.
pub fn fresh(file: &Path, now: i64, max: i64, unit: &str) -> Result<FleetState, String> {
    let f = file.display();
    let text = std::fs::read_to_string(file)
        .map_err(|_| format!("no state document at {f}: check {unit}"))?;
    let doc = FleetState::parse(&text)
        .ok_or_else(|| format!("the state document at {f} is not JSON: check {unit}"))?;
    let epoch = doc
        .generated_epoch()
        .ok_or_else(|| format!("the state document at {f} has no generated_epoch: check {unit}"))?;
    let age = now - epoch;
    if age > max {
        return Err(format!(
            "the state document is {}m old: check {unit}",
            age / 60
        ));
    }
    Ok(doc)
}

/// The unit that writes the document.
pub const SERVICE: &str = "fleet-state.service";

/// The timer that starts [`SERVICE`] each pass, the thing a reader of a stale document checks.
pub const TIMER: &str = "fleet-state.timer";

/// Start the writer (`start`, which says whether it ran) until the document at `file` is fresh
/// against `max` and written at or after `since`, two starts at most. Each complaint goes to
/// `say`; `false` when the document is missing, stale, or still older than `since`.
pub fn refresh(
    file: &Path,
    since: i64,
    max: i64,
    start: &mut dyn FnMut() -> Result<(), String>,
    now: &dyn Fn() -> i64,
    say: &mut dyn FnMut(String),
) -> bool {
    for n in 1..=2 {
        if let Err(what) = start() {
            say(format!("state_refresh: {what} failed (start {n})"));
        }
        match fresh(file, now(), max, SERVICE) {
            Err(why) => {
                say(format!("state_refresh: {why}"));
                return false;
            }
            Ok(doc) if doc.generated_epoch().unwrap_or(0) >= since => return true,
            Ok(_) => {}
        }
    }
    say(format!(
        "state_refresh: the state document still predates {since} after two starts: check {SERVICE}"
    ));
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{"generated_epoch": 1000,
        "vocab": {"buckets": ["NEEDS", "WORKING"], "finished": ["DONE"], "in_progress": ["WORKING"]},
        "sessions": [{"bucket": "WORKING"}, {"bucket": "NEEDS"}],
        "silent": [{"host": "razer", "why": "no answer"}]}"#;

    #[test]
    fn a_document_names_its_pass_its_rows_its_silent_workers_and_its_vocabulary() {
        let s = FleetState::parse(DOC).unwrap();
        assert_eq!(s.generated_epoch(), Some(1000));
        assert_eq!(s.sessions().map(<[_]>::len), Some(2));
        assert_eq!(s.silent().len(), 1);
        assert_eq!(s.vocab().buckets(), ["NEEDS", "WORKING"]);
        assert!(s.vocab().finished("DONE") && s.vocab().in_progress("WORKING"));
    }

    #[test]
    fn a_document_missing_a_part_gives_that_part_empty_and_not_json_gives_none() {
        let s = FleetState::parse("{}").unwrap();
        assert_eq!(s.generated_epoch(), None);
        assert_eq!(s.sessions(), None, "no sessions array is not an empty one");
        assert!(s.silent().is_empty());
        assert!(s.vocab().buckets().is_empty());
        assert_eq!(FleetState::parse("not json"), None);
        assert_eq!(FleetState::read(Path::new("/nonexistent/state.json")), None);
        assert_eq!(FleetState::default().sessions(), None);
    }

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("fleet-state-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    #[test]
    fn the_stale_age_is_the_confs_number_and_anything_else_is_an_error_naming_the_conf() {
        let d = dir("conf");
        let conf = d.0.join("state.conf");
        std::fs::write(
            &conf,
            "# x\nFLEET_STATE_STALE_SECS=900\nFLEET_STATE_STALE_SECS=5\n",
        )
        .unwrap();
        assert_eq!(stale_secs(&conf), Ok(900), "the first line wins");
        for bad in [
            "FLEET_STATE_STALE_SECS=\n",
            "FLEET_STATE_STALE_SECS=9m\n",
            "OTHER=1\n",
        ] {
            std::fs::write(&conf, bad).unwrap();
            let e = stale_secs(&conf).unwrap_err();
            assert!(
                e.contains("is not set to a number in") && e.contains("state.conf"),
                "{e}"
            );
        }
        assert!(stale_secs(&d.0.join("missing.conf")).is_err());
    }

    #[test]
    fn a_document_is_fresh_within_the_age_and_otherwise_names_the_unit_to_check() {
        let d = dir("fresh");
        let f = d.0.join("state.json");
        let unit = "fleet-state.timer";
        let e = fresh(&f, 1000, 60, unit).unwrap_err();
        assert_eq!(
            e,
            format!("no state document at {}: check {unit}", f.display())
        );
        std::fs::write(&f, "{half").unwrap();
        assert_eq!(
            fresh(&f, 1000, 60, unit).unwrap_err(),
            format!(
                "the state document at {} is not JSON: check {unit}",
                f.display()
            )
        );
        std::fs::write(&f, r#"{"sessions": []}"#).unwrap();
        assert_eq!(
            fresh(&f, 1000, 60, unit).unwrap_err(),
            format!(
                "the state document at {} has no generated_epoch: check {unit}",
                f.display()
            )
        );
        std::fs::write(&f, r#"{"generated_epoch": 1000, "sessions": [{"a": 1}]}"#).unwrap();
        assert_eq!(
            fresh(&f, 1060, 60, unit)
                .unwrap()
                .sessions()
                .map(<[_]>::len),
            Some(1)
        );
        assert_eq!(
            fresh(&f, 1200, 60, unit).unwrap_err(),
            "the state document is 3m old: check fleet-state.timer"
        );
    }

    #[test]
    fn a_refresh_starts_the_writer_until_the_document_postdates_since_two_starts_at_most() {
        let d = dir("refresh");
        let f = d.0.join("state.json");
        let write = |e: i64| std::fs::write(&f, format!(r#"{{"generated_epoch": {e}}}"#)).unwrap();
        let mut said = Vec::new();
        let mut starts = 0;
        write(1000);
        let ok = refresh(
            &f,
            0,
            60,
            &mut || {
                starts += 1;
                Ok(())
            },
            &|| 1000,
            &mut |m| said.push(m),
        );
        assert!(ok && starts == 1 && said.is_empty());
        let mut starts = 0;
        let ok = refresh(
            &f,
            2000,
            60,
            &mut || {
                starts += 1;
                Ok(())
            },
            &|| 1000,
            &mut |m| said.push(m),
        );
        assert!(!ok && starts == 2);
        assert!(
            said[0].contains("still predates 2000 after two starts"),
            "{said:?}"
        );
        said.clear();
        let ok = refresh(
            &f,
            0,
            60,
            &mut || Err("start-it".into()),
            &|| 5000,
            &mut |m| said.push(m),
        );
        assert!(!ok);
        assert_eq!(
            said,
            [
                "state_refresh: start-it failed (start 1)",
                "state_refresh: the state document is 66m old: check fleet-state.service"
            ]
        );
    }
}
