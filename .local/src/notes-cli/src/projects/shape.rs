//! lanes, scaffolding and shape findings

use super::*;
use crate::agent_sheet::Lane;

/// The `archived/` sibling of the current-projects dir.
pub(super) fn archived_dir(p: &Profile) -> Option<PathBuf> {
    p.projects.as_ref()?.parent().map(|d| d.join("archived"))
}

/// `- [[<vault-relative target>|<name>]]` — the index lane entry for a project note.
pub(super) fn lane_line(p: &Profile, target: &Path, name: &str) -> String {
    format!("- [[{}|{}]]", config::wikilink(&p.root, target), name)
}

/// Real (non-placeholder) entries in a lane.
pub(super) fn lane_entries(content: &str, heading: &str) -> Vec<String> {
    md::section_lines(content, heading)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && t != "-" && !(t.starts_with('_') && t.ends_with('_'))
        })
        .collect()
}

/// Drop a lane's `_(nothing yet)_` placeholder — called before inserting a real entry.
pub(super) fn strip_lane_placeholder(content: &str, heading: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_lane = false;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            in_lane = rest.trim().eq_ignore_ascii_case(heading);
            out.push(line.to_string());
            continue;
        }
        let t = line.trim();
        if in_lane && t.starts_with('_') && t.ends_with('_') && !t.is_empty() {
            continue; // placeholder — drop
        }
        out.push(line.to_string());
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Re-add `_(nothing yet)_` when a lane has been emptied, so the hub reads cleanly.
pub(super) fn ensure_lane_placeholder(content: &str, heading: &str) -> String {
    if !lane_entries(content, heading).is_empty() {
        return content.to_string();
    }
    md::insert_under_heading(content, heading, &["_(nothing yet)_".to_string()])
}

/// Remove the first entry naming `name` from the `## heading` lane.
/// `None` when the lane has no such entry.
pub(super) fn remove_from_lane(content: &str, heading: &str, name: &str) -> Option<String> {
    let want = name.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut in_lane = false;
    let mut removed = false;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            in_lane = rest.trim().eq_ignore_ascii_case(heading);
            out.push(line.to_string());
            continue;
        }
        if in_lane && !removed {
            if let Some((_, n)) = parse_wikilink(line) {
                if n.to_lowercase() == want {
                    removed = true;
                    continue; // drop the entry
                }
            }
        }
        out.push(line.to_string());
    }
    if !removed {
        return None;
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    Some(joined)
}

/// Add `name`'s entry (linking `target`) to the `## heading` lane of index `content`.
///
/// `notes projects` reads the Current lane, else the dir scan, so a first entry written into
/// a Current lane with none would flip it from every project to just this one (bnb,
/// 2026-11-05). An empty Current lane is seeded from the dir scan first, so adding a project
/// never drops the others.
pub(super) fn add_to_lane(
    p: &Profile,
    content: &str,
    heading: &str,
    target: &Path,
    name: &str,
) -> String {
    // The new entry goes first, where an insert into a listed lane puts it too.
    let mut lines = vec![lane_line(p, target, name)];
    if heading.eq_ignore_ascii_case("Current") && current_lane(p, content).is_empty() {
        for (n, summary) in daily::discover_project_dirs(p) {
            if !n.eq_ignore_ascii_case(name) {
                let dir = summary.parent().unwrap_or(&summary);
                lines.push(lane_line(p, &front_page(dir), &n));
            }
        }
    }
    let content = strip_lane_placeholder(content, heading);
    md::insert_under_heading(&content, heading, &lines)
}

/// Move a project's index entry from one lane to another (rewriting its link target).
pub(super) fn move_lane(
    p: &Profile,
    index: Option<(PathBuf, String)>,
    from: &str,
    to: &str,
    name: &str,
    new_summary: &Path,
) -> Result<()> {
    let Some((idx, content)) = index else {
        return Ok(()); // no index configured — the dir move is the whole story
    };
    let content = remove_from_lane(&content, from, name).unwrap_or(content);
    let content = ensure_lane_placeholder(&content, from);
    let content = add_to_lane(p, &content, to, new_summary, name);
    fs::write(idx, content)?;
    Ok(())
}

/// Reject names that would escape the projects dir or collide with the index.
pub(super) fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('/') || name.starts_with('.') || name == "index" {
        bail!("invalid project name '{name}' (no slashes / leading dot)");
    }
    Ok(())
}

/// Scaffold for a new `summary.md`: two generated blocks and nothing a person edits. The
/// task list lives on the README sheet ([`sheet_body`]). The STATUS/AUTO markers are
/// load-bearing (lab-status and lab-sync key on them), so they are verbatim. There is no
/// wiring marker: that is the project's entry in project-map.json.
///
/// There is deliberately NO `## → For the agents` section. It was the human's channel TO
/// the agent, and it was the wrong one in the most complete way available: the session
/// preflight read it, and it sat as the untouched placeholder in all seven live projects,
/// while the project BOARD held 41 open items — 21 of them `#ai` — that nothing read.
/// Scaffolding it into every new project only widened the trap, because a section that
/// invites you to "type a want" and is then read by nothing is worse than no section.
/// The agent lane of the project board is the channel now, and the preflight reads that.
///
/// There is deliberately NO `<!-- canonical: -->` line. The directory name IS the
/// project name: project-map.json is the sole registry and the sole minter, and
/// project-map-doctor fails if a lab directory has no entry there. Scaffolding a marker
/// here is what created the problem it was meant to solve -- every new project got a
/// second, hand-editable place to declare its name, and four of them ended up naming
/// projects the registry had never heard of.
///
/// The maturity tag is NOT here: it is `#draft` on the sheet's `Version:` line, where a
/// person can see and change it. See the stage/group section above. This file keeps only
/// generated blocks.
pub(super) fn summary_template(name: &str) -> String {
    include_str!("../../templates/summary.md").replace("{name}", name)
}

