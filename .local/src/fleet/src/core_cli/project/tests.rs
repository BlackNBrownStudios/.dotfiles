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

// -- ported from tests/unit/project_name.bats, project_names.bats and project_visible.bats, whose
// shell lib (project-name.sh) these verbs replaced. Directory -> project cases live in the
// project-map crate's project_for_path_answers_each_case; the version owner in
// release_state::version, the machine profile in machine.rs, the tag ladder in release_state::tags.

/// `verb ARGS`'s lines; a panic on a bad call.
fn ask(reg: Option<&Registry>, verb: &str, args: &[&str]) -> Vec<String> {
    answer(reg, verb, args).unwrap_or_else(|| panic!("{verb} {args:?} is no call"))
}

/// The one line `verb ARGS` prints, empty for none.
fn one(reg: &Registry, verb: &str, args: &[&str]) -> String {
    ask(Some(reg), verb, args).join("\n")
}

fn reg_of(json: &str) -> Registry {
    Registry::parse(json).unwrap_or_else(|| panic!("{json} does not parse"))
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = fleet_base::output(
        std::process::Command::new("git")
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "tag.gpgSign=false",
                "-C",
            ])
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null"),
    )
    .expect("git runs");
    assert!(out.status.success(), "git {args:?} in {}", dir.display());
}

/// A repo at `dir` with one commit and the given directories.
fn git_repo(dir: &std::path::Path, dirs: &[&str]) {
    for d in dirs {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("README.md"), "").unwrap();
    git(dir, &["init", "-q", "-b", "develop"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "init"]);
}

/// The real registry's shape: a string-valued key inside `trackers` is the negative control, since
/// an iteration with no type guard dies on it.
const TRACKERS: &str = r#"{
  "paths": { "/repos/toolrepo": "toolrepo", "/repos/monorepo": "monorepo" },
  "trackers": {
    "_comment_lab_projects": "lab project -> repo. Keys here are NOT paths.",
    "default":  { "system": "board" },
    "monorepo": { "system": "clickup" },
    "app-one":  { "system": "board", "repo": "monorepo", "path": "apps/one" },
    "app-two":  { "system": "board", "repo": "monorepo" },
    "cockpit":  { "system": "board", "repo": "toolrepo" },
    "runtime":  { "system": "board", "repo": "toolrepo" },
    "no-repo":  { "system": "board" }
  }
}"#;

#[test]
fn repo_name_and_repo_path_hop_through_the_trackers_repo() {
    let r = reg_of(TRACKERS);
    for (p, want) in [
        ("cockpit", "toolrepo"),
        ("monorepo", "monorepo"),
        ("no-repo", "no-repo"),
        ("never-heard-of-it", "never-heard-of-it"),
        ("_comment_lab_projects", "_comment_lab_projects"),
    ] {
        assert_eq!(one(&r, "repo-name", &[p]), want, "repo-name {p}");
    }
    assert_eq!(one(&r, "repo-path", &["app-two"]), "/repos/monorepo");
    assert_eq!(one(&r, "repo-path", &["monorepo"]), "/repos/monorepo");
    assert!(ask(Some(&r), "repo-path", &["no-repo"]).is_empty());
    assert!(ask(None, "repo-path", &["app-two"]).is_empty());
    assert_eq!(ask(None, "repo-name", &["cockpit"]), ["cockpit"]);
}

#[test]
fn all_keys_are_paths_names_and_object_trackers_never_default_or_a_comment() {
    let r = reg_of(TRACKERS);
    let all = ask(Some(&r), "all-keys", &[]);
    assert_eq!(
        all,
        ["app-one", "app-two", "cockpit", "monorepo", "no-repo", "runtime", "toolrepo"]
    );
    assert!(ask(None, "all-keys", &[]).is_empty());
    // anchor-keys: a repo-only key (cockpit, runtime, app-two) has no directory, so no anchor
    let anchors: Vec<&str> = all
        .iter()
        .map(String::as_str)
        .filter(|k| r.pathless_repo(k).is_none())
        .collect();
    assert_eq!(anchors, ["app-one", "monorepo", "no-repo", "toolrepo"]);
}

#[test]
fn dir_key_is_a_repo_only_keys_repo_else_the_key() {
    let r = reg_of(TRACKERS);
    for (k, want) in [
        ("cockpit", "toolrepo"),
        ("app-two", "monorepo"),
        ("app-one", "app-one"),
        ("no-repo", "no-repo"),
        ("unmapped", "unmapped"),
        ("_comment_lab_projects", "_comment_lab_projects"),
    ] {
        assert_eq!(one(&r, "dir-key", &[k]), want, "dir-key {k}");
    }
    assert_eq!(ask(None, "dir-key", &["cockpit"]), ["cockpit"]);
}

