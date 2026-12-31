use super::*;
use crate::fit::plain;
use hub_core::home::Level;
use hub_core::queue::Stats;
use hub_core::queue_verdict::{Line as VerdictLine, Verdict};

pub fn fixture() -> Queue {
    let jsonl = concat!(
        r#"{"slug":"pick-sides","project":"game","mode":"plan","weight":"heavy","priority":"high","queued":"2026-11-03T10:00:00Z","started":"2026-11-03T10:05:00Z","session":"lab:game-agent-2","state":"queued","tags":"ask:a1","hold":"ask:a1 (pending)","task":"Pick a side\nmore"}"#,
        "\n",
        r#"{"slug":"fix-menu","project":"game","mode":"oneshot","priority":"high","queued":"2026-11-03T10:10:00Z","started":"2026-11-03T10:20:00Z","session":"lab:game-agent-3","state":"running","task":"Fix the menu"}"#,
        "\n",
        // agent-queue's own order: priority, then queued.
        r#"{"slug":"next-up","project":"dotfiles","mode":"oneshot","priority":"urgent","queued":"2026-11-03T11:30:00Z","state":"queued","task":"Next"}"#,
        "\n",
        r#"{"slug":"night-sweep","project":"dotfiles","mode":"oneshot","priority":"low","tags":"night","queued":"2026-11-03T11:00:00Z","state":"queued","hold":"night (01:00-06:00)","task":"Sweep"}"#,
        "\n",
        r#"{"slug":"landed","project":"dotfiles","mode":"oneshot","priority":"high","state":"done","status":"ok","pr":"812","finished":"2026-11-03T12:00:00Z","task":"Landed"}"#,
        "\n",
    );
    Queue {
        items: hub_core::queue::parse(jsonl),
        sessions: None,
        prs: None,
        stats: Some(Stats {
            since: "2026-10-27".into(),
            done: [("ok".to_string(), 3), ("cancelled".to_string(), 1)].into(),
            wait_minutes_median: Some(12),
            to_pr_minutes_median: Some(95),
            ..Default::default()
        }),
        verdict: Some(Verdict {
            exceptions: vec![VerdictLine {
                level: Level::Warn,
                text: hub_core::display::Shown::note(
                    "Dispatch paused 2h00m: load 31 is over its cap of 24",
                ),
                act: hub_core::display::Shown::next("See the fleet-pace skill"),
                run: "",
                to: String::new(),
                node: "dispatch",
            }],
            ..Default::default()
        }),
        errors: vec![],
    }
}

/// Three hours after the fixture's first item was queued: its running rows have run 2h55 and 2h40.
fn now() -> i64 {
    chrono::DateTime::parse_from_rfc3339("2026-11-03T13:00:00Z")
        .unwrap()
        .timestamp()
}

/// The public stage registry with no hold in force.
fn stages() -> hub_core::stage_switch::Stages {
    hub_core::stage_switch::Stages::of(Ok(agent_core::stages::fixture()), &Default::default())
}

/// The rail over `q` alone: no snapshot and no board feed read.
fn rail_of(q: &Queue) -> Rail {
    Rail::build(
        Some(q),
        None,
        hub_core::flow::Board::default(),
        &stages(),
        now(),
    )
}

fn text(q: &Queue, v: &QueueView, w: usize) -> String {
    text_with(q, v, None, w)
}

fn text_with(q: &Queue, v: &QueueView, c: Option<&Result<Candidates, String>>, w: usize) -> String {
    page(
        q,
        v,
        c,
        (&rail_of(q), false, None),
        Palette { no_color: true },
        now(),
        w,
        None,
    )
    .0
    .iter()
    .map(plain)
    .collect::<Vec<_>>()
    .join("\n")
}

/// Three ranked rows: an auto one with a verdict, a held auto one, a human-owned manual one. The
/// heading and the fold hold the two agent rows, never the human's.
pub fn cands() -> Candidates {
    hub_core::queue::parse_candidates(concat!(
        r##"{"profile":"bnb","project":"shape-city","owner":"agent","key":"bar-17","text":"- [ ] fix the jump arc #high <!-- id:bar-17 -->","why":"due today, #high, beta","auto":true,"verdict":"dispatch","held":false}"##,
        "\n",
        r##"{"profile":"bnb","project":"unity-core-playground","owner":"agent","key":"ucp-408","text":"- [ ] fix(cutscene): smooth the blend #requested <!-- id:ucp-408 -->","why":"requested, #high, beta, 5d old","auto":true,"verdict":"unjudged","held":true,"area":"unity"}"##,
        "\n",
        r##"{"profile":"personal","project":"trader","owner":"human","key":"tr-41","text":"- [ ] backtest report <!-- id:tr-41 -->","why":"#high, alpha, 9d old","auto":false,"verdict":"unjudged","held":false}"##,
        "\n",
    ))
}

fn key(c: char) -> KeyEvent {
    KeyEvent::from(KeyCode::Char(c))
}

/// One key on the view, with no candidates unless given.
fn press(v: &mut QueueView, q: &Queue, c: &[Candidate], ch: char) -> Ask {
    v.key(key(ch), Some(q), c, 10, now())
}

/// The view on the `all` chip: the default `active` hides done rows.
fn all() -> QueueView {
    let mut v = QueueView::default();
    v.table.view.state = "all".into();
    v
}

fn slugs(v: &QueueView, q: &Queue) -> Vec<String> {
    v.shown(q, now())
        .iter()
        .map(|r| r.item.slug.clone())
        .collect()
}

