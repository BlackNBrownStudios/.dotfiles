//! archive, restore, move and version lookups

use super::*;

/// `notes projects --archive <name>` — move `current/<name>` to `archived/<name>` and
/// move its index entry from `## Current` to `## Archived`.
pub fn archive(p: &Profile, log: &Logger, name: &str) -> Result<()> {
    let name = name.trim();
    check_name(name)?;
    let Some(cur_root) = p.projects.as_ref() else {
        bail!("this profile has no `projects` dir configured");
    };
    let src = cur_root.join(name);
    if !src.is_dir() {
        bail!("no current project named '{name}'");
    }
    let Some(arch_root) = archived_dir(p) else {
        bail!("cannot resolve the archived/ dir");
    };
    fs::create_dir_all(&arch_root)?;
    let dest = arch_root.join(name);
    if dest.exists() {
        bail!("'{name}' is already archived at {}", dest.display());
    }
    let index = read_index(p)?; // before the move: an unreadable index stops it untouched
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the project dir into archived/"
    )]
    fs::rename(&src, &dest)?;
    move_lane(p, index, "Current", "Archived", name, &front_page(&dest))?;
    log.info("projects", &format!("archived {name}"));
    println!("archived {name} -> {}", dest.display());
    Ok(())
}

/// `notes projects --restore <name>` — the inverse of `archive`: pull an archived
/// project back into `current/` and the `## Current` lane.
pub fn restore(p: &Profile, log: &Logger, name: &str) -> Result<()> {
    let name = name.trim();
    check_name(name)?;
    let Some(cur_root) = p.projects.as_ref() else {
        bail!("this profile has no `projects` dir configured");
    };
    let Some(arch_root) = archived_dir(p) else {
        bail!("cannot resolve the archived/ dir");
    };
    let src = arch_root.join(name);
    if !src.is_dir() {
        bail!("no archived project named '{name}'");
    }
    let dest = cur_root.join(name);
    if dest.exists() {
        bail!("'{name}' already exists in current/");
    }
    let index = read_index(p)?; // before the move: an unreadable index stops it untouched
    fs::create_dir_all(cur_root)?;
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the project dir back into current/"
    )]
    fs::rename(&src, &dest)?;
    move_lane(p, index, "Archived", "Current", name, &front_page(&dest))?;
    log.info("projects", &format!("restored {name}"));
    println!("restored {name} -> {}", dest.display());
    Ok(())
}

// -- moving a project to another profile -------------------------------------
//
// The same dir/lane lockstep archive/restore keep, across two indexes instead of one. A
// hand move leaves lanes pointing into the other org's tree; doctor's "project layout"
// check reports those.

/// Where a project lives in its own profile: its dir and the lane that mirrors it.
/// `current/` wins over `archived/`, the same precedence `notes projects` lists in.
pub(super) fn locate(p: &Profile, name: &str) -> Option<(PathBuf, &'static str)> {
    let cur = p.projects.as_ref()?.join(name);
    if cur.is_dir() {
        return Some((cur, "Current"));
    }
    let arch = archived_dir(p)?.join(name);
    arch.is_dir().then_some((arch, "Archived"))
}

/// `notes [--profile <src>] projects --move <name> --to-profile <dest>`: move a project
/// dir to the same lifecycle dir (`current/` or `archived/`) of another profile, and its
/// entry to the same-named lane of that profile's index.
pub fn move_to_profile(p: &Profile, log: &Logger, name: &str, dest: &str) -> Result<()> {
    move_with(p, log, name, dest, |n| config::resolve(Some(n)))
}

/// A profile's project index and its text, None when it has none configured. A missing file
/// reads as empty; one that does not read is the error, so no rewrite starts from nothing.
pub(super) fn read_index(p: &Profile) -> Result<Option<(PathBuf, String)>> {
    p.project_index
        .as_ref()
        .map(|idx| md::read_or_empty(idx).map(|c| (idx.clone(), c)))
        .transpose()
}

