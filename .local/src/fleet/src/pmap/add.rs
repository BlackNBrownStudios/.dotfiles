//! `project-map add`: the one way a project enters the registry. Everything is checked before
//! anything is written; jq's edit of the parsed registry decides the content and [`splice`] keeps
//! the layout.

use std::path::Path;
use std::process::{Command, Stdio};

use project_map::Registry;

use super::scaffold::{self, Cut, Template};
use super::splice::splice;
use super::{checkout_file, die, usage, REFUSED};
use fleet_base::json::{self, Value};
use fleet_base::signals::{self, SIGHUP, SIGINT, SIGTERM};

/// The parsed command line; an empty field was not given.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Opts {
    pub(super) name: String,
    pub(super) ty: String,
    pub(super) lab: String,
    pub(super) repo: String,
    pub(super) path: String,
    pub(super) repo_dir: String,
    pub(super) branch: String,
    pub(super) scaffold: bool,
}

/// The registry as read, and what the checks found.
struct Checked {
    text: String,
    m: Value,
    template: Option<Template>,
}

pub(super) fn run(args: &[String]) -> i32 {
    let Some((name, rest)) = args.split_first() else {
        return usage(REFUSED);
    };
    let mut o = match parse(name, rest) {
        Ok(Some(o)) => o,
        Ok(None) => return usage(0),
        Err(e) => return die(&e),
    };
    let map = project_map::map_path();
    let c = match check(&mut o, &map) {
        Ok(c) => c,
        Err(e) => return die(&e),
    };
    let mut cut = Cut::default();
    if let Some(t) = &c.template {
        // An interrupt during the cut is only recorded, so what was cut is removed below.
        signals::catch(&[SIGHUP, SIGINT, SIGTERM]);
        if let Err(e) = scaffold::cut(t, &mut o, &c.m, &mut cut) {
            return die(&e);
        }
        if let Some(n) = signals::caught() {
            return 128 + n;
        }
    }
    write(&o, &map, &c, &mut cut)
}

/// The arguments after `add <name>`; `Ok(None)` for --help.
fn parse(name: &str, rest: &[String]) -> Result<Option<Opts>, String> {
    let mut o = Opts {
        name: name.to_string(),
        ..Opts::default()
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "--type" => &mut o.ty,
            "--lab" => &mut o.lab,
            "--repo" => &mut o.repo,
            "--path" => &mut o.path,
            "--repo-dir" => &mut o.repo_dir,
            "--branch" => &mut o.branch,
            "--scaffold" => {
                o.scaffold = true;
                continue;
            }
            "-h" | "--help" => return Ok(None),
            _ => return Err(format!("unknown option: {a}")),
        };
        *slot = it
            .next()
            .ok_or_else(|| format!("{a} needs a value"))?
            .clone();
    }
    Ok(Some(o))
}

/// Every check, before anything is written; Err refuses the add.
fn check(o: &mut Opts, map: &Path) -> Result<Checked, String> {
    let shown = map.display();
    let text = std::fs::read_to_string(map)
        .ok()
        .filter(|_| map.is_file())
        .ok_or_else(|| format!("no registry at {shown}"))?;
    let invalid = || format!("{shown} is not valid JSON");
    let m = json::parse(&text).ok_or_else(invalid)?;
    let reg = Registry::parse(&text).ok_or_else(invalid)?;
    let in_paths = check_name(o, &m, &reg)?;
    let template = if o.scaffold {
        Some(scaffold::plan(o, in_paths, &m, &reg)?)
    } else {
        None
    };
    check_place(o, in_paths, &m, &reg)?;
    if !o.lab.is_empty() {
        check_lab(&o.lab)?;
    }
    Ok(Checked { text, m, template })
}

/// The name and type checks; whether `paths` already holds the name.
fn check_name(o: &Opts, m: &Value, reg: &Registry) -> Result<bool, String> {
    let name = &o.name;
    let ok = name.bytes().enumerate().all(|(i, b)| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && (b == b'_' || b == b'-'))
    });
    if name.is_empty() || !ok {
        return Err(format!(
            "name \"{name}\": lowercase letters, digits, - and _ only"
        ));
    }
    let types = project_types()?;
    if o.ty.is_empty() {
        return Err(format!("--type is required (one of: {types})"));
    }
    if !types.split_whitespace().any(|t| t == o.ty) {
        return Err(format!("type \"{}\" (one of: {types})", o.ty));
    }
    if matches!(m.dig(&["trackers", name]), Value::Obj(_)) {
        return Err(format!(
            "\"{name}\" is already registered (trackers.{name}); edit the registry to change it"
        ));
    }
    // A key `paths` already registers (a repo with no tracker entry yet) may gain its type and
    // lab; a name the index already spells for a project (one of its `names`, a forge slug, a
    // checkout basename) may not.
    let in_paths = m
        .at("paths")
        .entries()
        .iter()
        .any(|(_, v)| v.as_str() == Some(name));
    if let Some(owner) = reg.lookup(name).filter(|_| !in_paths) {
        return Err(format!(
            "\"{name}\" already names {owner} in the registry; pick another"
        ));
    }
    Ok(in_paths)
}

