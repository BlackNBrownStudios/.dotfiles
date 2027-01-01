//! release-state's native verbs, each the bash it replaced: the same arguments, output, error
//! lines and exit codes (2 for a refusal, as the bash `die` and `usage` exit).

use super::board;
use super::prov::{epoch_value, Line};
use super::scope;
use super::tags;
use super::view;
use fleet_base::call::emit;
use fleet_base::json::{str_or_null, Value};
use fleet_base::Verb;

pub const VERBS: &[(&str, Verb)] = &[
    ("refresh", super::refresh::verb),
    ("provenance", provenance),
    ("changelog", changelog),
    ("released", released),
    ("merged", merged),
    ("show", view::show),
    ("check", view::check),
    ("creds", super::refresh::stores::creds),
];

/// Most merged-PR lines a tag's changelog lists when it has no CHANGELOG.md section, and most rows
/// of one kind a board version's does.
pub(super) const CHANGELOG_LINES: usize = 100; // mechanism: a display length, the list's cut for a reader, no operator choice
/// The cap on subjects a read collects before any cut, as the bash passed it.
const ALL_SUBJECTS: usize = 100_000; // mechanism: git log -n's stand-in for no cap, every subject in range

pub(super) fn die(msg: &str) -> i32 {
    fleet_base::die("release-state", 2, msg)
}

/// The usage text, then `code`.
pub(super) fn usage(code: i32) -> i32 {
    let text = include_str!("usage.txt");
    emit(text.strip_suffix('\n').unwrap_or(text));
    code
}

/// The project's registry `branch`, else the checkout's default branch (merge_proof_branch).
fn branch_of(reg: &project_map::Registry, proj: &str, repo: &str) -> String {
    let b = reg.field(proj, "branch");
    if !b.is_empty() {
        return b;
    }
    tags::default_branch(repo)
}

/// `provenance [--fetch] [--dated|--tagged|--line] <project> [value...]`: with no value, every tag
/// the project owns; with values, one {value, provenance} each; `--dated` takes <value> <epoch>
/// pairs (a Deployment) and places a value with no x.y.z by that date; `--tagged` takes <version>
/// <tagger> pairs and reads the rule on that tagger (refresh's history and link facts, whose
/// versions are tags it already read); `--line` prints the line's {from, cutter, note}.
fn provenance(args: &[String]) -> i32 {
    let (mut fetch, mut mode) = (false, "");
    let mut rest = args;
    while let Some(a) = rest.first() {
        match a.as_str() {
            "--fetch" => fetch = true,
            "--dated" | "--tagged" | "--line" => mode = a.as_str(),
            _ => break,
        }
        rest = &rest[1..];
    }
    let Some((proj, vals)) = rest.split_first().filter(|(p, _)| !p.is_empty()) else {
        return usage(2);
    };
    let reg = scope::registry();
    if fetch && !fetch_tags(&reg, proj) {
        eprintln!("release-state: {proj}: tags not fetched, reading the local ones");
    }
    let line = Line::load(&reg, proj);
    match mode {
        "--line" => emit(line.facts().to_json()),
        _ if !vals.is_empty() || !mode.is_empty() => match placed(&line, mode, vals) {
            Ok(rows) => rows.iter().for_each(|r| emit(r.to_json())),
            Err(what) => return die(&format!("provenance {mode} takes <value> <{what}> pairs")),
        },
        _ => match line.tags() {
            Some(rows) => rows.iter().for_each(|r| emit(r.to_json())),
            None => return die(&format!("{proj} has no checkout, so no tags to read")),
        },
    }
    0
}

/// One row per value given: `--dated` <value> <epoch> pairs as {value, at, provenance},
/// `--tagged` <version> <tagger> pairs as {value, tagger, provenance}, else each value as {value,
/// provenance}. Err names the pair's second word when a pair mode has an odd count.
fn placed(line: &Line, mode: &str, vals: &[String]) -> Result<Vec<Value>, &'static str> {
    let row = |p: &[String]| -> Value {
        let v = Value::Str(p[0].clone());
        match mode {
            "--dated" => Value::obj(vec![
                ("value", v),
                ("at", epoch_value(&p[1])),
                ("provenance", Value::Str(line.of_value(&p[0], &p[1]).into())),
            ]),
            "--tagged" => Value::obj(vec![
                ("value", v),
                ("tagger", str_or_null(&p[1])),
                ("provenance", Value::Str(line.of(&p[0], &p[1], "").into())),
            ]),
            _ => Value::obj(vec![
                ("value", v),
                ("provenance", Value::Str(line.of_value(&p[0], "").into())),
            ]),
        }
    };
    let (n, what) = match mode {
        "--dated" => (2, "epoch"),
        "--tagged" => (2, "tagger"),
        _ => (1, ""),
    };
    if !vals.len().is_multiple_of(n) {
        return Err(what);
    }
    Ok(vals.chunks(n).map(row).collect())
}