/// The core every project carries, relative to its dir, in the order they are scaffolded:
///
/// - `README.md`: the task sheet, every row of both owners, `summary.md`: STATUS + AUTO.
/// - `ideas.md`: unshaped ideas, kept by hand.
///
/// Every other note doc (pitch, briefs, research) lives in `docs/`. A project's registry
/// type adds root files on top of this core: [`Overlays`].
pub(crate) const SHAPE: [&str; 3] = ["README.md", "summary.md", "ideas.md"];

/// Root files a project may hold without the shape requiring them: the agents' own
/// nice-to-haves, written only by `notes improve`.
pub(super) const OPTIONAL_ROOT_MD: [&str; 1] = ["improvements.md"];

/// A fresh `ideas.md`.
pub(crate) fn ideas_template(name: &str) -> String {
    include_str!("../../templates/ideas.md").replace("{name}", name)
}

/// What a project carries beyond [`SHAPE`]: its type in the project registry, and that
/// type's `[project_type.<type>]` table from config. `reg` is None when there is no
/// registry on this machine; then nothing is typed and `--new` checks no name.
#[derive(Default)]
pub(crate) struct Overlays {
    pub reg: Option<Registry>,
    pub(super) types: HashMap<String, ProjectType>,
}

/// The overlay of a type config has no table for.
pub(super) static NO_EXTRAS: ProjectType = ProjectType {
    files: Vec::new(),
    requires: Vec::new(),
};

impl Overlays {
    pub fn load() -> Result<Self> {
        Ok(Overlays {
            reg: Registry::load(),
            types: config::project_types()?,
        })
    }

    /// The registry, `name`'s type in it, and that type's table ([`NO_EXTRAS`] when config
    /// has none). None when there is no registry or `name` has no type.
    pub(super) fn of(&self, name: &str) -> Option<(&Registry, String, &ProjectType)> {
        let reg = self.reg.as_ref()?;
        let kind = reg.kind(name)?;
        let t = self.types.get(&kind).unwrap_or(&NO_EXTRAS);
        Some((reg, kind, t))
    }

    /// The files `name` carries: [`SHAPE`], then its type's `files`.
    pub(super) fn shape_files<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        let extra = self
            .of(name)
            .map_or(&[][..], |(_, _, t)| t.files.as_slice());
        SHAPE
            .iter()
            .copied()
            .chain(extra.iter().map(String::as_str))
    }

    /// The root `*.md` files `name` may hold: the core root files plus its type's `files`.
    /// An untyped project may hold any type's, so a missing registry never makes a file loose.
    pub(super) fn root_md(&self, name: &str) -> Vec<&str> {
        let extra: Vec<&str> = match self.of(name) {
            Some((_, _, t)) => t.files.iter().map(String::as_str).collect(),
            None => self
                .types
                .values()
                .flat_map(|t| t.files.iter().map(String::as_str))
                .collect(),
        };
        SHAPE
            .iter()
            .copied()
            .chain(OPTIONAL_ROOT_MD)
            .chain(extra)
            .filter(|f| !f.contains('/'))
            .collect()
    }
}

/// Write every [`Overlays::shape_files`] file `dir` lacks, never touching one that exists.
/// Returns the files written, in that order.
pub(super) fn scaffold_missing(dir: &Path, name: &str, o: &Overlays) -> Result<Vec<PathBuf>> {
    let mut wrote = Vec::new();
    for rel in o.shape_files(name) {
        let path = dir.join(rel);
        if path.exists() {
            continue;
        }
        let body = match rel {
            "README.md" => sheet_body(&format!("# {name}"), "v0.0.1"),
            "summary.md" => summary_template(name),
            "ideas.md" => ideas_template(name),
            other => {
                let stem = Path::new(other).file_stem().unwrap_or_default();
                format!("# {name} - {}\n", stem.to_string_lossy())
            }
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, body)?;
        wrote.push(path);
    }
    Ok(wrote)
}

/// `notes projects --new <name>`: scaffold the project [`SHAPE`], plus the overlay files
/// of its registry type, under `current/<name>/` and add it to the index's `## Current`
/// lane. Prints each file written. When a registry is present, a name it does not know is
/// refused before anything is written: the registry is the one place a project is named.
///
/// On a project that already exists it writes only the files it is missing and leaves the
/// index alone, so the same verb brings an old project up to the shape.
pub fn new_project(p: &Profile, log: &Logger, name: &str, o: &Overlays) -> Result<()> {
    let name = name.trim();
    check_name(name)?;
    if o.reg.as_ref().is_some_and(|r| !r.known(name)) {
        bail!("'{name}' is not a registered project: add its entry to project-map.json first");
    }
    let Some(dir_root) = p.projects.as_ref() else {
        bail!("this profile has no `projects` dir configured");
    };
    let dir = dir_root.join(name);
    let existed = dir.exists();
    // Read before anything is written: an unreadable index leaves no project half made.
    let index = if existed { None } else { read_index(p)? };
    fs::create_dir_all(&dir)?;
    let wrote = scaffold_missing(&dir, name, o)?;

    if let Some((idx, content)) = index {
        let content = add_to_lane(p, &content, "Current", &front_page(&dir), name);
        fs::write(idx, content)?;
    }
    if existed && wrote.is_empty() {
        println!("{name} already has every shape file");
        return Ok(());
    }
    let verb = if existed { "filled in" } else { "created" };
    log.info(
        "projects",
        &format!("{verb} {} ({} files)", dir.display(), wrote.len()),
    );
    for f in &wrote {
        println!("{}", f.display());
    }
    Ok(())
}

