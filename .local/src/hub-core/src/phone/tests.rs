use super::*;
use crate::display::Shown;
use crate::home;
use crate::prom;
use crate::queue::{Item, State};
use serde_json::json;

const NOW: i64 = 1_800_000_000;

fn series(rows: Vec<Value>) -> Vec<prom::Series> {
    let resp = json!({"status": "success", "data": {"result": rows}});
    prom::flatten(&resp).unwrap()
}

fn metric(name: &str, labels: Value, v: &str) -> Value {
    let mut m = labels;
    m["__name__"] = json!(name);
    json!({"metric": m, "value": [0, v]})
}

fn infra(extra: Vec<(&'static str, Vec<Value>)>) -> Infra {
    let mut inf = Infra::default();
    inf.instant.insert(
        "cc",
        series(vec![metric("cc:overall_status", json!({}), "0")]),
    );
    // GitHub's reads answered (`Infra::github_gap`), so no CI figure is unread unless a test says so.
    for k in ["exporter_up", "api"] {
        inf.instant
            .insert(k, series(vec![metric("x", json!({}), "1")]));
    }
    inf.instant
        .insert("rate_left", series(vec![metric("x", json!({}), "4000")]));
    for (k, rows) in extra {
        inf.instant.insert(k, series(rows));
    }
    crate::infra::judge(&mut inf, vec![]);
    inf.derive();
    // The line reads the glance: its jobs and pass rate set here, its runners up, down and
    // alert as the runner series derived them.
    let g = &mut inf.ci.glance;
    (g.busy, g.pass) = (6, Some(0.8));
    inf
}

/// System domains (printer is no DOMAINS entry), two cc:red_now items, one a watch whose state
/// file also trips, and a quiet watch: the Infra and Alerts figures the waybar health chip and
/// the phone's System and RED lines read.
fn reds() -> (
    Infra,
    crate::alerts::Alerts,
    Vec<crate::fleet::runner::Watch>,
) {
    let inf = infra(vec![
        (
            "cc",
            vec![
                metric("cc:overall_status", json!({}), "2"),
                metric("cc:domain_status", json!({"domain": "ci"}), "2"),
                metric("cc:domain_status", json!({"domain": "prod"}), "1"),
                metric("cc:domain_status", json!({"domain": "printer"}), "0"),
            ],
        ),
        (
            "red",
            vec![
                metric("cc:red_now", json!({"item": "watch dot_drift"}), "1"),
                metric("cc:red_now", json!({"item": "node n1 NotReady"}), "1"),
            ],
        ),
    ]);
    let watch = |name: &str, state: &str| crate::fleet::runner::Watch {
        watch: name.into(),
        state: state.into(),
        ..Default::default()
    };
    let watches = vec![watch("dot_drift", "TRIP"), watch("quiet", "OK")];
    let alerts = crate::alerts::join(
        &inf,
        Ok(watches.clone()),
        Ok(Default::default()),
        Ok(String::new()),
        Ok(vec![]),
        NOW,
    );
    (inf, alerts, watches)
}

fn bench() -> Vec<Value> {
    vec![
        metric(
            "agent_bench_waiting_hours",
            json!({"project": "a"}),
            "150.4",
        ),
        metric("agent_bench_waiting_hours", json!({"project": "b"}), "42.6"),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "ci_red_per_pr", "window": "7d"}),
            "0.863",
        ),
        metric(
            "agent_bench_kpi_limit",
            json!({"kpi": "ci_red_per_pr"}),
            "0.5",
        ),
        metric("agent_bench_kpi_past", json!({"kpi": "ci_red_per_pr"}), "1"),
        metric(
            "agent_bench_vital",
            json!({"question": "output", "kpi": "revert_rate"}),
            "0",
        ),
        metric(
            "agent_bench_vital",
            json!({"question": "flow", "kpi": "board_open"}),
            "1",
        ),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "board_open", "window": "7d"}),
            "372",
        ),
        metric("agent_bench_kpi_limit", json!({"kpi": "board_open"}), "60"),
        metric("agent_bench_kpi_past", json!({"kpi": "board_open"}), "1"),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "revert_rate", "window": "7d"}),
            "0.002",
        ),
        metric(
            "agent_bench_kpi_limit",
            json!({"kpi": "revert_rate"}),
            "0.05",
        ),
        metric("agent_bench_kpi_past", json!({"kpi": "revert_rate"}), "0"),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "cost_per_pr", "window": "7d"}),
            "6.538",
        ),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "cost_per_pr", "window": "28d"}),
            "7.004",
        ),
    ]
}

fn state() -> Value {
    json!({
        "generated_epoch": NOW,
        "counts": {"WORKING": 8, "STALLED": 1, "CHAT": 3, "NEEDS": 2},
        "asks": [
            {"id": "aB1", "project": "unity-core-playground", "question": "Which title?",
             "created": 1799949600, "session": "s1"},
            {"id": "aB2", "project": ".dotfiles", "question": "Keep it?", "session": ""},
        ],
        "main": [{"repo": ".dotfiles", "reason": "red"}],
        "vocab": {"buckets": ["NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"],
                  "in_progress": ["WORKING", "NEEDS", "STALLED"]},
        "sessions": [
            {"target": "w/s2:1", "bucket": "WORKING", "cwd": "/x/trader", "eta_epoch": NOW - 7200,
             "overdue": {"phase": "phase 2/4", "age_min": 125}},
            {"target": "w/s3:1", "bucket": "NEEDS", "cwd": "/x/trader", "idle_min": 30,
             "reason": "permission", "eta_epoch": NOW - 3600},
            {"target": "w/s4:1", "bucket": "WORKING", "cwd": "/x/y", "eta_epoch": NOW + 600},
            {"target": "w/s5:1", "bucket": "DONE", "cwd": "/x/y", "eta_epoch": NOW - 90000,
             "overdue": {"phase": "phase 1/1", "age_min": 9000}},
        ],
    })
}