/// The project's checkout fetches its remote's tags (the remote its default branch tracks),
/// bounded by tags.rs PROBE_TIMEOUT; never forced, so a local tag is never moved. False when it
/// has no checkout or the fetch failed.
pub(super) fn fetch_tags(reg: &project_map::Registry, proj: &str) -> bool {
    let dir = scope::repo_path(reg, proj);
    if !tags::has_git(&dir) {
        return false;
    }
    let rf = agent_core::merge_proof::merge_proof_ref(
        &dir,
        &agent_core::merge_proof::env_remote(),
        &agent_core::merge_proof::env_branch(),
    )
    .unwrap_or_default();
    let remote = match rf.split('/').next() {
        Some(r) if !r.is_empty() => r.to_string(),
        _ => "origin".into(),
    };
    tags::fetch(&dir, &["--no-tags", &remote, "refs/tags/*:refs/tags/*"])
}

/// The subjects as a markdown list, cut at CHANGELOG_LINES with a line saying so.
fn cl_list(subjects: &[String]) -> String {
    let mut out: Vec<String> = subjects
        .iter()
        .take(CHANGELOG_LINES)
        .map(|s| format!("- {s}"))
        .collect();
    if subjects.len() > CHANGELOG_LINES {
        out.push("- ... and older PRs, not shown".into());
    }
    out.join("\n")
}

/// `changelog [--json|--list] <project> [tag]`: what a tag shipped (default: the newest release),
/// its CHANGELOG.md section, else the merged PRs since the release before it. A project with no
/// release tag ships by its board's versions, and reads those. `--list` names every tag to pick from.
fn changelog(args: &[String]) -> i32 {
    let (mut json, mut list) = (false, false);
    let (mut proj, mut tag) = (String::new(), String::new());
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "--list" => list = true,
            "-h" | "--help" => return usage(0),
            o if o.starts_with('-') => return die(&format!("unknown option: {o}")),
            _ if proj.is_empty() => proj = a.clone(),
            _ if tag.is_empty() => tag = a.clone(),
            _ => return die("too many arguments"),
        }
    }
    if proj.is_empty() {
        return usage(2);
    }
    let read = if list {
        list_of(&proj)
    } else {
        changelog_of(&proj, &tag, json)
    };
    match read {
        Ok(out) => {
            emit(out);
            0
        }
        Err(msg) => die(&msg),
    }
}

/// A project's tags as changelog reads them: the registry, its tag scope, its release tags newest
/// first and the glob that read them.
struct Tagged {
    reg: project_map::Registry,
    scope: scope::Scope,
    all: Vec<String>,
    glob: String,
}

/// The project's [`Tagged`], None when it has no release tag and ships by its board; Err is the
/// refusal `changelog` dies with.
fn read_tags(proj: &str) -> Result<Option<Tagged>, String> {
    let reg = scope::registry();
    let Some(scope) = scope::tag_scope(&reg, proj) else {
        return Err(format!("{proj} has no checkout, so no tags to read"));
    };
    Ok(release_tags(proj, &scope)?.map(|(all, glob)| Tagged {
        reg,
        scope,
        all,
        glob,
    }))
}

/// `changelog --list`: every tag, or for a board-shipped project every version, newest first.
fn list_of(proj: &str) -> Result<String, String> {
    Ok(match read_tags(proj)? {
        Some(t) => t.all,
        None => board_versions(proj)?.1,
    }
    .join("\n"))
}

/// What `tag` (empty: the newest release) shipped, as `changelog [--json]` prints it.
pub(super) fn changelog_of(proj: &str, tag: &str, json: bool) -> Result<String, String> {
    let Some(Tagged {
        reg,
        scope: s,
        all,
        glob,
    }) = read_tags(proj)?
    else {
        return board_changelog(json, proj, tag);
    };
    let tag = match tag {
        "" => tags::newest(&all).cloned().unwrap_or_default(),
        t => t.to_string(),
    };
    // Only a tag of this project's line: the argument reaches git, so it is never taken as typed.
    if !all.contains(&tag) {
        return Err(format!("{tag} is not a release tag of {proj}"));
    }
    let prev = tags::prev_tag(&s.repo, proj, s.scoped, &glob, &tag);
    let found = shipped(&reg, proj, &s, &tag, &prev);
    // at: when the tag was made (epoch; a lightweight tag's commit date), so a caller can tell a
    // new one
    let at = epoch_value(tags::at_field(&tags::tag_at(&s.repo, &tag), 1));
    Ok(changelog_text(json, proj, at, &tag, &prev, found, all))
}