/// The dirs a project root may hold besides its files: the agent notes (`agent/versions/`),
/// frozen versions, the release windows (`sprints/`), and `docs/`, which takes everything else.
pub(super) const ROOT_DIRS: [&str; 4] = ["agent", "versions", "sprints", "docs"];

/// What a project's [`SHAPE`] check finds, one line per finding:
///
/// - a missing shape file or type overlay file (`notes projects --new <name>` writes it);
/// - a registry fact its type requires and the registry lacks (only `repo` today);
/// - a root entry outside the shape: a `*.md` outside [`Overlays::root_md`] or a dir outside
///   [`ROOT_DIRS`] belongs in `docs/`, any other file in `docs/assets/` (dotfiles are not
///   checked; a version note or a changelog is the layout check's finding, fixed by `--migrate`);
/// - an open row written twice on one sheet (same [`md::task_key`]).
pub(crate) fn shape_findings(dir: &Path, name: &str, o: &Overlays) -> Vec<String> {
    let mut out = required_findings(dir, name, o);

    // The sheet `--target` writes, README.md or tasks.md, so a hand edit on either is seen.
    let sheet = read_or_empty(sheet_path(dir));
    if let Some(raw) = target_raw(&sheet).filter(|raw| parse_target(raw).is_err()) {
        out.push(format!(
            "malformed `{TARGET} {raw}` (notes projects --target {name} --set 'vX.Y.Z YYYY-MM-DD')"
        ));
    }

    out.extend(loose_root_findings(dir, name, o));

    if let Ok(content) = fs::read_to_string(dir.join("summary.md")) {
        out.extend(summary_findings(&content));
    }

    let tree = crate::epics::Index::of(dir, open_version(dir));
    if let Ok(content) = fs::read_to_string(dir.join("README.md")) {
        out.extend(sheet_findings(name, &content, &tree));
    }
    out.extend(tree.findings());
    out
}

/// The shape files the project lacks and the registry facts its type requires and lacks.
fn required_findings(dir: &Path, name: &str, o: &Overlays) -> Vec<String> {
    let mut out = Vec::new();
    for rel in o.shape_files(name) {
        if !dir.join(rel).exists() {
            out.push(format!("missing {rel} (notes projects --new {name})"));
        }
    }
    if let Some((reg, kind, t)) = o.of(name) {
        for need in &t.requires {
            match need.as_str() {
                "repo" if !reg.has_repo(name) => out.push(format!(
                    "type {kind} requires a repo: set trackers.{name}.repo or register its repo in paths"
                )),
                "repo" => {}
                other => out.push(format!(
                    "type {kind} requires \"{other}\", which notes cannot check (only \"repo\")"
                )),
            }
        }
    }
    out
}

/// The root entries outside the shape, sorted, each with where it belongs.
fn loose_root_findings(dir: &Path, name: &str, o: &Overlays) -> Vec<String> {
    let root_md = o.root_md(name);
    let mut loose: Vec<(String, bool)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.to_string(), e.path().is_dir())))
        .filter(|(f, _)| !f.starts_with('.'))
        .filter(|(f, is_dir)| {
            if *is_dir {
                !ROOT_DIRS.contains(&f.as_str())
            } else {
                !root_md.contains(&f.as_str())
                    && !is_version_file(f)
                    && !f.eq_ignore_ascii_case("changelog.md")
            }
        })
        .collect();
    loose.sort();
    loose
        .into_iter()
        .map(|(f, is_dir)| {
            if is_dir {
                format!("loose {f}/ (move it to docs/)")
            } else if f.ends_with(".md") {
                format!("loose {f} (move it to docs/)")
            } else {
                format!("loose {f} (move it to docs/assets/)")
            }
        })
        .collect()
}

/// The sheet's own findings: twice-open rows, bad rows, untriaged, row counts, rootless, owners.
fn sheet_findings(name: &str, content: &str, tree: &crate::epics::Index) -> Vec<String> {
    let mut out = Vec::new();
    let label = "sheet";
    for (key, n) in duplicate_open_rows(content) {
        out.push(format!("{label} has \"{key}\" open {n} times"));
    }
    for f in row_findings(content, false) {
        out.push(format!("{label} {f}"));
    }
    let today = chrono::Local::now().date_naive();
    out.extend(untriaged_finding(content, today).map(|f| format!("{label} {f}")));
    out.extend(row_count_findings(label, content));
    let mut owners = Owners::default();
    owners.count(content);
    out.extend(rootless_finding(&tree.rootless(label, content)));
    out.extend(owners.finding(name));
    out
}

/// The open rows of the sheet that reach no epic (`epics::Index::rootless`), as one count.
fn rootless_finding(rootless: &[String]) -> Option<String> {
    let first = rootless.first()?;
    Some(format!(
        "{} open row(s) reach no epic, file each under one with #of/<epic> (first: {first})",
        rootless.len()
    ))
}

/// Who owns a project's open rows: a `#owner/` tag, else the human (notes-cli docs/board.md, "The task row").
#[derive(Default)]
pub(crate) struct Owners {
    human: usize,
    agent: usize,
    /// The open rows with no `#owner/` tag, the human's by default.
    by_sheet: usize,
}