fn queue_of(items: Vec<(State, &str)>) -> Queue {
    let items = items
        .into_iter()
        .map(|(state, slug)| Item {
            slug: slug.into(),
            project: "p".into(),
            state,
            ..Item::default()
        })
        .collect();
    Queue {
        items,
        ..Queue::default()
    }
}

/// `n` merged PRs, two of every three in one project.
fn merged(n: usize) -> Vec<String> {
    (0..n)
        .map(|k| {
            if k % 3 == 2 {
                "dotfiles"
            } else {
                "unity-core-playground"
            }
            .to_string()
        })
        .collect()
}

fn done_item(slug: &str, project: &str, finished: i64) -> Item {
    Item {
        slug: slug.into(),
        project: project.into(),
        state: State::Done,
        status: Some("ok".into()),
        finished: Some(
            chrono::DateTime::from_timestamp(finished, 0)
                .unwrap()
                .to_rfc3339(),
        ),
        ..Item::default()
    }
}

/// The chain beside a queue, as the caller of `build` gives it: the fixture registry and a snapshot that reads.
fn chain_of(q: Option<&Queue>) -> Option<crate::chain::Chain> {
    q.map(|q| {
        let st = crate::flow::tests::stages();
        let read = Ok(Some(crate::flow::tests::pipe(0.5)));
        let rail =
            crate::flow::Rail::build(Some(q), Some(&read), crate::flow::tests::fed(), &st, NOW);
        crate::chain::Chain::strip(&rail, &st, q, NOW)
    })
}

fn phone(state: &Value, q: Option<&Queue>, inf: Option<&Infra>) -> Phone {
    let h = home::build(Some(state), q, None, inf, NOW);
    build(
        &h,
        &Inputs {
            state,
            queue: q,
            infra: inf,
            projects: None,
            merged: Some(merged(85)),
            chain: chain_of(q).as_ref(),
            now: NOW,
        },
    )
}

fn texts(p: &Phone, head: &str) -> Vec<String> {
    p.rows
        .iter()
        .filter(|r| r.head == head)
        .map(|r| r.text.full().to_string())
        .collect()
}

#[test]
fn needs_count_the_rows_home_counts() {
    // A queued item is no row of Needs you: its ask is.
    let (s, q) = (state(), queue_of(vec![(State::Queued, "w1")]));
    let inf = infra(vec![]);
    let p = phone(&s, Some(&q), Some(&inf));
    let home = home::build(Some(&s), Some(&q), None, Some(&inf), NOW);
    let needs = texts(&p, "needs");
    assert_eq!(home.waiting().count, 3);
    assert_eq!(
        needs[0],
        "Needs you: 3 (Question 2, Your turn 1, Only you 3, Sessions 1, Decide 0, Parked 0)"
    );
    assert!(needs[1].starts_with("dotfiles 1"), "{}", needs[1]);
}

/// Where the cards, the widget document, the published `figures` and the phone's heads say
/// different numbers for one card figure, one line each; empty when every surface agrees.
fn disagree(
    cards: &[crate::cards::Card],
    doc: &crate::widget_doc::Document,
    figs: &BTreeMap<String, i64>,
    p: &Phone,
) -> Vec<String> {
    use crate::widget_doc::Item as W;
    let mut bad = vec![];
    let mut want = BTreeMap::new();
    for c in cards {
        let Some(sec) = doc.sections.iter().find(|x| x.id == c.tab) else {
            bad.push(format!("{}: no section in the document", c.tab));
            continue;
        };
        let metric = sec.items.iter().find_map(|i| match i {
            W::Metric { value, .. } => Some(value.as_str()),
            _ => None,
        });
        // An empty big (Costs with nothing read) is no metric at all.
        if metric != Some(c.big.full()).filter(|b| !b.is_empty()) {
            bad.push(format!("{}: card {} but document {metric:?}", c.tab, c.big));
        }
        let pills: Vec<(&str, &str)> = sec
            .items
            .iter()
            .filter_map(|i| match i {
                W::Pill { label, value, .. } => Some((label.as_str(), value.as_str())),
                _ => None,
            })
            .collect();
        let parts: Vec<(&str, &str)> = c
            .parts
            .iter()
            .map(|x| (x.label.full(), x.value.full()))
            .collect();
        if pills != parts {
            bad.push(format!(
                "{}: card parts {parts:?} but document {pills:?}",
                c.tab
            ));
        }
        if let Some(n) = crate::widget_doc::figure_value(c.big.full()) {
            want.insert(format!("{}_headline", c.tab), n);
        }
        for (l, v) in parts {
            if let Some(n) = crate::widget_doc::figure_value(v) {
                want.insert(crate::widget_doc::figure_name(c.tab, l), n);
            }
        }
    }
    if *figs != want {
        bad.push(format!("figures {figs:?} but the cards say {want:?}"));
    }
    let card = |tab: &str| cards.iter().find(|c| c.tab == tab);
    let part = |tab: &str, label: &str| {
        card(tab)
            .and_then(|c| c.parts.iter().find(|x| x.label == label))
            .map_or("?", |x| x.value.full())
    };
    let head = |h: &str| texts(p, h).first().cloned().unwrap_or_default();
    let shipped = card("done").map_or("?", |c| c.big.full());
    // The chain line is the Home head's, not the Queue card's: its Done count is the Done card's.
    bad.extend(chain_miss(&head("queue"), shipped));
    let mut says = |what: &str, got: String, want: String| {
        // The figures lead the head; what may follow is more text, never more digits, so
        // "of 2" does not pass for "of 20".
        let rest = got.strip_prefix(&want);
        if !rest.is_some_and(|r| !r.starts_with(|ch: char| ch.is_ascii_digit())) {
            bad.push(format!("phone {what}: {got:?}, the cards say {want:?}"));
        }
    };
    if let Some(n) = card("needs") {
        let split: Vec<String> = n
            .parts
            .iter()
            .map(|x| format!("{} {}", x.label, x.value))
            .collect();
        says(
            "needs",
            head("needs"),
            format!("Needs you: {} ({})", n.big, split.join(", ")),
        );
    }
    let checks = part("done", "Checks");
    says(
        "done",
        head("done"),
        format!(
            "Done today: {shipped} shipped, {checks} {}",
            if checks == "1" { "check" } else { "checks" }
        ),
    );
    if card("projects").is_some() {
        says(
            "projects",
            head("projects"),
            format!(
                "Projects: {} in flight of {}",
                part("projects", "In flight"),
                part("projects", "Lab projects")
            ),
        );
    }
    // Not checked: the phone's Agents head counts fleet-sessions' `counts` while the Sessions
    // card counts the live rows; one source for both is the outbox item "sessions figures
    // from one source" (plan ar-4329).
    bad
}

