//! The private forge unreachable, or its fetch hanging: the gate reads the cached origin/main and says so, or refuses with none cached.

use super::*;

/// The private checkout's origin cannot be reached, as the private forge's 403 from 2026-12-12 to 12-14 (ar-9726).
fn forge_down(f: &Fx) {
    g(
        &f.private,
        &["remote", "set-url", "origin", &f.at("unreachable.git")],
    );
}

#[test]
fn the_private_forge_unreachable_the_gate_reads_the_cached_origin_main_not_the_local_main_and_the_head_lands(
) {
    let mut f = Fx::new("ov-down-cached");
    f.private_main("a\nb\n");
    let cached = g(&f.private, &["rev-parse", "origin/main"]);
    g(&f.private, &["reset", "-q", "--hard", "HEAD~1"]);
    forge_down(&f);
    let said = f.passed();
    assert!(said.contains("fetching private main failed ("), "{said}");
    let reads = format!(
        "so the gate reads the cached origin/main {}, committed 20",
        short(&cached)
    );
    assert!(said.contains(&reads), "{said}");
    let pass = format!(
        "the queue doc suites pass with #42 against private main {}",
        short(&cached)
    );
    assert!(said.contains(&pass), "{said}");
}

#[test]
fn the_private_forge_unreachable_a_head_red_against_the_cached_main_is_still_refused() {
    let mut f = Fx::new("ov-down-red");
    forge_down(&f);
    let (got, said) = f.land();
    let Err(Stop::Die(why)) = got else {
        panic!("not a refusal: {got:?}")
    };
    assert!(why.contains(RED), "{why}");
    assert!(
        said.join("\n")
            .contains("so the gate reads the cached origin/main"),
        "{said:?}"
    );
}

#[test]
fn the_private_forge_unreachable_and_no_cached_origin_main_refuses_nothing_touched() {
    let mut f = Fx::new("ov-down-no-cache");
    forge_down(&f);
    g(
        &f.private,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let why = f.refused();
    assert!(
        why.contains("has no cached origin/main, nothing touched"),
        "{why}"
    );
    assert!(f.clones_gone());
}

#[test]
fn a_private_fetch_that_hangs_is_cut_at_the_fetch_guard_and_falls_back_to_the_cached_main() {
    let mut f = Fx::new("ov-fetch-hangs");
    f.private_main("a\nb\n");
    g(
        &f.private,
        &[
            "config",
            "remote.origin.uploadpack",
            "sleep 5; git-upload-pack",
        ],
    );
    f.tweak = |conf| conf.fetch_timeout = "1".into();
    let said = f.passed();
    assert!(
        said.contains("fetching private main failed (timed out after 1s)"),
        "{said}"
    );
}