/// [`move_to_profile`] with the profile lookup injected, so the refusals are testable
/// without a config file. Every check runs before the first write: a refused move leaves
/// both trees and both indexes exactly as they were.
#[allow(
    clippy::disallowed_methods,
    reason = "a real move: the project dir to its new lane's root"
)]
pub(super) fn move_with(
    src: &Profile,
    log: &Logger,
    name: &str,
    dest_name: &str,
    resolve: impl Fn(&str) -> Result<Profile>,
) -> Result<()> {
    let name = name.trim();
    check_name(name)?;
    if dest_name == src.name {
        bail!("'{name}' is already in profile '{dest_name}'");
    }
    let dest = resolve(dest_name)?;
    let Some((from, lane)) = locate(src, name) else {
        bail!(
            "no project named '{name}' in profile '{}' (current/ or archived/)",
            src.name
        );
    };
    if let Some((there, _)) = locate(&dest, name) {
        bail!(
            "profile '{}' already has a project named '{name}' at {}",
            dest.name,
            there.display()
        );
    }
    let dest_root = match lane {
        "Current" => dest.projects.clone(),
        _ => archived_dir(&dest),
    };
    let Some(dest_root) = dest_root else {
        bail!("profile '{}' has no `projects` dir configured", dest.name);
    };
    let to = dest_root.join(name);

    // Both index rewrites are built BEFORE the dir moves, so nothing is half-done if one
    // cannot be read. The link names the same file the source lane did (sheet, else
    // summary), re-rooted under the destination.
    let target = to.join(front_page(&from).file_name().unwrap_or_default());
    let src_index = read_index(src)?.and_then(|(idx, c)| {
        let c = remove_from_lane(&c, lane, name)?;
        Some((idx, ensure_lane_placeholder(&c, lane)))
    });
    let dest_index = read_index(&dest)?.map(|(idx, c)| {
        let c = add_to_lane(&dest, &c, lane, &target, name);
        (idx, c)
    });

    fs::create_dir_all(&dest_root)?;
    fs::rename(&from, &to)?;
    for (idx, content) in src_index.iter().chain(dest_index.iter()) {
        md::write_atomic(idx, content)?;
    }
    log.info(
        "projects",
        &format!(
            "moved {name} {} -> {} ({})",
            src.name,
            dest.name,
            to.display()
        ),
    );
    println!("moved {name} -> {} ({} ## {lane})", to.display(), dest.name);

    // Links elsewhere are NOT rewritten: a wikilink can sit in any note, in either root's
    // form, and a silent vault-wide rewrite is a bigger change than a move. Say how many
    // are left so they can be fixed on purpose.
    let mut olds = vec![config::wikilink(&src.vault, &from)];
    let rooted = config::wikilink(&src.root, &from);
    if !olds.contains(&rooted) {
        olds.push(rooted);
    }
    let stale = files_linking(&src.vault, &olds);
    if stale > 0 {
        println!(
            "hint: {stale} note(s) under {} still link [[{}/...]] - not rewritten",
            src.vault.display(),
            olds[0]
        );
    }
    Ok(())
}

/// How many `.md` files under `root` hold a wikilink into one of `prefixes` (vault- or
/// org-relative dir paths). Anchored on `[[` so an org-relative `projects/current/x` does
/// not match inside the longer `lab/projects/current/x`. Hidden dirs (`.git`) are skipped.
pub(super) fn files_linking(root: &Path, prefixes: &[String]) -> usize {
    let needles: Vec<String> = prefixes
        .iter()
        .flat_map(|p| [format!("[[{p}/"), format!("[[{p}|"), format!("[[{p}]]")])
        .collect();
    let mut n = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(path),
                Ok(_)
                    if path.extension().and_then(|x| x.to_str()) == Some("md")
                        && fs::read_to_string(&path)
                            .is_ok_and(|c| needles.iter().any(|nd| c.contains(nd.as_str()))) =>
                {
                    n += 1;
                }
                _ => {}
            }
        }
    }
    n
}

// ── versions ────────────────────────────────────────────────────────────────
//
// Every lab project is version-based and starts at v0.0.1. A version is a
// `vX.Y.Z.md` note holding that release's task list — the third level of the
// projects hub ("a vX.Y.Z.md file — deep detail for one release").

/// How far to bump: `v0.1.2` -> patch `v0.1.3`, minor `v0.2.0`, major `v1.0.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bump {
    Patch,
    Minor,
    Major,
}

/// Parse `vX.Y.Z` from a file stem. `None` when it isn't a version note.
pub(crate) fn parse_version(stem: &str) -> Option<(u32, u32, u32)> {
    let rest = stem.strip_prefix('v')?;
    let mut it = rest.split('.');
    let v = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    if it.next().is_some() {
        return None;
    }
    Some(v)
}

/// A `vX.Y.Z.md` file name: a version note, wherever it happens to sit.
pub(super) fn is_version_file(fname: &str) -> bool {
    fname.strip_suffix(".md").and_then(parse_version).is_some()
}

pub(crate) fn fmt_version(v: (u32, u32, u32)) -> String {
    format!("v{}.{}.{}", v.0, v.1, v.2)
}