/// A read fleet cost, so its dollars are in the parity check (`hub-figure costs_*`, which
/// fleet-bench reads).
fn read_costs() -> crate::costs::Costs {
    let mut costs = crate::costs::Costs::default();
    costs.fleet_cost.usd = crate::display::Shown::chip("$1,203");
    costs.fleet_cost.cash = crate::display::Shown::chip("$403");
    costs.fleet_cost.burn = crate::display::Shown::chip("$800");
    costs
}

/// The queue head must be the chain line, whose last node is Done (by its `plain()` word: the
/// fixture's icon chip reads as its label) and whose count is the Done card's shipped.
fn chain_miss(chain: &str, shipped: &str) -> Option<String> {
    let done = format!("Done today {shipped}");
    (!chain.starts_with("Chain: ") || !chain.ends_with(&done))
        .then(|| format!("phone queue: {chain:?}, the Done card says {done:?}"))
}

/// Holds a queued item on an unanswered ask, as agent-queue lists it.
fn on_ask(i: &mut Item) {
    i.tags = "ask:a1".into();
    i.extra.insert("hold".into(), "ask:a1 (pending)".into());
}

/// The fixture reaches the figures the phone shares: shipped counts the stray project's item, and
/// on deck is the runnable count, not every queued item.
fn fixture_reaches(figs: &std::collections::BTreeMap<String, i64>) {
    assert_eq!((figs["done_headline"], figs["done_prs_merged"]), (2, 3));
    assert_eq!(figs["done_checks"], 1);
    assert_eq!(figs["queue_on_deck"], 2);
    assert!(figs["needs_headline"] > 0);
}

