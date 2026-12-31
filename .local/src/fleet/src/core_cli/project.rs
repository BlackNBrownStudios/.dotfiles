//! `agent-core project <verb>`: the project names project-name.sh's functions wrap, over the
//! [`project_map`] registry at `project_map::map_path()` (the lib passes its own `project_map_file`
//! as AGENT_QUEUE_PROJECT_MAP, so both read one file).
//!
//! - `canonical NAME`: the key NAME spells, else its last path segment without a leading dot
//! - `of-code CODE`: the project whose row ids carry CODE; nothing when none does
//! - `codes`: every row-id code, `|`-joined (an empty line when there is none)
//! - `board NAME`: the notes board NAME's rows go on; nothing when it has none
//! - `slug NAME`: NAME's short name
//! - `for-path PATH`: the project PATH belongs to (against a registry a relative PATH is read from the cwd)
//! - `timeline [--days N] NAME`: one JSON object of NAME's commits, PRs, CI runs and release tags in
//!   the last N days (1 to 30, default 7), the facts hub_core::timeline joins ([`crate::timeline`]);
//!   schedules-sync is `$SCHEDULES_SYNC`, else the one on PATH
//!
//! With no registry each answers as the shell does then: canonical and for-path by the last path
//! segment of the NAME or PATH as given, slug by [`project_map::slug_of`], the other three nothing. Every verb exits 0.

use super::{print_lines, usage};
use project_map::Registry;

/// The lines `verb ARGS` prints against `reg` (None: no registry), or None for a bad call.
fn answer(reg: Option<&Registry>, verb: &str, args: &[&str]) -> Option<Vec<String>> {
    let some = |v: Option<String>| v.into_iter().collect::<Vec<_>>();
    Some(match (verb, args) {
        ("canonical", [name]) => {
            vec![reg.map_or_else(|| project_map::bare_name(name), |r| r.canonical(name))]
        }
        ("of-code", [code]) => some(reg.and_then(|r| r.of_code(code)).map(str::to_string)),
        ("codes", []) => vec![reg.map(|r| r.codes().join("|")).unwrap_or_default()],
        ("board", [name]) => some(reg.and_then(|r| r.board(name))),
        ("slug", [name]) => vec![reg.map_or_else(|| project_map::slug_of(name), |r| r.slug(name))],
        ("for-path", [path]) => vec![for_path(reg, path)],
        _ => return None,
    })
}

/// The project `path` belongs to: the registry's answer, else its last path segment.
pub(crate) fn for_path(reg: Option<&Registry>, path: &str) -> String {
    reg.map_or_else(
        || project_map::bare_name(path),
        |r| r.project_for_path(&absolute(path)),
    )
}

/// `path` as given when absolute, else under the cwd.
fn absolute(path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    std::env::current_dir()
        .map(|d| d.join(path).to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("project: no verb");
    };
    if verb == "timeline" {
        return timeline(rest);
    }
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    let reg = project_map::cached();
    match answer(reg.as_deref(), verb, &a) {
        Some(lines) => print_lines(lines),
        None => usage(&format!(
            "project: unknown verb or wrong arguments '{verb}'"
        )),
    }
}

/// `timeline [--days N] NAME`: its facts on one line.
fn timeline(args: &[String]) -> i32 {
    let Some((days, name)) = crate::timeline::args(args) else {
        return usage(
            "project timeline [--days N] <project>: N is 1 to 30, the project a plain name",
        );
    };
    let sync = match fleet_base::var("SCHEDULES_SYNC") {
        s if s.is_empty() => "schedules-sync".to_string(),
        s => s,
    };
    let reg = crate::release_state::scope::registry();
    let facts = crate::timeline::facts(&reg, &name, days, agent_core::now(), &sync);
    print_lines([facts.to_json()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let p = format!(
            "{}/../../../tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    /// The verb for a relation the fixture names (`of_code` is the verb `of-code`).
    fn verb_of(relation: &str) -> String {
        relation.replace('_', "-")
    }

    #[test]
    fn the_verbs_answer_every_project_relations_row() {
        let reg = Registry::parse(&fixture("project-relations.json")).expect("fixture map");
        let mut rows = 0;
        for line in fixture("project-relations.tsv").lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let (rel, arg, want) = (f[0], f[1], f[2]);
            let args: Vec<&str> = if rel == "codes" { vec![] } else { vec![arg] };
            let got = answer(Some(&reg), &verb_of(rel), &args).expect("a known verb");
            let got = got.first().map(String::as_str).unwrap_or("");
            let want = if want == "-" { "" } else { want };
            assert_eq!(got, want, "{rel} {arg}");
            rows += 1;
        }
        assert!(rows >= 20, "only {rows} rows read");
    }

    #[test]
    fn with_no_registry_the_names_are_their_own() {
        let ask = |verb: &str, args: &[&str]| answer(None, verb, args).expect("a known verb");
        assert_eq!(
            ask("canonical", &["BlackNBrownStudios/.dotfiles/"]),
            ["dotfiles"]
        );
        assert_eq!(ask("for-path", &["/home/u/.dotfiles"]), ["dotfiles"]);
        assert_eq!(ask("slug", &["unity-core-playground"]), ["ucp"]);
        assert_eq!(ask("slug", &["dotfiles"]), ["dotfiles"]);
        assert!(ask("of-code", &["ar"]).is_empty());
        assert!(ask("board", &["dotfiles"]).is_empty());
        assert_eq!(ask("codes", &[]), [""]);
    }

    #[test]
    fn a_bad_call_is_none() {
        assert!(answer(None, "canonical", &[]).is_none());
        assert!(answer(None, "codes", &["x"]).is_none());
        assert!(answer(None, "bogus", &["x"]).is_none());
    }
}
