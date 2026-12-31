use super::*;
use fleet_base::test_util::{write, Scratch};
use std::path::PathBuf;

fn plan(root: &Path, name: &str) -> PathBuf {
    let p = root.join("_live").join(name);
    write(&p, "# a plan\n");
    p
}

fn target(root: &Path, project: &str, name: &str) -> Option<PathBuf> {
    fs::read_link(root.join(project).join(name)).ok()
}

#[test]
fn a_plan_lands_as_a_relative_link_into_live_and_a_second_run_leaves_it() {
    let s = Scratch::new("plans-link");
    let p = plan(&s.0, "a.md");
    link(&s.0, &p, "demo");
    assert_eq!(
        target(&s.0, "demo", "a.md"),
        Some(PathBuf::from("../_live/a.md"))
    );
    assert!(s.0.join("demo/a.md").is_file(), "the link resolves");
    link(&s.0, &p, "demo");
    assert_eq!(
        target(&s.0, "demo", "a.md"),
        Some(PathBuf::from("../_live/a.md"))
    );
}

#[test]
fn a_stale_copy_becomes_the_link() {
    let s = Scratch::new("plans-copy");
    let p = plan(&s.0, "a.md");
    write(&s.0.join("demo/a.md"), "an old copy\n");
    link(&s.0, &p, "demo");
    assert_eq!(
        target(&s.0, "demo", "a.md"),
        Some(PathBuf::from("../_live/a.md"))
    );
}

#[test]
fn a_plan_another_project_holds_keeps_that_home() {
    let s = Scratch::new("plans-held");
    let p = plan(&s.0, "a.md");
    write(&s.0.join("other/a.md"), "# a plan\n");
    link(&s.0, &p, "demo");
    assert_eq!(target(&s.0, "demo", "a.md"), None);
}

#[test]
fn only_the_plans_the_transcript_names_are_claimed() {
    let s = Scratch::new("plans-named");
    let t = s.0.join("t.jsonl");
    write(
        &t,
        concat!(
            r#"{"file_path":"/home/u/.claude/plans/a.md"}"#,
            "\n",
            r#"{"text":"see /home/u/.claude-bnb/plans/b.md and /x/plans/c.md"}"#,
            "\n",
            r#"{"text":"no plan here"}"#,
            "\n"
        ),
    );
    assert_eq!(named_in(&Ere::new(PLAN_PATH_RE), &t), ["a.md", "b.md"]);
}