/// Every card figure from one fixture, on every surface that shows it: the card (the hub and
/// agent-web draw it as is), the widget document (`/widget.json`, Tilecast), `figures` (the
/// publisher's summary/cards, so the waybar chips and Home Assistant) and the phone's heads
/// (`hub phone --json`). The publisher sends the document unchanged (agent_mqtt_publish.bats).
#[test]
fn every_card_figure_reads_the_same_on_every_surface() {
    let s = state();
    let mut q = queue_of(vec![
        (State::Queued, "w1"),
        (State::Running, "r1"),
        (State::Queued, "q1"),
        (State::Queued, "q2"),
    ]);
    // w1 is held on an ask: in flight on its project's card, no slot's work.
    on_ask(&mut q.items[0]);
    q.items[1].project = "agent-runtime".into();
    let mut shipped = done_item("a", "agent-runtime", NOW);
    shipped.merged = Some("abc123".into());
    shipped.result = Some("landed".into());
    q.items.push(shipped);
    q.items.push(done_item("b", "agent-runtime", NOW));
    // An item whose project is no lab project still counts: one figure for the whole queue.
    let mut stray = done_item("c", "scratch", NOW);
    stray.merged = Some("def456".into());
    stray.result = Some("landed".into());
    q.items.push(stray);
    let (inf, alerts, _) = reds();
    let stats: Vec<crate::projects::Stats> = ["agent-runtime", "unity-core-playground"]
        .iter()
        .map(|n| crate::projects::Stats {
            project: n.to_string(),
            ..Default::default()
        })
        .collect();
    let at = chrono::DateTime::from_timestamp(NOW, 0).unwrap();
    let projects = crate::projects::build(&stats, None, &s, Some(&q), at);
    let home = home::build(Some(&s), Some(&q), None, Some(&inf), NOW);
    let vocab = Vocab::from_state(&s);
    let sessions = crate::session_table::rows(
        s["sessions"].as_array().unwrap(),
        &vocab,
        &Default::default(),
        &[],
    );
    let costs = read_costs();
    let mut cards = vec![crate::cards::needs(&home), crate::cards::main_red(&home)];
    // A day-log record is read: a card with a source unread carries an error and publishes
    // no figures, so the Done card's would not be in the check.
    let prs = merged(3);
    cards.extend(crate::cards::grid(&crate::cards::Reads {
        sessions: Some(Ok(&sessions)),
        waits: Some(Ok(&home.waiting_sessions())),
        board: Some(Ok(&Default::default())),
        queue: Some(Ok(&q)),
        merged: Some(&prs),
        now: NOW,
        alerts: Some(Ok(&alerts)),
        infra: Some(Ok(&inf)),
        costs: Some(Ok(&costs)),
        releases: Some(Ok(&Default::default())),
        schedules: Some(Ok(&Default::default())),
        projects: Some(Ok(&projects)),
        ..Default::default()
    }));
    let cards = crate::cards::with_bar(cards);
    assert_eq!(
        cards.iter().map(|c| c.tab).collect::<Vec<_>>(),
        crate::cards::ORDER,
        "every card is in the check"
    );
    // The bar's Flow figures and the cards that lead the widget in their place say one number.
    let st = crate::flow::tests::stages();
    let read = Ok(Some(crate::flow::tests::pipe(0.5)));
    let fed = crate::flow::tests::fed();
    let rail = crate::flow::Rail::build(Some(&q), Some(&read), fed, &st, NOW);
    let bar = crate::cards::bar(&[crate::cards::flow(&rail, Some(0))]);
    let pill = |label: &str| {
        let p = bar.parts.iter().find(|p| p.label == label).unwrap();
        p.value.full().to_string()
    };
    let card = |tab: &str| cards.iter().find(|c| c.tab == tab).unwrap();
    let on_deck = card("queue").parts.iter().find(|p| p.label == "On deck");
    assert_eq!(pill("Running"), card("queue").big.full());
    assert_eq!(pill("Up next"), on_deck.unwrap().value.full());
    assert_eq!(pill("Done today"), card("done").big.full());
    assert_eq!(pill("Inbox"), crate::cards::inbox(&rail).big.full());
    let doc = crate::widget_doc::document(&cards, &[], NOW, None);
    let figs = crate::widget_doc::figures(&cards);
    let p = build(
        &home,
        &Inputs {
            state: &s,
            queue: Some(&q),
            infra: Some(&inf),
            projects: Some(&projects),
            merged: Some(prs.clone()),
            chain: chain_of(Some(&q)).as_ref(),
            now: NOW,
        },
    );
    assert_eq!(disagree(&cards, &doc, &figs, &p), Vec::<String>::new());
    fixture_reaches(&figs);

    // Negative controls: a surface that counts a figure itself fails the check.
    let mut d = doc.clone();
    let queue = d.sections.iter_mut().find(|x| x.id == "queue").unwrap();
    for i in &mut queue.items {
        if let crate::widget_doc::Item::Pill { label, value, .. } = i {
            if label == "On deck" {
                *value = "3".into();
            }
        }
    }
    assert_eq!(
        disagree(&cards, &d, &figs, &p).len(),
        1,
        "a document that recounts on deck"
    );
    let mut f = figs.clone();
    f.insert("done_headline".into(), 3);
    assert_eq!(
        disagree(&cards, &doc, &f, &p).len(),
        1,
        "a figure that recounts shipped"
    );
    let mut ph = p.clone();
    let done = ph.rows.iter_mut().find(|r| r.head == "done").unwrap();
    // The old Projects card's count: shipped over the lab projects only.
    done.text = crate::display::Shown::note("Done today: 1 shipped, 1 check");
    assert_eq!(
        disagree(&cards, &doc, &figs, &ph).len(),
        1,
        "a phone that recounts shipped"
    );
    let mut ph = p.clone();
    let proj = ph.rows.iter_mut().find(|r| r.head == "projects").unwrap();
    let of = format!("of {}", projects.cards.len());
    proj.text = crate::display::Shown::note(&proj.text.full().replacen(&of, &format!("{of}0"), 1));
    assert_eq!(
        disagree(&cards, &doc, &figs, &ph).len(),
        1,
        "a longer number behind the card's"
    );
    // A Home row of any kind moves the needs figure on every surface together.
    let mut more = home.clone();
    more.needs.push(more.needs[0].clone());
    more.needs.last_mut().unwrap().kind = Kind::Sheet;
    assert_eq!(
        crate::cards::needs(&more).big,
        (home.waiting().count + 1).to_string()
    );
}

/// The System and red figures: every domain Prometheus has, both cc:red_now items (the watch's
/// too, though its row is the watch's), the TRIP watch, and one count for tripped on every
/// surface (the runner page's count is the Alerts card's).
#[test]
fn the_system_and_red_figures_count_what_prometheus_and_the_watches_say() {
    let (inf, alerts, watches) = reds();
    let figs =
        crate::widget_doc::figures(&[crate::cards::health(&inf), crate::cards::alerts(&alerts)]);
    let sys = ["down", "warn", "up"].map(|l| figs[&format!("health_domains_{l}")]);
    assert_eq!(sys, [1, 1, 1]);
    assert_eq!(figs["alerts_red_now"], 2);
    assert_eq!(figs["alerts_watches_tripped"], 1);
    let crate::fleet::runner::Extras::SentinelWatches { tripped, .. } =
        crate::fleet::runner::Extras::sentinel(watches)
    else {
        unreachable!()
    };
    assert_eq!(tripped as i64, figs["alerts_watches_tripped"]);
}

#[test]
fn the_needs_card_rides_the_document_with_the_state_age() {
    let (s, q) = (state(), queue_of(vec![(State::Queued, "w1")]));
    let inf = infra(vec![]);
    let home = home::build(Some(&s), Some(&q), None, Some(&inf), NOW);
    let p = phone(&s, Some(&q), Some(&inf));
    let card = p.needs.expect("a read state carries the needs card");
    assert_eq!(card.big, home.waiting().count.to_string());
    assert_eq!(p.as_of, Some(NOW));
    // Negative control: no state read is no card and no age, never a zero.
    let none = phone(&Value::Null, Some(&q), Some(&inf));
    assert_eq!(none.needs, None);
    assert_eq!(none.as_of, None);
}