/// The first line of `s` that has `what` in it.
fn line<'a>(s: &'a str, what: &str) -> &'a str {
    s.lines()
        .find(|l| l.contains(what))
        .unwrap_or_else(|| panic!("{what} missing from\n{s}"))
}

/// A stuck row says so before its title, which a narrow terminal cuts.
#[test]
fn a_stuck_row_with_a_long_title_still_says_so() {
    let mut q = fixture();
    // Read, with no session for the running rows.
    q.sessions = Some(Default::default());
    let fix = q.items.iter_mut().find(|i| i.slug == "fix-menu").unwrap();
    fix.title = hub_core::display::Shown::title(&"Fix the menu ".repeat(20));
    for w in [80, 160] {
        let s = text(&q, &all(), w);
        assert!(s.contains("no session: Fix"), "{w}: {s}");
    }
}

#[test]
fn the_table_opens_exceptions_first_with_its_states_columns() {
    let q = fixture();
    let s = text(&q, &all(), 200);
    let header = line(&s, "in state");
    let heads: Vec<&str> = header.split_whitespace().collect();
    let named = "# title project priority state waiting on";
    assert!(
        heads.join(" ").starts_with(named),
        "columns in order: {header}"
    );
    let wide = text(&q, &all(), 260);
    for c in [
        "from", "wait", "row", "kind", "size", "acct", "mode", "plan", "session",
    ] {
        let found = line(&wide, "in state").split_whitespace().any(|h| h == c);
        assert!(found, "a wide terminal has room for {c}: {wide}");
    }
    let order = ["Pick a side", "Fix the menu", "Next", "Sweep", "Landed"];
    let pos: Vec<usize> = order.iter().map(|t| s.find(t).unwrap()).collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{s}");
    // A row an ask holds: waiting on the ask, in its state for 2h55 (since started), no PR.
    let waiting = line(&s, "Pick a side");
    assert!(
        waiting.contains("ask a1") && waiting.contains("2h55"),
        "{waiting}"
    );
    // Running: 2h40 in state and run.
    let running = line(&s, "Fix the menu");
    assert!(running.contains("2h40"), "{running}");
    // Held: its WAITING ON cell says why.
    assert!(line(&s, "Sweep").contains("night"), "{s}");
    assert!(line(&s, "Landed").contains("812"), "{s}");
    let s = text(&q, &all(), 200);
    assert!(
            s.contains(
                "active 4  needs you 1  running 1  on a PR 0  ready 1  held 2  stuck 0  done 1  cancelled 0  all 5    5 of 5"
            ),
            "{s}"
        );
    assert!(
        s.contains(
            "Dispatch paused 2h00m: load 31 is over its cap of 24. See the fleet-pace skill."
        ),
        "{s}"
    );
    let open = text(&q, &QueueView::default(), 160);
    assert!(
        !open.contains("Landed") && open.contains("Sweep"),
        "it opens on active work, done one chip away\n{open}"
    );
    let empty = text(&Queue::default(), &QueueView::default(), 120);
    assert!(empty.contains("Nothing in the queue."), "{empty}");
}

#[test]
fn ready_leads_with_its_start_order_and_holds_nothing_held() {
    let q = fixture();
    let mut ready = QueueView::default();
    ready.table.view.state = "ready".into();
    let s = text(&q, &ready, 200);
    assert_eq!(
        line(&s, "priority").split_whitespace().collect::<Vec<_>>(),
        [
            "#", "title", "project", "priority", "state", "waiting", "on", "from", "waited",
            "wait", "run", "pr", "row", "kind", "size", "acct", "mode", "plan", "session", "ci",
            "lands"
        ]
    );
    let next = line(&s, "Next");
    assert!(next.contains("urgent"), "{next}");
    assert!(
        next.trim_start().starts_with("1 "),
        "the first ready item starts first: {next}"
    );
    assert!(!s.contains("Sweep"), "{s}");
}

#[test]
fn each_median_sits_on_the_rail_state_it_measures_not_the_heading() {
    let q = fixture();
    let s = text(&q, &all(), 160);
    assert!(
        !s.contains("done since") && !s.contains("to PR median"),
        "{s}"
    );
    let rail = rail_of(&q);
    let facts = |k: &str| {
        rail.nodes
            .iter()
            .find(|n| n.key == k)
            .unwrap()
            .facts
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("|")
    };
    assert!(
        facts("running").contains("To PR median: 1h35m"),
        "{}",
        facts("running")
    );
    assert!(
        facts("queued").contains("Wait median: 12m"),
        "{}",
        facts("queued")
    );
}

#[test]
fn the_flow_verdict_lines_wear_their_level_under_the_step_they_name() {
    let p = Palette { no_color: false };
    let fg = |q: &Queue, head: &str| {
        let lines = page(
            q,
            &all(),
            None,
            (&rail_of(q), false, None),
            p,
            now(),
            160,
            None,
        )
        .0;
        let l = lines.iter().find(|l| plain(l).starts_with(head))?;
        // The label wears the head tone; the verdict words after it wear their level.
        let words = l.spans.iter().rfind(|s| !s.content.trim().is_empty())?;
        Some(l.style.patch(words.style).fg)
    };
    let mut q = fixture();
    assert_eq!(
        fg(&q, "dispatch: Dispatch "),
        Some(p.warn().fg),
        "a pause reads amber"
    );
    // NEGATIVE CONTROL: with no exception the verdict says nothing: no Flowing line, no step line.
    q.verdict = Some(Verdict::default());
    assert_eq!(fg(&q, "Flowing"), None);
    assert_eq!(fg(&q, "dispatch: "), None);
}