/// The board a project with no release tag ships by, and its shipped versions newest first.
fn board_versions(proj: &str) -> Result<(board::Shipped, Vec<String>), String> {
    let shipped = board::Shipped::read(proj)
        .map_err(|why| format!("{proj} has no release tags, and {why}"))?;
    let all = shipped.versions();
    if all.is_empty() {
        return Err(format!(
            "{proj} has no release tags and no shipped board version"
        ));
    }
    Ok((shipped, all))
}

/// [`changelog_of`] for a project with no release tag: a version its board shipped, by the rows
/// it closed. `at` is null: the board keeps no time for a version.
fn board_changelog(json: bool, proj: &str, version: &str) -> Result<String, String> {
    let (shipped, all) = board_versions(proj)?;
    let version = if version.is_empty() { &all[0] } else { version }.to_string();
    if !all.contains(&version) {
        return Err(format!("{version} is not a shipped version of {proj}"));
    }
    let found = ("board rows", shipped.text(&version));
    let prev = shipped.prev(&version);
    Ok(changelog_text(
        json,
        proj,
        Value::Null,
        &version,
        &prev,
        found,
        all,
    ))
}

/// The changelog as `--json` prints it (pretty, with every tag to pick from) or as text.
fn changelog_text(
    json: bool,
    proj: &str,
    at: Value,
    tag: &str,
    prev: &str,
    (source, text): (&str, String),
    all: Vec<String>,
) -> String {
    let range = tags::range(prev, tag);
    if json {
        let v = Value::obj(vec![
            ("project", Value::Str(proj.into())),
            ("tag", Value::Str(tag.into())),
            ("prev", str_or_null(prev)),
            ("at", at),
            ("source", Value::Str(source.into())),
            ("range", Value::Str(range)),
            ("text", Value::Str(text)),
            (
                "tags",
                Value::Arr(all.into_iter().map(Value::Str).collect()),
            ),
        ]);
        v.to_pretty()
    } else {
        let text = if text.is_empty() {
            format!("no merged PRs in {range}")
        } else {
            text
        };
        format!("{proj} {tag} ({range}, from {source})\n\n{text}")
    }
}

/// The project's release tags newest first and the glob that read them: a game with no release
/// family yet reads its per-build tags, as history does. None when it has neither and declares
/// neither; Err when git does not list the checkout's tags, which is not the same as having none,
/// or when a declared tagGlob or buildTags matches nothing (a checkout that has not fetched them).
fn release_tags(proj: &str, s: &scope::Scope) -> Result<Option<(Vec<String>, String)>, String> {
    // Resolved here, so prev_tag reads the glob these tags came by without probing the ladder again.
    let glob = tags::tag_glob(&s.repo, proj, s.scoped, &s.glob);
    let all = tags::tags(&s.repo, proj, s.scoped, &glob);
    if !all.is_empty() {
        return Ok(Some((all, glob)));
    }
    if !s.builds.is_empty() {
        let builds = tags::tags(&s.repo, proj, s.scoped, &s.builds);
        if !builds.is_empty() {
            return Ok(Some((builds, s.builds.clone())));
        }
    }
    if !tags::git(&s.repo, &["tag", "--list"]).0 {
        return Err(format!("{proj}: git did not list the tags of {}", s.repo));
    }
    // A project that names its tag line ships by tags, so zero is a checkout behind, not a board.
    if !s.glob.is_empty() || !s.builds.is_empty() {
        let b = if s.builds.is_empty() {
            ""
        } else {
            " and no build tags"
        };
        return Err(format!(
            "{proj} has no release tags{b} though it declares them: fetch the checkout's tags"
        ));
    }
    Ok(None)
}