#[test]
fn the_heuristics_are_counted_and_keep_their_baselines() {
    let s = state();
    let inf = infra(vec![("bench", bench())]);
    let agents = texts(&phone(&s, None, Some(&inf)), "agents");
    let next = chrono::DateTime::from_timestamp(NOW + 600, 0)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%H:%M");
    assert_eq!(
        agents,
        [
            "Agents: 8 working, 1 stalled".to_string(),
            format!("1 overdue (longest phase open 2h), next done {next}"),
            "Vitals: 1 of 2 off target: Flow".to_string(),
        ]
    );
    // What a PR costs reads with the queue; how many merged is the Done section's.
    assert_eq!(
        texts(&phone(&s, None, Some(&inf)), "queue"),
        ["$6.54 per PR (28d $7.00)"]
    );
}

#[test]
fn the_queue_line_is_the_chain_and_says_how_long_the_oldest_waited() {
    let mut q = queue_of(vec![
        (State::Running, "r1"),
        (State::Queued, "q1"),
        (State::Queued, "q2"),
    ]);
    q.stats = Some(crate::queue::Stats {
        sitting: Some(crate::queue::Sitting {
            oldest_runnable: vec![crate::queue::Waiter {
                minutes: 37 * 60,
                ..Default::default()
            }],
        }),
        ..Default::default()
    });
    let p = phone(&state(), Some(&q), Some(&infra(vec![("bench", bench())])));
    assert_eq!(
        texts(&p, "queue"),
        [
            "Chain: Inbox 4 Board 312 Up next 2 Running 1 On a PR 0 Done today 0",
            "oldest waited 37h, $6.54 per PR (28d $7.00)",
        ]
    );
}

#[test]
fn done_leads_with_the_day_per_project_and_counts_only_what_was_read() {
    let mut q = queue_of(vec![(State::Running, "r1")]);
    // Every finish is NOW itself, so the machine's timezone cannot move one across midnight.
    // a and c merged (shipped); b merged nothing (a check), and so did a's second run.
    let merged = |mut x: Item| {
        x.merged = Some("abc123".into());
        x.result = Some("landed".into());
        x
    };
    q.items.push(merged(done_item("a", "agent-runtime", NOW)));
    q.items.push(done_item("a", "agent-runtime", NOW));
    q.items.push(done_item("b", "agent-runtime", NOW));
    q.items.push(merged(done_item("c", ".dotfiles", NOW)));
    q.items
        .push(done_item("old", "agent-runtime", NOW - 3 * 86400));
    // Negative control: a failed run with a merge counts in neither.
    let mut failed = merged(done_item("bad", "agent-runtime", NOW));
    failed.status = Some("failed".into());
    failed.result = Some("failed".into());
    q.items.push(failed);
    let p = phone(&state(), Some(&q), Some(&infra(vec![])));
    assert_eq!(
        texts(&p, "done"),
        [
            "Done today: 2 shipped, 1 check, 85 PRs merged",
            "unity-core-playground 57 PRs",
            "dotfiles 1 shipped, 28 PRs, +1 more",
        ]
    );
    // After Needs, before Agents: near the top, not a detail under Queue.
    let heads: Vec<&str> = p.rows.iter().map(|r| r.head).collect();
    let at = |h: &str| heads.iter().position(|x| *x == h).unwrap();
    assert!(at("needs") < at("done") && at("done") < at("agents"));
    assert!(at("done") < at("queue"));
}

#[test]
fn done_names_the_busiest_projects_and_folds_the_rest() {
    let mut q = queue_of(vec![]);
    for (k, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        for n in 0..=k {
            q.items.push(done_item(&format!("{name}{n}"), name, NOW));
        }
    }
    let h = home::build(Some(&state()), Some(&q), None, None, NOW);
    let p = build(
        &h,
        &Inputs {
            state: &state(),
            queue: Some(&q),
            infra: None,
            projects: None,
            merged: None,
            chain: chain_of(Some(&q)).as_ref(),
            now: NOW,
        },
    );
    assert_eq!(
        texts(&p, "done"),
        [
            "Done today: 0 shipped, 15 checks",
            "e 5 checks",
            "d 4 checks, +3 more",
        ]
    );
}

#[test]
fn a_failed_queue_list_is_not_a_zero_and_a_missing_status_counts_in_neither() {
    // agent-queue stats counts only status ok, so the phone does too (no done item in the
    // ledger lacked a status, 2026-11-21).
    let mut q = queue_of(vec![]);
    let mut bare = done_item("a", "p", NOW);
    bare.status = None;
    q.items.push(bare);
    let p = phone(&state(), Some(&q), None);
    assert_eq!(
        texts(&p, "done")[0],
        "Done today: 0 shipped, 0 checks, 85 PRs merged"
    );
    q.items.clear();
    q.errors
        .push(crate::display::Shown::note("agent-queue list: boom"));
    let p = phone(&state(), Some(&q), None);
    assert_eq!(texts(&p, "done")[0], "Done today: 85 PRs merged");
}

#[test]
fn done_is_absent_when_neither_source_could_be_read() {
    let h = home::build(Some(&state()), None, None, None, NOW);
    let p = build(
        &h,
        &Inputs {
            state: &state(),
            queue: None,
            infra: None,
            projects: None,
            merged: None,
            chain: None,
            now: NOW,
        },
    );
    assert!(texts(&p, "done").is_empty());
}