#[test]
fn lab_names_are_the_repo_and_every_project_filed_under_it() {
    let r = reg_of(TRACKERS);
    let mut mono = ask(Some(&r), "lab-names", &["monorepo"]);
    mono.sort();
    assert_eq!(mono, ["app-one", "app-two", "monorepo"]);
    let tool = ask(Some(&r), "lab-names", &["toolrepo"]);
    assert!(
        tool.iter().any(|k| k == "cockpit") && tool.iter().any(|k| k == "runtime"),
        "{tool:?}"
    );
    // NEGATIVE CONTROL: the string-valued comment key is never a project
    assert!(!tool.iter().any(|k| k.starts_with("_comment")), "{tool:?}");
    // an unmapped repo has no board: its own name here files a row on a board that does not exist
    assert!(ask(Some(&r), "lab-names", &["unmapped"]).is_empty());
    assert_eq!(ask(None, "lab-names", &["toolrepo"]), ["toolrepo"]);
}

/// A registry whose `monorepo` is the checkout at `repo`, so the hops reach real tags.
fn release_map(repo: &std::path::Path) -> Registry {
    reg_of(&format!(
        r#"{{"paths": {{"{}": "monorepo"}}, "trackers": {{
          "_comment_lab_projects": "lab project -> repo",
          "monorepo":  {{"system": "board"}},
          "shipper":   {{"system": "board", "repo": "monorepo"}},
          "webbish":   {{"system": "board", "repo": "monorepo"}},
          "quiet-app": {{"system": "board", "repo": "monorepo"}},
          "portfolio-site": {{"system": "board", "repo": "monorepo", "tagGlob": "portfolio-v*", "lab": "personal"}},
          "strict":    {{"system": "board", "repo": "monorepo", "tagGlob": "absent-v*"}},
          "no-repo":   {{"system": "board"}}
        }}}}"#,
        repo.display()
    ))
}

#[test]
fn field_is_one_scalar_of_the_projects_own_entry() {
    let r = release_map(std::path::Path::new("/nowhere"));
    assert_eq!(one(&r, "field", &["portfolio-site", "lab"]), "personal");
    assert_eq!(
        one(&r, "field", &["portfolio-site", "tagGlob"]),
        "portfolio-v*"
    );
    for (p, k) in [
        ("shipper", "lab"),
        ("nobody", "lab"),
        ("_comment_lab_projects", "lab"),
    ] {
        assert!(ask(Some(&r), "field", &[p, k]).is_empty(), "field {p} {k}");
    }
    assert!(ask(None, "field", &["portfolio-site", "lab"]).is_empty());
}

#[test]
fn release_version_is_the_projects_own_line_never_a_siblings() {
    use crate::release_state::version::shipped;
    let s = fleet_base::test_util::Scratch::new("project-release-version");
    // (tags, project, want): each in its own checkout so no case reads another's tags
    let cases: &[(&[&str], &str, &str)] = &[
        (
            &["shipper-v1.11.0", "shipper-v1.10.0"],
            "shipper",
            "v1.11.0",
        ),
        // NEGATIVE CONTROL: a bare v* in a monorepo is every product's, so an untagged app has none
        (&["shipper-v1.11.0", "v9.9.9"], "quiet-app", ""),
        (
            &["webbish-web-v1.0.1", "webbish-mobile-v1.0.0"],
            "webbish",
            "v1.0.1",
        ),
        (
            &["shipper-v1.11.0", "shipper-mobile-v1.12.0"],
            "shipper",
            "v1.11.0",
        ),
        (&["v2.3.4"], "monorepo", "v2.3.4"),
        (&[], "shipper", ""),
        (&["shipper-v1.11.0"], "no-repo", ""),
        (
            &["portfolio-v1.6.4", "shipper-v9.9.9"],
            "portfolio-site",
            "v1.6.4",
        ),
        // NEGATIVE CONTROL: a tagGlob that matches nothing never falls through to a sibling's tag
        (&["strict-v2.0.0", "v9.9.9"], "strict", ""),
        (
            &["shipper-v1.11.0", "shipper-v1.12.0-rc1"],
            "shipper",
            "v1.11.0",
        ),
    ];
    for (i, (tags, p, want)) in cases.iter().enumerate() {
        let repo = s.0.join(format!("repo-{i}"));
        git_repo(&repo, &[]);
        for t in *tags {
            git(&repo, &["tag", t]);
        }
        let r = release_map(&repo);
        assert_eq!(shipped(&r, p), *want, "{p} over {tags:?}");
        if !want.is_empty() {
            assert!(crate::release_state::tags::release(want), "{want}");
        }
    }
    let none = reg_of("{}");
    assert_eq!(shipped(&none, "shipper"), "", "no registry ships nothing");
}