#[test]
fn at_80_columns_the_columns_drop_by_priority_and_the_title_stays() {
    let mut q = fixture();
    q.items.extend(hub_core::queue::parse(concat!(
            r#"{"slug":"wide","project":"unity-core-playground","type":"feat","size":"m","account":"claude-lazer","queued":"2026-11-03T12:00:00Z","state":"done","status":"ok","pr":"owner/repo#1234","finished":"2026-11-03T12:30:00Z","task":"Wide row"}"#,
            "\n",
        )));
    let heads = |w: usize| -> Vec<String> {
        let s = text(&q, &all(), w);
        line(&s, "title ")
            .split_whitespace()
            .map(String::from)
            .collect()
    };
    let wide = heads(200);
    assert!(wide.contains(&"ci".to_string()), "{wide:?}");
    // The extra columns give way first, then ci; title and state never do.
    let narrow = heads(80);
    assert!(
        narrow.starts_with(&["#".to_string(), "title".to_string()])
            && narrow.contains(&"state".to_string())
            && !narrow.contains(&"ci".to_string()),
        "{}",
        text(&q, &all(), 80)
    );
    let s = text(&q, &all(), 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    assert!(line(&s, "Pick a side").contains("game"), "{s}");
    assert!(line(&s, "Wide row").contains("unity-core"), "{s}");
    let s = text(&q, &all(), 40);
    assert!(s.contains("Pick a side"), "{s}");
    assert!(s.lines().all(|l| l.chars().count() <= 40), "{s}");
}

#[test]
fn f_cycles_the_state_chip_and_the_sort_keys_reorder() {
    let q = fixture();
    let mut v = QueueView::default();
    press(&mut v, &q, &[], 'j');
    press(&mut v, &q, &[], 'j');
    assert_eq!(v.table.sel, 2);
    let want: [(&str, &[&str]); 10] = [
        ("needs you", &["pick-sides"]),
        ("running", &["fix-menu"]),
        ("on a PR", &[]),
        ("ready", &["next-up"]),
        ("held", &["pick-sides", "night-sweep"]),
        ("stuck", &[]),
        ("done", &["landed"]),
        ("cancelled", &[]),
        (
            "all",
            &["pick-sides", "fix-menu", "next-up", "night-sweep", "landed"],
        ),
        ("", &["pick-sides", "fix-menu", "next-up", "night-sweep"]),
    ];
    for (chip, slugs_in) in want {
        assert_eq!(press(&mut v, &q, &[], 'f'), Ask::Done);
        assert_eq!(v.table.view.state, chip);
        assert_eq!(slugs(&v, &q), slugs_in, "{chip}");
        assert_eq!(v.table.sel, 0, "a changed view starts at the top");
    }
    // s sorts by the next column, S flips it: by `in` the longest-waiting row goes first.
    press(&mut v, &q, &[], 's');
    assert_eq!(v.table.view.sort, "order");
    press(&mut v, &q, &[], 'S');
    assert_eq!(
        slugs(&v, &q)[0],
        "next-up",
        "by order flipped the item that starts next comes first"
    );
    press(&mut v, &q, &[], 'x');
    assert!(v.table.is_default());
    v.table.view.state = "all".into();
    while v.table.view.sort != "in" {
        press(&mut v, &q, &[], 's');
        assert!(!v.table.view.sort.is_empty(), "s reaches the in column");
    }
    assert_eq!(
        slugs(&v, &q),
        ["pick-sides", "fix-menu", "night-sweep", "next-up", "landed"],
        "the longest in its state first, the done row (no time) last"
    );
    assert_eq!(press(&mut v, &q, &[], 'S'), Ask::Done);
    assert_eq!(
        slugs(&v, &q),
        ["next-up", "night-sweep", "fix-menu", "pick-sides", "landed"],
        "S flips it"
    );
}

#[test]
fn l_marks_each_record_an_opened_item_names_and_enter_opens_it() {
    use hub_core::links::{Kind, Link};
    let q = fixture();
    let mut v = QueueView::default();
    assert_eq!(v.selected(&q, now()).unwrap().slug, "pick-sides");
    assert_eq!(
        press(&mut v, &q, &[], 'l'),
        Ask::Pass,
        "a closed row has no links to mark"
    );
    v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now());
    assert!(v.detail);
    let s = text(&q, &v, 160);
    assert!(s.contains("opens (l marks, Enter opens)"), "{s}");
    assert!(s.contains("  session  lab:game-agent-2"), "{s}");
    press(&mut v, &q, &[], 'l');
    assert!(text(&q, &v, 160).contains("> session  lab:game-agent-2"));
    press(&mut v, &q, &[], 'l');
    assert_eq!(
        v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now()),
        Ask::Follow(Link::to(Kind::Project, "game"))
    );
    assert!(
        v.detail && v.link.is_none(),
        "the detail stays, the mark goes"
    );
    v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now());
    assert!(
        !v.detail,
        "Enter with nothing marked closes the detail as before"
    );
    v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now());
    press(&mut v, &q, &[], 'l');
    // A refresh that puts another item under the selection: its mark is not this item's.
    v.link.as_mut().unwrap().0 = "another-item".into();
    assert!(!text(&q, &v, 160).contains("> session"));
    v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now());
    assert!(!v.detail, "Enter follows no other item's mark");
}