/// The `vX.Y.Z.md` notes in `dir` (a `versions/`), with their versions, in no order.
pub(crate) fn version_notes(dir: &Path) -> Vec<(V, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                return None;
            }
            let v = parse_version(path.file_stem()?.to_str()?)?;
            Some((v, path))
        })
        .collect()
}

/// The `Version: vX.Y.Z` declared on a working sheet (first such line), parsed. `None`
/// when the sheet has no version line.
pub(crate) fn sheet_version(content: &str) -> Option<(u32, u32, u32)> {
    content.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("Version:")?;
        // The stage tag shares this line (`Version: v1.7.0 #prod`), so stop at the first
        // `#`. Without this a tagged sheet parses as having no version at all, which reads
        // downstream as "not a sheet" and takes the project off the board.
        let v = rest.split('#').next().unwrap_or(rest);
        parse_version(v.trim())
    })
}

/// A project's working SHEET — the human-edited task list (title + `Version: vX.Y.Z` +
/// `## Tasks`). `README.md` is the sheet when it carries a `Version:` line; otherwise (a prose
/// brief, e.g. media_player_fleet) `tasks.md` is. `None` for a summary-cockpit-only /
/// legacy version-note project, which has no sheet to edit or release.
pub(crate) fn sheet_path(dir: &Path) -> Option<PathBuf> {
    let readme = dir.join("README.md");
    if fs::read_to_string(&readme)
        .ok()
        .as_deref()
        .is_some_and(|c| sheet_version(c).is_some())
    {
        return Some(readme);
    }
    let tasks = dir.join("tasks.md");
    tasks.exists().then_some(tasks)
}

/// The lab dir of the project whose open version is project `dir`'s (stages.md, "Versions": a
/// game built from the playground has no number of its own), or `None`. The registry names the
/// parent ([`Registry::version_parent`]), and its dir is the sibling of the same name. A sheet
/// that still carries its own `Version:` line keeps it: one number, never two read together.
pub(crate) fn version_parent_dir(dir: &Path) -> Option<PathBuf> {
    version_parent_dir_in(project_map::cached().as_deref(), dir)
}

pub(super) fn version_parent_dir_in(reg: Option<&Registry>, dir: &Path) -> Option<PathBuf> {
    if has_own_version(dir) {
        return None;
    }
    let parent = reg?.version_parent(dir.file_name()?.to_str()?)?;
    // The parent keeps its own `Version:` line, so the chain is one hop and never a cycle.
    Some(dir.parent()?.join(parent)).filter(|d| d.is_dir() && has_own_version(d))
}

/// The lab dirs whose open version is project `dir`'s ([`version_parent_dir`]): the rows its
/// window commits and scores beside its own.
pub(crate) fn version_child_dirs(dir: &Path) -> Vec<PathBuf> {
    version_child_dirs_in(project_map::cached().as_deref(), dir)
}

pub(super) fn version_child_dirs_in(reg: Option<&Registry>, dir: &Path) -> Vec<PathBuf> {
    let (Some(reg), Some(name), Some(up)) =
        (reg, dir.file_name().and_then(|n| n.to_str()), dir.parent())
    else {
        return Vec::new();
    };
    reg.version_children(name)
        .into_iter()
        .map(|c| up.join(c))
        .filter(|d| d.is_dir() && !has_own_version(d))
        .collect()
}

/// The file a person edits for project `dir`: its working sheet, else, for a project its parent
/// versions, the README that holds its rows and head tags with no `Version:` line.
pub(super) fn editable_sheet(dir: &Path) -> Option<PathBuf> {
    sheet_path(dir).or_else(|| {
        version_parent_dir(dir)?;
        Some(dir.join("README.md")).filter(|p| p.is_file())
    })
}

/// Whether project `dir`'s sheet declares a `Version:` of its own.
pub(super) fn has_own_version(dir: &Path) -> bool {
    sheet_path(dir)
        .and_then(|p| fs::read_to_string(p).ok())
        .is_some_and(|c| sheet_version(&c).is_some())
}

/// A project's current version. The sheet's `Version:` line is the source of truth; a sheet
/// that has lost it falls back to the highest note in `versions/`.
///
/// `versions/` and nothing else. The fallback used to scan the project root and `changelog/`
/// instead - the two places the frozen record is NOT kept - so the one directory holding
/// frozen versions was invisible here while two legacy locations were authoritative.
pub(super) fn current_version(dir: &Path) -> Option<(u32, u32, u32)> {
    if let Some(sheet) = sheet_path(dir) {
        if let Some(v) = fs::read_to_string(&sheet)
            .ok()
            .and_then(|c| sheet_version(&c))
        {
            return Some(v);
        }
    }
    version_notes(&dir.join("versions"))
        .into_iter()
        .map(|(v, _)| v)
        .max()
}

