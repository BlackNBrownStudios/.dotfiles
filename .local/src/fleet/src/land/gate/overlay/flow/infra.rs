//! The callers home-config holds of a file the landing deletes: each refuses until home-config stops calling it.

use super::*;

/// home-config's role file that named the helper #8108 deleted, and the line that did.
const ROLE: &str = "ansible/roles/fleet-worker/tasks/forgejo-login.yml";
const HELPER: &str = "    value: \"!'{{ ansible_env.HOME }}/.dotfiles/.local/bin/tool'\"\n";

#[test]
fn a_head_that_deletes_a_command_home_config_still_runs_is_refused_until_its_branch_stops() {
    // ar-13224: #8108 deleted git-credential-forgejo while a role wrote its path into every Forgejo clone's git config.
    let mut f = Fx::new("ov-infra");
    f.private_main("a\nb\n");
    f.head_deletes(".local/bin/tool", TOOL);
    f.home_config_has(ROLE, HELPER);
    f.home_config_has("scripts/sweep", "#!/bin/sh\ntool --all\n");
    // A doc, a test and a comment name it and run nothing.
    f.home_config_has("docs/runbooks/x.md", "run `.local/bin/tool`\n");
    f.home_config_has("ansible/roles/x/tests/sweep", "#!/bin/sh\ntool\n");
    f.home_config_has("apps/x.yaml", "# was .local/bin/tool\na: 1\n");
    let why = f.refused();
    for caller in [ROLE, "scripts/sweep"] {
        assert!(
            why.contains(&format!("home-config {caller} runs .local/bin/tool")),
            "{why}"
        );
    }
    for quiet in ["docs/runbooks", "x/tests/sweep", "apps/x.yaml"] {
        assert!(!why.contains(quiet), "{why}");
    }
    // The home-config half lands, and the same head passes.
    f.home_config_has(ROLE, "    value: \"!fleet-forge credential\"\n");
    f.home_config_has("scripts/sweep", "#!/bin/sh\ntrue\n");
    let said = f.passed();
    assert!(
        said.contains("calls none of the 1 file(s) #42 deletes"),
        "{said}"
    );
}

#[test]
fn a_head_that_deletes_a_file_home_config_runs_from_the_checkout_is_refused_naming_the_task() {
    // ar-13441: the fleet-worker role runs tests/bootstrap.sh, which is in no command dir, so its deletion passed.
    let mut f = Fx::new("ov-infra-checkout");
    f.private_main("a\nb\n");
    f.head_deletes("tests/bootstrap.sh", TOOL);
    let task = "ansible/roles/fleet-worker/tasks/main.yml";
    f.home_config_has(
        task,
        "  command: \"{{ ansible_env.HOME }}/.dotfiles/tests/bootstrap.sh\"\n",
    );
    // A stowed file is named by its $HOME path too.
    f.head_deletes(".config/systemd/user/asr.service", "[Unit]\n");
    let unit = "ansible/roles/asr-servers/tasks/main.yml";
    f.home_config_has(
        unit,
        "  path: \"{{ ansible_env.HOME }}/.config/systemd/user/asr.service\"\n",
    );
    // Its own tests/bootstrap.sh is another file.
    f.home_config_has("scripts/ci", "#!/bin/sh\ntests/bootstrap.sh\n");
    let why = f.refused();
    assert!(
        why.contains(&format!("home-config {task} runs tests/bootstrap.sh")),
        "{why}"
    );
    assert!(
        why.contains(&format!(
            "home-config {unit} runs .config/systemd/user/asr.service"
        )),
        "{why}"
    );
    assert!(!why.contains("scripts/ci"), "{why}");
    f.home_config_has(unit, "  path: /etc/asr.service\n");
    f.home_config_has(task, "  command: \"true\"\n");
    f.passed();
}

#[test]
fn a_command_moved_to_the_private_repo_is_refused_while_home_config_runs_it_from_the_checkout() {
    let mut f = Fx::new("ov-infra-moved");
    f.private_main("a\nb\n");
    f.private_main_has(".local/bin/tool", TOOL);
    f.head_deletes(".local/bin/tool", TOOL);
    f.home_config_has(ROLE, HELPER);
    // $HOME still has it, from the private repo.
    f.home_config_has("scripts/sweep", "#!/bin/sh\ntool --all\n");
    let why = f.refused();
    assert!(
        why.contains(&format!("home-config {ROLE} runs .local/bin/tool")),
        "{why}"
    );
    assert!(!why.contains("scripts/sweep"), "{why}");
}

#[test]
fn a_deletion_with_no_home_config_checkout_to_read_is_refused() {
    let mut f = Fx::new("ov-infra-none");
    f.private_main("a\nb\n");
    f.head_deletes(".local/bin/tool", TOOL);
    f.tweak = |conf| conf.home_config = Box::new(|| None);
    let why = f.refused();
    assert!(why.contains("names no home-config checkout here"), "{why}");
}

#[test]
fn an_unreachable_home_config_forge_reads_the_branch_as_last_fetched_and_says_so() {
    let mut f = Fx::new("ov-infra-cached");
    f.private_main("a\nb\n");
    f.head_deletes(".local/bin/tool", TOOL);
    f.home_config_has(ROLE, HELPER);
    g(f.at("hc"), &["fetch", "-q", "origin"]);
    std::fs::remove_dir_all(f.at("hc.git")).unwrap();
    let (got, said) = f.land();
    assert!(
        matches!(&got, Err(Stop::Die(why)) if why.contains(ROLE)),
        "{got:?}"
    );
    assert!(
        said.iter().any(|l| l.contains("reads it as last fetched")),
        "{said:?}"
    );
}

#[test]
fn a_head_that_deletes_no_file_never_reads_home_config() {
    let mut f = Fx::new("ov-infra-unread");
    f.private_main("a\nb\n");
    f.tweak = |conf| {
        conf.home_config =
            Box::new(|| -> Option<(String, String)> { panic!("home-config was read") });
    };
    f.passed();
}
