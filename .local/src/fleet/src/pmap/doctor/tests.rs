use super::*;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;
use std::cell::Cell;

const TYPES: &str = "game app infra";
/// Trackers that replace or precede the clean map's.
type Over<'a> = &'a [(&'a str, &'a str)];
/// What a lab case makes in its scratch home before the run.
type Setup<'a> = &'a dyn Fn(&Fx);
/// One repo, one app, one other spelling, one forge slug, one repo relation: everything resolves.
const CLEAN: [(&str, &str); 4] = [
    (
        "mono-canon",
        r#"{"system": "board", "names": ["mono"], "github": "Org/mono-canon"}"#,
    ),
    ("alpha", r#"{"repo": "mono-canon", "path": "apps/alpha"}"#),
    ("labonly", r#"{"repo": "other-canon"}"#),
    ("default", r#"{"system": "board"}"#),
];
const PATHS: &str = r#""paths": {"@D/mono": "mono-canon", "@D/other": "other-canon"}"#;

/// The clean map with OVER's trackers in place of its own; a key it lacks goes first.
fn clean(over: &[(&str, &str)], extra: &str) -> String {
    let get = |k: &str| over.iter().find(|(o, _)| *o == k).map(|(_, v)| *v);
    let new = over
        .iter()
        .filter(|(k, _)| !CLEAN.iter().any(|(c, _)| c == k))
        .copied();
    let all = new.chain(CLEAN.iter().map(|(k, v)| (*k, get(k).unwrap_or(v))));
    let t: Vec<String> = all.map(|(k, v)| format!("\"{k}\": {v}")).collect();
    format!("{{{PATHS}{extra}, \"trackers\": {{{}}}}}", t.join(", "))
}

/// A scratch home every store and feed points under, with no notes CLI unless a test scripts one.
struct Fx {
    d: Scratch,
    s: Script,
    armed: Cell<bool>,
}

impl Fx {
    fn new() -> Fx {
        let d = Scratch::new("doctor");
        let s = Script::new();
        let at = |rel: &str| d.0.join(rel).display().to_string();
        for (k, v) in [
            ("HOME", at("")),
            ("AGENT_DIR", at("agent")),
            ("CI_RUNS_FILE", at("ci/runs.jsonl")),
            ("SCHEDULES_RUNS_LEDGER", at("ci/runs.jsonl")),
            ("RELEASE_CUT_CONF", at("release-cut.json")),
            ("LAB_STAGES", "draft dev alpha beta prod".into()),
            ("PROJECT_MACHINE_PROFILE", "personal".into()),
            ("CC_GATUS_URL", String::new()),
            ("LAB_CURRENT", String::new()),
            ("STAGE_CHECK", String::new()),
            ("SYSTEMS_DOC", String::new()),
        ] {
            s.env(k, &v);
        }
        s.real("git");
        for k in ["plans", "lessons", "sessions"] {
            std::fs::create_dir_all(d.0.join("agent").join(k)).unwrap();
        }
        Fx {
            d,
            s,
            armed: Cell::new(false),
        }
    }
    fn at(&self, rel: &str) -> PathBuf {
        self.d.0.join(rel)
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.at(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn mkdir(&self, rel: &str) -> PathBuf {
        let p = self.at(rel);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    /// Notes lists PROFILES, each with its projects root under vault/ (made by `lab_root`).
    fn profiles(&self, profiles: &[&str]) {
        self.s.ok("notes config --profiles", &profiles.join("\n"));
        for p in profiles {
            let root = self.at(&format!("vault/{p}/projects/current"));
            self.s.ok(
                &format!("notes --profile {p} path projects"),
                &root.display().to_string(),
            );
        }
    }
    fn lab_root(&self, p: &str) -> PathBuf {
        self.mkdir(&format!("vault/{p}/projects/current"))
    }
    /// The doctor over MAP (@D its scratch dir): its lines and whether it passed.
    fn run(&self, map: &str) -> (String, bool) {
        if !self.armed.replace(true) {
            self.s.on("notes", 127, "", "");
        }
        let path = self.at("project-map.json");
        std::fs::write(&path, map.replace("@D", &self.d.0.display().to_string())).unwrap();
        let r = check(&path, TYPES);
        (r.lines.join("\n"), r.fails == 0)
    }
    fn anchors(&self, names: &[&str]) {
        for n in names {
            self.write(
                &format!("agent/anchors/{n}.md"),
                &format!("# {n}\n\n## Key URLs & facts\n- a fact\n"),
            );
        }
    }
    /// A git repo at REL with one commit.
    fn repo(&self, rel: &str) -> PathBuf {
        let r = self.mkdir(rel);
        git(&r, &["init", "-q", "-b", "main"]);
        git(&r, &["commit", "-q", "--allow-empty", "-m", "init"]);
        r
    }
}

fn git(dir: &Path, args: &[&str]) {
    agent_core::git_fixture::git(dir, args);
}

#[track_caller]
fn has(out: &str, want: &str) {
    assert!(out.contains(want), "missing {want:?} in:\n{out}");
}
#[track_caller]
fn lacks(out: &str, want: &str) {
    assert!(!out.contains(want), "unexpected {want:?} in:\n{out}");
}

#[test]
fn a_clean_map_passes_and_says_skip_where_it_cannot_look() {
    let f = Fx::new();
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(ok, "{out}");
    has(&out, "PASS  all 1 app paths have a repo");
    has(&out, "PASS  all 2 repo relations resolve");
    has(&out, "spellings in the name index name one project");
    has(&out, "SKIP  lab roots unavailable");
    has(
        &out,
        &format!("SKIP  no {}", f.at("agent/anchors").display()),
    );
    has(&out, "SKIP  no release-cut registry at");
    lacks(&out, "names more than one project");
    lacks(&out, "PASS  all 0");
}

#[test]
fn a_missing_or_broken_map_fails() {
    let f = Fx::new();
    let (out, ok) = f.run("{ \"paths\": { oops\n");
    assert!(!ok);
    has(&out, "not valid JSON");
    let r = check(&f.at("definitely-not-here.json"), TYPES);
    assert_eq!(r.fails, 1);
    has(&r.lines.join("\n"), "no project map at");
}

#[test]
fn relations_name_what_dangles() {
    let cases: [(Over, &[&str]); 4] = [
        (
            &[("labonly", r#"{"path": "apps/lab"}"#)],
            &[r#"trackers.labonly has path "apps/lab" but no repo"#],
        ),
        (
            &[("labonly", r#"{"repo": "no-such-repo"}"#)],
            &[r#"repo "no-such-repo""#],
        ),
        // A string comment key does not hide the relations after it.
        (
            &[
                ("_comment", r#""doc""#),
                ("alpha", r#"{"repo": "nope", "path": "apps/alpha"}"#),
                ("labonly", r#"{"repo": "nope"}"#),
            ],
            &[
                r#"trackers.alpha has repo "nope""#,
                r#"trackers.labonly has repo "nope""#,
            ],
        ),
        (
            &[
                ("aaa", r#"{"board": ["x"]}"#),
                ("labonly", r#"{"repo": "other-canon", "board": "alpha"}"#),
            ],
            &[
                r#"trackers.aaa has board "["x"]""#,
                r#"trackers.labonly has board "alpha", which names no project with a lab and a code"#,
            ],
        ),
    ];
    for (over, wants) in cases {
        let (out, ok) = Fx::new().run(&clean(over, ""));
        assert!(!ok, "{out}");
        wants.iter().for_each(|w| has(&out, w));
    }
    let board = [
        (
            "alpha",
            r#"{"repo": "mono-canon", "path": "apps/alpha", "lab": "personal", "code": "al", "type": "app"}"#,
        ),
        ("labonly", r#"{"repo": "other-canon", "board": "alpha"}"#),
    ];
    let (out, _) = Fx::new().run(&clean(&board, ""));
    has(&out, "PASS  all 1 board relations name a sheet");
    lacks(&out, "has board");
}

#[test]
fn a_client_must_name_a_clients_profile() {
    let clients = r#", "clients": {"acme": {"profile": "acmework"}}"#;
    let alpha = (
        "alpha",
        r#"{"repo": "mono-canon", "path": "apps/alpha", "client": "acme"}"#,
    );
    let (out, _) = Fx::new().run(&clean(&[alpha], clients));
    has(&out, "PASS  all 1 tracker clients name a clients profile");
    lacks(&out, "has client");
    let (out, ok) = Fx::new().run(&clean(
        &[
            alpha,
            ("labonly", r#"{"repo": "other-canon", "client": "acmee"}"#),
        ],
        clients,
    ));
    assert!(!ok);
    has(
        &out,
        r#"trackers.labonly has client "acmee", which clients does not define with a profile"#,
    );
    lacks(&out, "tracker clients name a clients profile");
}

#[test]
fn work_projects_another_machine_lists_still_resolve() {
    let clients = r#", "clients": {"acme": {"profile": "acmework"}}"#;
    let work = |lab: &str| {
        let wapp =
            format!(r#"{{"client": "acme", "repo": "wrepo", "lab": "{lab}", "type": "app"}}"#);
        clean(
            &[("wapp", &wapp), ("wrepo", r#"{"client": "acme"}"#)],
            clients,
        )
    };
    {
        let f = Fx::new();
        f.profiles(&["personal"]);
        f.write("agent/lessons/wrepo.md", "");
        let (out, ok) = f.run(&work("acmework"));
        assert!(ok, "{out}");
        lacks(&out, "names no registered project");
        lacks(&out, "\"wrepo\"");
        lacks(&out, "is not a notes profile");
    }
    let f = Fx::new();
    f.s.env("PROJECT_MACHINE_PROFILE", "acmework");
    f.profiles(&["personal", "acmework"]);
    let (out, ok) = f.run(&work("acmewrk"));
    assert!(!ok);
    has(&out, r#"trackers.wapp has lab "acmewrk""#);
}

#[test]
fn row_id_codes_are_well_formed_and_unshared() {
    let with = |a: &str, l: &str| {
        let alpha = format!(r#"{{"repo": "mono-canon", "path": "apps/alpha", "code": "{a}"}}"#);
        let lab = format!(r#"{{"repo": "other-canon", "code": "{l}"}}"#);
        Fx::new().run(&clean(&[("alpha", &alpha), ("labonly", &lab)], ""))
    };
    let (out, ok) = with("mo", "mo");
    assert!(!ok);
    has(&out, r#""mo" is shared by alpha, labonly"#);
    let (out, ok) = with("al", "Lab-1");
    assert!(!ok);
    has(&out, r#"trackers.labonly has code "Lab-1""#);
    let (out, _) = with("al", "lab");
    has(&out, "PASS  all 2 row-id codes checked");
    lacks(&out, "code \"");
}

#[test]
fn a_project_the_release_cut_lane_cuts_has_a_release_from() {
    let f = Fx::new();
    f.write(
        "release-cut.json",
        r#"{"_doc": "d", "alpha": {"cut_workflow": "cut-alpha.yml"}}"#,
    );
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(!ok);
    has(
        &out,
        "trackers.alpha has no releaseFrom, yet cut-alpha.yml cuts it",
    );
    let alpha = (
        "alpha",
        r#"{"repo": "mono-canon", "path": "apps/alpha", "releaseFrom": "v1.0.0"}"#,
    );
    let (out, _) = f.run(&clean(&[alpha], ""));
    has(
        &out,
        "PASS  every project the release-cut lane cuts has a releaseFrom",
    );
    lacks(&out, "has no releaseFrom");
    f.write(
        "release-cut.json",
        r#"{"ghost": {"cut_workflow": "cut-ghost.yml"}}"#,
    );
    has(
        &f.run(&clean(&[alpha], "")).0,
        "trackers.ghost has no releaseFrom, yet cut-ghost.yml cuts it",
    );
    f.write("release-cut.json", r#"{"alpha": {"#);
    let (out, ok) = f.run(&clean(&[alpha], ""));
    assert!(!ok);
    has(&out, "is not a JSON object");
    lacks(&out, "PASS  every project the release-cut lane cuts");
}

#[test]
fn names_and_slugs_have_their_shape_and_a_spelling_one_owner() {
    let over = [
        (
            "mono-canon",
            r#"{"system": "board", "names": "mono", "github": "Org/mono-canon"}"#,
        ),
        (
            "alpha",
            r#"{"repo": "mono-canon", "path": "apps/alpha", "forgejo": "alpha"}"#,
        ),
    ];
    let (out, ok) = Fx::new().run(&clean(&over, ""));
    assert!(!ok);
    has(
        &out,
        "trackers.mono-canon.names is not a list of non-empty strings",
    );
    has(&out, r#"trackers.alpha slug "alpha" is not owner/repo"#);
    let alpha = (
        "alpha",
        r#"{"repo": "mono-canon", "path": "apps/alpha", "names": ["mono"]}"#,
    );
    let (out, ok) = Fx::new().run(&clean(&[alpha], ""));
    assert!(!ok);
    has(
        &out,
        r#"spelling "mono" names more than one project: alpha"#,
    );
    has(&out, "mono-canon");
}

#[test]
fn every_spelling_the_runtime_wrote_resolves() {
    let f = Fx::new();
    f.write(
        "agent/queue/queued/a.md",
        "---\nproject: mono\n---\nproject: not-this-line\n",
    );
    f.write(
        "ci/runs.jsonl",
        "{\"repo\":\"Org/mono-canon\"}\n{\"repo\":\"other\"}\n",
    );
    f.write(
        "agent/outcomes/mono-canon/2026-11.jsonl",
        "{\"prs\":[{\"repo\":\"Org/alpha\"}]}\n",
    );
    has(
        &f.run(&clean(&[], "")).0,
        "PASS  all 4 spellings in the queue, runs.jsonl and outcomes resolve",
    );
    f.write("agent/queue/queued/b.md", "---\nproject: mono-old\n---\n");
    f.write(
        "ci/runs.jsonl",
        "{\"repo\":\"Org/mono-canon\"}\n{\"repo\":\"other\"}\n{\"repo\":\"mono-old\"}\n",
    );
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(!ok);
    has(
        &out,
        r#""mono-old" (2 in queue,runs.jsonl) names no project"#,
    );
    lacks(&out, "\"not-this-line\"");
    let mono = (
        "mono-canon",
        r#"{"system": "board", "names": ["mono", "mono-old"], "github": "Org/mono-canon"}"#,
    );
    has(
        &f.run(&clean(&[mono], "")).0,
        "PASS  all 5 spellings in the queue, runs.jsonl and outcomes resolve",
    );
    // The tracker fallback is no project, or every typo would resolve to it.
    let f = Fx::new();
    f.write("agent/queue/queued/a.md", "---\nproject: default\n---\n");
    has(
        &f.run(&clean(&[], "")).0,
        r#""default" (1 in queue) names no project"#,
    );
}

#[test]
fn runtime_keys_are_registered_projects() {
    let f = Fx::new();
    f.mkdir("agent/plans/ghost-project");
    f.mkdir("agent/sessions/ghost-project");
    f.write("agent/lessons/ghost-project.md", "x\n");
    f.mkdir("agent/plans/mono");
    f.mkdir("agent/sessions/mono-agent-3");
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(!ok);
    let d = f.at("agent").display().to_string();
    has(
        &out,
        &format!(r#"runtime key "ghost-project" (lessons plans sessions) under {d}"#),
    );
    has(
        &out,
        &format!(
            r#"runtime key "mono" (plans) under {d} is another spelling of mono-canon; readers look under mono-canon"#
        ),
    );
    has(&out, r#""mono-agent-3" (sessions)"#);
    let f = Fx::new();
    f.mkdir("agent/plans/alpha");
    f.mkdir("agent/sessions/_unscoped");
    f.write("agent/lessons/mono-canon.md", "x\n");
    f.write("agent/anchors/alpha.decisions.md", "x\n");
    f.write("agent/anchors/README.md", "x\n");
    f.write("agent/sessions/index.tsv", "x\n");
    // A dot entry is no key, as a shell `*` glob never listed one (`outcomes/.langfuse`).
    f.mkdir("agent/plans/.langfuse");
    f.write("agent/lessons/.hidden.md", "x\n");
    f.anchors(&["mono-canon", "other-canon", "alpha"]);
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(ok, "{out}");
    has(
        &out,
        &format!(
            "PASS  all 3 runtime keys under {} are registered projects",
            f.at("agent").display()
        ),
    );
    // A repo-only key needs no anchor: no directory resolves to it.
    has(
        &out,
        "PASS  all 3 projects have an anchor inside the budget",
    );
}

#[test]
fn anchors_are_present_and_inside_their_budget() {
    let f = Fx::new();
    f.anchors(&["mono-canon", "other-canon"]);
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(!ok);
    has(&out, r#"FAIL  project "alpha" has no anchor"#);
    let x = |n: usize| "x".repeat(n);
    let base = "# a\n\n## Key URLs & facts\n- a fact\n";
    // The decisions log is not injected; the key facts are their header and line.
    assert_eq!(
        anchor_bytes(format!("{base}## Decisions log\n{}\n## Links\n", x(9000)).as_bytes()),
        (base.len() + 9, base.len() - 5)
    );
    for (tail, want) in [
        (
            format!("## Blockers / known issues\n{}\n", x(7000)),
            Some("FAIL  anchor alpha injects"),
        ),
        (format!("{}\n", x(2500)), Some("bytes of key facts")),
        (format!("## Decisions log\n{}\n## Links\n", x(9000)), None),
    ] {
        f.write("agent/anchors/alpha.md", &format!("{base}{tail}"));
        let (out, ok) = f.run(&clean(&[], ""));
        assert_eq!(ok, want.is_none(), "{out}");
        want.into_iter().for_each(|w| has(&out, w));
    }
}

/// One repo with an app that has a lab.
const LAB_MAP: &str = r#"{"paths": {"@D/mono": "mono-canon"}, "trackers": {
    "mono-canon": {"system": "board"},
    "alpha": {"repo": "mono-canon", "lab": "LAB", "type": "TYPE"},
    "default": {"system": "board"}}}"#;

fn lab_map(lab: &str, ty: &str) -> String {
    let m = LAB_MAP.replace("LAB", lab).replace("TYPE", ty);
    if ty.is_empty() {
        m.replace(r#", "type": """#, "")
    } else {
        m
    }
}

/// One lab case: the notes profiles `personal` and `work`, SETUP applied, then the run.
fn lab_run(setup: Setup, lab: &str, ty: &str) -> (String, bool) {
    let f = Fx::new();
    f.profiles(&["personal", "work"]);
    setup(&f);
    f.run(&lab_map(lab, ty))
}

#[test]
fn lab_dirs_match_the_registry_both_ways() {
    let (out, ok) = lab_run(
        &|f| drop(f.mkdir("vault/personal/projects/current/alpha")),
        "personal",
        "app",
    );
    assert!(ok, "{out}");
    has(&out, "lab dirs match the registry both ways");
    let (out, ok) = lab_run(
        &|f| drop(f.mkdir("vault/personal/projects/archived/alpha")),
        "personal",
        "app",
    );
    assert!(ok, "{out}");
}

#[test]
fn lab_dirs_that_disagree_with_the_registry_fail() {
    let fails: [(Setup, &str, &str, &[&str]); 5] = [
        (
            &|f| drop(f.mkdir("vault/personal/projects/current/alpha")),
            "personal",
            "website",
            &[r#"trackers.alpha has type "website""#],
        ),
        (
            &|f| drop(f.mkdir("vault/personal/projects/current/alpha")),
            "personal",
            "",
            &[r#"has lab "personal" but no type"#],
        ),
        (
            &|_| {},
            "nowhere",
            "app",
            &[r#"lab "nowhere", which is not a notes profile"#],
        ),
        (
            &|f| {
                f.lab_root("personal");
                f.mkdir("vault/work/projects/current/alpha");
            },
            "personal",
            "app",
            &[
                r#"sits under profile work but trackers.alpha.lab is "personal""#,
                "has no alpha/",
            ],
        ),
        (
            &|f| {
                f.mkdir("vault/personal/projects/current/alpha");
                f.mkdir("vault/personal/projects/current/stray");
            },
            "personal",
            "app",
            &[
                r#"lab project "stray" sits under profile personal but trackers.stray.lab is "unset""#,
            ],
        ),
    ];
    for (setup, l, ty, wants) in fails {
        let (out, ok) = lab_run(setup, l, ty);
        assert!(!ok, "{out}");
        wants.iter().for_each(|w| has(&out, w));
    }
}

#[test]
fn without_the_notes_cli_the_lab_dir_match_skips() {
    // Without the notes CLI the dir match is a SKIP, never a silent pass.
    let (out, ok) = Fx::new().run(&lab_map("personal", "app"));
    assert!(ok, "{out}");
    has(&out, "SKIP  notes CLI unavailable");
}

/// A game whose lab sheet says #STAGE, on a repo whose origin/main holds STATUS ("" for no
/// Game JSON); the checkout is left on another status, to prove it is not read.
fn staged_game(stage: &str, status: &str) -> (String, bool) {
    let f = Fx::new();
    let repo = f
        .mkdir("games/Assets/Games/Shooter/Resources/Games")
        .join("../../../../..");
    let json = repo.join("Assets/Games/Shooter/Resources/Games/shooter.json");
    git(&repo, &["init", "-q", "-b", "main"]);
    if !status.is_empty() {
        std::fs::write(
            &json,
            format!(r#"{{"category":"Game","status":"{status}"}}"#),
        )
        .unwrap();
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    if !status.is_empty() {
        std::fs::write(&json, r#"{"category":"Game","status":"Draft"}"#).unwrap();
    }
    let root = f.lab_root("personal");
    let sheet = root.join("shooter/summary.md");
    f.write(
        &sheet.display().to_string(),
        &format!("# shooter\nVersion: v0.1.0 #{stage}\n\n## Inbox\n"),
    );
    f.s.env("LAB_CURRENT", &root.display().to_string());
    f.s.ok("notes projects --front-page", &sheet.display().to_string());
    f.s.ok("project-stage-check", "");
    f.run(
        r#"{"paths": {"@D/games": "games-canon"}, "trackers": {
        "games-canon": {"system": "board"},
        "shooter": {"repo": "games-canon", "path": "Assets/Games/Shooter", "lab": "personal", "type": "game"},
        "default": {"system": "board"}}}"#,
    )
}

#[test]
fn a_game_lab_stage_agrees_with_its_status_on_origin_main() {
    has(
        &staged_game("alpha", "Alpha").0,
        "PASS  1 game project(s): lab stage agrees with the game status",
    );
    let (out, ok) = staged_game("beta", "Dev");
    assert!(!ok);
    has(
        &out,
        r#"game project "shooter" is #beta on its lab sheet but its game status is dev on origin/main"#,
    );
    has(&out, "notes projects --stage shooter --set dev");
    has(
        &staged_game("dev", "").0,
        r#"game project "shooter" has no Game-category JSON under Assets/Games/Shooter on origin/main"#,
    );
}

/// The lab app with sheet `Version: SHEET` ("" for no line) and tags alpha-<TAGS>, oldest first.
fn tagged_app(sheet: &str, tags: &[&str]) -> (String, bool) {
    let f = Fx::new();
    let repo = f.repo("mono");
    for t in tags {
        git(&repo, &["commit", "-q", "--allow-empty", "-m", t]);
        git(&repo, &["tag", &format!("alpha-{t}")]);
    }
    f.profiles(&["personal"]);
    let line = if sheet.is_empty() {
        String::new()
    } else {
        format!("Version: {sheet} #prod\n")
    };
    f.write(
        "vault/personal/projects/current/alpha/README.md",
        &format!("# alpha\n{line}\n## Inbox\n\n## Tasks\n"),
    );
    f.run(&lab_map("personal", "app"))
}

#[test]
fn a_shipping_sheet_is_ahead_of_its_newest_tag() {
    let (out, ok) = tagged_app("v1.2.1", &["v1.2.0"]);
    assert!(ok, "{out}");
    has(
        &out,
        "all 1 shipping apps and games have a sheet ahead of their newest tag",
    );
    let (out, ok) = tagged_app("v1.2.0", &["v1.2.0"]);
    assert!(ok, "{out}");
    has(
        &out,
        r#"WARN  lab project "alpha" sheet v1.2.0 is the shipped tag"#,
    );
    let (out, ok) = tagged_app("v1.1.9", &["v1.2.0"]);
    assert!(!ok);
    has(
        &out,
        "sheet v1.1.9 is behind its shipped tag v1.2.0 (run: agentctl-wave-roll alpha)",
    );
    has(
        &tagged_app("v1.2.1", &["v1.2.0", "v1.2.1"]).0,
        "sheet v1.2.1 is the shipped tag",
    );
    let (out, _) = tagged_app("v1.2.0", &["v1.1.0", "v1.2.0", "v1.2.1"]);
    has(&out, "sheet v1.2.0 is behind its shipped tag v1.2.1");
    assert_eq!(out.matches("behind its shipped tag").count(), 1);
    let (out, ok) = tagged_app("", &["v1.2.0"]);
    assert!(!ok);
    has(&out, "ships v1.2.0 but its sheet declares no Version: line");
    let (out, ok) = tagged_app("v0.0.1", &[]);
    assert!(ok, "{out}");
    has(
        &out,
        "SKIP  no app or game here has a sheet and a release tag to compare",
    );
}

#[test]
fn sheet_versions_compare_by_semver() {
    assert_eq!(
        sheet_version("# a\nVersion: v1.10.0 #prod\nVersion: v2.0.0\n"),
        "v1.10.0"
    );
    assert_eq!(sheet_version("Version: next\n"), "");
    assert_eq!(sheet_verdict("v1.10.0", "v1.9.3"), Verdict::Ahead);
    assert_eq!(sheet_verdict("v1.9.3", "v1.10.0"), Verdict::Behind);
    assert_eq!(sheet_verdict("v1.2.0", "v1.2.0"), Verdict::At);
    assert_eq!(sheet_verdict("", "v1.2.0"), Verdict::NoLine);
}

#[test]
fn release_fields_have_their_shape() {
    let run = |m: &str| {
        Fx::new().run(&format!(
            r#"{{"paths": {{"@D/r": "r", "@D/mono": "mono-canon"}}, "trackers": {m}}}"#
        ))
    };
    let tags = |glob: &str| {
        format!(
            r#"{{"mono-canon": {{"system": "board"{glob}}}, "game": {{"repo": "mono-canon", "buildTags": ["v*-game*"]}}}}"#
        )
    };
    let (out, ok) = run(&tags(""));
    assert!(!ok);
    has(&out, "trackers.mono-canon has no tagGlob");
    lacks(&run(&tags(r#", "tagGlob": "v*""#)).0, "has no tagGlob");
    let bad = r#"{"r": {"system": "board", "github": "Org/r", "testWorkflows": ["tests.yml"], "buildWorkflows": ["release.yml"], "artifactStore": "../art.py"},
        "bare": {"system": "board", "testWorkflows": [".github/workflows/tests.yml"], "buildWorkflows": [".github/workflows/release.yml"], "artifactStore": "art.py"}}"#;
    let (out, ok) = run(bad);
    assert!(!ok);
    for w in [
        r#"trackers.r.testWorkflows has "tests.yml""#,
        "trackers.bare.testWorkflows needs a github slug",
        r#"trackers.r.buildWorkflows has "release.yml""#,
        "trackers.bare.buildWorkflows needs a github slug",
        r#"trackers.r.artifactStore is "../art.py""#,
        "trackers.bare.artifactStore needs a github slug",
    ] {
        has(&out, w);
    }
    let good = bad
        .replace(r#"["tests.yml"]"#, r#"[".github/workflows/tests.yml"]"#)
        .replace(r#"["release.yml"]"#, r#"[".github/workflows/release.yml"]"#)
        .replace("../art.py", ".github/actions/artifact/artifact.py")
        .replace(
            r#""bare": {"system": "board", "#,
            r#""bare": {"system": "board", "github": "Org/bare", "#,
        );
    let (out, _) = run(&good);
    for w in ["Workflows", "artifactStore"] {
        lacks(&out, w);
    }
}

/// One app with a prod k8s target, and one game whose prod server is on k8s too: a game server is
/// UDP and sleeps until played, so it needs no HTTP check. CURL is Gatus's answer.
fn gatus(rc: i32, curl: &str) -> String {
    let f = Fx::new();
    f.s.env("CC_GATUS_URL", "http://gatus");
    f.s.on("curl", rc, curl, "");
    let target = |id: &str| {
        format!(
            r#"[{{"id": "{id}", "channel": "prod", "pinned": {{"tag": true}}, "live": {{"k8s": {{"context": "c", "namespace": "n", "deployment": "d"}}}}}}]"#
        )
    };
    let map = format!(
        r#"{{"channels": {{"prod": "beta"}}, "trackers": {{"shop": {{"type": "app", "targets": {}}}, "game": {{"type": "game", "targets": {}}}}}}}"#,
        target("shop-prod"),
        target("game-server")
    );
    f.run(&map).0
}

#[test]
fn an_app_with_a_prod_web_target_has_a_gatus_group() {
    let out = gatus(0, r#"[{"group":"other","name":"x"}]"#);
    has(
        &out,
        r#"WARN  app "shop" has a prod web target but no Gatus check in group "shop""#,
    );
    lacks(&out, "\"game\"");
    has(
        &gatus(0, r#"[{"group":"shop","name":"web"}]"#),
        "PASS  every app with a prod web target has a Gatus group (1 apps)",
    );
    let out = gatus(22, "");
    has(&out, "SKIP  Gatus at http://gatus did not answer");
    lacks(&out, "Gatus group (");
}

#[test]
fn the_exporter_feed_lists_every_forgejo_repo_of_the_map() {
    let map = r#"{"trackers": {"infra": {"forgejo": "o/Infra"}, "game": {"forgejo": "o/game"}, "web": {"github": "o/web"}}}"#;
    let fed = |repos: &str| {
        let f = Fx::new();
        f.write(
            "ci/sync.json",
            &format!(r#"{{"exporter": {{"forgejo_repos": {repos}}}}}"#),
        );
        f.run(map).0
    };
    let out = fed(r#"["o/infra"]"#);
    has(
        &out,
        "FAIL  the map lists Forgejo repo o/game but the exporter feed's forgejo_repos lacks it",
    );
    lacks(&out, "Forgejo repo o/infra");
    has(
        &fed(r#"["o/infra", "o/game"]"#),
        "PASS  the exporter feed lists all 2 Forgejo repos the map names",
    );
    let out = Fx::new().run(map).0;
    has(&out, "SKIP  no exporter feed with forgejo_repos");
    lacks(&out, "Forgejo repos the map names");
}

/// The doctor's lines over trackers T (a JSON object body) with channels CH ("" for none).
fn targets_run(ch: &str, t: &str) -> (String, bool) {
    let ch = if ch.is_empty() {
        String::new()
    } else {
        format!(r#""channels": {ch}, "#)
    };
    Fx::new().run(&format!(r#"{{{ch}"paths": {{"@D/code": "code"}}, "trackers": {{"code": {{"system": "none"}}, {t}}}}}"#))
}

#[test]
fn a_malformed_target_and_a_duplicate_id_are_named() {
    let web = r#""web": {"repo": "code", "type": "app", "targets": [
        {"id": "Bad Id", "channel": "prod", "pinned": {"repo": "code"}},
        {"id": "dup", "channel": "staging", "pinned": {"tag": true}, "live": {"k8s": {"context": "c"}}, "deps": ["ghost"]},
        {"id": "dup", "channel": "prod", "pinned": {"tag": true}}]}"#;
    let (out, ok) = targets_run(r#"{"prod": "prod", "beta": "beta"}"#, web);
    assert!(!ok);
    for w in [
        r#"target "Bad Id": id must be lowercase"#,
        r#"target "Bad Id": pinned needs {tag: true}, {deployed: true}, {deployed: "manual", reason} or repo and path"#,
        r#"target "dup": channel "staging" is not one of beta|prod"#,
        r#"target "dup": live needs k8s"#,
        r#"dep "ghost" is not a registered project"#,
        r#"deploy target id "dup" is used 2 times"#,
    ] {
        has(&out, w);
    }
    // The store kinds pass; one missing a field, or naming two kinds, is named.
    let game = r#""game": {"repo": "code", "targets": [
        {"id": "a-steam-beta", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1", "branch": "beta"}}},
        {"id": "a-play", "channel": "beta", "pinned": {"deployed": true}, "live": {"play": {"package": "p", "track": "internal"}}},
        {"id": "a-testflight", "channel": "beta", "pinned": {"deployed": true}, "live": {"testflight": {"app": "2"}}},
        {"id": "a-manual", "channel": "beta", "pinned": {"deployed": "manual", "reason": "by hand"}},
        {"id": "b-steam-beta", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1"}}},
        {"id": "c-two-kinds", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1", "branch": "beta"}, "testflight": {"app": "2"}}},
        {"id": "d-manual", "channel": "beta", "pinned": {"deployed": "manual"}}]}"#;
    let (out, _) = targets_run(r#"{"beta": "beta"}"#, game);
    has(&out, r#"target "b-steam-beta": live needs"#);
    has(
        &out,
        r#"target "c-two-kinds": live names more than one kind"#,
    );
    has(
        &out,
        r#"target "d-manual": {deployed: "manual"} needs a reason"#,
    );
    lacks(&out, r#"target "a-"#);
}

#[test]
fn channel_words_are_stages_at_or_above_alpha() {
    let web = r#""web": {"repo": "code", "targets": [{"id": "web-prod", "channel": "prod", "pinned": {"tag": true}}]}"#;
    lacks(
        &targets_run(r#"{"prod": "prod", "beta": "beta"}"#, web).0,
        "channels",
    );
    let (out, ok) = targets_run(
        r#"{"prod": "prod", "preview": "dev", "edge": "staging"}"#,
        web,
    );
    assert!(!ok);
    has(
        &out,
        r#"channels.preview: "dev" is not a stage at or above alpha (draft|dev|alpha|beta|prod)"#,
    );
    has(
        &out,
        r#"channels.edge: "staging" is not a stage at or above alpha"#,
    );
    // With no map, a registry with targets fails once, not once per target.
    let (out, ok) = targets_run("", web);
    assert!(!ok);
    assert_eq!(
        out.matches("registry has no channels map").count(),
        1,
        "{out}"
    );
    lacks(&out, "is not one of");
}

#[test]
fn build_tags_and_release_from_have_their_shape() {
    let t = r#""web": {"repo": "code", "buildTags": ["v*-web*"], "releaseFrom": "v1.0.0"},
        "shop": {"repo": "code", "buildTags": ["v*-a v*-b", ""], "releaseFrom": "1.0.0"},
        "lonely": {"buildTags": "v*", "releaseFrom": 5}"#;
    let (out, ok) = targets_run("", t);
    assert!(!ok);
    for w in [
        r#"trackers.shop.buildTags has "v*-a v*-b": each entry is one glob"#,
        r#"trackers.shop.buildTags has "":"#,
        "trackers.lonely.buildTags is not a list of globs",
        r#"trackers.shop.releaseFrom is "1.0.0": give the version the line starts at"#,
        "trackers.lonely.releaseFrom is 5:",
    ] {
        has(&out, w);
    }
    lacks(&out, "trackers.web.");
}

#[test]
fn a_tag_two_projects_of_one_repo_list_fails() {
    let f = Fx::new();
    let code = f.repo("code");
    git(&code, &["tag", "v0.1.0"]);
    git(&code, &["tag", "game-v0.2.0"]);
    let map = |glob: &str| {
        format!(
            r#"{{"paths": {{"@D/code": "code"}}, "trackers": {{"code": {{"system": "none"}},
            "api": {{"repo": "code", "tagGlob": "v*", "targets": [{{"id": "api-prod", "channel": "prod", "pinned": {{"tag": true}}}}]}},
            "game": {{"repo": "code", "tagGlob": "{glob}", "lab": "game"}}}}}}"#
        )
    };
    lacks(&f.run(&map("game-v*")).0, "one tag, one project");
    let (out, ok) = f.run(&map("v0.1*"));
    assert!(!ok);
    has(
        &out,
        &format!(
            "tag v0.1.0 in {} is listed by api and game: one tag, one project",
            code.display()
        ),
    );
    lacks(&out, "tag game-v0.2.0");
}

/// A systems doc with one base, one game and one infra system.
const SYSTEMS: &str = "# Systems\n\n## Systems\n\n| System | Applies | Is |\n|---|---|---|\n\
    | tests | base | The tests |\n| hud | game | The HUD |\n| cluster | infra | The cluster |\n";

/// The doctor over the clean map with alpha, an app, declaring SYSTEMS_JSON, and the doc deployed.
fn systems_run(systems_json: &str) -> (String, bool) {
    let f = Fx::new();
    f.write(".local/src/docs/systems.md", SYSTEMS);
    let alpha = format!(
        r#"{{"repo": "mono-canon", "path": "apps/alpha", "type": "app", "systems": {systems_json}}}"#
    );
    f.run(&clean(&[("alpha", &alpha)], ""))
}

#[test]
fn a_systems_list_that_builds_passes() {
    let (out, ok) = systems_run(
        r#"{"tests": {"aliases": ["e2e"]}, "chat": {"is": "The chat", "aliases": ["dm"]}}"#,
    );
    assert!(ok, "{out}");
    has(&out, "PASS  all 4 systems lists build");
}

#[test]
fn a_systems_list_that_does_not_build_fails_naming_the_project_and_the_entry() {
    let cases = [
        (
            r#"{"chat": {"aliases": ["dm"]}}"#,
            r#"need an "is" line: chat"#,
        ),
        (
            r#"{"chat": {"is": "The chat", "aliases": ["tests"]}}"#,
            "an alias names two systems or is itself a system id: tests",
        ),
        (
            r#"{"hud": {"aliases": ["ui"]}}"#,
            "hud does not apply to a app project",
        ),
        (
            r#"{"Chat": {"is": "The chat"}}"#,
            "bad systems entries: Chat",
        ),
        (r#"["chat"]"#, "systems is not an object"),
    ];
    for (systems, want) in cases {
        let (out, ok) = systems_run(systems);
        assert!(!ok, "{systems} passed:\n{out}");
        has(
            &out,
            "FAIL  trackers.alpha: the systems list did not build: ",
        );
        has(&out, want);
        lacks(&out, "systems lists build");
        lacks(&out, "trackers.labonly: the systems list");
    }
}

#[test]
fn an_unread_systems_doc_is_a_skip_and_a_named_one_a_fail() {
    let f = Fx::new();
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(ok, "{out}");
    has(&out, "SKIP  no systems doc at");
    f.s.env("SYSTEMS_DOC", &f.at("gone.md").display().to_string());
    let (out, ok) = f.run(&clean(&[], ""));
    assert!(!ok);
    has(&out, "FAIL  no systems doc at");
}
