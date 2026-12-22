//! A brief over what the dispatch judge reads (`DISPATCH_DETAIL_CHARS`, 800 in the fixture conf) is
//! written with a warning that names the limit; one that fits is written with none (ar-11440).

use super::caller::as_writer;
use super::{err, ok, Home};
use std::fs;
use std::process::Output;

const KEY: &str = "DISPATCH_DETAIL_CHARS";
const CONF: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/fleet-dispatch.conf"
);

/// A brief of exactly `n` characters, more bytes than that: the judge's cut counts characters.
fn brief(n: usize) -> String {
    let head = "goal: the menu opens at once\ncheck: the menu test passes\nctx: ";
    let b = format!("{head}{}", "\u{e9}".repeat(n - head.chars().count()));
    assert_eq!(b.chars().count(), n);
    b
}

/// `notes ptask demo <args>` as the writer `env` describes, under the dispatch conf at `conf`.
fn ptask(h: &Home, conf: &str, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut c = h.bare_cmd(&[&["ptask", "demo"], args].concat());
    as_writer(&mut c, env);
    c.env_remove(KEY).env("DISPATCH_CONF", conf);
    c.output().unwrap()
}

fn agent(h: &Home, args: &[&str]) -> Output {
    ptask(h, CONF, &[], &[&["--owner", "agent"], args].concat())
}

fn warned(o: &Output, len: usize) {
    let want =
        format!("the brief is {len} characters and the dispatch judge reads the first 800 ({KEY})");
    assert!(err(o).contains(&want), "no '{want}' in: {}", err(o));
}

fn quiet(o: &Output) {
    assert!(!err(o).contains("the brief"), "warned: {}", err(o));
}

#[test]
fn add_warns_on_a_brief_of_801_characters_and_not_on_one_of_800() {
    let h = Home::new("limit-add");
    let o = agent(
        &h,
        &[
            "add",
            "fix(ui): the menu is slow #size/s",
            "--detail",
            &brief(801),
        ],
    );
    ok(&o);
    warned(&o, 801);
    assert_eq!(err(&o).matches(KEY).count(), 1, "said once: {}", err(&o));
    assert!(
        h.sheet().contains("the menu is slow"),
        "written: {}",
        h.sheet()
    );
    // NEGATIVE CONTROL: one that fits.
    let o = agent(
        &h,
        &[
            "add",
            "fix(db): vacuum locks the table #size/s",
            "--detail",
            &brief(800),
        ],
    );
    ok(&o);
    quiet(&o);
    assert!(h.sheet().contains("vacuum locks"), "written: {}", h.sheet());
}

#[test]
fn edit_warns_on_the_brief_it_leaves() {
    let h = Home::new("limit-edit");
    ok(&agent(
        &h,
        &[
            "add",
            "fix(ui): the menu is slow #size/s",
            "--detail",
            &brief(100),
        ],
    ));
    let o = agent(&h, &["edit", "the menu is slow", "--brief", &brief(801)]);
    ok(&o);
    warned(&o, 801);
    let o = agent(&h, &["edit", "the menu is slow", "--brief", &brief(800)]);
    ok(&o);
    quiet(&o);
    // A detail line added to a full brief counts with it: its newline and three characters.
    let o = agent(&h, &["edit", "the menu is slow", "--detail", "abc"]);
    ok(&o);
    warned(&o, 804);
}

#[test]
fn split_warns_on_each_row_it_writes() {
    let h = Home::new("limit-split");
    ok(&agent(
        &h,
        &[
            "add",
            "fix(ui): the menu is slow #size/s",
            "--detail",
            &brief(100),
        ],
    ));
    let row = |title: &str, n: usize| format!("{title} #size/s\n{}", brief(n));
    let (long, fits) = (
        row("fix(ui): the icons load late", 801),
        row("fix(ui): the font is fetched twice", 800),
    );
    let o = agent(&h, &["split", "dm-1", "--as", &long, "--as", &fits]);
    ok(&o);
    warned(&o, 801);
    assert_eq!(
        err(&o).matches(KEY).count(),
        1,
        "the long row alone: {}",
        err(&o)
    );
    assert!(err(&o).contains("the icons load late"), "{}", err(&o));
}

/// A session's row waits in the outbox, and its writer is gone when triage files it.
#[test]
fn a_row_bound_for_the_outbox_is_warned_about_as_it_is_written() {
    let h = Home::new("limit-outbox");
    let add = |title: &str, n: usize| {
        let b = brief(n);
        let args = ["--owner", "agent", "add", title, "--detail", &b];
        ptask(&h, CONF, &[("AGENT_QUEUE_ITEM", "ar-9")], &args)
    };
    let o = add("fix(ui): the menu is slow #size/s", 801);
    assert_eq!(o.status.code(), Some(4), "{}", err(&o));
    warned(&o, 801);
    let o = add("fix(db): vacuum locks the table #size/s", 800);
    assert_eq!(o.status.code(), Some(4), "{}", err(&o));
    quiet(&o);
}

