//! What the pass held, by cause, on the up-next node and the dispatch panel (ar-10156).

use super::*;

/// ar-10156, from 2026-12-17's facts: razer-laptop's pass held 9 items on project-off and 3 on its
/// memory, then ctl-hel1's passes were stopped at 1800 s. Up next names those causes as its
/// sublines and the dispatch panel lists them; no line says a limit holds them or room is left.
#[test]
fn up_next_and_the_panel_name_what_the_pass_held_by_cause() {
    let p = crate::pass_health::last(&crate::pass_health::tests::held_on_razer()).unwrap();
    let now = p.epoch.unwrap() + 60;
    let feed = [
        "runner_fleet_dispatch.blocked=1",
        "summary_dispatch.passes_cut=4",
        "summary_dispatch.could_start=11",
        "summary_dispatch.runnable=12",
    ];
    let mut q = queue();
    q.verdict = Some(crate::queue_verdict::tests::judge(&feed).with_pass(Ok(Some(p.at(now))), now));
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    let up = subs(node_at(&r, "queued"));
    assert!(
        up.ends_with(&["project-off 9", "memory on razer-laptop 3"]),
        "{up:?}"
    );
    let facts = lines(&link_at(&r, "dispatch").facts);
    assert!(
        facts
            .iter()
            .any(|f| f == "Held at gates now: project-off 9, memory on razer-laptop 3"),
        "{facts:?}"
    );
    let drawn = serde_json::to_string(&r).unwrap();
    for never in ["a limit holds them", "more fit the room", "could start"] {
        assert!(!drawn.contains(never), "{never}: {drawn}");
    }
    // NEGATIVE CONTROL: passes that never carried a count draw no held line.
    let mut bare = queue();
    let p = crate::pass_health::last(crate::pass_health::tests::STOPPED_ON_HEL1).unwrap();
    bare.verdict =
        Some(crate::queue_verdict::tests::judge(&feed).with_pass(Ok(Some(p.at(now))), now));
    let r = build(Some(&bare), Some(pipe(0.5)), &stages());
    assert!(!subs(node_at(&r, "queued")).contains(&"project-off 9"));
    assert!(!lines(&link_at(&r, "dispatch").facts)
        .iter()
        .any(|f| f.starts_with("Held at gates now")));
}
