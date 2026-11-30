use super::*;
use hub_core::costs::Eval;

fn costs() -> Costs {
    let s = |id: &str, h: &str, m: &str, usd: f64| hub_core::spend_history::Sess {
        sid: id.into(),
        usd,
        project: Some("dotfiles".into()),
        harness: Some(h.into()),
        origin: Some("interactive".into()),
        models: [(m.to_string(), usd)].into(),
        ..Default::default()
    };
    // at is 1970-01-12: the 7d cut reads the day before.
    let day = hub_core::spend_history::Day {
        date: "1970-01-11".into(),
        usd: 15.5,
        sessions: vec![
            s("aaaaaaaa1", "claude", "claude-opus-5-5", 12.5),
            s("bbbbbbbb2", "codex", "gpt-5.6-sol", 3.0),
        ]
        .into(),
        ..Default::default()
    };
    Costs {
        at: 1_000_000,
        spend_days: vec![day],
        evals: vec![Eval {
            model: "opus".into(),
            run_type: "claude".into(),
            harnesses: vec!["claude".into()],
            done: 5,
            landed: 3,
            landed_n: 4,
            priced: 3,
            cost_usd: 9.0,
            source: "list".into(),
            ..Eval::default()
        }],
        ..Costs::default()
    }
}

fn series(account: &str, name: &str, v: f64) -> hub_core::prom::Series {
    hub_core::prom::Series {
        labels: [
            ("__name__".to_string(), format!("claude_account_{name}")),
            ("account".to_string(), account.to_string()),
        ]
        .into(),
        value: Some(v),
        points: vec![],
    }
}

/// 2026-11-06's numbers: three accounts, 39 live, 3.3x over what the weeks carry.
fn burning() -> Costs {
    let mut all = vec![];
    for (n, live, used, gone, burn, sustain) in [
        ("main", 13.0, 33.0, 12.0, 1.51, 0.45),
        ("alt", 9.0, 55.0, 25.0, 1.04, 0.36),
        ("bnb", 17.0, 7.0, 1.0, 1.97, 0.56),
    ] {
        for (k, v) in [
            ("live_sessions", live),
            ("week_used_percent", used),
            ("week_gone_percent", gone),
            ("burn_points_per_hour", burn),
            ("sustain_points_per_hour", sustain),
            (
                "on_pace_idle_timestamp_seconds",
                1_000_000.0 + 36.0 * 3600.0,
            ),
            ("resets_timestamp_seconds", 1_000_000.0 + 80.0 * 3600.0),
        ] {
            all.push(series(n, k, v));
        }
    }
    for (k, v) in [
        ("five_hour_percent", 61.4),
        (
            "five_hour_resets_timestamp_seconds",
            1_000_000.0 + 2.0 * 3600.0,
        ),
        ("cost_24h_usd", 12.5),
    ] {
        all.push(series("main", k, v));
    }
    let mut age = series("", "textfile_age_seconds", 120.0);
    age.labels.remove("account");
    all.push(age);
    // claude-acct's fleet sum of the three accounts
    for (k, v) in [
        ("live_sessions", 39.0),
        ("burn_points_per_hour", 4.52),
        ("sustain_points_per_hour", 1.37),
        ("session_rate_points_per_hour", 0.116),
    ] {
        all.push(hub_core::prom::Series {
            labels: [("__name__".to_string(), format!("claude_fleet_{k}"))].into(),
            value: Some(v),
            points: vec![],
        });
    }
    let drip = hub_core::burn::Drip {
        hour: 15,
        day: 349,
        held: Some("fleet-assess says HOLD".into()),
    };
    Costs {
        burn: burn::build(&all, drip, 1_000_000),
        fleet_cost: fleet_block(),
        ..costs()
    }
}

fn fleet_block() -> FleetCost {
    FleetCost {
        usd: "$849".into(),
        cash: "$310".into(),
        burn: "$538".into(),
        as_of: Some(1_000_000),
        coverage: "71% of tokens estimated: 280 of 458 sessions have no cost telemetry".into(),
        unpriced: vec![
            "claude-sonnet-4-6: 32M tokens in 3 sessions not in the total, no billed sessions"
                .into(),
        ],
        foot: hub_core::fleet_cost::FOOT,
        ..FleetCost::default()
    }
}

/// A view with one inner tab shown.
#[test]
fn v_from_another_inner_tab_only_switches_until_spend_has_drawn_its_rows() {
    let mut v = on("limits");
    assert_eq!(
        v.fold(KeyCode::Char('v'), None, None),
        Some(Some("sessions"))
    );
    assert_eq!(
        (v.inner, v.sess_at),
        ("spend", 0),
        "the switch opens no session"
    );
    v.sess_n.set(3);
    v.fold(KeyCode::Char('v'), None, None);
    assert_eq!(v.sess_at, 1, "on Spend, v steps to the first session");
    assert_eq!(key_section(KeyCode::Char('w')), Some("table"));
    assert_eq!(key_section(KeyCode::Char('T')), Some("sections"));
    assert_eq!(key_section(KeyCode::Left), None);
}

fn on(inner: &'static str) -> CostsView {
    CostsView {
        inner,
        ..CostsView::default()
    }
}