#[test]
fn a_done_row_is_selectable_but_cancel_and_priority_refuse_it() {
    let q = fixture();
    let mut v = all();
    press(&mut v, &q, &[], 'G');
    assert_eq!(v.selected(&q, now()).unwrap().slug, "landed");
    for ch in ['c', '+', '-'] {
        assert_eq!(press(&mut v, &q, &[], ch), Ask::Done);
        assert!(
            matches!(&v.said, Some(Err(e)) if e == "landed is done"),
            "{ch}: {:?}",
            v.said
        );
        assert!(v.menu.is_none());
    }
    // NEGATIVE CONTROL: the same key on an active row acts.
    press(&mut v, &q, &[], 'k');
    press(&mut v, &q, &[], 'k');
    assert_eq!(v.selected(&q, now()).unwrap().slug, "next-up");
    assert!(matches!(press(&mut v, &q, &[], '-'), Ask::Bump(..)));
}

#[test]
fn slash_searches_with_a_project_token_and_enter_applies_it() {
    let q = fixture();
    let mut v = QueueView::default();
    press(&mut v, &q, &[], 'j');
    press(&mut v, &q, &[], '/');
    for ch in "project:dotfiles".chars() {
        assert_eq!(
            press(&mut v, &q, &[], ch),
            Ask::Done,
            "typed into the query"
        );
    }
    assert_eq!(slugs(&v, &q).len(), 4, "nothing applies before Enter");
    assert!(text(&q, &v, 160).contains("| /project:dotfiles_"));
    assert_eq!(
        v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now()),
        Ask::Done
    );
    assert_eq!(slugs(&v, &q), ["next-up", "night-sweep"]);
    assert_eq!(v.table.sel, 0);
    let s = text(&q, &v, 160);
    assert!(
        s.contains("2 of 5") && s.contains("| /project:dotfiles"),
        "{s}"
    );
    assert!(!s.contains("Pick a side"), "{s}");
    // A bare word searches the row's text, its slug among it: `night` finds night-sweep.
    v.table.view.q = "night".into();
    assert_eq!(slugs(&v, &q), ["night-sweep"]);
    // Esc clears the view; with it clear Esc is the app's.
    let esc = || KeyEvent::from(KeyCode::Esc);
    assert_eq!(v.key(esc(), Some(&q), &[], 10, now()), Ask::Done);
    assert!(v.table.is_default());
    assert_eq!(v.key(esc(), Some(&q), &[], 10, now()), Ask::Pass);
    v.table.view.q = "zzz".into();
    assert!(text(&q, &v, 160).contains("No item matches"));
}

#[test]
fn an_old_section_id_opens_the_table_on_its_chip_and_other_words_search() {
    let q = fixture();
    for (old, chip, n) in [
        ("waiting", "needs you", 1),
        ("running", "running", 1),
        ("queued", "ready", 1),
        ("done", "done", 1),
    ] {
        let mut v = QueueView::default();
        v.open(old);
        assert_eq!(v.table.view.state, chip, "{old}");
        assert!(v.table.view.q.is_empty());
        assert_eq!(slugs(&v, &q).len(), n, "{old}");
    }
    let mut v = QueueView::default();
    v.open("Running");
    assert_eq!(v.table.view.state, "running", "case does not matter");
    v.open("landed");
    assert_eq!(v.table.view.q, "landed");
    assert_eq!(
        slugs(&v, &q),
        ["landed"],
        "a slug finds its item, done ones too"
    );
    v.open("Running");
    v.open("project:game");
    assert_eq!(v.table.view.q, "project:game");
    assert_eq!(
        v.table.view.state, "all",
        "a new request starts from the table's own view, over every row"
    );
    // agent-web's old section ids and the one table's chips open that chip.
    for (id, chip) in [
        ("needs", "needs you"),
        ("pr", "on a PR"),
        ("next", "ready"),
        ("stuck", "stuck"),
        ("On a PR", "on a PR"),
    ] {
        v.open(id);
        assert_eq!(v.table.view.state, chip, "{id}");
    }
    v.open("candidates");
    assert!(v.cands_open && v.table.is_default());
    for page in ["table", "state", "flow"] {
        v.open(page);
        assert!(v.table.is_default(), "{page}");
    }
    v.open("  ");
    assert!(v.table.is_default());
}

/// Gaps are minutes from the step before: ready +10m, started +15m, waiting +35m, finished +30m.
fn assert_timeline_gaps(tl: &str) {
    for (stage, gap) in [
        ("ready", "+10m"),
        ("started", "+15m"),
        ("waiting", "+35m"),
        ("finished", "+30m"),
    ] {
        let row = tl.lines().find(|l| l.starts_with(&format!("{stage} ")));
        assert!(row.is_some_and(|l| l.contains(gap)), "{stage}\n{tl}");
    }
}

