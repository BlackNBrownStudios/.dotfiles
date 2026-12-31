//! Checks over lab projects: their dirs, stages, game status, profiles and sheets.

use super::*;

/// Checks 6 and 6b: each lab project is a registered name (one that is not can only mint one), and
/// lives in one root: two copies drift, and which one a tool reads is not visible from either
/// (2026-08-11, a week of wave items typed into the stub copy).
pub(super) fn lab_projects(roots: Option<&[String]>, c: &Ctx, r: &mut Report) {
    let Some(roots) = roots else {
        return r.skip("lab roots unavailable (notes cannot run); cannot check lab projects");
    };
    let mut seen: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut n = 0;
    let mut bad = 0;
    for root in roots {
        for d in dir_entries(Path::new(root))
            .into_iter()
            .filter(|d| d.is_dir())
        {
            let name = file_name(&d);
            n += 1;
            if !c.is_known(&name) {
                r.fail(format!(
                    "lab project \"{name}\" names no registered project (it can only mint one)"
                ));
                bad += 1;
            }
            seen.entry(name).or_default().push(root);
        }
    }
    if n == 0 {
        return r.skip("lab roots present but empty");
    } else if bad == 0 {
        r.pass(format!("all {n} lab projects are registered"));
    }
    let dups: Vec<_> = seen.iter().filter(|(_, rs)| rs.len() > 1).collect();
    for (name, rs) in &dups {
        let roots: String = rs.iter().map(|x| format!("{x} ")).collect();
        r.fail(format!(
            "lab project \"{name}\" lives in more than one root: {roots}(delete the stale one)"
        ));
    }
    if dups.is_empty() {
        r.pass("no lab project name resolves in two roots");
    }
}

/// Check 6c: each lab project's head declares a stage tag (a declared fact no tool derives: a toy
/// and a load-bearing app ship alike), and `project-stage-check` says it meets it: its exit 1 is a
/// FAIL, 0 with FAIL rows the report-only window (WARN), 2 could not run (SKIP).
pub(super) fn stages(roots: Option<&[String]>, c: &Ctx, r: &mut Report) {
    if c.ladder.is_empty() {
        return r.skip("notes projects --stages printed nothing; cannot check project stages");
    }
    let Some(roots) = roots else {
        return r.skip("lab roots unavailable (notes cannot run); cannot check project stages");
    };
    // The checker built beside this binary, as the bash ran the one beside itself: a PATH one may be
    // another checkout's.
    let stage_check = fleet_base::env_set("STAGE_CHECK").unwrap_or_else(|| {
        fleet_base::checkout::own_exe()
            .map(|me| {
                me.with_file_name("project-stage-check")
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|_| "project-stage-check".into())
    });
    let (mut n, mut quiet) = (0, true);
    for d in roots
        .iter()
        .flat_map(|root| dir_entries(Path::new(root)))
        .filter(|d| d.join("summary.md").is_file())
    {
        let name = file_name(&d);
        n += 1;
        let Some(stage) = lab_stage(c, &d) else {
            r.skip(format!(
                "notes projects --front-page printed no path; cannot read \"{name}\" stage tag"
            ));
            quiet = false;
            continue;
        };
        if stage.is_empty() {
            r.warn(format!("lab project \"{name}\" declares no stage (tag its sheet #draft, or: notes projects --stage {name} --set draft)"));
            quiet = false;
            continue;
        }
        quiet &= stage_verdict(c, r, &stage_check, &name, &stage);
    }
    if n == 0 {
        r.skip("lab roots present but empty; no stages to check");
    } else if quiet {
        r.pass(format!("all {n} lab projects declare a stage and meet it"));
    }
}

/// What `project-stage-check` says of lab project NAME at STAGE, as a report line; whether it was
/// silent (a pass).
pub(super) fn stage_verdict(
    c: &Ctx,
    r: &mut Report,
    stage_check: &str,
    name: &str,
    stage: &str,
) -> bool {
    let run = fleet_base::output(
        Command::new(stage_check)
            .args([name, "--stage", stage])
            .env("LAB_STAGES", c.ladder.join(" "))
            .stdin(Stdio::null()),
    );
    let Ok(run) = run else {
        r.skip(format!(
            "project-stage-check could not run for \"{name}\": it did not start"
        ));
        return false;
    };
    let (rc, out) = (
        run.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&run.stdout),
    );
    if rc == 2 {
        let err = String::from_utf8_lossy(&run.stderr);
        r.skip(format!(
            "project-stage-check could not run for \"{name}\": {}",
            out.lines().chain(err.lines()).last().unwrap_or("")
        ));
        return false;
    }
    let rows: Vec<&str> = out.lines().filter(|l| l.starts_with("FAIL")).collect();
    if rows.is_empty() && rc == 0 {
        return true;
    }
    let mut at: Vec<&str> = Vec::new();
    for s in rows.iter().filter_map(|l| l.split_whitespace().nth(1)) {
        if !at.contains(&s) {
            at.push(s);
        }
    }
    let at = if at.is_empty() {
        String::new()
    } else {
        format!(" (at {})", at.join(","))
    };
    let msg = format!(
        "lab project \"{name}\" fails {} row(s) of #{stage}{at}; see: project-stage-check {name}",
        rows.len()
    );
    if rc != 0 {
        r.fail(msg)
    } else {
        r.warn(msg)
    }
    false
}

