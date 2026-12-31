//! `--systems [--json]`: each system with the skills, passes, watches and red owner that serve it,
//! derived from what each skill and watch declares, never a table of its own.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use super::modes::strs;
use super::statics::system_raw;
use super::{basename, dirname, expand, lines, out, read, Ctx};
use fleet_base::ere::Ere;
use fleet_base::json::Value;

/// One row the systems report reads: a skill or a watch, the ids it names, and whether it is a pass.
struct Row {
    kind: &'static str,
    name: String,
    ids: Vec<String>,
    pass: bool,
}

/// One system: its id, then the skills, passes, watches and red owners that serve it.
type System = (String, [Vec<String>; 4]);

/// What the report prints.
struct Report {
    systems: Vec<System>,
    any: Vec<String>,
    none_sk: Vec<String>,
    none_wa: Vec<String>,
    /// (kind, name, the id no registry has)
    unknown: Vec<(String, String, String)>,
    no_skill: Vec<String>,
}

/// The ids in a raw `system:` value, with the characters in `cut` dropped.
fn ids_of(raw: &str, cut: &[char]) -> Vec<String> {
    raw.chars()
        .filter(|c| !cut.contains(c))
        .collect::<String>()
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// The names in `list`, "none" when there are none.
fn list(v: &[String]) -> String {
    if v.is_empty() {
        "none".into()
    } else {
        v.join(" ")
    }
}

/// The names of the rows `f` keeps.
fn names(rs: &[&Row], f: &dyn Fn(&Row) -> bool) -> Vec<String> {
    rs.iter().filter(|r| f(r)).map(|r| r.name.clone()).collect()
}

/// The watch rows under `watches`, and the `watch <name>` key of each that names a system.
fn watch_rows(watches: &str) -> (Vec<Row>, Vec<String>) {
    let comment = Ere::new("[[:space:]]*#.*$");
    let (mut rows, mut keys) = (Vec::new(), Vec::new());
    for f in expand(&format!("{watches}/*.yaml")) {
        if !Path::new(&f).is_file() {
            continue;
        }
        let w = basename(&f)
            .strip_suffix(".yaml")
            .unwrap_or(basename(&f))
            .to_string();
        let text = read(&f).unwrap_or_default();
        let raw = lines(&text)
            .iter()
            .find_map(|l| l.strip_prefix("system:"))
            .map(|v| comment.replace(v.trim_start(), "", false))
            .unwrap_or_default();
        let ids = ids_of(&raw, &['[', ']', ',', '"', '\'']);
        if !ids.is_empty() {
            keys.push(format!("watch {w}"));
        }
        rows.push(Row {
            kind: "watch",
            name: w,
            ids,
            pass: false,
        });
    }
    (rows, keys)
}

/// The skills, passes, watches and red owners of system `id`.
fn serving(
    id: &str,
    skills: &[&Row],
    watches: &[&Row],
    skill_of: &HashMap<String, String>,
) -> System {
    let has = |r: &Row| r.ids.iter().any(|x| x == id);
    let w = names(watches, &|r: &Row| has(r));
    let mut owner: Vec<String> = w
        .iter()
        .map(|n| match skill_of.get(n).map(String::as_str) {
            None | Some("-") => "fix-red".to_string(),
            Some(s) => s.to_string(),
        })
        .collect();
    owner.sort();
    owner.dedup();
    if owner.is_empty() {
        owner.push("fix-red".into());
    }
    let sk = names(skills, &|r: &Row| has(r));
    let pass = names(skills, &|r: &Row| r.pass && has(r));
    (id.to_string(), [sk, pass, w, owner])
}

/// The report over `rows`, for the system ids `sys` (sorted, unique).
fn report(rows: &[Row], sys: &[String], skill_of: &HashMap<String, String>) -> Report {
    let skills: Vec<&Row> = rows.iter().filter(|r| r.kind == "skill").collect();
    let watches: Vec<&Row> = rows.iter().filter(|r| r.kind == "watch").collect();
    let systems: Vec<System> = sys
        .iter()
        .map(|id| serving(id, &skills, &watches, skill_of))
        .collect();
    let unknown = rows
        .iter()
        .flat_map(|r| {
            r.ids
                .iter()
                .filter(|i| *i != "any" && !sys.contains(*i))
                .map(move |i| (r.kind.to_string(), r.name.clone(), i.clone()))
        })
        .collect();
    let no_skill = systems
        .iter()
        .filter(|s| s.1[0].is_empty())
        .map(|s| s.0.clone())
        .collect();
    Report {
        any: names(&skills, &|r: &Row| r.ids.len() == 1 && r.ids[0] == "any"),
        none_sk: names(&skills, &|r: &Row| r.ids.is_empty()),
        none_wa: names(&watches, &|r: &Row| r.ids.is_empty()),
        systems,
        unknown,
        no_skill,
    }
}

fn print_json(r: &Report) {
    let systems = r.systems.iter().map(|(id, [sk, pass, w, owner])| {
        Value::obj(vec![
            ("id", Value::Str(id.clone())),
            ("skills", strs(sk)),
            ("pass", strs(pass)),
            ("watches", strs(w)),
            ("red_owner", strs(owner)),
        ])
    });
    let unknown = r.unknown.iter().map(|(k, n, s)| {
        Value::obj(vec![
            ("kind", Value::Str(k.clone())),
            ("name", Value::Str(n.clone())),
            ("system", Value::Str(s.clone())),
        ])
    });
    let doc = Value::obj(vec![
        ("systems", Value::Arr(systems.collect())),
        ("any", strs(&r.any)),
        (
            "no_system",
            Value::obj(vec![
                ("skills", strs(&r.none_sk)),
                ("watches", strs(&r.none_wa)),
            ]),
        ),
        ("unknown", Value::Arr(unknown.collect())),
        ("no_skill", strs(&r.no_skill)),
    ]);
    out(&doc.to_json());
}

fn print_text(r: &Report) {
    for (id, [sk, pass, w, owner]) in &r.systems {
        out(id);
        out(&format!("  skills     {}", list(sk)));
        out(&format!("  pass       {}", list(pass)));
        out(&format!("  watches    {}", list(w)));
        out(&format!("  red owner  {}", list(owner)));
    }
    out("");
    out(&format!(
        "every system ([any]): {} skill(s): {}",
        r.any.len(),
        list(&r.any)
    ));
    if !r.none_sk.is_empty() {
        out(&format!("skills naming no system: {}", list(&r.none_sk)));
    }
    let tail = if r.none_wa.is_empty() {
        String::new()
    } else {
        format!(": {}", list(&r.none_wa))
    };
    out(&format!(
        "watches naming no system: {}{tail}",
        r.none_wa.len()
    ));
    for (k, n, s) in &r.unknown {
        out(&format!("unknown system id: {k} {n} names {s}"));
    }
    out(&format!(
        "systems with no skill: {} of {}: {}",
        r.no_skill.len(),
        r.systems.len(),
        list(&r.no_skill)
    ));
}

impl Ctx {
    /// `--systems [--json]`.
    pub(super) fn systems(&mut self) -> i32 {
        // Only here: --lint runs from a checkout of the tool alone, with no registry beside it.
        let watches = agent_core::store::env_dir("SKILL_WATCHES", "watches")
            .to_string_lossy()
            .into_owned();
        if self.systems_blank() {
            eprintln!(
                "skill-drift --systems: no Systems table read from {}",
                self.systems_doc
            );
            return 2;
        }
        let mut rows = self.skill_rows();
        if rows.is_empty() {
            eprintln!("skill-drift --systems: no skill under {}", self.skills);
            return 2;
        }
        let (watch, keys) = watch_rows(&watches);
        rows.extend(watch);
        let Some(skill_of) = self.red_owners(&keys) else {
            eprintln!(
                "skill-drift --systems: {} triage --route failed, so no red owner was read",
                self.fleet_triage
            );
            return 2;
        };
        let mut sys: Vec<String> = self
            .system_ids
            .iter()
            .chain(&self.own_ids)
            .filter(|s| !s.is_empty())
            .cloned()
            .collect();
        sys.sort();
        sys.dedup();
        let r = report(&rows, &sys, &skill_of);
        if self.json {
            print_json(&r);
        } else {
            print_text(&r);
        }
        0
    }

    fn skill_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for f in expand(&format!("{}/*/SKILL.md", self.skills)) {
            if !Path::new(&f).is_file() {
                continue;
            }
            let text = read(&f).unwrap_or_default();
            rows.push(Row {
                kind: "skill",
                name: basename(&dirname(&f)).to_string(),
                ids: ids_of(&system_raw(&text), &['[', ']', ',']),
                pass: text.contains("analysis-streams.md"),
            });
        }
        rows
    }

    /// The route table has one reader, fleet-triage's; one call answers every watch with a system.
    /// watch name -> the skill that owns its red; None when the call fails.
    fn red_owners(&self, keys: &[String]) -> Option<HashMap<String, String>> {
        let mut skill_of = HashMap::new();
        if keys.is_empty() {
            return Some(skill_of);
        }
        let o = fleet_base::output(
            Command::new(&self.fleet_triage)
                .arg("triage")
                .arg("--route")
                .args(keys)
                .stdin(Stdio::null())
                .stderr(Stdio::inherit()),
        );
        let o = o.ok().filter(|o| o.status.success())?;
        for l in String::from_utf8_lossy(&o.stdout).split('\n') {
            let p: Vec<&str> = l.split('\t').collect();
            if p.len() >= 3 {
                let k = p[0].strip_prefix("watch ").unwrap_or(p[0]);
                skill_of.insert(k.to_string(), p[2].to_string());
            }
        }
        Some(skill_of)
    }
}
