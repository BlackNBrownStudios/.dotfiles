//! `agent-core project <verb>`: the project registry's answers for a shell, over the
//! [`project_map`] registry at `project_map::map_path()` ($AGENT_QUEUE_PROJECT_MAP, else
//! $PROJECT_MAP_FILE, else the stowed `~/.config/shared-hooks/project-map.json`).
//!
//! - `map-file`: the registry's path; `wt-root`: where worktrees live (`$WT_ROOT`, else ~/.worktrees)
//! - `canonical NAME`: the key NAME spells, else its last path segment without a leading dot
//! - `lookup NAME`: the key NAME spells; exit 1 when no entry names it
//! - `index-json`: every spelling as one `{"<spelling>": "<key>"}` object
//! - `of-repos-json NAME...`: `{"<NAME>": "<canonical>"}` for forge repo names
//! - `of-code CODE`: the project whose row ids carry CODE; `codes`: every code, `|`-joined
//! - `epic-of FILE`: the project of the plan FILE's `epic: <code>-<N>` line
//! - `board NAME`: the notes board NAME's rows go on; `slug NAME`: NAME's short name
//! - `for-path [PATH]`: the project PATH (default the cwd) belongs to
//! - `repo-name P`, `repo-path P`: P's repo key (else P) and its checkout path
//! - `field P KEY`: a scalar of P's tracker; `inherited P KEY`: that, else the one value its projects share
//! - `lab-names REPO`: REPO and every project whose repo it is, mapped ones only (nothing for an unmapped REPO)
//! - `all-keys`: every project key; `keys`: those this machine lists; `anchor-keys`: those with a directory
//! - `dir-key KEY`: the key a session in KEY's directory resolves to (its repo for a pathless key)
//! - `known NAME`: exit 0 when NAME is a key, 1 when not, 2 with no registry
//! - `visible KEY`: exit 0 when this machine lists it; `work-machine`: exit 0 on a client's machine
//! - `machine-profile`: this machine's notes profile (`$PROJECT_MACHINE_PROFILE` stands in)
//! - `release-tag P`, `release-version P`: the newest shipped tag and its `v<version>`
//! - `release-tags-since P [DAY]`: `vX.Y.Z` of each release tagged on or after DAY
//!   (default `$RELEASE_NOTES_SINCE`, else 2026-11-11), lowest first
//! - `version-owner P [SHIPPED [PARENT]]`: tag, parent, unread or sheet (stages.md, "Versions")
//! - `release-cut P`: exit 0 when release-window cuts P; `checkout-missing P`: exit 0 printing the
//!   path when no git checkout of P is there, 1 when one is
//! - `timeline [--days N] NAME`: one JSON object of NAME's commits, PRs, CI runs and release tags in
//!   the last N days (1 to 30, default 7), the facts hub_core::timeline joins ([`crate::timeline`]);
//!   schedules-sync is `$SCHEDULES_SYNC`, else the one on PATH
//!
//! With no registry each answers by the registry-free rules: canonical and for-path by the last
//! path segment, slug by [`project_map::slug_of`], repo-name and dir-key the name itself, lab-names
//! REPO alone, `{}` for index-json, nothing for the rest; visible says yes, the others with an exit say no.

use super::{print_lines, usage};
use fleet_base::json::Value;
use project_map::Registry;