/// What `tag` shipped and where that came from: its CHANGELOG.md section, the tag's own file first
/// (a project that writes its entry after tagging has it on the branch), else its merged PRs.
fn shipped(
    reg: &project_map::Registry,
    proj: &str,
    s: &scope::Scope,
    tag: &str,
    prev: &str,
) -> (&'static str, String) {
    let repo = s.repo.as_str();
    let path = reg.field(proj, "path");
    let branch = branch_of(reg, proj, repo);
    let ver = tags::tag_version(tag);
    let mut refs = vec![tag.to_string()];
    if !branch.is_empty() {
        refs.push(tags::branch_ref(repo, &branch));
    }
    let mut files = Vec::new();
    if !path.is_empty() {
        files.push(format!("{path}/CHANGELOG.md"));
    }
    // A root CHANGELOG.md is this project's own only when it is its repo or has no folder of its
    // own: in a monorepo it may hold another product's `## 1.1.0`.
    if path.is_empty() || !s.scoped {
        files.push("CHANGELOG.md".to_string());
    }
    let found = refs.iter().find_map(|r| {
        files
            .iter()
            .map(|f| tags::changelog_section(repo, r, f, ver))
            .find(|t| !t.is_empty())
    });
    match found {
        Some(t) => ("CHANGELOG.md", t),
        None => ("merged PRs", merged_text(repo, prev, tag, &path, s.scoped)),
    }
}

/// The merged PRs a tag shipped, listed. A product in a monorepo ships what the whole repo merged
/// (its engine, packages, CI), so the PRs that touch nothing under its folder list too, counted,
/// never dropped unsaid.
fn merged_text(repo: &str, prev: &str, tag: &str, path: &str, scoped: bool) -> String {
    // Whole, not cut: a PR of its own past the cut must not list again as one elsewhere.
    let own = tags::tag_changes(repo, prev, tag, path, ALL_SUBJECTS);
    let mut text = cl_list(&own);
    if scoped && !path.is_empty() {
        let mine: std::collections::HashSet<&str> = own.iter().map(String::as_str).collect();
        let elsewhere: Vec<String> = tags::tag_changes(repo, prev, tag, "", ALL_SUBJECTS)
            .into_iter()
            .filter(|s| !mine.contains(s.as_str()))
            .collect();
        if !elsewhere.is_empty() {
            let prs = agent_core::fmt::plural(elsewhere.len(), "merged PR", "merged PRs");
            let said = format!("{prs} elsewhere in the repo, touching nothing under {path}:");
            text = if text.is_empty() {
                format!("No merged PR touches {path}. {said}")
            } else {
                format!("{text}\n\n{said}")
            };
            text = format!("{text}\n\n{}", cl_list(&elsewhere));
        }
    }
    text
}

/// `merged [--days N] <project>`: "#N subject" for each PR merged on the project's branch in the
/// last N days, newest first, scoped to the project's folder in a monorepo. Read from the fetched
/// remote branch, so an unpushed local commit is not a merge.
fn merged(args: &[String]) -> i32 {
    let (mut days, mut proj) = ("7".to_string(), String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => days = it.next().cloned().unwrap_or_default(),
            o if o.starts_with('-') => return die(&format!("unknown option: {o}")),
            _ if proj.is_empty() => proj = a.clone(),
            _ => return die("too many arguments"),
        }
    }
    if proj.is_empty() {
        return usage(2);
    }
    if days.is_empty() || !days.bytes().all(|b| b.is_ascii_digit()) {
        return die("--days takes a whole number");
    }
    let reg = scope::registry();
    let Some(s) = scope::tag_scope(&reg, &proj) else {
        return die(&format!("{proj} has no checkout, so no merges to read"));
    };
    let path = reg.field(&proj, "path");
    let branch = branch_of(&reg, &proj, &s.repo);
    if branch.is_empty() {
        return die(&format!(
            "{proj}: no branch to read (no default branch on origin, none declared)"
        ));
    }
    let range = tags::branch_ref(&s.repo, &branch);
    for subj in tags::subjects(
        &s.repo,
        &range,
        &path,
        ALL_SUBJECTS,
        Some(&format!("{days} days ago")),
    ) {
        emit(pr_first(&subj));
    }
    0
}

/// `Subject words (#12)` as `#12 Subject words`: the last parenthesised group when it is `(#N)`
/// with no parenthesis after it; any other subject as it is.
fn pr_first(s: &str) -> String {
    let Some(open) = s.rfind('(') else {
        return s.to_string();
    };
    let after = &s[open + 1..];
    let Some(num) = after.strip_prefix('#') else {
        return s.to_string();
    };
    let digits = num.bytes().take_while(u8::is_ascii_digit).count();
    let tail = &num[digits..];
    let head = s[..open].trim_end_matches(' ');
    if digits == 0 || !tail.starts_with(')') || tail[1..].contains(['(', ')']) || head.is_empty() {
        return s.to_string();
    }
    format!("#{} {head}", &num[..digits])
}