#[test]
fn enter_opens_the_detail_with_every_header_and_the_timeline_in_minutes() {
    let mut q = fixture();
    q.items.extend(hub_core::queue::parse(concat!(
            r#"{"slug":"shipped","project":"dotfiles","mode":"oneshot","weight":"heavy","priority":"high","type":"feat","size":"m","account":"a2","model":"opus","tags":"night","queued":"2026-11-03T08:00:00Z","ready":"2026-11-03T08:10:00Z","started":"2026-11-03T08:25:00Z","waiting":"2026-11-03T09:00:00Z","finished":"2026-11-03T09:30:00Z","state":"done","status":"ok","pr":"o/r#7","merged":"abcdef1234567","cost_usd":"6.10","task":"feat(x): Ship it\nthe body"}"#,
            "\n",
        )));
    let mut v = all();
    v.table.view.q = "shipped".into();
    assert_eq!(
        v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now()),
        Ask::Done
    );
    assert!(v.detail);
    let s = text(&q, &v, 100);
    for want in [
        "shipped",
        "done (ok)",
        "oneshot heavy",
        "dotfiles",
        "feat",
        "a2",
        "opus",
        "night",
        "PR r#7 merged",
        "$6.10",
        "in -  wait 15m  run 1h05m  lead 1h30m",
    ] {
        assert!(s.contains(want), "{want} missing from\n{s}");
    }
    // The rail above the table has a step called waiting too: the timeline starts at queued.
    let tl = &s[s.find("\nqueued ").expect("a timeline")..];
    let at = |h: &str| tl.find(h).unwrap_or_else(|| panic!("{h}\n{s}"));
    let order = [
        "queued ",
        "ready ",
        "started ",
        "waiting ",
        "finished ",
        "merged ",
    ];
    let pos: Vec<usize> = order.iter().map(|h| at(&format!("\n{h}")) + 1).collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{tl}");
    assert_timeline_gaps(tl);
    assert!(line(&s, "merged ").contains("abcdef1234"), "{s}");
    // The detail replaces the table, and a history not asked for draws nothing.
    assert!(!s.contains("in state ") && !s.contains("HISTORY"), "{s}");
    // The open detail asks for its history once; it says it reads, then draws the steps under
    // the timeline. A read for an item left since is dropped.
    assert_eq!(v.wants_history(Some(&q), now()), Some("shipped".into()));
    assert_eq!(v.wants_history(Some(&q), now()), None, "asked once");
    assert!(text(&q, &v, 100).contains("HISTORY  reading..."));
    v.read_history("other".into(), Ok(History::default()));
    assert!(text(&q, &v, 100).contains("HISTORY  reading..."));
    let step = hub_core::item_history::Line {
        at: "2026-11-03T09:30:00Z".into(),
        text: hub_core::display::Shown::note("merged o/r#7"),
    };
    let read = History {
        attempts: 2,
        steps: 25,
        lines: vec![step],
        days: 30,
    };
    v.read_history("shipped".into(), Ok(read));
    let s = text(&q, &v, 100);
    assert!(s.contains("HISTORY  2 attempts, 25 steps, last 1"), "{s}");
    let (timeline, hist) = (s.find("\nmerged "), s.find("HISTORY"));
    assert!(timeline.is_some() && timeline < hist, "{s}");
    assert!(s.contains("merged o/r#7"), "{s}");
    v.read_history("shipped".into(), Err("boom".into()));
    assert!(text(&q, &v, 100).contains("no history: boom"));
    // Esc closes the detail first, and the query stays; the history goes with it.
    let esc = || KeyEvent::from(KeyCode::Esc);
    assert_eq!(v.key(esc(), Some(&q), &[], 10, now()), Ask::Done);
    assert!(!v.detail && v.table.view.q == "shipped");
    assert!(text(&q, &v, 100).contains("in state"));
    assert_eq!(v.wants_history(Some(&q), now()), None);
    assert!(v.history.is_none(), "a shut detail holds no history");
}

#[test]
fn a_done_row_shows_its_pr_in_the_column_and_flags_a_finish_with_no_proof() {
    let mut q = fixture();
    q.items.extend(hub_core::queue::parse(concat!(
            r#"{"slug":"merged-one","project":"dotfiles","state":"done","status":"ok","outcome":"landed","pr":"o/r#7","merged":"abc","cost_usd":"6.10","finished":"2026-11-03T12:00:00Z","task":"Merged one"}"#,
            "\n",
            r#"{"slug":"nothing-shown","project":"dotfiles","state":"done","status":"ok","outcome":"no-pr","cost_usd":"0","finished":"2026-11-03T12:00:00Z","task":"Nothing shown"}"#,
            "\n",
            r#"{"slug":"broke","project":"dotfiles","state":"done","status":"failed","finished":"2026-11-03T12:00:00Z","task":"Broke"}"#,
            "\n",
        )));
    let s = text(&q, &all(), 200);
    assert!(line(&s, "Merged one").contains("r#7"), "{s}");
    assert!(line(&s, "Nothing shown").contains("! none"), "{s}");
    let mut done = QueueView::default();
    done.table.view.state = "done".into();
    assert!(
        line(&text(&q, &done, 200), "Broke").contains("failed"),
        "{s}"
    );
    let mut v = all();
    v.table.view.q = "merged-one".into();
    v.key(KeyEvent::from(KeyCode::Enter), Some(&q), &[], 10, now());
    let s = text(&q, &v, 200);
    assert!(s.contains("PR r#7 merged") && s.contains("$6.10"), "{s}");
}

#[test]
fn every_row_the_view_keeps_is_drawn_and_a_frame_formats_one_screen() {
    let n = 200;
    let jsonl: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    r#"{{"slug":"d-{i}","project":"p","state":"done","status":"ok","finished":"2026-11-03T{:02}:{:02}:00Z","task":"T{i}"}}"#,
                    i / 60 % 24,
                    i % 60
                )
            })
            .collect();
    let q = Queue {
        items: hub_core::queue::parse(&jsonl.join("\n")),
        ..Default::default()
    };
    let v = all();
    assert_eq!(v.shown(&q, now()).len(), n);
    let s = text(&q, &v, 120);
    assert!(!s.contains("older"), "{s}");
    // The done chip counts only today's, which hangs on the zone the test runs in.
    assert!(s.contains(&format!("{n} of {n}")), "{s}");
    let frame = |v: &QueueView, win| {
        page(
            &q,
            v,
            None,
            (&rail_of(&q), false, None),
            Palette { no_color: true },
            now(),
            120,
            win,
        )
    };
    let row = |l: &Line| plain(l).trim_start().starts_with('T');
    let (every, _) = frame(&v, None);
    let (top, at) = frame(&v, Some((0, 20)));
    assert_eq!(
        top.len(),
        every.len(),
        "the same lines, so the scroll means the same"
    );
    let formatted = top.iter().filter(|l| row(l)).count();
    assert!(formatted < 50, "one screen of rows, not {n}: {formatted}");
    let at = at.unwrap();
    assert_eq!(
        plain(&top[at]),
        plain(&every[at]),
        "the selected row is drawn"
    );
    let mut far = all();
    for _ in 0..150 {
        far.key(KeyEvent::from(KeyCode::Char('j')), Some(&q), &[], 20, now());
    }
    let (l, at) = frame(&far, Some((0, 20)));
    let at = at.unwrap();
    assert!(row(&l[at]), "a row far down is drawn once selected");
    assert_eq!(plain(&l[at]), plain(&every[at]));
}