/// The lines `verb ARGS` prints against `reg` (None: no registry), or None for a bad call or a
/// verb [`exits`] answers.
fn answer(reg: Option<&Registry>, verb: &str, args: &[&str]) -> Option<Vec<String>> {
    let some = |v: Option<String>| v.into_iter().collect::<Vec<_>>();
    let full = |v: Option<String>| some(v.filter(|s| !s.is_empty()));
    Some(match (verb, args) {
        ("canonical", [name]) => {
            vec![reg.map_or_else(|| project_map::bare_name(name), |r| r.canonical(name))]
        }
        ("of-code", [code]) => some(reg.and_then(|r| r.of_code(code)).map(str::to_string)),
        ("codes", []) => vec![reg.map(|r| r.codes().join("|")).unwrap_or_default()],
        ("board", [name]) => some(reg.and_then(|r| r.board(name))),
        ("slug", [name]) => vec![reg.map_or_else(|| project_map::slug_of(name), |r| r.slug(name))],
        ("for-path", [path]) => vec![for_path(reg, path)],
        ("for-path", []) => vec![for_path(reg, &absolute(""))],
        ("map-file", []) => vec![project_map::map_path().display().to_string()],
        ("wt-root", []) => vec![fleet_base::var_or(
            "WT_ROOT",
            &format!("{}/.worktrees", fleet_base::var("HOME")),
        )],
        ("index-json", []) => vec![index_json(reg)],
        ("of-repos-json", names) => vec![of_repos_json(reg, names)],
        ("epic-of", [file]) => some(epic_of(reg, file)),
        ("repo-name", [p]) => vec![reg.map_or(*p, |r| r.repo_name(p)).to_string()],
        ("repo-path", [p]) => some(reg.and_then(|r| r.repo_path(p)).map(str::to_string)),
        ("field", [p, k]) => full(reg.map(|r| r.field(p, k))),
        ("inherited", [p, k]) => full(reg.map(|r| r.inherited(p, k))),
        ("lab-names", [repo]) => reg.map_or_else(
            || vec![repo.to_string()],
            |r| {
                let mut names = r.lab_names(repo);
                names.retain(|n| r.tracker(n).is_some());
                names
            },
        ),
        ("all-keys", []) => reg.map(Registry::keys).unwrap_or_default(),
        ("dir-key", [k]) => vec![reg
            .and_then(|r| r.pathless_repo(k))
            .unwrap_or(k)
            .to_string()],
        _ => return None,
    })
}

/// The verbs that read this machine, git or the release-cut registry, or answer by exit: their
/// exit, None for a bad call.
fn exits(reg: Option<&Registry>, verb: &str, args: &[&str]) -> Option<i32> {
    let empty = Registry::parse("{}").expect("an empty registry parses");
    let r = reg.unwrap_or(&empty);
    machine_exits(reg, r, verb, args).or_else(|| release_exits(r, verb, args))
}

/// [`exits`] for the verbs that ask the registry or this machine.
fn machine_exits(reg: Option<&Registry>, r: &Registry, verb: &str, args: &[&str]) -> Option<i32> {
    let say = |lines: Vec<String>| print_lines(lines);
    Some(match (verb, args) {
        ("lookup", [name]) => match reg.and_then(|r| r.lookup(name)) {
            Some(k) => say(vec![k.to_string()]),
            None => 1,
        },
        ("known", [name]) => reg.map_or(2, |r| i32::from(!r.known(name))),
        ("visible", [k]) => i32::from(!(reg.is_none() || machine().sees(r, k))),
        ("work-machine", []) => {
            let mut profiles = r.work_profiles().peekable();
            if profiles.peek().is_none() {
                return Some(1);
            }
            let me = machine().profile();
            i32::from(!r.work_profiles().any(|p| p == me))
        }
        ("machine-profile", []) => say(vec![machine().profile()]),
        ("keys", []) => say(visible_keys(reg)),
        ("anchor-keys", []) => say(anchor_keys(reg)),
        _ => return None,
    })
}