/// `released <project> <sha>...`: one JSON line a commit, {sha, tag, at}: the oldest tag of the
/// project's line that holds it and its creatordate epoch (a lower bound for a lightweight tag);
/// tag and at null when no tag holds it yet. A commit the checkout lacks carries an error instead:
/// an unfetched merge is unknown, never unreleased. One cat-file resolves every sha and one tag
/// walk places them all.
fn released(args: &[String]) -> i32 {
    let Some((proj, shas)) = args
        .split_first()
        .filter(|(p, s)| !p.is_empty() && !s.is_empty())
    else {
        return usage(2);
    };
    let reg = scope::registry();
    let Some(s) = scope::tag_scope(&reg, proj) else {
        return die(&format!("{proj} has no checkout, so no tags to read"));
    };
    let short = fleet_base::ere::Ere::new("^[0-9a-f]{7,40}$");
    let (full, hits) = place(proj, &s, shas, &short);
    for sha in shas {
        let (hit, err) = if !short.is_match(sha) {
            (None, "not a commit sha")
        } else if let Some(id) = full.get(sha.as_str()) {
            match &hits {
                Some(h) => (h.get(id), ""),
                None => (None, "tag lookup failed"),
            }
        } else {
            (None, "commit not in the checkout")
        };
        let (tag, at) = hit.map_or(("", ""), |(t, a)| (t.as_str(), a.as_str()));
        let mut v = Value::obj(vec![
            ("sha", Value::Str(sha.clone())),
            ("tag", str_or_null(tag)),
            ("at", epoch_value(at)),
        ]);
        if !err.is_empty() {
            v.put("error", Value::Str(err.into()));
        }
        emit(v.to_json());
    }
    0
}

type Resolved<'a> = std::collections::HashMap<&'a str, String>;
/// A full commit id's first tag and its epoch, from [`tags::first_tags`].
type Placed = std::collections::HashMap<String, (String, String)>;

/// Each sha `short` accepts resolved to its full id in one cat-file (one the checkout lacks left
/// out), and the full ids placed on the project's tag line in one walk: None when that walk fails.
fn place<'a>(
    proj: &str,
    s: &scope::Scope,
    shas: &'a [String],
    short: &fleet_base::ere::Ere,
) -> (Resolved<'a>, Option<Placed>) {
    let ok: Vec<&str> = shas
        .iter()
        .map(String::as_str)
        .filter(|x| short.is_match(x))
        .collect();
    let full: Resolved = if ok.is_empty() {
        Default::default()
    } else {
        ok.iter()
            .copied()
            .zip(tags::resolve(&s.repo, &ok))
            .filter_map(|(k, v)| Some((k, v?)))
            .collect()
    };
    if full.is_empty() {
        return (full, Some(Default::default()));
    }
    let mut ids: Vec<String> = full.values().cloned().collect();
    ids.sort();
    ids.dedup();
    let hits = tags::first_tags(&s.repo, proj, s.scoped, &s.glob, &ids);
    (full, hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_squash_subject_leads_with_its_pr() {
        assert_eq!(pr_first("feat: x (#12)"), "#12 feat: x");
        assert_eq!(pr_first("fix(a): y (#7) trailing"), "#7 fix(a): y");
        assert_eq!(pr_first("a (b) (#3)"), "#3 a (b)");
        // NEGATIVE CONTROL: a subject whose last group is not a PR, or with nothing before it
        assert_eq!(pr_first("no pr (#3) (x)"), "no pr (#3) (x)");
        assert_eq!(pr_first("(#3)"), "(#3)");
        assert_eq!(pr_first("plain"), "plain");
    }

    #[test]
    fn a_long_list_is_cut_with_a_line_saying_so() {
        let many: Vec<String> = (0..CHANGELOG_LINES + 1).map(|i| format!("s{i}")).collect();
        let out = cl_list(&many);
        assert_eq!(out.lines().count(), CHANGELOG_LINES + 1);
        assert!(out.ends_with("- ... and older PRs, not shown"));
        // NEGATIVE CONTROL: a list at the cut is whole
        let out = cl_list(&many[..CHANGELOG_LINES]);
        assert!(!out.contains("older PRs"));
        assert_eq!(cl_list(&[]), "");
    }
}