#[test]
fn c_asks_for_the_cancel_menu_which_waits_on_y_twice() {
    let q = fixture();
    let mut v = all();
    assert_eq!(v.selected(&q, now()).unwrap().slug, "pick-sides");
    assert_eq!(press(&mut v, &q, &[], 'c'), Ask::Menu(Some("item-cancel")));
    let i = v.selected(&q, now()).unwrap();
    v.menu = Some(acts::cancel(i, &[]).unwrap());
    assert!(text(&q, &v, 200).contains("Cancel? This will close this item cancelled"));
    assert_eq!(press(&mut v, &q, &[], 'y'), Ask::Done, "Cancel asks twice");
    assert!(text(&q, &v, 200).contains("Sure? Cancel?"));
    assert_eq!(
        press(&mut v, &q, &[], 'n'),
        Ask::Done,
        "n goes back to the list"
    );
    assert_eq!(press(&mut v, &q, &[], 'q'), Ask::Done, "q closes it");
    assert!(v.menu.is_none());
    v.menu = Some(acts::cancel(i, &[]).unwrap());
    press(&mut v, &q, &[], 'y');
    let Ask::Run(label, crate::actmenu::Run::Table { name, args }) = press(&mut v, &q, &[], 'y')
    else {
        panic!("the second y runs it")
    };
    assert_eq!(
        (label.as_str(), name, args["target"].as_str()),
        ("cancel pick-sides", "item-cancel", "pick-sides")
    );
    assert!(v.menu.is_none(), "a run closes the menu");
}

#[test]
fn bump_steps_the_selected_item_and_no_action_starts_while_one_runs() {
    let q = fixture();
    let mut v = all();
    assert_eq!(
        press(&mut v, &q, &[], '+'),
        Ask::Bump("pick-sides".into(), "urgent")
    );
    for _ in 0..3 {
        press(&mut v, &q, &[], 'j');
    }
    let at = |v: &QueueView| v.selected(&q, now()).unwrap().slug.clone();
    assert_eq!(at(&v), "night-sweep");
    assert_eq!(press(&mut v, &q, &[], '-'), Ask::Done);
    assert!(
        matches!(&v.said, Some(Err(e)) if e.contains("already low")),
        "{:?}",
        v.said
    );
    // One step up the four words: low -> normal (priority::words).
    assert_eq!(
        press(&mut v, &q, &[], '+'),
        Ask::Bump("night-sweep".into(), "normal")
    );
    press(&mut v, &q, &[], 'k');
    assert_eq!(at(&v), "next-up");
    assert_eq!(press(&mut v, &q, &[], '+'), Ask::Done);
    assert!(
        matches!(&v.said, Some(Err(e)) if e.contains("already urgent")),
        "{:?}",
        v.said
    );
    assert_eq!(
        press(&mut v, &q, &[], '-'),
        Ask::Bump("next-up".into(), "high")
    );

    v.running = Some("cancel x".into());
    for ch in ['a', 'c', 'H'] {
        assert_eq!(
            press(&mut v, &q, &[], ch),
            Ask::Done,
            "no second action while one runs"
        );
    }
    assert_eq!(press(&mut v, &q, &[], 'o'), Ask::Pass);
    for _ in 0..10 {
        press(&mut v, &q, &[], 'j');
    }
    assert_eq!(at(&v), "landed", "j stops at the last row, a done one");
}

#[test]
fn a_new_read_keeps_the_selection_on_its_slug() {
    let q = fixture();
    let mut v = all();
    v.table.sel = 2;
    assert_eq!(v.selected(&q, now()).unwrap().slug, "next-up");
    let mut fewer = fixture();
    fewer.items.retain(|i| i.slug != "pick-sides");
    v.reselect(Some("next-up".into()), &fewer, &[], now());
    assert_eq!(v.selected(&fewer, now()).unwrap().slug, "next-up");
    v.reselect(Some("landed".into()), &fewer, &[], now());
    assert_eq!(
        v.selected(&fewer, now()).unwrap().slug,
        "landed",
        "a done row keeps its place too"
    );
    v.reselect(Some("gone".into()), &Queue::default(), &[], now());
    assert_eq!(v.table.sel, 0);
}

#[test]
fn the_state_legend_is_behind_question_mark_not_on_the_page() {
    let q = fixture();
    let mut v = QueueView::default();
    let said = |v: &QueueView| text_with(&q, v, None, 200);
    assert!(
        !said(&v).contains("starts when dispatch has a slot"),
        "off by default"
    );
    press(&mut v, &q, &[], '?');
    assert!(
        said(&v).contains("starts when dispatch has a slot"),
        "? opens it"
    );
    press(&mut v, &q, &[], '?');
    assert!(
        !said(&v).contains("starts when dispatch has a slot"),
        "? again shuts it"
    );
}