/// [`exits`] for the verbs that read git or the release-cut registry.
fn release_exits(r: &Registry, verb: &str, args: &[&str]) -> Option<i32> {
    use crate::release_state::{scope, tags, version};
    let say = |lines: Vec<String>| print_lines(lines);
    let shipped = |r: &Registry, p: &str| version::shipped(r, p);
    Some(match (verb, args) {
        ("release-tag", [p]) => say(scope::tag_scope(r, p)
            .map(|s| tags::latest_tag(&s.repo, p, s.scoped, &s.glob))
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect()),
        ("release-version", [p]) => say(Some(shipped(r, p))
            .filter(|v| !v.is_empty())
            .into_iter()
            .collect()),
        ("release-tags-since", [p, day @ ..]) if day.len() <= 1 => {
            let env = fleet_base::var_or(
                "RELEASE_NOTES_SINCE",
                crate::release_state::RELEASE_NOTES_SINCE,
            );
            let since = day.first().copied().unwrap_or(&env);
            let Some(s) = scope::tag_scope(r, p) else {
                return Some(0);
            };
            say(tags::tags_since(&s.repo, p, s.scoped, &s.glob, since)
                .iter()
                .map(|t| format!("v{}", tags::tag_version(t)))
                .filter(|v| tags::release(v))
                .collect())
        }
        ("version-owner", [p, rest @ ..]) if rest.len() <= 2 => {
            let shipped = rest
                .first()
                .map_or_else(|| shipped(r, p), |s| s.to_string());
            let parented = rest.get(1).is_some_and(|v| !v.is_empty());
            let owner = version::owner(r, &scope::cut_rows(), p, &shipped, parented);
            say(vec![format!("{owner:?}").to_lowercase()])
        }
        ("release-cut", [p]) => i32::from(scope::cut_rows().get(p).is_none()),
        ("checkout-missing", [p]) => {
            if !version::checkout_missing(r, p) {
                return Some(1);
            }
            say(vec![scope::repo_path(r, p)])
        }
        _ => return None,
    })
}

/// This machine, its profile from PROJECT_MACHINE_PROFILE or notes.
fn machine() -> fleet_store::machine::Machine<'static> {
    fn notes(prog: &str, args: &[&str]) -> (i32, String) {
        crate::release_state::facts::quiet(prog, args)
    }
    fleet_store::machine::Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &notes)
}

/// The [`Registry::keys`] this machine lists: a client's project only on that client's machine.
fn visible_keys(reg: Option<&Registry>) -> Vec<String> {
    let Some(r) = reg else { return Vec::new() };
    let mut m = machine();
    r.keys().into_iter().filter(|k| m.sees(r, k)).collect()
}

/// The [`visible_keys`] that have an anchor: a key with a `repo` and no `path` has none of its own.
pub(crate) fn anchor_keys(reg: Option<&Registry>) -> Vec<String> {
    let Some(r) = reg else { return Vec::new() };
    visible_keys(reg)
        .into_iter()
        .filter(|k| r.pathless_repo(k).is_none())
        .collect()
}

/// The name index as one JSON object, `{}` with no registry.
fn index_json(reg: Option<&Registry>) -> String {
    let mut idx: Vec<(&str, &str)> = reg.into_iter().flat_map(|r| r.spellings()).collect();
    idx.sort_unstable();
    Value::obj(
        idx.into_iter()
            .map(|(s, k)| (s, Value::Str(k.into())))
            .collect(),
    )
    .to_json()
}

/// `{"<name>": "<canonical>"}` for each non-empty name.
fn of_repos_json(reg: Option<&Registry>, names: &[&str]) -> String {
    let canon = |n: &str| reg.map_or_else(|| project_map::bare_name(n), |r| r.canonical(n));
    let mut m: Vec<(&str, Value)> = Vec::new();
    for n in names.iter().filter(|n| !n.is_empty()) {
        if !m.iter().any(|(k, _)| k == n) {
            m.push((n, Value::Str(canon(n))));
        }
    }
    Value::obj(m).to_json()
}

/// The project whose row code the plan's `epic: <code>-<N>` line carries.
fn epic_of(reg: Option<&Registry>, file: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let id = fleet_store::plans::epic_id(&text)?;
    let code = id.rsplit_once('-')?.0;
    reg?.of_code(code).map(str::to_string)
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
        .map(|d| {
            d.join(path)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_string()
        })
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
    if let Some(lines) = answer(reg.as_deref(), verb, &a) {
        return print_lines(lines);
    }
    exits(reg.as_deref(), verb, &a).unwrap_or_else(|| {
        usage(&format!(
            "project: unknown verb or wrong arguments '{verb}'"
        ))
    })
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
mod tests;
