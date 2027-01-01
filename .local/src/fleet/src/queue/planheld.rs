//! The plan adds the epic gate held, one file each in the queue store's `plans-epic-held/`: the words of
//! an `add --plan` whose `epic: new` proposal had no verdict yet. fleet-dispatch's reap runs them again every
//! pass (dispatch/reapplans.rs `retry_held`), so the phases are queued once triage files the epic, whoever ran
//! the add. The approved-plan ledger cannot carry it: a line there is the human's approval, and a headless
//! session earns none (ar-13267: store-log-segments.md sat a day with its epic filed and no phase queued).

use super::add::{queue_dir, Args};
use super::store;
use agent_core::files;
use fleet_base::json::{self, text_at, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One held add.
pub(crate) struct Held {
    file: PathBuf,
    pub plan: String,
    pub project: String,
    /// What follows `agent-queue`: `add --plan <plan> --project <project> ...`.
    pub words: Vec<String>,
}

fn dir() -> Result<PathBuf, String> {
    queue_dir().map(|d| d.join("plans-epic-held"))
}

/// The add `a` of `plan` on `project` as the words to run it again. `--keep` is left out: that phase was
/// filed running at the hold, and an add never files it twice. An add that named no `--from` is the reap's
/// own by then.
fn words(a: &Args, plan: &str, project: &str) -> Vec<String> {
    let given = |set: bool, value: &str, or: &str| (if set { value } else { or }).to_string();
    let from = given(a.from_given, &a.from, "auto:plans");
    let priority = given(a.priority_given, &a.priority, "");
    let mut out = vec!["add".to_string()];
    for (flag, value) in [
        ("--plan", plan),
        ("--project", project),
        ("--from", from.as_str()),
        ("--priority", priority.as_str()),
        ("--weight", a.weight.as_str()),
        ("--tags", a.tags.as_str()),
        ("--after", a.after.as_str()),
        ("--agent", a.agent.as_str()),
        ("--slug", a.slug.as_str()),
        ("--title", a.title.as_str()),
        ("--epic", a.epic.as_str()),
        ("--why", a.why.as_str()),
        ("--takes", a.takes.as_str()),
        ("--phase", a.phase.as_str()),
    ] {
        let value = value.trim();
        if !value.is_empty() {
            out.extend([flag.to_string(), value.to_string()]);
        }
    }
    if a.repeat {
        out.push("--repeat".into());
    }
    out
}

/// The record's file: the plan's path and the phases the add named, so an add of one phase and an add of the
/// whole plan are two records, and the same add held again is one.
fn file(dir: &Path, plan: &str, phase: &str) -> PathBuf {
    let mut key = plan.replace('/', "%");
    for p in phase.split([' ', ',']).filter(|p| !p.is_empty()) {
        key.push('+');
        key.push_str(p);
    }
    dir.join(format!("{key}.json"))
}

/// Records the add the gate just held; one that cannot be written is said, since nothing would retry it.
pub(super) fn hold(a: &Args, plan: &str, project: &str) {
    let all = words(a, plan, project);
    let record = Value::obj(vec![
        ("plan", Value::Str(plan.into())),
        ("project", Value::Str(project.into())),
        (
            "words",
            Value::Arr(all.into_iter().map(Value::Str).collect()),
        ),
    ]);
    match dir() {
        Ok(d) => {
            let path = file(&d, plan, &a.phase);
            let wrote = store::write_record(&path, &format!("{}\n", record.to_json()));
            files::report_write(&path, wrote);
        }
        Err(e) => eprintln!("agent-queue: the held add of {plan} is not recorded: {e}"),
    }
}

/// Every held add, in file name order; a file that is no record is said and left.
pub(crate) fn all() -> Vec<Held> {
    dir().map_or_else(
        |e| {
            eprintln!("agent-queue: the held adds cannot be read: {e}");
            Vec::new()
        },
        |d| read(&d),
    )
}

fn read(dir: &Path) -> Vec<Held> {
    let mut names: Vec<String> = files::names(dir)
        .into_iter()
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|n| {
            let file = dir.join(n);
            let v = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| json::parse(&t));
            let Some(v) = v.filter(|v| !v.at("words").items().is_empty()) else {
                eprintln!("agent-queue: {} is no held add", file.display());
                return None;
            };
            Some(Held {
                plan: text_at(&v, "plan"),
                project: text_at(&v, "project"),
                words: v.at("words").items().iter().map(Value::text).collect(),
                file,
            })
        })
        .collect()
}

/// Drops every held add of `plan`: the gate refused it, so a retry has nothing left to wait for.
pub(super) fn forget(plan: &str) {
    all()
        .iter()
        .filter(|h| h.plan == plan)
        .for_each(Held::forget);
}

impl Held {
    pub(crate) fn forget(&self) {
        let _ = std::fs::remove_file(&self.file);
    }

    /// How long ago the gate last held it: each hold writes the record again.
    pub(crate) fn since_held(&self) -> Duration {
        let held = std::fs::metadata(&self.file).and_then(|m| m.modified());
        held.ok().and_then(|t| t.elapsed().ok()).unwrap_or_default()
    }

    /// Whether the record still stands: the gate drops it when it refuses the plan ([`forget`]).
    pub(crate) fn stands(&self) -> bool {
        self.file.exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_add_keeps_its_words_but_the_phase_it_kept() {
        let a = Args {
            from: "human".into(),
            priority: "high".into(),
            tags: "size/s".into(),
            phase: " P2 P3".into(),
            keep: "1".into(),
            ..Args::default()
        };
        assert_eq!(
            words(&a, "/p/x.md", "level").join(" "),
            "add --plan /p/x.md --project level --from auto:plans --tags size/s --phase P2 P3"
        );
        let given = Args {
            from: "item:x".into(),
            from_given: true,
            priority: "low".into(),
            priority_given: true,
            repeat: true,
            ..Args::default()
        };
        assert_eq!(
            words(&given, "/p/x.md", "level").join(" "),
            "add --plan /p/x.md --project level --from item:x --priority low --repeat"
        );
    }

    #[test]
    fn an_add_of_one_phase_and_one_of_the_whole_plan_are_two_records() {
        let of = |plan, phase| file(Path::new("/d"), plan, phase);
        assert_eq!(of("/p/x.md", ""), Path::new("/d/%p%x.md.json"));
        assert_eq!(of("/p/x.md", " P2,P3"), Path::new("/d/%p%x.md+P2+P3.json"));
        // two projects' plans of one name stay two
        assert_ne!(of("/a/x.md", ""), of("/b/x.md", ""));
    }
}