#[test]
fn ci_sums_the_sites_and_names_only_what_is_down() {
    let runners = vec![
        metric("x", json!({"host": "aws-burst-1", "state": "offline"}), "0"),
        metric("x", json!({"host": "aws-burst-1", "state": "offline"}), "0"),
        metric("x", json!({"host": "box", "state": "idle"}), "1"),
    ];
    let inf = infra(vec![("runners", runners.clone())]);
    let p = phone(&state(), None, Some(&inf));
    assert_eq!(
        texts(&p, "ci"),
        ["CI: 6 running, 1/3 up, aws-burst-1 offline"]
    );
    assert_eq!(
        p.rows.iter().find(|r| r.head == "ci").unwrap().level,
        Level::Red
    );
    // Every runner up and a job nobody can take: red, and the row says so.
    let mut inf = inf;
    inf.ci.red = crate::display::Shown::notes(["Build desktop needs [unity-build]"]);
    inf.ci.glance.alert = Level::Red;
    let p = phone(&state(), None, Some(&inf));
    assert_eq!(
        texts(&p, "ci"),
        ["CI: 6 running, 1/3 up, aws-burst-1 offline, 1 no runner"]
    );
    // No runner read: what runs still shows, at no verdict, and nothing at all is no row.
    let mut inf = infra(vec![]);
    let p = phone(&state(), None, Some(&inf));
    assert_eq!(texts(&p, "ci"), ["CI: 6 running, -/- up"]);
    let row = p.rows.iter().find(|r| r.head == "ci").unwrap();
    assert_eq!(row.level, Level::Nodata);
    inf.ci.glance.busy = 0;
    let p = phone(&state(), None, Some(&inf));
    assert!(texts(&p, "ci").is_empty());
}

#[test]
fn the_ci_row_says_github_is_unread_never_zero_running() {
    let mut inf = infra(vec![]);
    inf.ci.glance.busy = 0;
    inf.ci.glance.queued = 0;
    inf.ci.glance.unread = Some(crate::display::Shown::note(
        "GitHub rate-limited until 16:35",
    ));
    let p = phone(&state(), None, Some(&inf));
    let row = p.rows.iter().find(|r| r.head == "ci").unwrap();
    assert_eq!(
        texts(&p, "ci"),
        ["CI: GitHub rate-limited until 16:35, -/- up"]
    );
    assert_eq!(row.level, Level::Warn);
    // A runner already down stays red: the unread words never lower it.
    inf.ci.glance.alert = Level::Red;
    let p = phone(&state(), None, Some(&inf));
    assert_eq!(
        p.rows.iter().find(|r| r.head == "ci").unwrap().level,
        Level::Red
    );
}

#[test]
fn an_all_green_fleet_is_one_line_a_section() {
    let s = json!({"generated_epoch": NOW, "counts": {"WORKING": 2}, "asks": [], "main": [], "sessions": []});
    let q = queue_of(vec![(State::Running, "r1")]);
    let up = metric(
        "x",
        json!({"host": "box", "name": "box-1", "state": "idle"}),
        "1",
    );
    let inf = infra(vec![("runners", vec![up])]);
    let p = phone(&s, Some(&q), Some(&inf));
    assert_eq!(p.state, "ok");
    assert_eq!(
        p.rows.iter().map(|r| r.text.full()).collect::<Vec<_>>(),
        [
            "Needs you: nothing",
            "Done today: 0 shipped, 0 checks, 85 PRs merged",
            "unity-core-playground 57 PRs",
            "dotfiles 28 PRs",
            "Agents: 2 working",
            "Chain: Inbox 4 Board 312 Up next 0 Running 1 On a PR 0 Done today 0",
            "CI: 6 running, 1/1 up",
        ]
    );
}

#[test]
fn a_red_main_is_critical_and_leads() {
    let p = phone(&state(), None, Some(&infra(vec![])));
    assert_eq!(p.state, "critical");
    assert_eq!(p.rows[0].head, "red");
    assert_eq!(p.rows[0].text, "main red: dotfiles");
}

#[test]
fn no_prometheus_says_so_and_keeps_what_it_can_read() {
    let inf = Infra {
        error: Some(Shown::note("cannot read https://p")),
        ..Infra::default()
    };
    let p = phone(&state(), None, Some(&inf));
    assert_eq!(texts(&p, "error"), ["Prometheus: cannot read https://p"]);
    assert!(texts(&p, "ci").is_empty());
    let agents = texts(&p, "agents");
    assert_eq!(agents[0], "Agents: 8 working, 1 stalled");
    assert!(texts(&p, "queue").is_empty());
    assert_eq!(texts(&p, "done")[0], "Done today: 85 PRs merged");
}

#[test]
fn no_state_file_is_an_error_not_nothing_needed() {
    let p = phone(&Value::Null, None, Some(&infra(vec![])));
    assert_eq!(p.state, "warn");
    assert!(texts(&p, "needs").is_empty());
    assert!(texts(&p, "error")[0].starts_with("no fleet state yet"));
}

/// A card whose window, when it has one, is `delivered/committed` due 11-22.
fn card(name: &str, window: Option<(u32, u32)>, running: usize, waiting: usize) -> Card {
    let r = crate::home::Running {
        slug: "s".into(),
        title: crate::display::Shown::name("t"),
        project: name.into(),
        started: None,
        target: None,
        phases: None,
        ..Default::default()
    };
    Card {
        project: name.into(),
        window: window.map(|(delivered, committed)| crate::projects::Window {
            due: Some("2026-11-22".into()),
            delivered,
            committed,
            ..Default::default()
        }),
        running: vec![r; running],
        waiting,
        ..Card::default()
    }
}