/// The ladder stage lab dir D's front page declares in its head, "" for none; None when notes names
/// no front page.
pub(super) fn lab_stage(c: &Ctx, d: &Path) -> Option<String> {
    let page = crate::stage_check::front_page(&d.to_string_lossy()).ok()?;
    let text = std::fs::read_to_string(page).unwrap_or_default();
    let ladder: Vec<&str> = c.ladder.iter().map(String::as_str).collect();
    Some(
        fleet_base::text::head_tag(&text, &ladder)
            .unwrap_or("")
            .to_string(),
    )
}

/// Check 6d: a game's playground `status` and its lab tag use one ladder, written in two places; the
/// game JSON is read from the remote branch, so a clone on a feature branch does not decide.
pub(super) fn game_status(roots: Option<&[String]>, c: &Ctx, r: &mut Report) {
    let (Some(roots), false) = (roots, c.ladder.is_empty()) else {
        return r.skip("no ladder or lab roots; cannot compare game statuses with lab stages");
    };
    let (mut checked, mut bad) = (0, 0);
    for (name, t) in c
        .trackers()
        .filter(|(_, t)| t.at("type").as_str() == Some("game") && nonempty(t.at("path")))
    {
        let repo = scope::repo_path(&c.reg, name);
        let lab = roots
            .iter()
            .map(|root| Path::new(root).join(name))
            .find(|d| d.join("summary.md").is_file());
        let (Some(lab), true) = (
            lab,
            !repo.is_empty() && Path::new(&repo).join(".git").exists(),
        ) else {
            continue;
        };
        let Some(stage) = lab_stage(c, &lab) else {
            r.skip(format!(
                "notes projects --front-page printed no path; cannot check \"{name}\" game status"
            ));
            continue;
        };
        let (path, branch) = (
            t.at("path").text(),
            t.or("branch", &Value::Null)
                .as_str()
                .unwrap_or("main")
                .to_string(),
        );
        let rf = format!("origin/{branch}");
        let statuses = game_statuses(&repo, &rf, &path);
        let shown = if stage.is_empty() { "unset" } else { &stage };
        if statuses.is_empty() {
            r.warn(format!("game project \"{name}\" has no Game-category JSON under {path} on {rf}, so its #{shown} cannot be checked against a game status"));
            continue;
        }
        checked += 1;
        for st in statuses.iter().filter(|st| **st != stage) {
            r.fail(format!("game project \"{name}\" is #{shown} on its lab sheet but its game status is {st} on {rf}; move one (notes projects --stage {name} --set {st}, or the game's status on the admin site, then Save to repo)"));
            bad += 1;
        }
    }
    if checked > 0 && bad == 0 {
        r.pass(format!(
            "{checked} game project(s): lab stage agrees with the game status"
        ));
    }
}