impl Owners {
    /// Add the open rows of the sheet `content`.
    pub(crate) fn count(&mut self, content: &str) {
        for (_, line) in md::section_numbered(content, sheet::TASKS)
            .into_iter()
            .filter(|(_, l)| l.starts_with("- [") && md::is_open_task(l))
        {
            match crate::agent_sheet::owner(line) {
                Lane::Human => self.human += 1,
                Lane::Agent => self.agent += 1,
            }
            if crate::agent_sheet::owner_of(line).is_none() {
                self.by_sheet += 1;
            }
        }
    }

    /// The project's owner count, while any open row carries no `#owner/` tag.
    pub(crate) fn finding(&self, name: &str) -> Option<String> {
        (self.by_sheet > 0).then(|| {
            format!(
                "owners: {} human, {} agent, {} of them with no #owner/ tag (`notes ptask {name} owner <id> human|agent` tags one)",
                self.human, self.agent, self.by_sheet
            )
        })
    }
}

/// `summary.md` is generated: frontmatter, a title, the template's two pointer lines, and
/// the STATUS and AUTO blocks. Any other line is hand text, or a retired marker
/// (`cockpit:`, `nextup:auto`) that nothing reads any more; it belongs on the sheet or
/// under `docs/`.
pub(super) fn summary_findings(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in ["STATUS", "AUTO"] {
        let has = |edge: &str| content.contains(&format!("<!-- {block}:{edge}"));
        if !has("START") || !has("END") {
            out.push(format!("summary.md has no {block} block"));
        }
    }
    let mut front = content.starts_with("---\n");
    let mut in_block = false;
    let mut stray = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if front {
            front = i == 0 || line != "---";
            continue;
        }
        if line.contains(":START") && (line.contains("STATUS") || line.contains("AUTO")) {
            in_block = true;
        }
        if in_block {
            in_block = !(line.contains("STATUS:END") || line.contains("AUTO:END"));
            continue;
        }
        let t = line.trim();
        let allowed = t.is_empty()
            || t.starts_with("# ")
            || t.starts_with("Working sheet:")
            || t.starts_with("Wants for the agents");
        if !allowed {
            stray.push(i + 1);
        }
    }
    if let Some(first) = stray.first() {
        out.push(format!(
            "summary.md line {first}: {} line(s) outside STATUS and AUTO (hand text goes on the sheet or under docs/)",
            stray.len()
        ));
    }
    out
}

/// Priority words no reader knows. A row carrying one sorts as untagged (normal), so the
/// word looks meaningful and is not.
pub(super) const RETIRED_PRIORITIES: &[&str] = &["medium", "p0", "p1", "p2", "p3"];

/// Why an edit from `old` to `new` is refused: `new` carries a [`RETIRED_PRIORITIES`] word or a
/// retired tag ([`refuse_retired_tag`]),
/// before its marker, that `old` did not. A row that already had one still takes an edit, so
/// it can be fixed or closed.
pub(crate) fn refuse_retired(old: &str, new: &str) -> anyhow::Result<()> {
    let retired = |line: &str| -> Vec<String> {
        let head = line.find("<!--").map_or(line, |i| &line[..i]);
        md::find_hashtags(head)
            .into_iter()
            .filter(|t| RETIRED_PRIORITIES.contains(&t.as_str()))
            .collect()
    };
    let had = retired(old);
    match retired(new).into_iter().find(|t| !had.contains(t)) {
        Some(t) => anyhow::bail!(
            "#{t} is not a priority (urgent, high, normal or low; quote it in backticks to mean the word), so nothing was written"
        ),
        None => refuse_retired_tag(old, new),
    }
}

/// Tags nothing reads any more. Each looks meaningful on a row and changes nothing.
/// `#ci` work is the `ci(<area>):` type; `#oneshot`, `#ai` and `#high-priority` have no reader;
/// `#o` is the stub a mid-tag length cut left of `#of/<id>` (inbox-triage `clean`, ar-12175).
pub(super) const RETIRED_TAGS: &[&str] = &["oneshot", "ci", "ai", "high-priority", "o"];

/// Retired tag families, refused on a write as well as flagged by doctor, each with what a row
/// says instead: `#pts/<n>` (ar-12174) and `#worker/<name>` (ar-12173).
pub(super) const RETIRED_FAMILIES: &[(&str, &str)] = &[
    ("pts", "a row's size is its #size/ tag"),
    ("worker", "dispatch takes a row by its tier and lane"),
];

/// What a row says instead of `t` (a bare, lower-cased tag) when `t` is a value of a
/// [`RETIRED_FAMILIES`] family (`pts/3`).
fn retired_family(t: &str) -> Option<&'static str> {
    let (family, _) = t.split_once('/')?;
    RETIRED_FAMILIES
        .iter()
        .find_map(|(f, instead)| (*f == family).then_some(*instead))
}

/// Is `t` retired: a [`RETIRED_TAGS`] word or a [`RETIRED_FAMILIES`] value?
pub(crate) fn is_retired_tag(t: &str) -> bool {
    RETIRED_TAGS.contains(&t) || retired_family(t).is_some()
}

/// Why an edit from `old` to `new`, or a filing (`old` empty), is refused: `new` carries a
/// [`RETIRED_FAMILIES`] tag, before its marker, that `old` did not. A row that already had one
/// still takes an edit, so it can be fixed, stripped or closed.
pub(crate) fn refuse_retired_tag(old: &str, new: &str) -> anyhow::Result<()> {
    let retired = |line: &str| -> Vec<String> {
        let head = line.find("<!--").map_or(line, |i| &line[..i]);
        md::find_hashtags(head)
            .into_iter()
            .filter(|t| retired_family(t).is_some())
            .collect()
    };
    let had = retired(old);
    match retired(new).into_iter().find(|t| !had.contains(t)) {
        Some(t) => anyhow::bail!(
            "#{t} is retired (nothing reads it; {}), so nothing was written",
            retired_family(&t).unwrap_or_default()
        ),
        None => Ok(()),
    }
}