/// The closed set of types a map entry may declare, space-joined: `.config/project-map/types` of
/// this checkout, one per line, which `project-map doctor` checks the map against too.
pub(super) fn project_types() -> Result<String, String> {
    let file = checkout_file(".config/project-map/types")?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let types: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if types.is_empty() {
        return Err(format!("no types in {}", file.display()));
    }
    Ok(types.join(" "))
}

/// Where the project's code is: part of a repo (`--repo`, `--path`), a checkout (`--repo-dir`), or
/// neither.
fn check_place(o: &mut Opts, in_paths: bool, m: &Value, reg: &Registry) -> Result<(), String> {
    let (name, repo) = (&o.name, &o.repo);
    if !o.path.is_empty() && repo.is_empty() {
        return Err("--path needs --repo".into());
    }
    if !repo.is_empty() && !o.repo_dir.is_empty() {
        return Err("--repo and --repo-dir are exclusive: part of a repo, or a repo".into());
    }
    if in_paths && !o.repo_dir.is_empty() {
        return Err(format!("\"{name}\" already has a checkout in paths"));
    }
    if in_paths && !repo.is_empty() {
        return Err(format!(
            "\"{name}\" is a repo in paths; it cannot also be part of {repo}"
        ));
    }
    if !repo.is_empty() {
        if !reg.known(repo) {
            return Err(format!("--repo \"{repo}\" is not a registry key"));
        }
        if repo == name {
            return Err("--repo cannot name the project itself".into());
        }
        if !o.path.is_empty() {
            if o.path.starts_with('/') || o.path.contains("..") {
                return Err(format!(
                    "--path \"{}\" must be relative to the repo, without ..",
                    o.path
                ));
            }
            if let Some(p) = o.path.strip_suffix('/') {
                o.path = p.to_string();
            }
            // A checkout not on this machine cannot be looked at; the path is taken as given.
            let checkout = scaffold::repo_path(m, repo);
            let at = Path::new(&checkout).join(&o.path);
            if !o.scaffold && !checkout.is_empty() && Path::new(&checkout).is_dir() && !at.is_dir()
            {
                return Err(format!("--path: {checkout}/{} is not a directory", o.path));
            }
        }
    }
    // A scaffolded repo-dir does not exist yet; it is checked once it has been cut.
    if !o.repo_dir.is_empty() && !o.scaffold {
        o.repo_dir = scaffold::check_repo_dir(&o.repo_dir, m)?;
    }
    Ok(())
}

/// `--lab` must name a notes profile.
fn check_lab(lab: &str) -> Result<(), String> {
    if !crate::sandbox::on_path("notes") {
        return Err("--lab needs the notes CLI on PATH".into());
    }
    let mut c = Command::new("notes");
    c.args(["config", "--profiles"]).stderr(Stdio::null());
    let profiles = fleet_base::code_and_out(&mut c).1;
    if profiles.lines().any(|p| p == lab) {
        return Ok(());
    }
    let listed: String = profiles.lines().map(|p| format!("{p} ")).collect();
    Err(format!("--lab \"{lab}\" is not a notes profile ({listed})"))
}

/// The new tracker entry: repo, path, branch and lab when given, then type.
fn entry(o: &Opts) -> Value {
    let given = [
        ("repo", &o.repo),
        ("path", &o.path),
        ("branch", &o.branch),
        ("lab", &o.lab),
    ];
    let mut kv: Vec<(&str, Value)> = given
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, Value::Str(v.clone())))
        .collect();
    kv.push(("type", Value::Str(o.ty.clone())));
    Value::obj(kv)
}

/// `.<outer>[<inner>] = v`, as jq sets it.
fn set_in(v: &mut Value, outer: &str, inner: &str, val: Value) {
    let mut o = match v.at(outer) {
        Value::Null => Value::Obj(Vec::new()),
        o => o.clone(),
    };
    o.put(inner, val);
    v.put(outer, o);
}