/// The lowercased `status` (Draft when unset) of each Game-category JSON under PATH's
/// `Resources/Games/` on ref RF of REPO, unique and sorted.
pub(super) fn game_statuses(repo: &str, rf: &str, path: &str) -> BTreeSet<String> {
    let files = tags::git(repo, &["ls-tree", "-r", "--name-only", rf, "--", path]).1;
    files
        .lines()
        .filter(|f| {
            f.rsplit_once('/').is_some_and(|(dir, file)| {
                dir.ends_with("/Resources/Games") && file.ends_with(".json")
            })
        })
        .filter_map(|f| json::parse(&tags::git(repo, &["show", &format!("{rf}:{f}")]).1))
        .filter(|g| g.at("category").as_str() == Some("Game"))
        .map(|g| {
            g.or("status", &Value::Str("Draft".into()))
                .text()
                .to_lowercase()
        })
        .collect()
}

/// `notes config --profiles`, empty when notes cannot say.
pub(super) fn notes_profiles() -> Vec<String> {
    crate::release_state::facts::quiet("notes", &["config", "--profiles"])
        .1
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Profile P's projects root when it is a directory here.
pub(super) fn profile_root(p: &str) -> Option<PathBuf> {
    let out = crate::release_state::facts::quiet("notes", &["--profile", p, "path", "projects"]).1;
    Some(PathBuf::from(out)).filter(|d| !d.as_os_str().is_empty() && d.is_dir())
}

/// Check 7: the registry owns each project's wiring, so each `lab` is a notes profile, a project
/// with a lab has a type from the closed set and a dir under that profile (current or archived),
/// and every dir under a profile says that profile: a dir moved between orgs fails here instead of
/// reading the wrong org's state. A work project this machine does not list is checked on its own.
pub(super) fn labs(c: &Ctx, profiles: &[String], types: &str, r: &mut Report) {
    let declared: Vec<_> = c
        .trackers()
        .filter(|(_, t)| t.at("lab").truthy() || t.at("type").truthy())
        .collect();
    let mut bad = 0;
    for (name, t) in &declared {
        bad += r.fails(declaration_faults(c, profiles, types, name, t));
    }
    for p in profiles {
        bad += r.fails(orphan_dirs(c, p));
    }
    let n = declared.len();
    if n == 0 {
        r.skip("no registry entry declares a lab or type");
    } else if profiles.is_empty() {
        if bad == 0 {
            r.pass(format!("all {n} lab/type declarations use known types"));
        }
        r.skip("notes CLI unavailable; cannot match lab dirs to the registry");
    } else if bad == 0 {
        r.pass(format!(
            "all {n} lab/type declarations are valid, and lab dirs match the registry both ways"
        ));
    }
}

/// The faults of one tracker's `lab` and `type`: the type is in TYPES, a lab has a type, and (with
/// notes profiles to look at, on a machine that lists it) the lab is a profile that holds NAME.
pub(super) fn declaration_faults(
    c: &Ctx,
    profiles: &[String],
    types: &str,
    name: &str,
    t: &Value,
) -> Vec<String> {
    let mut out = Vec::new();
    let field = |f: &str| match t.at(f) {
        v if v.truthy() => v.text(),
        _ => String::new(),
    };
    let (lab, ty) = (field("lab"), field("type"));
    if !ty.is_empty() && !types.split(' ').any(|x| x == ty) {
        out.push(format!(
            "trackers.{name} has type \"{ty}\" (one of: {types})"
        ));
    }
    if lab.is_empty() {
        return out;
    }
    if ty.is_empty() {
        out.push(format!(
            "trackers.{name} has lab \"{lab}\" but no type (one of: {types})"
        ));
    }
    if profiles.is_empty() || !c.listed.iter().any(|k| k == name) {
        return out;
    }
    if !profiles.contains(&lab) {
        let all: String = profiles.iter().map(|p| format!("{p} ")).collect();
        out.push(format!(
            "trackers.{name} has lab \"{lab}\", which is not a notes profile ({all})"
        ));
        return out;
    }
    let Some(root) = profile_root(&lab) else {
        return out;
    };
    let archived = root.parent().map(|p| p.join("archived").join(name));
    if !root.join(name).is_dir() && !archived.is_some_and(|a| a.is_dir()) {
        out.push(format!(
            "trackers.{name} has lab \"{lab}\" but {} has no {name}/ (current or archived)",
            root.display()
        ));
    }
    out
}

/// A lab dir under profile P whose tracker names another lab.
pub(super) fn orphan_dirs(c: &Ctx, p: &str) -> Vec<String> {
    let Some(root) = profile_root(p) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in dir_entries(&root).into_iter().filter(|d| d.is_dir()) {
        let name = file_name(&d);
        let lab = c.tracker(&name).str_at("lab");
        if lab != p {
            out.push(format!(
                "lab project \"{name}\" sits under profile {p} but trackers.{name}.lab is \"{}\"",
                if lab.is_empty() { "unset" } else { lab }
            ));
        }
    }
    out
}

/// Check 7b: a shipping app or game's sheet `Version:` is the next open version, so one at its newest
/// tag is the roll window (agentctl-wave-roll rolls it every 30 minutes: WARN), one below it a roll
/// that is not happening (FAIL).
pub(super) fn sheets(c: &Ctx, profiles: &[String], r: &mut Report) {
    if profiles.is_empty() {
        return r.skip("notes CLI unavailable; cannot compare sheets to release tags");
    }
    let (mut n, mut quiet) = (0, true);
    let apps = c.trackers().filter(|(_, t)| {
        t.at("lab").truthy() && matches!(t.at("type").as_str(), Some("app" | "game"))
    });
    for (name, t) in apps {
        let Some(readme) = profile_root(&t.at("lab").text())
            .map(|root| root.join(name).join("README.md"))
            .filter(|f| f.is_file())
        else {
            continue;
        };
        let shipped = version::shipped(&c.reg, name);
        if shipped.is_empty() {
            continue;
        }
        n += 1;
        let sheet = sheet_version(&std::fs::read_to_string(readme).unwrap_or_default());
        match sheet_verdict(&sheet, &shipped) {
            Verdict::Ahead => continue,
            Verdict::NoLine => r.fail(format!("lab project \"{name}\" ships {shipped} but its sheet declares no Version: line")),
            Verdict::At => r.warn(format!("lab project \"{name}\" sheet {sheet} is the shipped tag; agentctl-wave-roll rolls it on its next pass")),
            Verdict::Behind => r.fail(format!("lab project \"{name}\" sheet {sheet} is behind its shipped tag {shipped} (run: agentctl-wave-roll {name})")),
        }
        quiet = false;
    }
    if n == 0 {
        r.skip("no app or game here has a sheet and a release tag to compare");
    } else if quiet {
        r.pass(format!(
            "all {n} shipping apps and games have a sheet ahead of their newest tag"
        ));
    }
}

/// Where a sheet's version stands against the newest shipped tag.
#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Ahead,
    NoLine,
    At,
    Behind,
}

pub(super) fn sheet_verdict(sheet: &str, shipped: &str) -> Verdict {
    if sheet.is_empty() {
        Verdict::NoLine
    } else if sheet == shipped {
        Verdict::At
    } else if tags::version_ge(shipped, sheet) {
        Verdict::Behind
    } else {
        Verdict::Ahead
    }
}

/// The `v<digits and dots>` of a sheet's first `Version:` line, "" for none.
pub(super) fn sheet_version(text: &str) -> String {
    text.lines()
        .filter_map(|l| l.strip_prefix("Version:"))
        .map(|v| {
            v.trim_start().strip_prefix('v').map(|d| {
                d.chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect::<String>()
            })
        })
        .find_map(|d| {
            d.filter(|d| d.starts_with(|c: char| c.is_ascii_digit()))
                .map(|d| format!("v{d}"))
        })
        .unwrap_or_default()
}