fn screen_of(c: &Costs, v: &CostsView, w: usize) -> String {
    v.lines(c, Palette::default(), 1_000_000, w)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_spend_tile_names_its_nightly_days_and_a_window_with_none_says_so_never_zero() {
    let s = screen_of(&costs(), &CostsView::default(), 200);
    assert!(s.contains("7D $15.50 (1d to 01-11)"), "{s}");
    let none = Costs {
        spend_days: vec![],
        ..costs()
    };
    let s = screen_of(&none, &CostsView::default(), 200);
    assert!(s.contains("7D - no nightly day in 7d"), "{s}");
    assert!(!s.contains("7D $0.00"), "{s}");
}

#[test]
fn a_priced_share_that_rounds_to_nothing_reads_under_one_percent() {
    assert_eq!(
        [pct_text(0.0), pct_text(0.2), pct_text(0.5), pct_text(0.6)],
        ["0%", "<1%", "<1%", "1%"]
    );
}

#[test]
fn the_spend_table_opens_on_the_live_day_by_who_and_g_v_and_the_day_keys_drive_it() {
    use hub_core::spend_history::{build, Day, Sess};
    let sess = |sid: &str, usd: f64, origin: &str, project: &str| Sess {
        sid: sid.into(),
        usd,
        measured: usd,
        origin: Some(origin.into()),
        project: Some(project.into()),
        title: Some(format!("title {sid}")),
        ..Sess::default()
    };
    let snap = Day {
        date: "2026-11-09".into(),
        usd: 10.0,
        sessions: vec![sess("old", 10.0, "queue", "dotfiles")].into(),
        ..Day::default()
    };
    let live = Day {
        date: "24h".into(),
        usd: 100.0,
        sessions: vec![
            sess("a", 60.0, "queue", "dotfiles"),
            sess("b", 30.0, "shepherd", "dotfiles"),
            sess("c", 10.0, "queue", "bnb"),
        ]
        .into(),
        ..Day::default()
    };
    let c = Costs {
        live: Some(live),
        history: build(std::slice::from_ref(&snap), "2026-11-10"),
        spend_days: vec![snap],
        ..burning()
    };
    let mut v = on("spend");
    let page = |v: &CostsView| screen_of(&c, v, 80);
    let rows_after = |s: &str, head: &str| -> Vec<String> {
        s.lines()
            .skip_while(|l| !l.contains(head))
            .skip(3)
            .take(3)
            .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
            .collect()
    };
    let s = page(&v);
    assert!(
        s.contains("SPEND TABLE  last 24h: 3 sessions"),
        "the live last 24h is the default: {s}"
    );
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    assert_eq!(
        rows_after(&s, "SPEND TABLE"),
        ["total", "queue", "shepherd"],
        "the total row leads, groups ranked by cost: {s}"
    );
    // g cuts by project (the cut steps on each press).
    v.fold(KeyCode::Char('g'), None, None);
    let s = page(&v);
    assert_eq!(
        rows_after(&s, "SPEND TABLE"),
        ["total", "dotfiles", "bnb"],
        "{s}"
    );
    // v highlights a group row and V opens it: its sessions under the group's own total.
    v.fold(KeyCode::Char('v'), None, None);
    v.fold(KeyCode::Char('V'), None, None);
    let s = page(&v);
    assert!(
        s.contains("title a") && s.contains("title b") && !s.contains("title c"),
        "the opened group lists its sessions only: {s}"
    );
    // V with nothing highlighted is the total row: back to the groups.
    v.fold(KeyCode::Char('V'), None, None);
    let s = page(&v);
    assert!(!s.contains("title a"), "{s}");
    // the sessions cut keeps the total row above the sessions
    v.group = 4;
    let s = page(&v);
    let at = |n: &str| s.find(n).unwrap_or_else(|| panic!("{n} missing\n{s}"));
    assert!(at("total") < at("title a"), "{s}");
    v.group = 1;
    // on another inner tab `g` is left to the page (scroll to the top)
    let mut other = on("limits");
    assert_eq!(other.fold(KeyCode::Char('g'), None, None), None);
    assert_eq!(other.inner, "limits");
    // , leaves the live day for the newest snapshot, and . returns.
    v.fold(KeyCode::Char(','), None, None);
    let s = page(&v);
    assert!(s.contains("SPEND TABLE  2026-11-09: 1 sessions"), "{s}");
    v.fold(KeyCode::Char('.'), None, None);
    let s = page(&v);
    assert!(s.contains("SPEND TABLE  last 24h: 3 sessions"), "{s}");
}

#[test]
fn the_strip_is_the_first_line_spend_opens_on_the_fleet_figure_and_the_spend_table_and_arrows_switch(
) {
    let mut v = CostsView::default();
    let spend = screen_of(&burning(), &v, 80);
    let lines: Vec<&str> = spend.lines().collect();
    assert!(
        lines[0].starts_with("[Spend] Limits 1  Models") && lines[0].contains("<- -> switch"),
        "the strip is the first line, Spend first: {spend}"
    );
    let at = |head: &str| lines.iter().position(|l| l.trim_start().starts_with(head));
    let (fleet, table) = (at("FLEET 24H").unwrap(), at("SPEND TABLE").unwrap());
    assert!(
        fleet == 1 && fleet < table,
        "the fleet figure heads Spend, the one spend table next: {spend}"
    );
    assert!(spend.contains("window:") && !spend.contains("WHERE THE TOKENS GO"));
    assert!(v.key(KeyCode::Right));
    assert_eq!(v.inner, "limits");
    let limits = screen_of(&burning(), &v, 80);
    assert!(
        !limits.contains("FLEET 24H") && !limits.contains("SPEND TABLE"),
        "no fleet figure on Limits: {limits}"
    );
    assert!(limits.contains("BURN"));
    v.key(KeyCode::Right);
    v.key(KeyCode::Right);
    v.key(KeyCode::Right);
    assert_eq!(v.inner, "spend", "Right wraps past the last");
    v.key(KeyCode::Left);
    assert_eq!(v.inner, "budget", "Left wraps before the first");
    // Esc clears the view, not the inner tab shown.
    v.q = "x".into();
    v.key(KeyCode::Esc);
    assert_eq!(v.inner, "budget");
}

fn with_budget(age: i64) -> Costs {
    let f: hub_core::budget::File = serde_json::from_value(serde_json::json!({
            "schema": 2, "month": "2026-11", "as_of_epoch": 1_000_000 - age, "day": 11, "days": 30,
            "total": {"spent": 838.3, "projected": 1303.52, "caps": 1445.0},
            "needs": [],
            "by_project": [{"name": "unity-core-playground", "usd": 334.31}, {"name": "agent-runtime", "usd": 200.91},
                           {"name": "dotfiles", "usd": 118.82}, {"name": "notes-cockpit", "usd": 93.08},
                           {"name": "unattributed", "usd": 91.18}],
            "by_lane": [{"name": "queue", "usd": 175.02}, {"name": "interactive", "usd": 171.06}],
            "lines": [
                {"name": "max4", "kind": "subscription", "cap": 200.0, "spent": 200.0, "projected": 200.0,
                 "list_usd": 1125.54, "status": "ok", "note": ""},
                {"name": "lazer", "kind": "litellm", "paid_by": "lazer", "cap": 50.0, "spent": 228.12,
                 "projected": 228.12, "status": "over", "note": "past its $50 cap"},
                {"name": "do", "kind": "digitalocean", "lane": "infra", "spent": 77.71, "projected": 224.0, "status": "ok", "note": ""},
                {"name": "aws", "kind": "aws", "lane": "ci", "cap": 600.0, "spent": 112.95, "projected": 379.86,
                 "status": "ok", "note": "AWS's own forecast"},
                {"name": "github", "kind": "github", "lane": "ci", "status": "unread", "note": "gh: no answer"}
            ]
        }))
        .unwrap();
    Costs {
        at: 1_000_000,
        budget: hub_core::budget::build(&f, 1_000_000),
        ..Costs::default()
    }
}

#[test]
fn budget_leads_with_the_month_then_what_needs_a_look_then_the_bills_within_80_columns() {
    let c = with_budget(600);
    let screen = screen_of(&c, &on("budget"), 80);
    for l in screen.lines() {
        assert!(crate::fit::len(l) <= 80, "{l:?} is wider than 80");
    }
    let lines: Vec<&str> = screen.lines().collect();
    assert!(
        lines[0].contains("Budget 1"),
        "the strip counts it: {screen}"
    );
    let at = |head: &str| {
        lines
            .iter()
            .position(|l| l.starts_with(head))
            .unwrap_or(usize::MAX)
    };
    let (head, needs, bills) = (at("BUDGET"), at("NEEDS LOOK 1"), at("BILL "));
    assert!(
        head < needs && needs < bills && bills < lines.len(),
        "{screen}"
    );
    assert!(
        lines[head].contains("$838 so far") && lines[head].contains("~$1,304 by month end"),
        "{screen}"
    );
    assert!(
        lines[needs + 1].contains("github unread: gh: no answer"),
        "{screen}"
    );
    assert!(
        lines[bills + 1].starts_with("AGENTS"),
        "the agents group leads: {screen}"
    );
    assert!(
        lines[bills + 2].starts_with("  max4"),
        "a bill someone else pays is no bill here: {screen}"
    );
    assert!(
        !screen.contains("lazer"),
        "lazer over its cap is a Limits row: {screen}"
    );
    let (ci, infra) = (at("CI "), at("INFRA "));
    assert!(
        bills < ci && ci < at("  aws") && at("  aws") < infra && infra < at("  do"),
        "{screen}"
    );
    assert!(
        screen.contains("BY PROJECT  unity-core-playground $334"),
        "{screen}"
    );
    assert!(screen.contains("unattributed $91"), "{screen}");
    assert!(
        !screen.contains("FLEET 24H"),
        "the fleet figure is on Spend, not Budget"
    );
    // negative control: three hours old says STALE and needs a look for it
    let stale = screen_of(&with_budget(3 * 3600), &on("budget"), 80);
    assert!(
        stale.contains("STALE, as of") && stale.contains("NEEDS LOOK 2"),
        "{stale}"
    );
}

#[test]
fn a_section_starts_open_and_its_key_folds_it_and_the_fold_stays() {
    let mut v = on("spend");
    let open = sections_screen(&v, 80);
    assert!(open.lines().any(|l| l.starts_with("- SECTIONS")), "{open}");
    assert!(open.contains("All PRs"), "open shows the table: {open}");
    v.key(KeyCode::Char('e'));
    let shut = sections_screen(&v, 80);
    assert!(shut.lines().any(|l| l.starts_with("+ SECTIONS")), "{shut}");
    assert!(
        !shut.lines().any(|l| l.starts_with("- SECTIONS")),
        "negative control"
    );
    v.key(KeyCode::Char('x'));
    assert!(!v.sections_open, "a reset keeps the reader's fold");
    assert!(sections_screen(&v, 80).contains("+ SECTIONS"));
}

#[test]
fn an_amber_section_puts_its_count_on_its_inner_tab() {
    let mut c = burning();
    c.burn.level = "warn";
    let v = on("spend");
    let strip = screen_of(&c, &v, 80)
        .lines()
        .find(|l| l.contains("<- -> switch"))
        .unwrap()
        .to_string();
    assert!(
        strip.contains("Limits 1") && !strip.contains("Spend 1"),
        "{strip}"
    );
    c.burn.level = "ok";
    let strip = screen_of(&c, &v, 80);
    assert!(!strip.contains("Limits 1"), "no count at zero");
}

#[test]
fn a_link_a_key_or_a_section_word_opens_the_inner_tab_holding_it() {
    let mut v = CostsView::default();
    v.open("models");
    assert_eq!(v.inner, "models");
    v.open("burn");
    assert_eq!(v.inner, "limits");
    v.open("table");
    assert_eq!(v.inner, "spend");
    assert!(v.q.is_empty(), "an inner tab's name is no query");
    // an unknown word stays a query and leaves the tab
    v.open("nonsense");
    assert_eq!((v.inner, v.q.as_str()), ("spend", "nonsense"));
    // a table key brings the table up; a fold key for another tab's section switches there
    let mut v = CostsView::default();
    v.key(KeyCode::Char('b'));
    assert_eq!(v.inner, "spend");
    assert_eq!(
        v.fold(KeyCode::Char('y'), None, None),
        Some(None),
        "on its own tab, y folds the open history"
    );
    let mut v = on("limits");
    assert_eq!(v.fold(KeyCode::Char('y'), None, None), Some(Some("spend")));
    assert!(
        v.history_open && v.inner == "spend",
        "a switch opens the fold"
    );
    v.inner = "limits";
    assert_eq!(v.fold(KeyCode::Char('y'), None, None), Some(Some("spend")));
    assert!(v.history_open, "it was open, and the switch keeps it open");
    // On Spend, where Sections now sits, `e` folds it; from another tab it switches and opens.
    v.key(KeyCode::Char('e'));
    assert_eq!((v.sections_open, v.inner), (false, "spend"));
    v.inner = "limits";
    v.key(KeyCode::Char('e'));
    assert_eq!((v.sections_open, v.inner), (true, "spend"));
}

#[test]
fn history_is_a_headline_until_y_opens_its_rows_within_80_columns() {
    use hub_core::spend_history::{build, Day};
    let day = |d: &str, usd: f64| Day {
        date: d.into(),
        usd,
        estimated: usd / 4.0,
        ..Day::default()
    };
    let c = Costs {
        history: build(
            &[
                day("2026-10-30", 1102.0),
                day("2026-10-31", 1102.0),
                day("2026-11-01", 1579.0),
            ],
            "2026-11-02",
        ),
        ..burning()
    };
    let page = |v: &CostsView| {
        v.lines(&c, Palette::default(), 1_000_000, 80)
            .0
            .iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut v = on("spend");
    assert!(page(&v).contains("- SPEND  "), "it starts open");
    assert_eq!(v.fold(KeyCode::Char('y'), None, None), Some(None));
    let shut = page(&v);
    assert!(
        shut.contains(
            "+ SPEND  Nov $1,579/day vs Oct $1,102/day (+43%)   y: by period\n  11-01 $1,579"
        ),
        "{shut}"
    );
    assert!(shut.lines().all(|l| l.chars().count() <= 80), "{shut}");
    assert!(!shut.contains("vs prev"), "folded: {shut}");
    assert_eq!(v.fold(KeyCode::Char('y'), None, None), Some(Some("spend")));
    let open = page(&v);
    assert!(open.lines().all(|l| l.chars().count() <= 80), "{open}");
    assert!(open.contains("- SPEND  "), "{open}");
    assert!(
        open.contains("vs prev") && open.contains("$/session"),
        "{open}"
    );
    let row = |p: &str| {
        open.lines()
            .find(|l| l.trim_start().starts_with(p))
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row("2026-11 "),
        ["2026-11", "$1,579", "1", "$1,579", "-", "+43%", "25%"]
    );
    assert_eq!(
        row("2026 "),
        ["2026", "$3,783", "3", "$1,261", "-", "-", "25%"]
    );
    assert_eq!(
        row("10-31"),
        ["10-31", "$1,102", "1", "$1,102", "-", "+0%", "25%"]
    );
}

#[test]
fn spend_charts_the_days_and_ranks_the_picked_days_sessions_by_session_within_80_columns() {
    use hub_core::spend_history::{build, Day, Sess};
    let sess = |sid: &str, usd: f64, title: &str| Sess {
        sid: sid.into(),
        usd,
        measured: usd,
        origin: Some("runner".into()),
        title: Some(title.into()),
        ..Sess::default()
    };
    let days = vec![
        Day {
            date: "2026-11-07".into(),
            usd: 30.0,
            sessions: vec![sess("a", 20.0, "dream"), sess("b", 10.0, "shepherd")].into(),
            ..Day::default()
        },
        // 11-08 has no snapshot: a gap, not a $0 bar.
        Day {
            date: "2026-11-09".into(),
            usd: 100.0,
            estimated: 40.0,
            sessions: vec![sess("b", 5.0, "shepherd"), sess("c", 90.0, "big run")].into(),
            ..Day::default()
        },
    ];
    let c = Costs {
        history: build(&days, "2026-11-10"),
        spend_days: days,
        ..burning()
    };
    let page = |v: &CostsView| {
        v.lines(&c, Palette::default(), 1_000_000, 80)
            .0
            .iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut v = on("spend");
    v.group = 4;
    let s = page(&v);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    assert!(s.contains("$/DAY, LAST 30 DAYS"), "{s}");
    let base = s
        .lines()
        .rev()
        .find(|l| l.starts_with("        ") && l.contains('.'))
        .unwrap();
    assert!(
        base.trim_end().ends_with(". \u{2588}"),
        "11-08 is a gap beside 11-09: {base:?}"
    );
    assert!(
        s.contains("2026-11-09: $100 ($60 billed, $40 estimated), 2 sessions"),
        "{s}"
    );
    let ranked: Vec<&str> = s
        .lines()
        .filter(|l| l.starts_with("big run") || l.starts_with("shepherd"))
        .collect();
    assert!(
        ranked[0].starts_with("big run") && ranked[0].contains("$90") && ranked[0].contains("90%"),
        "{s}"
    );
    assert_eq!(
        v.fold(KeyCode::Char(','), None, None),
        Some(Some("sessions"))
    );
    let s = page(&v);
    assert!(s.contains("2026-11-08: no figure"), "{s}");
    assert!(
        s.contains("SPEND TABLE  2026-11-08: no session rows"),
        "the picked day stays picked, and says it has no rows: {s}"
    );
    v.fold(KeyCode::Char(','), None, None);
    let s = page(&v);
    assert!(s.contains("SPEND TABLE  2026-11-07: 2 sessions"), "{s}");
    v.fold(KeyCode::Char('v'), None, None);
    v.fold(KeyCode::Char('v'), None, None);
    let s = page(&v);
    let line = s.lines().find(|l| l.contains("in 30 days")).expect(&s);
    assert!(
        line.trim_start().starts_with("shepherd") && line.contains("$15 in 30 days"),
        "both days the session ran: {line}"
    );
}

#[test]
fn the_fleet_figure_leads_spend_and_burn_leads_limits_all_in_80_columns() {
    let page = |v: CostsView| {
        v.lines(&burning(), Palette::default(), 1_000_000, 80)
            .0
            .iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (spend, limits) = (page(CostsView::default()), page(on("limits")));
    assert!(
        spend.starts_with("[Spend] Limits 1  Models")
            && spend
                .lines()
                .nth(1)
                .unwrap()
                .starts_with("FLEET 24H about $849  API cash $310  sub burn $538  as of "),
        "{spend}"
    );
    assert!(
        limits.lines().nth(1).unwrap().starts_with("BURN"),
        "{limits}"
    );
    let s = format!("{spend}\n{limits}");
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    let burn = s.lines().find(|l| l.starts_with("BURN")).unwrap();
    assert!(
        burn.starts_with("BURN  4.5 pts/h vs 1.4 sustainable, 3.3x, 39 live"),
        "{s}"
    );
    assert!(s.contains("DRIP  15 started in 1h, 349 in 24h"), "{s}");
    assert!(s.contains("dispatch held -> 5 Sessions"), "{s}");
    assert!(
        s.contains("BACK ON PACE  at this burn: not before the reset; if idle: all by"),
        "{s}"
    );
    assert!(
        s.contains("bnb") && s.contains("1.97") && s.contains("after reset"),
        "{s}"
    );
    assert!(
        !limits.contains("window:") && !limits.contains("7D "),
        "the spend tiles are on Spend, not Limits"
    );
    // a narrow pane wraps the headline between clauses instead of cutting its last one
    let narrow = on("limits")
        .lines(&burning(), Palette::default(), 1_000_000, 50)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        narrow.contains("3.3x, 39 live\n      carries ~11\n"),
        "{narrow}"
    );
    // every term on the section is defined under it, wrapped to the width
    for t in ["pts/h: ", "GONE: ", "AT BURN: ", "IF IDLE: ", "$24H: "] {
        assert!(s.contains(t), "{t} undefined: {s}");
    }
    // and every term the legend defines, bar the headline's unit, is a column the table prints
    let wide = on("limits")
        .lines(&burning(), Palette::default(), 1_000_000, 400)
        .0
        .iter()
        .map(crate::fit::plain)
        .find(|l| l.trim_start().starts_with("SOURCE"))
        .unwrap();
    for (t, _) in burn::LEGEND.iter().filter(|(t, _)| *t != "pts/h") {
        assert!(wide.contains(t), "{t} is not a column: {wide}");
    }
}

#[test]
fn a_burn_row_carries_the_five_hour_window_and_the_days_dollars() {
    let at = |w| {
        on("limits")
            .lines(&burning(), Palette::default(), 1_000_000, w)
            .0
            .iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
    };
    let wide = at(200);
    let head = wide.iter().find(|l| l.starts_with("SOURCE")).unwrap();
    for col in ["5H", "5H RESETS", "$24H"] {
        assert!(head.contains(col), "{col} missing from {head}");
    }
    let main = wide.iter().find(|l| l.starts_with("main")).unwrap();
    let five = crate::fmt::clock(1_000_000 + 2 * 3600, 1_000_000);
    assert!(
        main.contains("61%") && main.contains(&five) && main.contains("$12.50"),
        "{main}"
    );
    let bnb = wide.iter().find(|l| l.starts_with("bnb")).unwrap();
    assert!(!bnb.contains('$'), "no figure is no dollars: {bnb}");
    // Narrow, $24H is the first to go and the 5h window stays.
    let narrow = at(100);
    let head = narrow.iter().find(|l| l.starts_with("SOURCE")).unwrap();
    assert!(!head.contains("$24H") && head.contains("5H"), "{head}");
}

#[test]
fn the_token_folds_sit_under_burn_and_a_link_opens_them_where_the_page_says() {
    let mut c = burning();
    c.tokens = Some(Default::default());
    let mut v = CostsView::default();
    v.open("tokens");
    assert_eq!((v.tokens.open, v.q.as_str()), (Some(true), ""));
    assert_eq!(
        v.inner, "models",
        "a section's name opens the inner tab holding it"
    );
    v.open("langfuse");
    v.open("burn");
    assert_eq!(
        (v.langfuse, v.q.as_str()),
        (Some(true), ""),
        "a section is no query"
    );
    // Each inner tab's sections: together every Costs section has its anchor, in the
    // layout's order.
    let mut names: Vec<&str> = vec![];
    let mut pages = std::collections::HashMap::new();
    for i in layout::resolve("costs").unwrap().inner {
        v.inner = i.id;
        let (l, at) = v.lines(&c, Palette::default(), 1_000_000, 100);
        let l: Vec<String> = l.iter().map(crate::fit::plain).collect();
        names.extend(at.iter().map(|a| a.0));
        for (sec, n) in &at {
            pages.insert(*sec, l.get(*n).cloned().unwrap_or_default());
        }
    }
    assert_eq!(
        names,
        hub_core::layout::resolve("costs").unwrap().sections,
        "every Costs section has its anchor, in the layout's order"
    );
    assert!(pages["burn"].starts_with("BURN"), "{pages:#?}");
    assert!(
        pages["tokens"].starts_with("- WHERE THE TOKENS GO"),
        "{pages:#?}"
    );
    assert!(
        pages["langfuse"].starts_with("- WHAT LANGFUSE SEES"),
        "{pages:#?}"
    );
    assert!(pages["totals"].starts_with("FLEET 24H"), "{pages:#?}");
    assert!(
        pages["sessions"].trim_start().starts_with("SPEND TABLE"),
        "{pages:#?}"
    );
    assert!(pages["table"].starts_with("window:"), "{pages:#?}");
    assert!(pages["budget"].starts_with("BUDGET"), "{pages:#?}");
}

fn with_sections() -> Costs {
    let out = r#"{"days":7,"all":{"prs":598,"gated":460,"with_session":339,"first_try":0.515,"reds_per_pr":0.976,"gate_min_per_pr":144.7,"gate_h":1109,"green_lost":116,"cost_per_pr":7.33,"tokens_per_pr":14030412,"work_min_per_pr":34.4},
          "sections":[
            {"section":"Assets/Playground/Tests","prs":417,"gated":399,"with_session":209,"first_try":0.484,"reds_per_pr":1.065,"gate_min_per_pr":155.6,"gate_h":1035,"green_lost":107,"cost_per_pr":6.96,"tokens_per_pr":13026570,"work_min_per_pr":36.2},
            {"section":"docs","prs":472,"gated":369,"with_session":272,"first_try":0.45,"reds_per_pr":1.127,"gate_min_per_pr":162.9,"gate_h":1002,"green_lost":103,"cost_per_pr":7.69,"tokens_per_pr":14771869,"work_min_per_pr":35.7}]}"#;
    Costs {
        sections: hub_core::sections::parse(out).unwrap(),
        ..costs()
    }
}

fn sections_screen(v: &CostsView, w: usize) -> String {
    v.lines(&with_sections(), Palette::default(), 1_000_000, w)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn sections_fold_to_a_headline_on_e_and_open_all_prs_leads_both_caveats_show() {
    let mut v = on("spend");
    v.key(KeyCode::Char('e'));
    let s = sections_screen(&v, 80);
    assert!(
        s.contains("+ SECTIONS  598 PRs in 7d, 52% first try"),
        "{s}"
    );
    assert!(!s.contains("All PRs"), "folded: no table\n{s}");
    v.key(KeyCode::Char('e'));
    let s = sections_screen(&v, 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    let at = |n: &str| s.find(n).unwrap_or_else(|| panic!("{n} missing\n{s}"));
    assert!(at("All PRs") < at("Assets/Playground/Tests") && at("Tests") < at("docs"));
    assert!(s.contains("counts in every section it touches"), "{s}");
    assert!(
        s.contains("only the PRs a session claims (339 of 598"),
        "{s}"
    );
}

#[test]
fn t_sorts_the_sections_by_each_column_and_t_flips_it() {
    let mut v = on("models");
    v.key(KeyCode::Char('t'));
    assert_eq!(v.ssort, "section");
    // Descending by name: docs before Assets, All PRs still first.
    let s = sections_screen(&v, 80);
    assert!(s.find("All PRs").unwrap() < s.find("docs").unwrap(), "{s}");
    assert!(
        s.find("docs").unwrap() < s.find("Assets/Playground/Tests").unwrap(),
        "{s}"
    );
    v.key(KeyCode::Char('T'));
    let s = sections_screen(&v, 80);
    assert!(
        s.find("Assets/Playground/Tests").unwrap() < s.find("docs").unwrap(),
        "{s}"
    );
    assert!(
        s.contains("section ^"),
        "the header says its direction\n{s}"
    );
    assert!(!v.key(KeyCode::Char('r')), "r stays the page's refresh");
    v.key(KeyCode::Char('x'));
    assert!(
        v.ssort.is_empty() && v.sections_open,
        "x clears the sort, keeps the fold"
    );
}

#[test]
fn esc_clears_a_sections_sort_t_starts_each_column_descending_and_a_link_opens_it() {
    let mut v = CostsView::default();
    v.key(KeyCode::Char('t'));
    v.key(KeyCode::Char('T'));
    assert!(!v.is_default());
    v.key(KeyCode::Char('t'));
    assert!(!v.sasc, "the next column starts descending");
    assert!(v.key(KeyCode::Esc) && v.ssort.is_empty() && !v.sasc);
    let mut v = CostsView::default();
    v.open("sections&ssort=prs&sdir=asc");
    assert!(v.sections_open && v.ssort == "prs" && v.sasc && v.q.is_empty());
}

#[test]
fn a_narrow_screen_never_drops_the_sorted_column() {
    let mut v = CostsView::default();
    v.open("sections&ssort=tokens_per_pr");
    let s = sections_screen(&v, 60);
    assert!(s.contains("tokens/PR v"), "{s}");
}

#[test]
fn no_claude_acct_data_says_so_and_still_shows_the_spend() {
    let mut c = costs();
    c.burn = burn::build(&[], Default::default(), 1_000_000);
    let s = on("limits")
        .lines(&c, Palette::default(), 1_000_000, 80)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(s.contains("\nBURN  no data from claude-acct"), "{s}");
    assert!(screen(&on("spend"), 80).contains("window:"));
}

fn screen(v: &CostsView, w: usize) -> String {
    v.lines(&costs(), Palette::default(), 1_000_000, w)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>()
        .join("\n")
}

fn paced() -> Costs {
    use hub_core::settings::{Allowance, KeyRow, Schedule, View};
    let row = |value: &str, state: &'static str, by: &str, can_end| Schedule {
        value: value.into(),
        from: "-".into(),
        until: "-".into(),
        by: by.into(),
        state,
        start: None,
        can_end,
    };
    let mut c = burning();
    c.pace = View {
        error: None,
        allowance: Some(Allowance {
            key: "pace.BURN_OVER_PCT",
            in_force: "400%".into(),
            source: "window to Tue 22:00".into(),
            default: "200%".into(),
            level: "warn",
            lagging: false,
            max: Some(1000.0),
            allowed: Some(5.5),
            sustain: Some(1.37),
            burn: Some(4.52),
            spare: Some(3),
            as_of: Some(1_000_000 - 120),
            window_max_days: Some(7),
            note: "Loosens only committed.",
            rows: vec![
                row("400", "In force", "agent-web", true),
                row("200", "Default", "config file", false),
            ],
        }),
        keys: vec![
            KeyRow {
                key: "pace.BURN_OVER_PCT".into(),
                value: "400".into(),
                source: "window to Tue 22:00".into(),
                default: "200".into(),
                range: "0 to 1000".into(),
            },
            KeyRow {
                key: "pace.RESERVE_PCT".into(),
                value: "10".into(),
                source: "default".into(),
                default: "10".into(),
                range: "0 to 50".into(),
            },
        ],
    };
    c
}

#[test]
fn limits_shows_the_allowance_with_its_schedule_and_every_pace_key_read_only() {
    let s = screen_of(&paced(), &on("limits"), 100);
    assert!(s.lines().all(|l| l.chars().count() <= 100), "{s}");
    let at = |n: &str| s.find(n).unwrap_or_else(|| panic!("{n} missing\n{s}"));
    assert!(
        at("BURN  ") < at("ALLOWANCE  400% (window to Tue 22:00), default 200%")
            && at("ALLOWANCE  400%") < at("PACE CONFIG  2 keys")
            && at("PACE CONFIG") < at("CONSUMERS"),
        "burn, allowance, pace config, consumers\n{s}"
    );
    assert!(
        s.contains("4.52/h now against 1.37/h sustainable and 5.50/h allowed, 3 spare sessions"),
        "{s}"
    );
    assert!(s.contains("In force") && s.contains("agent-web"), "{s}");
    assert!(
        s.contains("pace.RESERVE_PCT") && s.contains("RANGE") && s.contains("0 to 1000"),
        "{s}"
    );
    assert!(s.contains("Set or end a window in agent-web"), "{s}");
}

#[test]
fn a_figure_from_before_the_change_says_so_and_the_verdict_is_the_views_not_the_burns() {
    let mut c = paced();
    if let Some(a) = c.pace.allowance.as_mut() {
        a.lagging = true;
    }
    let s = screen_of(&c, &on("limits"), 200);
    assert!(
        s.contains("figures are for the allowance before this one"),
        "{s}"
    );
    // the control: in step, the plain line
    let s = screen_of(&paced(), &on("limits"), 200);
    assert!(s.contains("claude-acct wrote the figures"), "{s}");
    assert!(!s.contains("before this one"), "{s}");
}

#[test]
fn an_unreadable_pace_config_says_why_in_both_sections() {
    let mut c = paced();
    c.pace = hub_core::settings::view(Err("settings: boom".into()), &c.burn);
    let s = screen_of(&c, &on("limits"), 100);
    assert!(s.contains("ALLOWANCE  settings: boom"), "{s}");
    assert!(s.contains("PACE CONFIG  settings: boom"), "{s}");
}

#[test]
fn the_model_cut_fits_80_columns_with_its_evaluation() {
    let s = screen(&on("spend"), 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    assert!(s.contains("[model]") && s.contains("[7d]"), "{s}");
    assert!(s.contains("LANDED") && s.contains("0.75"), "{s}");
    assert!(s.contains("opus-5-5") && s.contains("$12.50"), "{s}");
}

#[test]
fn the_direct_line_shows_what_direct_cannot_see_and_the_pool_is_no_tile() {
    let mut c = costs();
    c.spend_days[0].unpriced = vec![hub_core::spend_history::Sess {
        sid: "oc-direct".into(),
        provider: Some("lazer".into()),
        tokens: Some(900.0),
        ..Default::default()
    }]
    .into();
    let s = screen_of(&c, &on("spend"), 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    let direct = s.lines().find(|l| l.starts_with("DIRECT")).unwrap();
    assert!(direct.contains("$0.00 +1 unpriced"), "{s}");
    assert!(direct.ends_with(hub_core::costs::DIRECT_NOTE), "{s}");
    // the pool is a Burn row and its keys Consumers rows, never a line of their own
    assert!(
        !s.lines()
            .any(|l| l.starts_with("LAZER") || l.starts_with("GLM") || l.contains("RESERVE $")),
        "{s}"
    );
    let s = screen(&CostsView::default(), 80);
    assert!(!s.contains("unpriced"), "{s}");
}

#[test]
fn burn_points_at_consumers_for_the_keys_under_a_pool() {
    let mut all = vec![];
    for (n, kind, used) in [
        ("lazer", "litellm-team", 90.0),
        ("reserve", "litellm-key", 96.0),
    ] {
        for (k, v) in [("week_used_percent", used), ("paced", 0.0)] {
            let mut s = series(n, k, v);
            s.labels.insert("kind".into(), kind.into());
            all.push(s);
        }
    }
    let mut parent = series("reserve", "parent", 1.0);
    parent.labels.insert("kind".into(), "litellm-key".into());
    parent.labels.insert("parent".into(), "lazer".into());
    all.push(parent);
    let mut age = series("", "textfile_age_seconds", 120.0);
    age.labels.remove("account");
    all.push(age);
    let c = Costs {
        burn: burn::build(&all, Default::default(), 1_000_000),
        ..costs()
    };
    let shut = screen_of(&c, &on("limits"), 200);
    let shut: Vec<&str> = shut.lines().collect();
    assert!(
        shut.iter().any(|l| l.starts_with("lazer")),
        "the pool is a row: {shut:?}"
    );
    assert!(
        !shut.iter().any(|l| l.starts_with("reserve")),
        "the key is not: {shut:?}"
    );
    assert!(
        shut.iter().any(
            |l| l.starts_with("KEYS  1 in lazer, 0 live, tightest reserve 96%")
                && l.ends_with("rows in Consumers (K)")
        ),
        "{shut:?}"
    );
}

#[test]
fn consumers_starts_open_and_k_still_folds_it() {
    assert!(consumers_open(None));
    assert!(
        !consumers_open(Some(false)),
        "negative control: the reader's fold wins"
    );
}

/// The gateway as `claude-acct gateway` writes it: a capped low pool and a must core team.
fn gateway_read(confs: serde_json::Value) -> hub_core::gateway::Read {
    let snapshot = serde_json::from_value(serde_json::json!({
            "at": 1_000_000 - 600,
            "teams": [
                {"alias": "lazer-core", "spend": 0.5, "max_budget": 200.0, "priority": "must", "budget_duration": "1mo"},
                {"alias": "lazer-pool", "spend": 228.0, "max_budget": 50.0, "priority": "low", "budget_duration": "1mo"}
            ],
            "keys": [
                {"alias": "comms-triage", "team": "lazer-core", "spend": 0.02, "max_budget": 25.0, "budget_duration": "30d", "models": ["fast"], "priority": "must"},
                {"alias": "claude-reserve", "team": "lazer-pool", "spend": 92.0, "max_budget": 100.0, "budget_duration": "30d", "models": ["claude-sonnet-5"], "priority": "low"}
            ],
            "sources": [{"name": "codex", "kind": "codex", "reserve": 30, "priority": "low"}],
            "aliases": {"fast": "fast (gpt-oss-120b)"},
            "fallbacks": {"fast (gpt-oss-120b)": ["assist (gemini-flash)"]}
        }))
        .unwrap();
    hub_core::gateway::Read {
        snapshot: Some(snapshot),
        confs: serde_json::from_value(confs).unwrap(),
        errors: vec![],
    }
}

fn gateway_conf(name: &str, key: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name, "enabled": true, "priority": "must", "harness": "raw", "model": "fast",
        "route": "gateway-fast", "route_transport": "openai-compatible", "route_model": "fast",
        "route_key": key
    })
}

#[test]
fn green_consumers_start_open_and_k_folds_them_to_their_headline() {
    let c = Costs {
        consumers: gateway_read(serde_json::json!([gateway_conf(
            "version-summary",
            "rbw:litellm_comms_triage_key"
        )])),
        ..costs()
    };
    let mut v = on("limits");
    let open = screen_of(&c, &v, 80);
    assert_eq!(v.fold(KeyCode::Char('K'), None, Some("ok")), Some(None));
    let shut = screen_of(&c, &v, 80);
    let head = shut
        .lines()
        .find(|l| l.starts_with("+ CONSUMERS  "))
        .unwrap_or_else(|| panic!("{shut}"));
    assert!(head.contains("2 consumers: must 1, low 1"), "{shut}");
    assert!(!shut.contains("CONSUMER "), "folded, no table: {shut}");
    let mut linked = on("limits");
    linked.open("consumers");
    assert_eq!(
        screen_of(&c, &linked, 80),
        open,
        "`hub --tab 'costs consumers'` opens it"
    );
    assert!(open.lines().all(|l| l.chars().count() <= 80), "{open}");
    assert!(open.contains("- CONSUMERS  "), "{open}");
    let row = open
        .lines()
        .find(|l| l.starts_with("version-summary"))
        .unwrap_or_else(|| panic!("{open}"));
    assert!(row.contains("must") && row.contains("ok"), "{row}");
    assert!(open.contains("aliases: fast -> gpt-oss-120b"), "{open}");
    let legend: Vec<&str> = open
        .lines()
        .skip_while(|l| !l.starts_with("PRI: "))
        .collect();
    assert!(
        legend
            .join(" ")
            .contains("or the plan's week used. FALLBACK:"),
        "the legend wraps, never clips: {open}"
    );
}

#[test]
fn a_must_runner_on_the_low_pool_is_a_red_mismatch_that_starts_open_in_80_columns() {
    let c = Costs {
        consumers: gateway_read(serde_json::json!([
            gateway_conf("version-summary", "rbw:litellm_comms_triage_key"),
            gateway_conf("nightly-thing", "rbw:litellm_claude_reserve_key"),
        ])),
        ..costs()
    };
    let s = screen_of(&c, &on("limits"), 80);
    assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
    assert!(s.contains("- CONSUMERS  1 MISMATCH | "), "{s}");
    let lines: Vec<&str> = s.lines().collect();
    let header = lines
        .iter()
        .position(|l| l.starts_with("CONSUMER "))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(
        lines[header + 1].starts_with("nightly-thing")
            && lines[header + 1].contains("MISMATCH: lazer-pool"),
        "a MISMATCH leads: {s}"
    );
    assert!(
        c.burn.keys.is_none() && !s.contains("KEYS  "),
        "no keys, no pointer"
    );
}

#[test]
fn a_dollar_source_is_a_burn_row_with_its_kind_dollars_and_reserve() {
    let mut all = vec![];
    let mut kinded = |n: &str, kind: &str, k: &str, v: f64| {
        let mut s = series(n, k, v);
        s.labels.insert("kind".into(), kind.into());
        all.push(s);
    };
    for (k, v) in [
        ("week_used_percent", 41.0),
        ("usd_used", 41.0),
        ("usd_budget", 100.0),
        ("reserve_percent", 15.0),
        ("paced", 0.0),
        ("burn_points_per_hour", 9.0),
        ("sustain_points_per_hour", 1.0),
    ] {
        kinded("reserve", "litellm-key", k, v);
    }
    for (k, v) in [
        ("week_used_percent", 1.0),
        ("week_gone_percent", 14.0),
        ("reserve_percent", 5.0),
    ] {
        kinded("codex", "codex", k, v);
    }
    let mut pool = series("reserve", "parent", 1.0);
    pool.labels.insert("kind".into(), "litellm-key".into());
    pool.labels.insert("parent".into(), "lazer".into());
    all.push(pool);
    let mut age = series("", "textfile_age_seconds", 120.0);
    age.labels.remove("account");
    all.push(age);
    let c = Costs {
        burn: burn::build(&all, Default::default(), 1_000_000),
        ..costs()
    };
    let wide = on("limits")
        .lines(&c, Palette::default(), 1_000_000, 200)
        .0
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>();
    let head = wide.iter().find(|l| l.starts_with("SOURCE")).unwrap();
    for col in ["KIND", "RESERVE", "BAR"] {
        assert!(head.contains(col), "{col} missing from {head}");
    }
    assert!(!head.contains("POOL"), "nesting says it now: {head}");
    let row = wide.iter().find(|l| l.starts_with("reserve")).unwrap();
    assert!(
        row.contains("litellm-key") && row.contains("41% $41/$100"),
        "{row}"
    );
    assert!(row.contains("15%"), "{row}");
    assert!(row.contains("[#####.....]"), "41% rounds up: {row}");
    // negative control: a dollar budget has no pace line, so its 9 pts/h burn is not printed
    assert!(!row.contains("9.00") && !row.contains("on pace"), "{row}");
    let codex = wide.iter().find(|l| l.starts_with("codex")).unwrap();
    assert!(
        codex.contains("codex") && codex.contains("5%") && codex.contains("14%"),
        "{codex}"
    );
}

#[test]
fn the_keys_step_the_cut_the_window_and_the_sort() {
    let mut v = CostsView::default();
    assert!(v.key(KeyCode::Char('b')));
    assert_eq!(v.by, "harness");
    v.key(KeyCode::Char('B'));
    v.key(KeyCode::Char('B'));
    assert_eq!(v.by, "session");
    v.key(KeyCode::Char('w'));
    assert_eq!(v.window, "30d");
    v.key(KeyCode::Char('s'));
    assert_eq!(v.sort, "session");
    v.key(KeyCode::Char('S'));
    assert!(v.asc);
    assert!(!v.key(KeyCode::Char('r')), "r is the page's refresh");
    v.key(KeyCode::Char('x'));
    assert!(v.is_default() && v.by == "session", "x keeps the cut");
}

#[test]
fn a_typed_query_filters_and_one_with_no_match_says_so() {
    let mut v = CostsView::default();
    v.key(KeyCode::Char('/'));
    for c in "harness:codex".chars() {
        assert!(v.key(KeyCode::Char(c)), "q types, it does not quit");
    }
    v.key(KeyCode::Enter);
    let s = screen(&v, 80);
    assert!(s.contains("gpt-5.6-sol") && !s.contains("opus-5-5"), "{s}");
    v.q = "harness:nope".into();
    assert!(screen(&v, 80).contains("nothing matches the query"));
}

#[test]
fn a_link_names_the_cut_window_and_query() {
    let mut v = CostsView::default();
    v.open("by=runner&w=24h");
    assert_eq!((v.by, v.window), ("runner", "24h"));
    v.open("project 30d harness:codex");
    assert_eq!(
        (v.by, v.window, v.q.as_str()),
        ("project", "30d", "harness:codex")
    );
}