#[test]
fn candidates_start_open_and_c_folds_them_to_their_counts_below_the_queue() {
    let q = fixture();
    let c = Ok(cands());
    assert!(
        text_with(&q, &QueueView::default(), Some(&c), 200).contains("bar-17"),
        "the candidates start open"
    );
    let shut = QueueView {
        cands_open: false,
        ..QueueView::default()
    };
    let s = text_with(&q, &shut, Some(&c), 200);
    assert!(s.contains("+ CANDIDATES (2 auto)  C opens it"), "{s}");
    assert!(
        s.find("Sweep").unwrap() < s.find("CANDIDATES").unwrap(),
        "below the queue\n{s}"
    );
    assert!(!s.contains("bar-17"), "no row shows while folded\n{s}");
    assert!(text(&q, &QueueView::default(), 200).contains("No candidates: not read"));
    let err = Err("no snapshot yet, the next dispatch pass writes one".to_string());
    assert!(text_with(&q, &QueueView::default(), Some(&err), 200)
        .contains("No candidates: no snapshot yet, the next dispatch pass writes one"));
    let mut stamped = cands();
    let today = chrono::Local::now()
        .date_naive()
        .and_hms_opt(8, 7, 0)
        .unwrap();
    stamped.written = Some(today.and_local_timezone(chrono::Local).unwrap().into());
    let s = text_with(&q, &shut, Some(&Ok(stamped)), 200);
    assert!(
        s.contains("+ CANDIDATES (2 auto)  as of 08:07  C opens it"),
        "{s}"
    );
}