/// The work and human-only types a row title starts with (notes-cli docs/board.md, "The task row"), and
/// THE list of row kinds: `--stats --json` counts by it and `fleet-dispatch`'s kinds.json is
/// checked against it. A bug is a `fix` row; its severity is the row's priority tag.
pub(crate) const ROW_TYPES: &[&str] = &[
    "feat", "fix", "perf", "refactor", "docs", "test", "chore", "ci", "release", "research",
    "design", "legal", "run", "decide", "check", "epic",
];

/// The [`ROW_TYPES`] of new work, never a repair: a `feat`, `chore` or `docs` row that names a
/// crash or a token is a feature about it, so `notes improve`'s fault class skips it (ar-7912).
pub(crate) const NEW_WORK_TYPES: &[&str] = &["feat", "chore", "docs"];

/// The channels a human's want enters by (`ptask add|file --want`), and THE list: the writer
/// stamps `#requested` on a row that names one, and records it as the ingest event's `want`.
pub(crate) const WANT_CHANNELS: &[&str] = &[
    "outbox", "focus", "voice", "request", "ask", "meeting", "human",
];

/// The [`WANT_CHANNELS`] a machine writes by, not the human: `outbox` (a session's follow-up)
/// and `ask` (an ask sweep's row).
pub(crate) const MACHINE_WANTS: &[&str] = &["outbox", "ask"];

/// Is `want` (`--want`'s channel) the human's own ask? `#requested` rides on every want, so it
/// cannot be the signal. A human's want that joins an open twin marks that row (ar-6060).
pub(crate) fn human_channel(want: &str) -> bool {
    !MACHINE_WANTS.contains(&want)
}

/// `--want`'s value, or the channels there are.
pub(crate) fn want_channel(s: &str) -> anyhow::Result<&'static str> {
    WANT_CHANNELS
        .iter()
        .find(|c| **c == s.trim())
        .copied()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "--want takes one of {}, not '{s}'",
                WANT_CHANNELS.join(", ")
            )
        })
}

/// The `by_kind` key of a row with no well-formed `type(area):` prefix.
pub(crate) const UNTYPED: &str = "untyped";

/// A title longer than this belongs on a detail line under the row.
pub(crate) const TITLE_MAX: usize = 80;

/// The `type(area): ` prefix of a row's text, when it has a well-formed one: a known type,
/// then one lowercase kebab word in parentheses, a colon and a space. Returns the title
/// behind it.
pub(super) fn split_row_prefix(text: &str) -> Option<&str> {
    row_prefix(text).map(|(_, _, title)| title)
}

/// Does `text` open with a well-formed `type(area): ` (notes-cli docs/board.md, "The task row")?
pub(crate) fn is_typed(text: &str) -> bool {
    row_type_area(&format!("- [ ] {text}")).is_some()
}

/// A row line's `(type, area)`, when its text (hashtags aside) opens with a well-formed
/// `type(area): `.
pub(crate) fn row_type_area(line: &str) -> Option<(String, String)> {
    row_prefix(&bare_text(line)).map(|(ty, area, _)| (ty.to_string(), area.to_string()))
}

/// A row line's text with its hashtags out: what [`row_type_area`] and [`row_title`] parse.
/// `md::task_text` is eight tag passes over a row up to 2 KB long, so a reader of more than one
/// of the parts takes them from one call ([`RowParts`]).
fn bare_text(line: &str) -> String {
    let text = md::task_text(line);
    let bare: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    bare.join(" ")
}

/// A row's type, area and title from one parse of its text: [`super::stats::LeafRow`] reads all
/// three for every row of every version, and three parses of each were a third of a roadmap read
/// (ar-10008).
pub(crate) struct RowParts {
    /// The row's type, or [`UNTYPED`]: `row_kind`.
    pub kind: String,
    /// The area of a typed row, empty for an untyped one.
    pub area: String,
    /// [`row_title`].
    pub title: String,
}

impl RowParts {
    pub(crate) fn of(line: &str) -> RowParts {
        let bare = bare_text(line);
        match row_prefix(&bare) {
            Some((ty, area, title)) => RowParts {
                kind: ty.to_string(),
                area: area.to_string(),
                title: title.to_string(),
            },
            None => RowParts {
                kind: UNTYPED.to_string(),
                area: String::new(),
                title: bare,
            },
        }
    }
}

/// `(type, area, title)` of a well-formed `type(area): title`.
pub(crate) fn row_prefix(text: &str) -> Option<(&str, &str, &str)> {
    let (ty, rest) = text.split_once('(')?;
    let (area, title) = rest.split_once("): ")?;
    (ROW_TYPES.contains(&ty) && is_area(area) && !title.trim().is_empty())
        .then_some((ty, area, title))
}