/// The version currently OPEN - the one being worked on.
/// Distinct from `current_version`, which is the highest version RECORDED.
///
/// Normally they coincide: the `Version:` line names the open version, and a release freezes
/// the sheet under that name before advancing it. They diverge only for a sheet with no
/// `Version:` line, where everything in `versions/` has already been frozen, so the open
/// version is the next patch after the highest of them.
///
/// Conflating them is not cosmetic: the note a release freezes takes its name from this
/// number, so reading back an already-frozen version freezes a second, different note under
/// that name.
pub(crate) fn open_version(dir: &Path) -> Option<(u32, u32, u32)> {
    if let Some(sheet) = sheet_path(dir) {
        if let Some(v) = fs::read_to_string(&sheet)
            .ok()
            .and_then(|c| sheet_version(&c))
        {
            return Some(v);
        }
    }
    // No `Version:` line of its own: a game the playground versions has the playground's.
    if let Some(parent) = version_parent_dir(dir) {
        return open_version(&parent);
    }
    // No `Version:` line: everything in `versions/` is already frozen, so open the next patch.
    Some(next_version(current_version(dir), Bump::Patch))
}

/// The next version after `cur` (or the v0.0.1 seed when the project has none).
pub(crate) fn next_version(cur: Option<(u32, u32, u32)>, level: Bump) -> (u32, u32, u32) {
    match cur {
        None => (0, 0, 1), // every lab project starts here
        Some((a, b, c)) => match level {
            Bump::Patch => (a, b, c + 1),
            Bump::Minor => (a, b + 1, 0),
            Bump::Major => (a + 1, 0, 0),
        },
    }
}

/// Whether `cur` itself is a minor or a patch when nobody names one (`stages.md`, "Versions"):
/// minor when a feature epic closed on proof in it, else patch, with the feature that made it a
/// minor. It numbers `cur` ([`cut_version`]), never the version opened after it.
/// A standing epic (`<system> to standard`) is upkeep and an epic closed on landed work alone
/// is not proven, so neither counts. Major is the human's call, so it is never derived.
pub(crate) fn derived_bump(ix: &crate::epics::Index, cur: V) -> (Bump, Option<String>) {
    ix.closed_epics_in(cur, cur)
        .into_iter()
        .find(|e| e.verified && !crate::standing::is_standing(&e.system, &e.title))
        .map_or((Bump::Patch, None), |e| (Bump::Minor, Some(e.title)))
}

/// The number the open version `cur` is cut as when nobody names one, and the feature that
/// made it a minor. A version is numbered by its own epics: one holding a closed feature
/// ([`derived_bump`]) is the minor above the newest version frozen below it, and never lower
/// than `cur`, which a human's `--minor`, `--major` or `--next` may already have raised; any
/// other keeps `cur`, so a release only ever opens the patch above.
pub(crate) fn cut_version(dir: &Path, ix: &crate::epics::Index, cur: V) -> (V, Option<String>) {
    let (Bump::Minor, feature) = derived_bump(ix, cur) else {
        return (cur, None);
    };
    let (a, b, _) = version_notes(&dir.join("versions"))
        .into_iter()
        .map(|(v, _)| v)
        .filter(|v| *v < cur)
        .max()
        .unwrap_or((0, 0, 0));
    (cur.max((a, b + 1, 0)), feature)
}

/// Whether `--next` may open `next` after the open version `cur`.
///
/// Normally it must step up. `--renumber` lets it step DOWN, for a sheet whose number ran
/// ahead of the app's release tags: the open number
/// can never be tagged, so release tags would never advance the sheet again. Equal is refused
/// either way, since it would freeze the open version and reopen it.
pub(super) fn next_target_check(
    next: (u32, u32, u32),
    cur: (u32, u32, u32),
    renumber: bool,
) -> Result<()> {
    if next == cur || (next < cur && !renumber) {
        let hint = if next < cur {
            " (pass --renumber to realign a sheet that ran ahead of its tags)"
        } else {
            ""
        };
        bail!(
            "--next {} is not above the open version {}{hint}",
            fmt_version(next),
            fmt_version(cur)
        );
    }
    Ok(())
}