#[test]
fn is_release_is_v_and_three_numbers_only() {
    for v in ["v1.2.3", "v0.0.10"] {
        assert!(crate::release_state::tags::release(v), "{v}");
    }
    for v in [
        "1.2.3",
        "v1.2",
        "v1..3",
        "v1.2.3-rc1",
        "v1.2.3.4",
        "va.b.c",
        "",
    ] {
        assert!(!crate::release_state::tags::release(v), "{v}");
    }
}

/// The monorepo map of project_name.bats: `mono` registered by path, its apps as trackers.
fn mono_map(mono: &std::path::Path, trackers: &str) -> Registry {
    reg_of(&format!(
        r#"{{"paths": {{"{}": "mono-canon"}}, "trackers": {}}}"#,
        mono.display(),
        trackers
    ))
}

const APPS: &str = r#"{"alpha": {"repo": "mono-canon", "path": "apps/alpha"},
                      "beta":  {"repo": "mono-canon", "path": "apps/beta"}}"#;
const ALPHA: &str = r#"{"alpha": {"repo": "mono-canon", "path": "apps/alpha"}}"#;

/// A scratch monorepo with two apps and a package, and [`for_path`] at a dir under it.
fn mono_repo(name: &str) -> (fleet_base::test_util::Scratch, std::path::PathBuf) {
    let s = fleet_base::test_util::Scratch::new(name);
    let mono = s.0.join("repos/mono");
    git_repo(&mono, &["apps/alpha/api", "apps/beta", "packages/shared"]);
    (s, mono)
}

fn at(mono: &std::path::Path, r: &Registry, rel: &str) -> String {
    for_path(
        Some(r),
        mono.join(rel).to_str().unwrap().trim_end_matches('/'),
    )
}

#[test]
fn for_path_keeps_a_foreign_app_from_claiming_the_repo() {
    let (_s, mono) = mono_repo("project-for-path-app");
    let at = |r: &Registry, rel: &str| at(&mono, r, rel);
    assert_eq!(
        at(&mono_map(&mono, "{}"), "apps/alpha"),
        "mono-canon",
        "no apps: the repo"
    );
    assert_eq!(
        at(
            &mono_map(
                &mono,
                r#"{"alpha": {"repo": "other-canon", "path": "apps/alpha"}}"#
            ),
            "apps/alpha"
        ),
        "mono-canon",
        "an app of another repo"
    );
}

#[test]
fn for_path_keeps_a_branch_from_claiming_the_repo() {
    let (_s, mono) = mono_repo("project-for-path-branch");
    let at = |r: &Registry, rel: &str| at(&mono, r, rel);
    let apps = mono_map(&mono, APPS);
    let alpha = mono_map(&mono, ALPHA);
    git(
        &mono,
        &["checkout", "-q", "-b", "refactor/packages/auth-cleanup"],
    );
    assert_eq!(
        at(&apps, ""),
        "mono-canon",
        "a branch segment that is no app"
    );
    let repo_only = mono_map(&mono, r#"{"packages": {"repo": "mono-canon"}}"#);
    assert_eq!(
        at(&repo_only, ""),
        "mono-canon",
        "a tracker with a repo and no path"
    );
    git(&mono, &["checkout", "-q", "-b", "chore/ci-cache"]);
    assert_eq!(at(&apps, ""), "mono-canon", "a two-segment branch");
    git(&mono, &["checkout", "-q", "-b", "fix/alpha/some-bug"]);
    assert_eq!(
        at(&alpha, ""),
        "alpha",
        "positive control: the branch names the app at the root"
    );
    assert_eq!(at(&apps, "apps/beta"), "beta", "the cwd beats the branch");
    assert_eq!(
        at(&alpha, "packages/shared"),
        "mono-canon",
        "the branch is ignored below the root"
    );
    assert_eq!(
        at(&alpha, "apps/beta"),
        "mono-canon",
        "an unregistered sibling app is the repo"
    );
    git(&mono, &["checkout", "-q", "--detach"]);
    assert_eq!(at(&apps, ""), "mono-canon", "a detached HEAD");
}

#[test]
fn for_path_resolves_a_worktree_to_its_repo_not_the_worktree_directory_name() {
    // NEGATIVE CONTROL: without the git common dir this answers "mono-wt-junk", a fresh ~/.agent
    // namespace for every worktree.
    let (s, mono) = mono_repo("project-for-path-worktree");
    let wt = s.0.join("repos/mono-wt-junk");
    git(
        &mono,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-branch",
            wt.to_str().unwrap(),
        ],
    );
    let apps = mono_map(&mono, APPS);
    assert_eq!(at(&wt, &apps, ""), "mono-canon");
    assert_eq!(
        at(&wt, &apps, "apps/beta"),
        "beta",
        "the app mapping holds inside it"
    );
}