#[test]
fn projects_head_counts_in_flight_then_names_the_first_two() {
    let p = Projects {
        cards: vec![
            card("agent-runtime", Some((21, 84)), 4, 1),
            card("unity-core-playground", Some((1, 71)), 9, 0),
            card("dodginballs", None, 4, 0),
            card("trader", Some((3, 105)), 1, 0),
            card("idle", None, 0, 0),
        ],
        ..Projects::default()
    };
    let mut p = p;
    p.cards[0].state = crate::projects::AT_RISK.into();
    p.cards[1].state = crate::projects::ON_TRACK.into();
    let levels: Vec<Level> = projects(&p).iter().map(|r| r.level).collect();
    assert_eq!(
        levels,
        [Level::Ok, Level::Warn, Level::Ok],
        "a row wears its state's hue"
    );
    let rows: Vec<String> = projects(&p)
        .into_iter()
        .map(|r| r.text.full().to_string())
        .collect();
    assert_eq!(
        rows,
        vec![
            "Projects: 4 in flight of 5",
            "agent-runtime at risk, 21/84 due 11-22, 4 run, 1 wait",
            "unity-core-playground on track, 1/71 due 11-22, 9 run",
        ]
    );
    assert!(lint(&rows), "{rows:#?}");
}

#[test]
fn a_busy_project_shortens_its_counts_so_waiting_still_shows() {
    let busy = project(&card("unity-core-playground", Some((1, 71)), 11, 1));
    assert_eq!(busy, "unity-core-playground 1/71 due 11-22, 11 run, 1 wait");
    // Only the name is cut, so the window survives a long one too.
    let long = project(&card(
        "unity-core-playground-extras-x",
        Some((1, 71)),
        11,
        1,
    ));
    assert_eq!(
        long,
        "unity-core-playground-... 1/71 due 11-22, 11 run, 1 wait"
    );
    let spaced = project(&card(&"word ".repeat(12), Some((1, 71)), 11, 1));
    assert!(
        spaced.ends_with("... 1/71 due 11-22, 11 run, 1 wait"),
        "{spaced}"
    );
    let waiting = project(&card("unity-core-playground", None, 0, 3));
    assert_eq!(waiting, "unity-core-playground no window, 3 waiting");
    for r in [&busy, &long, &spaced, &waiting] {
        assert!(r.chars().count() <= LINE_MAX, "{r}");
    }
    assert!(lint(&[busy, long, spaced, waiting]));
}

#[test]
fn projects_with_nothing_in_flight_is_one_line_and_no_cards_is_none() {
    let p = Projects {
        cards: vec![card("idle", None, 0, 0)],
        ..Projects::default()
    };
    let rows: Vec<String> = projects(&p)
        .into_iter()
        .map(|r| r.text.full().to_string())
        .collect();
    assert_eq!(rows, vec!["Projects: nothing in flight of 1"]);
    assert!(projects(&Projects::default()).is_empty());
}

#[test]
fn build_carries_the_projects_rows_last() {
    let s = state();
    let h = home::build(Some(&s), None, None, None, NOW);
    let p = Projects {
        cards: vec![card("agent-runtime", Some((21, 84)), 1, 0)],
        ..Projects::default()
    };
    let out = build(
        &h,
        &Inputs {
            state: &s,
            queue: None,
            infra: None,
            projects: Some(&p),
            merged: None,
            chain: None,
            now: NOW,
        },
    );
    assert_eq!(out.rows.last().unwrap().head, "projects");
    assert_eq!(texts(&out, "projects")[0], "Projects: 1 in flight of 1");
}

/// `comms-lint --channel phone` over `rows`, from the repo's own script and channels.
fn lint(rows: &[String]) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let mut lint = Command::new(format!("{root}/.local/bin/comms-lint"))
        .args(["--channel", "phone", "-"])
        .env(
            "COMMS_CHANNELS",
            format!("{root}/.config/comms-lint/channels.toml"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = lint.stdin.take().unwrap();
    stdin.write_all(rows.join("\n").as_bytes()).unwrap();
    drop(stdin);
    lint.wait().unwrap().success()
}

#[test]
fn the_rows_pass_the_phone_channel() {
    let (s, q) = (state(), queue_of(vec![(State::Running, "r1")]));
    let inf = infra(vec![("bench", bench())]);
    let rows: Vec<String> = phone(&s, Some(&q), Some(&inf))
        .rows
        .into_iter()
        .map(|r| r.text.full().to_string())
        .collect();
    assert!(lint(&rows), "{rows:#?}");
    // Negative control: a line past the budget fails, so the pass above means something.
    assert!(!lint(&["x ".repeat(80)]));
    // And so does one row past the line budget, since the widget clips at the bottom.
    assert!(!lint(&vec!["ok".to_string(); 15]));
}

#[test]
fn ages_read_at_a_glance() {
    assert_eq!(age(2400), "40m");
    assert_eq!(age(5 * 3600), "5h");
    assert_eq!(age(47 * 3600), "47h");
    assert_eq!(age(3 * 86400), "3d");
}

/// One shipped and one check in agent-runtime and one shipped in dotfiles, all at NOW.
fn done_queue() -> Queue {
    let mut q = queue_of(vec![]);
    let mut a = done_item("a", "agent-runtime", NOW);
    a.merged = Some("abc123".into());
    a.result = Some("landed".into());
    let mut c = done_item("c", ".dotfiles", NOW);
    c.merged = Some("def456".into());
    c.result = Some("landed".into());
    q.items.extend([a, done_item("b", "agent-runtime", NOW), c]);
    q
}

#[test]
fn the_done_card_and_the_done_section_are_one_count() {
    let (q, m) = (done_queue(), merged(85));
    let p = phone(&state(), Some(&q), None);
    assert_eq!(
        texts(&p, "done")[0],
        "Done today: 2 shipped, 1 check, 85 PRs merged"
    );
    let grid = crate::cards::grid(&crate::cards::Reads {
        queue: Some(Ok(&q)),
        merged: Some(&m),
        now: NOW,
        ..Default::default()
    });
    let c = grid
        .iter()
        .find(|c| c.tab == "done")
        .expect("the Done today card");
    assert_eq!(
        (c.tab, c.big.full(), c.unit.as_str(), c.level),
        ("done", "2", "shipped", Level::Ok)
    );
    let parts: Vec<_> = c
        .parts
        .iter()
        .map(|p| (p.label.full(), p.value.full()))
        .collect();
    assert_eq!(parts, [("PRs merged", "85"), ("Checks", "1")]);
    let rows: Vec<_> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.sub.full()))
        .collect();
    assert_eq!(
        rows,
        [
            ("unity-core-playground", "57 PRs"),
            ("dotfiles", "1 shipped, 28 PRs"),
            ("agent-runtime", "1 shipped, 1 check"),
        ]
    );
    assert!(c.error.is_none());
}