/// The door holds a row too large for the board in the Inbox, and `file` writes it once it is
/// shaped (`agentctl-inbox-plan` gives its planned briefs that way): each says it to its writer.
#[test]
fn a_row_held_in_the_inbox_is_warned_about_and_so_is_its_filing() {
    let h = Home::new("limit-inbox");
    let long = brief(801);
    let o = agent(
        &h,
        &[
            "add",
            "fix(ui): the menu is slow #size/l",
            "--detail",
            &long,
        ],
    );
    assert_eq!(o.status.code(), Some(4), "{}", err(&o));
    assert!(err(&o).contains("not ready for the agent board"));
    warned(&o, 801);
    // The line's own detail stays under the row, so the filing's brief is the longer one.
    let row = "fix(ui): the menu is slow #size/s";
    let o = agent(&h, &["file", "the menu is slow", "--as", row]);
    ok(&o);
    assert!(err(&o).contains(KEY), "{}", err(&o));
    // NEGATIVE CONTROL: a filing whose brief fits.
    let fits = ["add", "fix(db): vacuum locks the table #size/l"];
    let o = agent(&h, &[&fits[..], &["--detail", &brief(100)]].concat());
    assert_eq!(o.status.code(), Some(4), "{}", err(&o));
    quiet(&o);
    let row = "fix(db): vacuum locks the table #size/s";
    let o = agent(&h, &["file", "vacuum locks", "--as", row]);
    ok(&o);
    quiet(&o);
}

/// A line filed onto an open row adds its details to that row's brief, which is the one judged.
#[test]
fn a_filing_that_joins_a_row_is_warned_about_when_the_joined_brief_is_over() {
    let h = Home::new("limit-join");
    let row = "fix(ui): the menu is slow #size/s";
    ok(&agent(&h, &["add", row, "--detail", &brief(700)]));
    let join = |line: &str, ctx: &str| {
        let o = agent(&h, &["add", line, "--detail", ctx]);
        assert_eq!(o.status.code(), Some(4), "{}", err(&o));
        quiet(&o);
        let words = line.split(" #").next().unwrap();
        agent(&h, &["file", words, "--dup", "dm-1"])
    };
    // NEGATIVE CONTROL: the joined brief still fits.
    let o = join("fix(db): vacuum locks the table #size/l", "src: a");
    ok(&o);
    quiet(&o);
    let src = format!("src: {}", "b".repeat(200));
    let o = join("fix(net): the proxy drops idle sockets #size/l", &src);
    ok(&o);
    assert!(err(&o).contains(KEY), "{}", err(&o));
    assert!(err(&o).contains("the menu is slow"), "{}", err(&o));
}

/// The human's row is never judged, and neither is a queue item's own story row.
#[test]
fn a_row_the_judge_never_reads_is_not_warned_about() {
    let h = Home::new("limit-unjudged");
    let long = brief(900);
    let o = ptask(
        &h,
        CONF,
        &[],
        &[
            "add",
            "fix(ui): the menu is slow #size/s",
            "--detail",
            &long,
        ],
    );
    ok(&o);
    quiet(&o);
    let story = [
        "add",
        "fix(db): vacuum locks the table #size/s",
        "--detail",
        &long,
        "--detail",
        "item: ar-9",
    ];
    let o = agent(&h, &story);
    ok(&o);
    quiet(&o);
}

#[test]
fn the_limit_is_the_live_setting_over_the_conf_and_an_unreadable_one_is_said() {
    let h = Home::new("limit-source");
    let add = |conf: &str, title: &str| {
        ptask(
            &h,
            conf,
            &[],
            &["--owner", "agent", "add", title, "--detail", &brief(801)],
        )
    };
    // No conf (a phone, a worker): no limit to read.
    let o = add(
        h.0.join("none.conf").to_str().unwrap(),
        "fix(ui): the menu is slow #size/s",
    );
    ok(&o);
    quiet(&o);
    // A conf that lost the key: the row is written, and the missed check is named.
    let bare = h.0.join("bare.conf");
    fs::write(&bare, "DISPATCH_JUDGE_MAX=40\n").unwrap();
    let o = add(
        bare.to_str().unwrap(),
        "fix(db): vacuum locks the table #size/s",
    );
    ok(&o);
    assert!(
        err(&o).contains("the brief's length was not checked"),
        "{}",
        err(&o)
    );
    assert!(
        err(&o).contains(&format!("does not set {KEY}")),
        "{}",
        err(&o)
    );
    // A live setting beats the conf's 800.
    let store = h.0.join(".agent/settings");
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("overrides"),
        "dispatch.DETAIL_CHARS|900|1||hand\n",
    )
    .unwrap();
    let o = add(CONF, "fix(net): the proxy drops idle sockets #size/s");
    ok(&o);
    quiet(&o);
}