#[test]
fn for_path_keeps_a_temp_dir_repo_and_with_no_registry_is_the_last_segment() {
    let s = fleet_base::test_util::Scratch::new("project-for-path-tmp");
    // the temp dir is no special case: a registered repo there keeps its project
    let kept = s.0.join("tmp.AbC123xyZ");
    git_repo(&kept, &[]);
    let r = reg_of(&format!(r#"{{"paths": {{"{}": "kept"}}}}"#, kept.display()));
    assert_eq!(for_path(Some(&r), kept.to_str().unwrap()), "kept");
    // no registry: the last segment
    assert_eq!(
        for_path(None, s.0.join("whatever").to_str().unwrap()),
        "whatever"
    );
}

#[test]
fn inherited_is_the_projects_own_value_else_the_one_its_projects_share() {
    let inh = |trackers: &str, p: &str, k: &str| {
        one(
            &mono_map(std::path::Path::new("/repos/mono"), trackers),
            "inherited",
            &[p, k],
        )
    };
    let own =
        r#"{"mono": {"type": "game"}, "app": {"repo": "mono", "path": "apps/a", "type": "app"}}"#;
    assert_eq!(inh(own, "mono", "type"), "game");
    let share = r#"{"a": {"repo": "mono", "path": "apps/a", "type": "infra"}, "b": {"repo": "mono", "path": "apps/b", "type": "infra"}}"#;
    assert_eq!(inh(share, "mono", "type"), "infra");
    let split = r#"{"a": {"repo": "mono", "path": "apps/a", "type": "infra"}, "b": {"repo": "mono", "path": "apps/b", "type": "game"}}"#;
    assert_eq!(inh(split, "mono", "type"), "", "projects that disagree");
    assert_eq!(
        inh(
            r#"{"a": {"repo": "mono", "path": "apps/a", "client": "acme"}}"#,
            "mono",
            "client"
        ),
        "acme"
    );
    assert_eq!(inh("{}", "nothing", "type"), "");
}

#[test]
fn board_is_owner_then_board_then_own_lab_then_first_lab_child() {
    let r = reg_of(
        r#"{"trackers": {"_comment": "x", "mono": {"owner": "tools"}, "tools": {"repo": "mono", "lab": "personal"},
        "shop": {"lab": "bnb"}, "plat": {}, "app": {"repo": "plat", "lab": "bnb"}, "app2": {"repo": "plat", "lab": "bnb"},
        "bare": {}, "overlay": {"board": "tools"}, "plat2": {"board": "shop"}, "app3": {"repo": "plat2", "lab": "bnb"}}}"#,
    );
    for (p, want) in [
        ("mono", "tools"),
        ("overlay", "tools"),
        ("plat2", "shop"),
        ("shop", "shop"),
        ("plat", "app"),
        ("bare", ""),
        ("nothing", ""),
    ] {
        assert_eq!(one(&r, "board", &[p]), want, "board {p}");
    }
}

#[test]
fn slug_is_the_registrys_else_short_name_else_initials_else_8_characters() {
    let r = reg_of(r#"{"trackers": {"lunchtracker": {"slug": "lt"}}}"#);
    for (p, want) in [
        ("lunchtracker", "lt"),
        ("dotfiles", "dotfiles"),
        ("unity-core-playground", "ucp"),
        ("agent-runtime", "ar"),
        ("supercalifragilistic", "supercal"),
    ] {
        assert_eq!(one(&r, "slug", &[p]), want, "slug {p}");
    }
}

/// tests/fixtures/project-names.tsv: spelling<TAB>key, `#` and blank lines skipped.
fn name_rows() -> Vec<(String, String)> {
    fixture("project-names.tsv")
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (s, k) = l
                .split_once('\t')
                .unwrap_or_else(|| panic!("spelling<TAB>key: {l}"));
            (s.to_string(), k.to_string())
        })
        .collect()
}