/// Whether `word` is the grammar's area: one lowercase kebab word.
pub(crate) fn is_area(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A row's title as the grammar counts it: its text with the stamps, the hashtags and the
/// `type(area): ` prefix taken off.
pub(crate) fn row_title(line: &str) -> String {
    let bare = bare_text(line);
    split_row_prefix(&bare).unwrap_or(&bare).to_string()
}

/// One `notes row parse` line for a row or its bare text: `type area title ok`, tab-separated,
/// `ok` 1 when the grammar parses it. An empty field prints as `-`, because a shell `read`
/// with a tab IFS merges empty columns.
pub(crate) fn row_parse_tsv(line: &str) -> String {
    let title = row_title(line);
    let title = if title.is_empty() {
        "-".to_string()
    } else {
        title
    };
    match row_type_area(line) {
        Some((ty, area)) => format!("{ty}\t{area}\t{title}\t1"),
        None => format!("-\t-\t{title}\t0"),
    }
}

/// The types a filer (a script, a prompt, `propose`) may give a row: every [`ROW_TYPES`]
/// entry but `epic`: an epic is filed only through its own path (the triager's `epic_new`, the
/// standing epic `notes ptask` files, or the human), never as a plain row. `notes row types` prints them.
pub(crate) fn filer_types() -> impl Iterator<Item = &'static str> {
    ROW_TYPES.iter().copied().filter(|t| *t != "epic")
}

/// The findings on row `n`'s own tags (`tags`, its hashtags before the marker): a retired
/// priority word or tag, a malformed tier, and an owner tag that is doubled or names no owner.
fn tag_findings(n: usize, tags: &[String], line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in tags {
        if RETIRED_PRIORITIES.contains(&t.as_str()) {
            out.push(format!(
                "line {n}: #{t} is not a priority (urgent, high, normal or low)"
            ));
        } else if is_retired_tag(t) {
            out.push(format!("line {n}: #{t} is retired (nothing reads it)"));
        } else if md::looks_like_tier(t) && md::tier_tag(t).is_none() {
            out.push(format!("line {n}: #{t} is not a tier (#tier/1, 2 or 3)"));
        }
    }
    let owners = agent_core::rows::owner_words(line);
    if owners.len() > 1 {
        out.push(format!("line {n}: {} #owner/ tags, keep one", owners.len()));
    }
    for w in owners.iter().filter(|w| Lane::parse(w).is_none()) {
        out.push(format!(
            "line {n}: #owner/{w} names no owner (#owner/human or #owner/agent)"
        ));
    }
    out
}

/// The row grammar the board feed parses, per top-level row: a retired priority word, two
/// priorities, two created stamps on an open row, a retired tag or `since:` stamp, a malformed tier, `#size/xl` on a row that
/// is not an epic, an epic with a priority tag, and with `agent` (agent rows being filed) an epic
/// or a done row with no proof marker (`ptask done` refuses one, so it was closed by hand).
/// With `agent` the open rows are also held to `type(area): title` with a title of [`TITLE_MAX`]
/// or fewer and to carrying an id, rolled up to one line each. Without it rows take free text:
/// the human closes by hand and triage rewrites.
pub(crate) fn row_findings(content: &str, agent: bool) -> Vec<String> {
    let mut out = Vec::new();
    let (mut unprefixed, mut long, mut no_id) = (Vec::new(), Vec::new(), Vec::new());
    let mut epic_tagged = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if !line.starts_with("- [") {
            continue;
        }
        let n = i + 1;
        let (head, marker) = line.find("<!--").map_or((line, ""), |i| line.split_at(i));
        let tags = md::find_hashtags(head);
        out.extend(tag_findings(n, &tags, line));
        let prios: Vec<&String> = tags
            .iter()
            .filter(|t| md::PRIORITIES.iter().any(|(w, _, _)| w == t))
            .collect();
        if prios.len() > 1 {
            let named: Vec<String> = prios.iter().map(|t| format!("#{t}")).collect();
            out.push(format!(
                "line {n}: {} priorities, keep one",
                named.join(" ")
            ));
        }
        let created: Vec<String> = tags
            .iter()
            .filter(|t| md::is_created_tag(t))
            .map(|t| format!("#{t}"))
            .collect();
        // Open rows only: `ptask tag --remove` reaches an open row, so the finding can be cleared.
        if created.len() > 1 && md::is_open_task(line) {
            out.push(format!(
                "line {n}: {} created stamps, keep the first",
                created.join(" ")
            ));
        }
        if marker.contains("since:") {
            out.push(format!(
                "line {n}: since: is retired, the created stamp is #cMMDD"
            ));
        }
        if agent && md::is_checked(line) && !has_proof(line) {
            out.push(format!(
                "line {n}: done with no proof marker (<!-- pr:N -->)"
            ));
        }
        if md::is_open_task(line) {
            let epic = crate::epics::is_epic(line);
            if epic && agent {
                out.push(format!(
                    "line {n}: an epic is the human's, not an agent row"
                ));
            }
            if epic && !prios.is_empty() {
                epic_tagged.push(n);
            }
            if !epic && project_tasks::size_tag(line) == Some("#size/xl") {
                out.push(format!(
                    "line {n}: #size/xl is an epic's size; split the row or size it l"
                ));
            }
        }
        if agent && md::is_open_task(line) {
            let text = md::task_text(line);
            let bare: Vec<&str> = text
                .split_whitespace()
                .filter(|w| !w.starts_with('#'))
                .collect();
            if split_row_prefix(&bare.join(" ")).is_none() {
                unprefixed.push(n);
            }
            if row_title(line).chars().count() > TITLE_MAX {
                long.push(n);
            }
            if md::row_id(line).is_none() {
                no_id.push(n);
            }
        }
    }
    if let Some(first) = unprefixed.first() {
        out.push(format!(
            "{} open row(s) not in `type(area): title` form (first: line {first}; `notes doctor --projects --untyped` proposes each)",
            unprefixed.len()
        ));
    }
    if let Some(first) = long.first() {
        out.push(format!(
            "{} open row(s) with a title over {TITLE_MAX} chars, detail goes on an indented line (first: line {first})",
            long.len()
        ));
    }
    if let Some(first) = no_id.first() {
        out.push(format!(
            "{} open row(s) with no id (<!-- id:<code>-<n> -->; `ptask add` stamps one) (first: line {first})",
            no_id.len()
        ));
    }
    if let Some(first) = epic_tagged.first() {
        out.push(format!(
            "{} open epic(s) with a priority tag, which nothing reads: {EPIC_RANKS} (first: line {first}; `notes ptask <p> sweep` drops it)",
            epic_tagged.len()
        ));
    }
    out
}