#[test]
fn a_done_source_not_read_is_a_dash_and_its_reason_never_a_zero() {
    let mut q = queue_of(vec![]);
    q.errors
        .push(crate::display::Shown::note("agent-queue list: boom"));
    let m = merged(3);
    let c = crate::cards::done(Done::read(Some(&q), Some(&m), NOW).as_ref(), None);
    // The headline is the items shipped, which were not read: the PRs merged are detail.
    assert_eq!((c.big.full(), c.level), ("-", Level::Nodata));
    let said = |l: &str| {
        c.parts
            .iter()
            .find(|p| p.label == l)
            .unwrap()
            .value
            .full()
            .to_string()
    };
    assert_eq!(
        (said("PRs merged"), said("Checks")),
        ("3".to_string(), crate::reading::NOT_READ.into())
    );
    assert!(c
        .error
        .as_ref()
        .is_some_and(|e| e.full().contains("agent-queue")));
    // No figure either, so waybar's D: reads -, never a zero (rule 6).
    assert!(!crate::widget_doc::figures(&[c]).contains_key("done_headline"));
    let c = crate::cards::done(Done::read(Some(&done_queue()), None, NOW).as_ref(), None);
    // The queue answered and the day-log did not: the headline stands, the PRs are a dash.
    assert_eq!((c.big.full(), c.level), ("2", Level::Warn));
    assert_eq!(
        c.parts
            .iter()
            .find(|p| p.label == "PRs merged")
            .unwrap()
            .value,
        crate::reading::NOT_READ
    );
    assert!(c
        .error
        .as_ref()
        .is_some_and(|e| e.full().contains("day-log")));
    let c = crate::cards::done(Done::read(None, None, NOW).as_ref(), None);
    assert_eq!(c.big, crate::reading::NO_DATA.to_uppercase());
}

#[test]
fn the_ci_card_reads_the_glance_the_ci_row_reads_and_health_keeps_the_vitals() {
    let up = metric(
        "x",
        json!({"host": "box", "name": "box-1", "state": "running"}),
        "1",
    );
    let inf = infra(vec![("runners", vec![up])]);
    let c = crate::cards::ci(&inf);
    assert_eq!((c.tab, c.title, c.link.href()), ("ci", "CI", "#ci".into()));
    let part = |l: &str| c.parts.iter().find(|p| p.label == l).unwrap();
    let running = &c.big;
    assert_eq!(*running, inf.ci.glance.busy.to_string());
    let up = &part("Runners up").value;
    assert_eq!(*up, inf.ci.glance.up_line());
    let ci = &texts(&phone(&state(), None, Some(&inf)), "ci")[0];
    assert!(
        ci.starts_with(&format!("CI: {running} running")) && ci.contains(&format!("{up} up")),
        "{ci} vs {running}, {up}"
    );
    let h = crate::cards::health(&inf);
    let vitals = crate::vitals::read(&inf).unwrap();
    assert_eq!(
        h.parts.iter().find(|p| p.label == "Vitals").unwrap().value,
        vitals.tally()
    );
    if !vitals.all_ok {
        assert_ne!(h.level, Level::Ok);
    }
}

#[test]
fn the_merged_read_keeps_its_parse_until_the_record_changes() {
    let dir = std::env::temp_dir().join(format!("hub-phone-merged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("day.json");
    let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    let write = |n: usize| {
        let prs = vec![json!({"project": "dotfiles"}); n];
        std::fs::write(&f, json!({ "merged": prs }).to_string()).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(at + std::time::Duration::from_secs(n as u64))
            .unwrap();
    };
    write(2);
    assert_eq!(merged_in(&f).map(|v| v.len()), Some(2));
    // Rewritten under the same time, the kept parse answers: no second parse.
    std::fs::write(&f, "not json").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&f)
        .unwrap()
        .set_modified(at + std::time::Duration::from_secs(2))
        .unwrap();
    assert_eq!(merged_in(&f).map(|v| v.len()), Some(2));
    // A new record is read again.
    write(3);
    assert_eq!(merged_in(&f).map(|v| v.len()), Some(3));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(merged_in(&f), None);
}