/// Write the entry, then the lab scaffold, anchor, doctor and stage check.
fn write(o: &Opts, map: &Path, c: &Checked, cut: &mut Cut) -> i32 {
    let (name, shown) = (&o.name, map.display());
    let dir = (!o.repo_dir.is_empty()).then_some(o.repo_dir.as_str());
    let new_entry = entry(o);
    let mut want = c.m.clone();
    if let Some(d) = dir {
        set_in(&mut want, "paths", d, Value::Str(name.clone()));
    }
    set_in(&mut want, "trackers", name, new_entry.clone());
    let text = match splice(&c.text, &want, name, dir) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("project-map: {e}");
            return die(&format!(
                "could not splice {name} into {shown}; the registry is unchanged"
            ));
        }
    };
    // A write through the path, never a rename: the registry is a stow symlink into the private
    // checkout, and a rename would replace the link with a file that no repo tracks.
    if let Err(e) = std::fs::write(map, text) {
        return die(&format!("cannot write {shown}: {e}"));
    }
    println!("registered {name}: {}", new_entry.to_json());
    if let Some(d) = dir {
        println!("registered {d} -> {name} in paths");
    }
    if !o.lab.is_empty() {
        let mut n = Command::new("notes");
        n.args(["--profile", &o.lab, "projects", "--new", name]);
        if !fleet_base::status(&mut n).is_ok_and(|s| s.success()) {
            agent_core::files::report_write(map, std::fs::write(map, &c.text));
            eprintln!(
                "project-map: notes could not scaffold {name}; the registry is back as it was"
            );
            return 1;
        }
    }
    // Registered: from here the entry and its code stay.
    cut.created = None;
    regen_anchor(name);
    let real = std::fs::canonicalize(map).unwrap_or_else(|_| map.to_path_buf());
    println!(
        "registry changed in {}; land it with dotfiles-land",
        real.display()
    );
    // The doctor runs as its own process, like the anchor regen above, so a test stubs it by PATH.
    if crate::sandbox::on_path("project-map") {
        let mut d = Command::new("project-map");
        d.arg("doctor").arg(map);
        if !fleet_base::status(&mut d).is_ok_and(|s| s.success()) {
            eprintln!("project-map: the doctor failed (the entry stays); fix what it names");
            return 1;
        }
    }
    if o.scaffold && !scaffold::stage_check(name) {
        return 1;
    }
    0
}

/// The project-index anchor for the new project, by the anchors store's writer in this checkout
/// (`.config/agent-stores/stores.json`); `REGEN_ANCHOR` overrides it.
fn regen_anchor(name: &str) {
    let regen = match fleet_base::env_set("REGEN_ANCHOR") {
        Some(r) => r,
        None => match anchor_writer() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("project-map: {e}; no anchor written for {name}");
                return;
            }
        },
    };
    if !agent_core::paths::executable(Path::new(&regen)) {
        eprintln!("project-map: {regen} not found; no anchor written for {name}");
        return;
    }
    let mut r = Command::new(&regen);
    r.arg(name).stdout(Stdio::null());
    if !fleet_base::status(&mut r).is_ok_and(|s| s.success()) {
        eprintln!("project-map: anchor regen failed for {name} (the entry stays)");
    }
}

/// The anchors store's writer as a path in this checkout.
pub(crate) fn anchor_writer() -> Result<String, String> {
    let ws = agent_core::store::writers_of("anchors").map_err(|e| e.to_string())?;
    let w = ws
        .first()
        .ok_or("the anchors store names no writer in .config/agent-stores/stores.json")?;
    Ok(checkout_file(w)?.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_reads_each_flag_and_refuses_the_rest() {
        let o = parse(
            "x",
            &args(&["--type", "app", "--repo", "mono", "--scaffold"]),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (o.ty.as_str(), o.repo.as_str(), o.scaffold),
            ("app", "mono", true)
        );
        assert_eq!(parse("x", &args(&["--help"])), Ok(None));
        assert_eq!(
            parse("x", &args(&["--nope"])).unwrap_err(),
            "unknown option: --nope"
        );
        assert_eq!(
            parse("x", &args(&["--lab"])).unwrap_err(),
            "--lab needs a value"
        );
    }

    #[test]
    fn the_entry_keeps_jqs_key_order() {
        let o = Opts {
            ty: "app".into(),
            lab: "beta".into(),
            repo: "mono".into(),
            ..Opts::default()
        };
        assert_eq!(
            entry(&o).to_json(),
            r#"{"repo":"mono","lab":"beta","type":"app"}"#
        );
    }

    #[test]
    fn set_in_makes_a_missing_object_and_appends_a_new_key() {
        let mut v = json::parse(r#"{"paths":{"a":"x"}}"#).unwrap();
        set_in(&mut v, "paths", "b", Value::Str("y".into()));
        set_in(&mut v, "trackers", "y", Value::obj(vec![]));
        assert_eq!(
            v.to_json(),
            r#"{"paths":{"a":"x","b":"y"},"trackers":{"y":{}}}"#
        );
    }
}