#[test]
fn open_candidates_list_ranked_rows_with_auto_or_man_and_held() {
    let q = fixture();
    let c = Ok(cands());
    let v = QueueView::default();
    let s = text_with(&q, &v, Some(&c), 200);
    assert!(
        s.contains("- CANDIDATES (2 auto)  C folds it")
            && s.contains("p promotes the selected row"),
        "{s}"
    );
    let (a, b) = (line(&s, "bar-17"), line(&s, "ucp-408"));
    assert!(
        !s.contains("tr-41"),
        "the human's own row is not on the agent board:\n{s}"
    );
    assert!(
        a.trim_start().starts_with("1 ") && b.trim_start().starts_with("2 "),
        "{s}"
    );
    assert!(
        a.contains("fix the jump arc") && !a.contains("<!--") && !a.contains("#high  "),
        "{a}"
    );
    assert!(
        a.contains("auto dispatch") && a.contains("due today, #high"),
        "{a}"
    );
    assert!(b.contains("auto held") && !b.contains("unjudged"), "{b}");

    let many: Vec<String> = (0..hub_core::queue::CANDIDATES_SHOWN + 5)
        .map(|i| format!(r#"{{"key":"k-{i}","owner":"agent"}}"#))
        .collect();
    let many = hub_core::queue::parse_candidates(&many.join("\n"));
    let s = text_with(&q, &v, Some(&Ok(many)), 200);
    assert!(
        s.contains("CANDIDATES (0 auto)") && s.contains("+5 more"),
        "{s}"
    );
    assert!(s.contains("k-29") && !s.contains("k-30"), "{s}");
}

/// One task wider than the screen is clipped and hides no other: at 80 columns every row still
/// shows the start of its task.
#[test]
fn a_long_task_never_hides_the_tasks_at_80_columns() {
    let long = "a-task-with-a-long-title-".repeat(8);
    let rows = [("k-1", long.as_str()), ("k-2", "a short task")]
        .map(|(k, t)| format!(r#"{{"key":"{k}","owner":"agent","text":"- [ ] {t}"}}"#));
    let c = Ok(hub_core::queue::parse_candidates(&rows.join("\n")));
    let s = text_with(&fixture(), &QueueView::default(), Some(&c), 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    for t in ["a-task-with-a-long", "a short task"] {
        assert!(s.contains(t), "80 columns hide {t}: {s}");
    }
}

#[test]
fn p_promotes_the_selected_candidate_through_the_boards_start() {
    let q = fixture();
    let c = cands().rows;
    let mut v = QueueView::default();
    press(&mut v, &q, &c, 'C');
    assert_eq!(
        press(&mut v, &q, &c, 'p'),
        Ask::Done,
        "shut: nothing to promote"
    );
    assert!(
        matches!(&v.said, Some(Err(e)) if e.contains("C opens")),
        "{:?}",
        v.said
    );
    press(&mut v, &q, &c, 'C');
    for _ in 0..4 {
        press(&mut v, &q, &c, 'j');
    }
    assert_eq!(
        v.selected_cand(&q, &c, now()).unwrap().key,
        "bar-17",
        "j runs on past the rows"
    );
    assert!(text_with(&q, &v, Some(&Ok(cands())), 200).contains("fix the jump arc"));
    let Ask::Promote(label, w) = press(&mut v, &q, &c, 'p') else {
        panic!("p promotes")
    };
    assert_eq!(label, "promote shape-city bar-17");
    assert_eq!(
        hub_core::tasks::argv(&w).unwrap(),
        [
            "fleet-dispatch",
            "promote",
            "--project",
            "shape-city",
            "--profile",
            "bnb",
            "--agent",
            "--raw",
            "- [ ] fix the jump arc #high <!-- id:bar-17 -->"
        ]
    );
    // NEGATIVE CONTROL: the human-owned row is promoted with no --agent.
    press(&mut v, &q, &c, 'j');
    press(&mut v, &q, &c, 'j');
    let Ask::Promote(_, w) = press(&mut v, &q, &c, 'p') else {
        panic!("p promotes")
    };
    let argv = hub_core::tasks::argv(&w).unwrap();
    assert!(argv.contains(&"trader".to_string()), "{argv:?}");
    assert!(!argv.contains(&"--agent".to_string()), "{argv:?}");
    assert_eq!(press(&mut v, &q, &c, 'c'), Ask::Done);
    assert!(v.menu.is_none(), "c does not cancel a candidate");

    press(&mut v, &q, &c, 'C');
    assert_eq!(
        v.table.sel, 3,
        "folding brings the selection back to the rows"
    );
    v.running = Some("promote x".into());
    press(&mut v, &q, &c, 'C');
    assert_eq!(
        press(&mut v, &q, &c, 'p'),
        Ask::Done,
        "no second action while one runs"
    );
}

#[test]
fn a_rail_pick_picks_the_tables_state_and_the_backlog_its_candidates() {
    let mut r = hub_core::flow::Rail {
        nodes: ["queued", "running", "review", "backlog", "done"]
            .iter()
            .map(|k| hub_core::flow::Node {
                key: k.to_string(),
                label: hub_core::display::Shown::name(k),
                count: None,
                subs: vec![],
                hot: false,
                stopped: false,
                calm: false,
                to: None,
                table: match *k {
                    "queued" => Some(("flow", "ready", "state")),
                    "running" => Some(("flow", "running", "state")),
                    "review" => Some(("flow", "on a PR", "state")),
                    "backlog" => Some(("flow", "", "candidates")),
                    _ => Some(("flow", "done", "state")),
                }
                .map(|(tab, state, section)| hub_core::flow::Target {
                    tab,
                    state,
                    section,
                }),
                ..hub_core::flow::Node::default()
            })
            .collect(),
        ..hub_core::flow::Rail::default()
    };
    let mut v = QueueView {
        cands_open: false,
        ..QueueView::default()
    };
    for (n, chip) in [(1, "running"), (2, "on a PR"), (0, "ready")] {
        (v.table.sel, v.table.top) = (5, 3);
        v.follow(hub_core::flow::Pick::Node(&r.nodes[n]));
        assert_eq!(v.table.view.state, chip);
        assert_eq!((v.table.sel, v.table.top), (0, 0), "{chip}: at the top");
    }
    assert!(!v.cands_open);
    v.follow(hub_core::flow::Pick::Node(&r.nodes[3]));
    assert!(v.cands_open, "the backlog opens the candidates");
    // Done today is the table's own done chip, where Reopen is.
    v.follow(hub_core::flow::Pick::Node(&r.nodes[4]));
    assert_eq!(v.table.view.state, "done");
    // NEGATIVE CONTROL: a node with no view on this table leaves its state as it is.
    r.nodes[0].table = None;
    v.follow(hub_core::flow::Pick::Node(&r.nodes[0]));
    assert_eq!(v.table.view.state, "done");
}

#[test]
fn gates_and_controls_open_intakes_and_dispatchs_panels_and_a_new_one_drops_the_old_read() {
    let read = || crate::flowgates::Gates {
        page: hub_core::settings_page::Page::default(),
        hours: vec![],
        errors: vec![],
        now: None,
    };
    let mut v = QueueView::default();
    v.open("controls");
    assert_eq!(v.gates_open, Some("dispatch"));
    assert!(v.wants_gates(), "an open panel with no read reads");
    v.gates = Some(read());
    v.open("controls");
    assert!(v.gates.is_some(), "the same panel keeps its read");
    v.open("gates");
    assert_eq!(v.gates_open, Some("intake"));
    assert!(
        v.gates.is_none(),
        "intake's panel does not draw dispatch's read"
    );
    // NEGATIVE CONTROL: a pick with no panel shuts it.
    v.gates = Some(read());
    let n = hub_core::flow::Node {
        key: "running".into(),
        label: hub_core::display::Shown::name("running"),
        count: None,
        subs: vec![],
        hot: false,
        stopped: false,
        calm: false,
        to: None,
        table: None,
        stop: None,
        facts: vec![],
        problems_n: 0,
        problems: vec![],
        moves: vec![],
        question: None,
        said: vec![],
    };
    v.follow(hub_core::flow::Pick::Node(&n));
    assert_eq!(v.gates_open, None);
    assert!(v.gates.is_none() && !v.wants_gates());
}

#[test]
fn stats_tables_draw_as_hub_core_describes_them_and_nothing_before_the_snapshot() {
    use hub_core::flow::{lanes, stats, StageRow};
    let none = std::collections::HashMap::new();
    let row = StageRow {
        label: hub_core::display::Shown::name("running"),
        in_24h: Some(4),
        ..StageRow::default()
    };
    let draw = |sections: &[hub_core::view::Section]| {
        super::stats(sections, Palette { no_color: true }, 100)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let read = [
        stats::stages(
            Ok(Some(vec![row])),
            &hub_core::table::Keys::of(&none, stats::PRE),
            false,
        ),
        lanes::section(
            Err("bad json".into()),
            &hub_core::table::Keys::of(&none, lanes::PRE),
            now(),
            false,
        ),
    ];
    let t = draw(&read);
    let at = t.find("STATS").expect(&t);
    assert!(
        t[at..].contains("in 24h") && t[at..].contains("top reason"),
        "{t}"
    );
    assert!(
        t[at..].contains("Items by time in stage") && t[at..].contains("Lanes not read: bad json"),
        "{t}"
    );
    // NEGATIVE CONTROL: before the snapshot answers there is no Stats heading and no table.
    assert_eq!(draw(&[]), "");
}