/// That org's current project by name (case-insensitive), if it has one.
pub(super) fn project_dir_in(p: &Profile, want: &str) -> Option<PathBuf> {
    indexed(p)
        .into_iter()
        .find(|(n, _)| n.to_lowercase() == want)
        .and_then(|(_, summary)| summary.parent().map(|d| d.to_path_buf()))
}

/// Resolve a current project's directory by name (case-insensitive), ACROSS ORGS.
///
/// A project name used to be resolvable only within the active org, so addressing a project
/// required knowing which org it was in:
///
///   notes ptask <name> list                 -> no current project named '<name>'
///   notes ptask --profile <org> <name> list  -> works
///
/// That does not scale with the number of orgs -- it is a flag whose correct value you memorise
/// per project -- and a keybinding cannot supply it at all, which is how it surfaced. Names are
/// unique across orgs (`project-map doctor` fails when one resolves in two roots), so the org is
/// derivable and should not have to be typed.
///
/// The active org still wins when it holds the name unambiguously, so explicit context is never
/// overridden. When several orgs hold it, the one carrying a live `## Tasks` sheet wins -- the
/// same tiebreak `lab_project_root` uses, and for the same reason: a leftover stub in one org
/// must not shadow the sheet someone is actually editing. Genuinely ambiguous stays an ERROR
/// naming the orgs, because guessing which of two live sheets you meant is how edits land in the
/// copy nothing reads.
pub(crate) fn project_dir(p: &Profile, name: &str) -> Result<PathBuf> {
    let want = project_map::canonical(name.trim()).to_lowercase();

    // Fast path: the active org has it AND it is the real sheet. No other org is consulted, so
    // the common case costs exactly what it did before.
    let active = project_dir_in(p, &want);
    if let Some(dir) = &active {
        if project_tasks::task_sheet(dir).is_some() {
            return Ok(dir.clone());
        }
    }

    let mut found: Vec<(String, PathBuf)> = Vec::new();
    if let Some(dir) = active {
        found.push((p.name.clone(), dir));
    }
    for org in config::all_profile_names().unwrap_or_default() {
        if org == p.name {
            continue;
        }
        // A profile that fails to resolve is skipped, not fatal: one broken org must not make
        // every other org's projects unaddressable.
        let Ok(op) = config::resolve(Some(&org)) else {
            continue;
        };
        if let Some(dir) = project_dir_in(&op, &want) {
            found.push((org, dir));
        }
    }

    let with_sheet: Vec<(String, PathBuf, bool)> = found
        .into_iter()
        .map(|(o, d)| {
            let live = project_tasks::task_sheet(&d).is_some();
            (o, d, live)
        })
        .collect();
    choose_project_dir(name, with_sheet)
}

/// The org (profile) whose project `name` resolves to, as [`project_dir`] picks it; None when it
/// resolves nowhere or the org is not a configured profile. The queue item working a moved row
/// records it (`agent-queue rehome --profile`).
pub(crate) fn project_org(p: &Profile, name: &str) -> Option<String> {
    let dir = project_dir(p, name).ok()?;
    let want = project_map::canonical(name.trim()).to_lowercase();
    if project_dir_in(p, &want).as_ref() == Some(&dir) {
        return Some(p.name.clone());
    }
    config::all_profile_names()
        .unwrap_or_default()
        .into_iter()
        .filter(|org| *org != p.name)
        .find(|org| {
            config::resolve(Some(org))
                .ok()
                .and_then(|op| project_dir_in(&op, &want))
                .as_ref()
                == Some(&dir)
        })
}

/// Pick between orgs that all hold the same project name. Split out from the directory walk so
/// the POLICY is testable without a config file or a vault on disk — the walk is I/O, this is
/// the decision, and the decision is the part that has been wrong before.
pub(super) fn choose_project_dir(
    name: &str,
    mut found: Vec<(String, PathBuf, bool)>,
) -> Result<PathBuf> {
    match found.len() {
        0 => bail!("no current project named '{name}' in any org"),
        1 => Ok(found.remove(0).1),
        _ => {
            // Carrying a live `## Tasks` sheet is what makes a copy the real one. 2026-08-11: a
            // stub in the always-first personal root shadowed the live sheet held by another
            // org, so writes went to the copy nothing read.
            let live: Vec<&(String, PathBuf, bool)> = found.iter().filter(|(_, _, l)| *l).collect();
            if live.len() == 1 {
                return Ok(live[0].1.clone());
            }
            let orgs: Vec<&str> = found.iter().map(|(o, _, _)| o.as_str()).collect();
            bail!(
                "'{name}' exists in {} orgs ({}) — pass --profile to say which",
                found.len(),
                orgs.join(", ")
            );
        }
    }
}