#[test]
fn every_names_row_answers_through_canonical_and_of_repos_json() {
    let r = Registry::parse(&fixture("project-names.json")).expect("fixture map");
    let rows = name_rows();
    assert!(
        rows.len() >= 20,
        "the fixture lost its rows: {}",
        rows.len()
    );
    for (spelling, want) in &rows {
        assert_eq!(one(&r, "canonical", &[spelling]), *want, "{spelling}");
    }
    let names: Vec<&str> = rows.iter().map(|(s, _)| s.as_str()).collect();
    let got =
        fleet_base::json::parse(&one(&r, "of-repos-json", &names)).expect("of-repos-json is JSON");
    for (spelling, want) in &rows {
        assert_eq!(
            got.get(spelling).and_then(|v| v.as_str()),
            Some(want.as_str()),
            "{spelling}"
        );
    }
    // NEGATIVE CONTROL: a row naming the wrong key would be caught
    assert_ne!(one(&r, "canonical", &["waybar"]), "bnb-platform");
}

#[test]
fn of_repos_json_skips_empty_and_repeated_names() {
    assert_eq!(
        of_repos_json(None, &["owner/.dotfiles", "", "owner/.dotfiles", "x"]),
        r#"{"owner/.dotfiles":"dotfiles","x":"x"}"#
    );
    assert_eq!(index_json(None), "{}");
}

/// A machine whose profile is given, so notes is never asked.
fn machine_of(profile: &str) -> fleet_store::machine::Machine<'static> {
    fn never(_: &str, _: &[&str]) -> (i32, String) {
        panic!("notes asked with a profile given")
    }
    fleet_store::machine::Machine::new(Some(profile.to_string()), &never)
}

#[test]
fn every_visibility_project_row_and_keys_per_profile() {
    let r = Registry::parse(&fixture("project-visibility.json")).expect("fixture map");
    let mut n = 0;
    for line in fixture("project-visibility.tsv")
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let [machine, kind, name, want] = f[..] else {
            panic!("machine<TAB>kind<TAB>name<TAB>yes|no: {line}")
        };
        if kind != "project" {
            continue;
        }
        assert_eq!(machine_of(machine).sees(&r, name), want == "yes", "{line}");
        n += 1;
    }
    assert!(n >= 12, "the fixture lost its rows: {n}");
    let keys = |profile: &str| {
        let mut m = machine_of(profile);
        r.keys()
            .into_iter()
            .filter(|k| m.sees(&r, k))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys("personal"), ["dotfiles", "false-client", "finance"]);
    assert_eq!(
        keys("acmework"),
        [
            "acme-platform",
            "acme_kiosk",
            "dotfiles",
            "false-client",
            "finance"
        ]
    );
    assert!(
        r.keys().iter().any(|k| k == "acme_kiosk"),
        "all-keys lists work projects everywhere"
    );
    assert!(visible_keys(None).is_empty());
    // work-machine: a client's profile is one; personal and an unknown profile are not
    for (profile, work) in [
        ("acmework", true),
        ("globex", true),
        ("personal", false),
        ("nobody", false),
    ] {
        assert_eq!(r.work_profiles().any(|p| p == profile), work, "{profile}");
    }
    assert!(
        reg_of("{}").work_profiles().next().is_none(),
        "no clients, no work machine"
    );
}

#[test]
fn tag_scope_drops_a_siblings_build_tags() {
    use crate::release_state::{scope, tags};
    let s = fleet_base::test_util::Scratch::new("project-tag-scope");
    let repo = s.0.join("infra");
    git_repo(&repo, &[]);
    git(&repo, &["tag", "v1.0.0"]);
    git(&repo, &["tag", "v0.5.0-web1"]);
    let reg = |web: &str| {
        reg_of(&format!(
            r#"{{"paths": {{"{}": "infra"}}, "trackers": {{"infra": {{"tagGlob": "v*"}}, "web": {{"repo": "infra"{web}}}}}}}"#,
            repo.display()
        ))
    };
    let listed = |r: &Registry| {
        let sc = scope::tag_scope(r, "infra").expect("infra is checked out");
        let mut all = tags::tags(&sc.repo, "infra", sc.scoped, &sc.glob);
        all.sort();
        (sc.glob, all)
    };
    // NEGATIVE CONTROL: with no sibling claiming it, the repo's v* lists the build
    assert_eq!(
        listed(&reg("")),
        (
            "v*".to_string(),
            vec!["v0.5.0-web1".to_string(), "v1.0.0".to_string()]
        )
    );
    assert_eq!(
        listed(&reg(r#", "buildTags": ["v*-web*"]"#)),
        ("v* !v*-web*".to_string(), vec!["v1.0.0".to_string()])
    );
}