/// Why an epic takes no priority tag, in every refusal and finding that names one.
pub(super) const EPIC_RANKS: &str =
    "an epic ranks as its most urgent open row (`notes board --json` priority), never by a tag of its own";

/// Why a write of `new` is refused: it is an epic with a priority tag ([`EPIC_RANKS`]). The
/// edit writer runs [`unrank_epic`] first, so only a tag the edit added is left to refuse.
pub(crate) fn refuse_epic_priority(new: &str) -> anyhow::Result<()> {
    match md::task_priority(new) {
        Some(tag) if crate::epics::is_epic(new) => {
            anyhow::bail!("{tag} on an epic: {EPIC_RANKS}, so nothing was written")
        }
        _ => Ok(()),
    }
}

/// `new`, the edit of `old`, with the priority tag dropped when it is an epic's and `old`
/// already had it: a tag left from before epics ranked by their rows goes on the next write,
/// and only a new one is refused ([`refuse_epic_priority`]).
pub(crate) fn unrank_epic(old: &str, new: String) -> String {
    match md::task_priority(&new) {
        Some(tag) if crate::epics::is_epic(&new) && md::task_priority(old) == Some(tag) => {
            md::strip_priority_tag(&new)
        }
        _ => new,
    }
}

/// The sheet's open rows with no priority. No writer defaults one, so an untagged row is one
/// nobody has ranked yet, and the nightly triage gives it one the same day (human, 2026-11-09).
/// A doctor finding, never a write refusal: a row may be added untagged.
pub(crate) fn untriaged_finding(content: &str, today: chrono::NaiveDate) -> Option<String> {
    let (mut rows, mut old) = (Vec::new(), 0);
    for (i, line) in content.lines().enumerate() {
        // An epic is never untriaged: it ranks as its most urgent open row.
        if line.starts_with("- [")
            && md::is_open_task(line)
            && md::task_priority(line).is_none()
            && !crate::epics::is_epic(line)
        {
            rows.push(i + 1);
            // A row with no created stamp predates the stamps, so it is old by definition.
            if md::find_created(line, today).is_none_or(|c| c < today) {
                old += 1;
            }
        }
    }
    let first = rows.first()?;
    Some(format!(
        "{} untriaged open row(s) with no #urgent, #high, #normal or #low, {old} older than a day (first: line {first}; `notes inbox-triage --priority` ranks them)",
        rows.len()
    ))
}

/// The sheet's open rows that carry a priority and no `#why/<slug>`: a priority nobody has given
/// a reason, which `ptask tag --why <slug>` writes and `priority-reasons.tsv` lists. An untagged
/// row is [`untriaged_finding`]'s, not counted twice. A finding, never a write refusal.
pub(crate) fn unreasoned_finding(content: &str) -> Option<String> {
    let rows: Vec<usize> = content
        .lines()
        .enumerate()
        .filter(|(_, l)| {
            l.starts_with("- [")
                && md::is_open_task(l)
                && md::task_priority(l).is_some()
                && crate::reasons::slug_of(l).is_none()
        })
        .map(|(i, _)| i + 1)
        .collect();
    let first = rows.first()?;
    Some(format!(
        "{} open row(s) with a priority and no #why/<reason> (first: line {first}; `notes ptask <p> tag --why <slug> <row>` gives one, the slugs are in priority-reasons.tsv)",
        rows.len()
    ))
}

/// The per-sheet row counts doctor prints: priorities with no reason, the agent-owned rows with
/// no brief, and the human-owned rows with no `capability:` line.
fn row_count_findings(label: &str, content: &str) -> Vec<String> {
    [
        unreasoned_finding(content),
        unbriefed_finding(content),
        uncapable_finding(content),
    ]
    .into_iter()
    .flatten()
    .map(|f| format!("{label} {f}"))
    .collect()
}

/// The open rows in the Tasks section of a sheet the human owns ([`crate::agent_sheet::owner`])
/// that carry no `capability: <key>` detail line, the line that says why the row is the human's
/// (`~/.local/src/docs/capabilities.md`). Exempt: an epic, a decision (`decide(...)`, whose
/// policy is the answer judge's) and an ask row (`ask:<id>` marker). A finding, never a refusal.
pub(crate) fn uncapable_finding(content: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    let rows: Vec<usize> = md::section_numbered(content, sheet::TASKS)
        .into_iter()
        .filter(|(n, l)| {
            l.starts_with("- [")
                && md::is_open_task(l)
                && crate::agent_sheet::owner(l) == Lane::Human
                && !crate::epics::is_epic(l)
                && row_type_area(l).is_none_or(|(t, _)| t != "decide")
                && !is_ask_row(l)
                && !md::brief_details(&lines, n - 1)
                    .iter()
                    .any(|d| d.starts_with("capability:"))
        })
        .map(|(n, _)| n)
        .collect();
    let first = rows.first()?;
    Some(format!(
        "{} human-owned open row(s) with no `capability: <key>` line (first: line {first}; the keys are in capabilities.md, or the row is the agent's: `notes ptask <p> owner <id> agent`)",
        rows.len()
    ))
}

