use super::*;

#[test]
fn expand_tilde() {
    std::env::set_var("HOME", "/home/test");
    assert_eq!(expand_home("~/.notes"), PathBuf::from("/home/test/.notes"));
    assert_eq!(expand_home("/abs/path"), PathBuf::from("/abs/path"));
    assert_eq!(expand_home("~"), PathBuf::from("/home/test"));
}

#[test]
fn a_unit_test_reads_no_machine_config() {
    // ar-4202: the live config's orgs leaked into fixtures that share a live project's name
    let set = std::env::var("NOTES_CONFIG").is_ok_and(|c| !c.is_empty());
    assert_eq!(config_paths().len(), usize::from(set));
}

/// `profiles.toml` (written when `text` is given) in a fresh dir; the test removes the dir.
fn shared_scratch(tag: &str, text: Option<&str>) -> PathBuf {
    let d = std::env::temp_dir().join(format!("notes-shared-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(SHARED_PROFILES);
    if let Some(t) = text {
        std::fs::write(&p, t).unwrap();
    }
    p
}

// ar-6354: a worker reads the shared tables beside its own config, with the same flags.
#[test]
fn shared_profiles_join_the_machine_config() {
    let p = shared_scratch(
        "join",
        Some("[profile.gig]\nroot = \"~/.notes/gig\"\nautomation = false\ndaily = \"log\"\n"),
    );
    let mut raw = builtin_default();
    let src = merge_shared(&mut raw, "cfg".into(), &p).unwrap();
    assert_eq!(src, format!("cfg + {}", p.display()));
    assert!(raw.profile.contains_key("personal"));
    assert!(!raw.profile["gig"].automation);
    assert_eq!(raw.profile["gig"].daily, "log");
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}

// Beside a $NOTES_CONFIG file, else the one place notes-bootstrap links; a unit test reads none.
#[test]
fn shared_profiles_sit_beside_an_env_config_and_nowhere_else_in_a_test() {
    assert_eq!(
        shared_profiles_path(Some(Path::new("/s/c/config.toml"))),
        Some(PathBuf::from("/s/c/profiles.toml"))
    );
    assert_eq!(shared_profiles_path(None), None);
}

#[test]
fn no_shared_file_changes_nothing_but_a_dangling_link_is_an_error() {
    let p = shared_scratch("none", None);
    let mut raw = builtin_default();
    assert_eq!(merge_shared(&mut raw, "cfg".into(), &p).unwrap(), "cfg");
    assert_eq!(raw.profile.len(), 1);
    std::os::unix::fs::symlink(p.with_file_name("gone.toml"), &p).unwrap();
    assert!(merge_shared(&mut raw, "cfg".into(), &p).is_err());
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}

/// Only no file is no config: a link to a missing one, or one byte that is not UTF-8 in the config
/// or the shared profiles, is an error, never the built-in default or no profiles.
#[test]
fn a_config_that_does_not_read_is_an_error_and_only_no_file_falls_through() {
    let p = shared_scratch("cfg-bad", None);
    let (none, cfg) = (
        p.with_file_name("none.toml"),
        p.with_file_name("config.toml"),
    );
    assert!(first_config(std::slice::from_ref(&none)).unwrap().is_none());
    std::fs::write(&cfg, "default_profile = \"personal\"\n").unwrap();
    let (at, _) = first_config(&[none.clone(), cfg.clone()]).unwrap().unwrap();
    assert_eq!(at, cfg, "no file goes on to the next path");
    std::fs::write(&cfg, b"# caf\xe9\n").unwrap();
    assert!(first_config(&[none.clone(), cfg.clone()]).is_err());
    let link = p.with_file_name("link.toml");
    std::os::unix::fs::symlink(&none, &link).unwrap();
    assert!(first_config(&[link, cfg]).is_err(), "a dangling link");
    std::fs::write(&p, b"# caf\xe9\n").unwrap();
    assert!(merge_shared(&mut builtin_default(), "cfg".into(), &p).is_err());
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}

#[test]
fn a_profile_in_both_files_or_a_non_profile_key_is_an_error() {
    let p = shared_scratch("dup", Some("[profile.personal]\nroot = \"/x\"\n"));
    let err = merge_shared(&mut builtin_default(), "cfg".into(), &p).unwrap_err();
    assert!(
        err.to_string()
            .contains("'personal' is defined in both cfg and"),
        "{err}"
    );
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    let p = shared_scratch("key", Some("default_profile = \"gig\"\n"));
    assert!(merge_shared(&mut builtin_default(), "cfg".into(), &p).is_err());
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}

#[test]
fn profile_pick_override_wins() {
    let raw = builtin_default();
    let (name, _) = pick_profile(&raw, Some("work"));
    assert_eq!(name, "work");
}

#[test]
fn profile_pick_hostname_map() {
    let mut raw = builtin_default();
    raw.hostname_map
        .insert("corp-laptop".into(), "AcmeCorp".into());
    std::env::remove_var("NOTES_PROFILE");
    std::env::set_var("NOTES_HOSTNAME", "corp-laptop");
    let (name, src) = pick_profile(&raw, None);
    assert_eq!(name, "AcmeCorp");
    assert!(src.contains("hostname_map"));
    std::env::remove_var("NOTES_HOSTNAME");
}

#[test]
fn system_hostname_reads_the_kernel_with_no_binary_or_env() {
    // ar-7608: a host with no `hostname` binary and no $HOSTNAME still names itself.
    let h = system_hostname();
    assert!(!h.is_empty());
    assert!(!h.contains('.'));
    #[cfg(target_os = "linux")]
    assert_eq!(
        h,
        short_hostname(&std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap())
    );
    assert_eq!(short_hostname("razer-laptop.lan\n"), "razer-laptop");
    assert_eq!(short_hostname("hp-victus"), "hp-victus");
}

// The personal fleet lists no work profile; the work machine lists its own and no other
// job's; no registry hides nothing. The rule itself: project-map's visibility fixture.
#[test]
fn a_work_profile_is_listed_only_on_its_own_machine() {
    let reg = project_map::Registry::parse(
        r#"{"clients":{"acme":{"profile":"acmework"},"globex":{"profile":"globex"}}}"#,
    );
    let names: Vec<String> = ["acmework", "bnb", "globex", "personal"]
        .map(String::from)
        .to_vec();
    let on = |machine: &str, r| listed_in(names.iter(), machine, r);
    assert_eq!(on("personal", reg.as_ref()), ["bnb", "personal"]);
    assert_eq!(
        on("acmework", reg.as_ref()),
        ["acmework", "bnb", "personal"]
    );
    assert_eq!(on("personal", None), names);
}

// A profile nested under another's root (a work profile under personal's ~/.notes) is the case
// that matters: its files are unmanaged, its parent's are not.
#[test]
fn automation_off_leaves_that_profile_out_and_no_other() {
    let raw: RawConfig = toml::from_str(
        "default_profile = \"personal\"\n\
             [profile.personal]\nroot = \"/n\"\n\
             [profile.gig]\nroot = \"/n/jobs/gig\"\nautomation = false\n",
    )
    .unwrap();
    assert!(raw.profile["personal"].automation, "on unless switched off");
    assert!(!managed_in(
        &raw,
        Path::new("/n/jobs/gig/projects/current/a/README.md")
    ));
    assert!(managed_in(
        &raw,
        Path::new("/n/lab/projects/current/a/README.md")
    ));
    assert!(
        managed_in(&raw, Path::new("/n/jobs/gigs/README.md")),
        "a prefix is no parent"
    );
}

#[test]
fn idle_days_default_to_28_and_the_projects_table_sets_them() {
    assert_eq!(ProjectsShape::default().idle_days, 28);
    let raw: RawConfig = toml::from_str("[projects]\nidle_days = 14\n").unwrap();
    assert_eq!(raw.projects.idle_days, 14);
}

#[test]
fn release_cadence_is_weekly_until_prod_and_a_partial_table_keeps_the_rest() {
    let d = ReleaseShape::default();
    assert_eq!((d.cadence("alpha"), d.cadence("prod")), (7, 14));
    assert_eq!(d.cadence(""), 7, "no stage reads as draft");
    let raw: RawConfig = toml::from_str("[release]\ncadence_days = { prod = 21 }\n").unwrap();
    assert_eq!(raw.release.cadence("prod"), 21);
    assert_eq!(
        raw.release.cadence("beta"),
        7,
        "an unlisted stage keeps its default"
    );
    let raw: RawConfig =
        toml::from_str("[release]\ncadence_days = { alpha = 0, beta = -3 }\n").unwrap();
    assert_eq!(
        (raw.release.cadence("alpha"), raw.release.cadence("beta")),
        (7, 7),
        "a cadence under a day is ignored, or every pass would cut"
    );
}

#[test]
fn a_project_window_beats_the_stage_cadence_until_its_day() {
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    let raw: RawConfig = toml::from_str(
        "[release.windows.dodginballs]\ndays = 1\nuntil = \"2026-11-26\"\n\
             [release.windows.shape-city]\ndays = 2\n\
             [release.windows.bad]\ndays = 0\n\
             [release.windows.typo]\ndays = 1\nuntil = \"11/26/2026\"\n",
    )
    .unwrap();
    let r = raw.release;
    assert_eq!(r.cadence_for("Dodginballs", "alpha", day("2026-11-26")), 1);
    assert_eq!(
        r.cadence_for("dodginballs", "alpha", day("2026-11-27")),
        7,
        "past its until the stage cadence is back"
    );
    assert_eq!(r.cadence_for("shape-city", "prod", day("2030-01-01")), 2);
    assert_eq!(
        r.cadence_for("bad", "prod", day("2026-11-19")),
        14,
        "a window under a day is ignored"
    );
    assert_eq!(
        r.cadence_for("typo", "beta", day("2026-11-19")),
        7,
        "an unreadable until is an expired one"
    );
    assert_eq!(r.cadence_for("other", "beta", day("2026-11-19")), 7);
}

#[test]
fn wikilink_strips_root_and_ext() {
    let root = Path::new("/home/test/.notes");
    let file = Path::new("/home/test/.notes/journal/backlog.md");
    assert_eq!(wikilink(root, file), "journal/backlog");
}

/// An org declares its root and nothing else. This is the whole point of the defaults:
/// every non-personal org was byte-identical on every one of these keys, each restating a
/// convention that had nowhere to live, and personal's divergence read as structure rather
/// than as the legacy override it is.
#[test]
fn an_org_is_one_line() {
    let raw: RawProfile = toml::from_str(r#"root = "~/notes/orgs/newco""#).unwrap();
    assert_eq!(raw.daily, "daily");
    assert_eq!(raw.refs, "refs");
    assert_eq!(raw.backlog, None);
    assert_eq!(raw.summaries, "summaries");
    assert_eq!(raw.archive, "daily_archive");
    assert_eq!(raw.zettel, "permanent");
    assert_eq!(raw.index, "index");
    assert_eq!(raw.captures, "captures");
    assert_eq!(raw.projects.as_deref(), Some("projects/current"));
}

/// The defaults must not become a straitjacket: personal overrides all ten, and that
/// override block is what "personal is still special" now means — visible and countable
/// instead of baked into the code.
#[test]
fn an_explicit_key_still_beats_the_default() {
    let raw: RawProfile = toml::from_str(
        r#"
            root = "~/.notes"
            daily = "journal/daily"
            projects = "lab/projects/current"
        "#,
    )
    .unwrap();
    assert_eq!(raw.daily, "journal/daily");
    assert_eq!(raw.projects.as_deref(), Some("lab/projects/current"));
    // untouched keys still fall through to the convention
    assert_eq!(raw.zettel, "permanent");
}

/// `[project_type.*]` is optional: a config without it parses to no overlays, and an
/// empty table (`[project_type.infra]`) is a type with no extras.
#[test]
fn project_type_tables_are_optional() {
    let old: RawConfig = toml::from_str("default_profile = \"personal\"\n").unwrap();
    assert!(old.project_type.is_empty());
    let new: RawConfig = toml::from_str(
        r#"
            [project_type.game]
            files = ["levels.md"]
            requires = ["repo"]
            [project_type.infra]
        "#,
    )
    .unwrap();
    assert_eq!(new.project_type["game"].files, vec!["levels.md"]);
    assert_eq!(new.project_type["game"].requires, vec!["repo"]);
    assert!(new.project_type["infra"].files.is_empty());
}

/// The shipped defaults parse, and a game carries its pitch.
#[test]
fn the_default_project_types_parse() {
    let types = default_project_types();
    assert_eq!(types["game"].files, vec!["docs/idea.md"]);
    assert_eq!(types["app"].requires, vec!["repo"]);
    assert!(types["infra"].files.is_empty());
}