/// The open rows of a sheet the agent owns (`#owner/agent`) that carry no brief (notes-cli docs/board.md, "The brief"): no `goal:` detail line, or no `check:` one. Exempt: an epic, a red row
/// triage filed (see [`is_triage_red`]), an ask row
/// (`ask:<id>` marker) and an item's own story row (an `item:` detail, whose brief is the plan
/// file). A doctor finding for a row already on a board: the door that refuses a new one with no
/// brief is `project_tasks::unready` (ar-7752).
pub(crate) fn unbriefed_finding(content: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    let rows: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| {
            l.starts_with("- [")
                && md::is_open_task(l)
                && crate::agent_sheet::owner(l) == Lane::Agent
                && needs_brief(l, &md::brief_details(&lines, *i))
        })
        .map(|(i, _)| i + 1)
        .collect();
    let first = rows.first()?;
    Some(format!(
        "{} open row(s) with no brief (a `goal:` and a `check:` detail line; first: line {first}; notes-cli docs/board.md, \"The brief\")",
        rows.len()
    ))
}

/// An agent-owned row `line` (`agent_sheet::owner`) with its own detail lines `details` needs a brief and carries
/// none: not exempt (an epic, an ask row, a triage red) and no `goal:` plus `check:` or `item:`
/// line. The one test behind doctor's `no brief` count and the board feed's `unbriefed`, which
/// `notes inbox-plan --backfill` selects on. The caller checks that the row is open.
pub(crate) fn needs_brief(line: &str, details: &[String]) -> bool {
    !is_brief_exempt(line) && !has_brief(details)
}

fn is_brief_exempt(line: &str) -> bool {
    crate::epics::is_epic(line) || is_ask_row(line) || is_triage_red(line)
}

/// A row an ask filed: its marker carries `ask:<id>`.
fn is_ask_row(line: &str) -> bool {
    let marker = line.find("<!--").map_or("", |i| &line[i..]);
    marker.split_whitespace().any(|t| t.starts_with("ask:"))
}

/// The rows fleet-triage files for a red: `check(watch)`, `check(alert)`, `fix(hold)`,
/// `fix(logs)` and `fix(unit)` (the kinds fleet-triage's retire closes), or a watch `row:` titled
/// `<name> flipped red <day>, expected: ...`.
fn is_triage_red(line: &str) -> bool {
    const RED_TYPES: &[(&str, &str)] = &[
        ("check", "watch"),
        ("check", "alert"),
        ("fix", "hold"),
        ("fix", "logs"),
        ("fix", "unit"),
    ];
    if row_type_area(line).is_some_and(|(t, a)| RED_TYPES.contains(&(t.as_str(), a.as_str()))) {
        return true;
    }
    // The `, expected:` tail tells a manifest trip from a title that only says the words.
    md::task_text(line)
        .split_once(" flipped red ")
        .is_some_and(|(_, tail)| tail.contains(", expected:"))
}

/// `details` are those of a queue item's own story row: they carry the `item:` line it ends with
/// (agent-queue `add`).
pub(crate) fn is_story(details: &[String]) -> bool {
    details.iter().any(|d| d.starts_with("item: "))
}

/// A row's details hold the brief when they carry a `goal:` line and a `check:` line, or are a
/// story row's ([`is_story`]), whose brief is the plan file. Only the row's own lines count: a
/// nested child's are indented.
fn has_brief(details: &[String]) -> bool {
    let key = |k: &str| details.iter().any(|d| d.starts_with(k));
    is_story(details) || (key("goal: ") && key("check: "))
}

/// A `<!-- ... -->` marker other than the bookkeeping ones (`carried:N`, `ask:<id>`): what
/// `ptask done --proof`/`--unverified` stamps.
pub(super) fn has_proof(line: &str) -> bool {
    line.split("<!--").skip(1).any(|m| {
        m.split("-->")
            .next()
            .unwrap_or("")
            .split_whitespace()
            .any(|t| !t.starts_with("carried") && !t.starts_with("ask:") && !t.starts_with("id:"))
    })
}

/// Open rows whose [`md::task_key`] appears more than once on a sheet, with the count, in
/// first-seen order.
pub(crate) fn duplicate_open_rows(content: &str) -> Vec<(String, usize)> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for line in content.lines().filter(|l| md::is_open_task(l)) {
        let key = md::task_key(line);
        match seen.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => seen.push((key, 1)),
        }
    }
    seen.retain(|(_, n)| *n > 1);
    seen
}

/// Every indexed project of `p` with its directory.
pub(crate) fn indexed_dirs(p: &Profile) -> Vec<(String, PathBuf)> {
    indexed(p)
        .into_iter()
        .filter_map(|(name, summary)| Some((name, summary.parent()?.to_path_buf())))
        .collect()
}

/// `notes doctor --projects`: [`shape_findings`] for every indexed project in every
/// profile, as `<profile>/<project>: <finding>` lines. A profile that does not resolve is
/// skipped, like [`stats`].
pub fn shape_report(o: &Overlays) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for profile in config::managed_profile_names()? {
        let Ok(p) = config::resolve(Some(&profile)) else {
            continue;
        };
        for (name, summary) in indexed(&p) {
            let Some(dir) = summary.parent() else {
                continue;
            };
            for f in shape_findings(dir, &name, o) {
                out.push(format!("{profile}/{name}: {f}"));
            }
        }
    }
    Ok(out)
}
