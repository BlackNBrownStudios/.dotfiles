use super::*;

fn fixture() -> Vec<Card> {
    let mut cards = vec![
        Card::reading("trader", "Trader"),
        Card::reading("ci", "CI"),
        Card::reading("projects", "Projects"),
        Card::reading("needs", "Needs you"),
        Card::reading("health", "Health"),
    ];
    for (i, card) in cards.iter_mut().enumerate() {
        card.big = Shown::note(&i.to_string());
        card.level = [Level::Ok, Level::Red, Level::Warn, Level::Nodata, Level::Ok][i];
    }
    cards.push(crate::cards::providers(&crate::providers::parse(
        1,
        r#"[{"name":"GitHub","state":"incident","incidents":[{"name":"Actions","impact":"critical"}]}]"#,
        10,
    )));
    cards.push(crate::cards::flow(
        &crate::flow::tests::rail::fixture(),
        Some(0),
    ));
    cards
}

#[test]
fn bar_pills_follow_waybar_order_and_keep_the_source_values_and_levels() {
    let cards = fixture();
    let bar = crate::cards::bar(&cards);
    let flow = cards.iter().find(|c| c.tab == "flow").unwrap();
    let sources = [
        ("Health", "4", Level::Ok),
        ("Providers", "1", Level::Red),
        ("Inbox", flow.parts[0].value.full(), flow.parts[0].level),
        ("Needs you", "3", Level::Nodata),
        ("Projects", "2", Level::Warn),
        ("Up next", flow.parts[2].value.full(), flow.parts[2].level),
        ("Running", flow.parts[3].value.full(), flow.parts[3].level),
        ("CI", "1", Level::Red),
        (
            "Done today",
            flow.parts[5].value.full(),
            flow.parts[5].level,
        ),
        ("Trader", "0", Level::Ok),
    ];
    let pills: Vec<_> = bar
        .parts
        .iter()
        .map(|p| (p.label.full(), p.value.full(), p.level))
        .collect();
    assert_eq!(pills, sources);
    assert_eq!(bar.level, Level::Red);
    assert!(bar.big.is_empty() && bar.bar.is_empty() && bar.lists.is_empty());
    assert!(bar.error.is_none());
    let all = with_bar(cards);
    assert_eq!(all.last().unwrap(), &bar);
    assert!(site(&all, "agents").iter().all(|c| c.tab != "bar"));
}

#[test]
fn an_errored_bar_source_is_question_mark_at_warn_including_each_flow_stage() {
    for tab in [
        "health",
        "providers",
        "needs",
        "flow",
        "projects",
        "ci",
        "trader",
    ] {
        let mut cards = fixture();
        let source = cards.iter_mut().find(|c| c.tab == tab).unwrap();
        source.error = Some(Shown::note("source did not answer"));
        source.level = Level::Ok;
        let title = source.title;
        let bar = crate::cards::bar(&cards);
        let labels: &[&str] = match tab {
            "flow" => &["Inbox", "Up next", "Running", "Done today"],
            _ => &[title],
        };
        for label in labels {
            let p = bar.parts.iter().find(|p| p.label == *label).unwrap();
            assert_eq!((p.value.full(), p.level), ("?", Level::Warn), "{tab}");
        }
    }
}

#[test]
fn bar_keeps_every_pill_when_sources_are_still_reading() {
    let mut cards = fixture();
    *cards.last_mut().unwrap() = Card::reading("flow", "Flow");
    let bar = crate::cards::bar(&cards);
    assert_eq!(bar.parts.len(), 10);
    for label in ["Inbox", "Up next", "Running", "Done today"] {
        let p = bar.parts.iter().find(|p| p.label == label).unwrap();
        assert_eq!((p.value.full(), p.level), ("?", Level::Warn));
    }
}

#[test]
fn bar_is_the_last_order_entry_and_no_grid_card() {
    let g = grid(&Reads::default());
    let tabs: Vec<_> = g.iter().map(|c| c.tab).collect();
    let own = |c: &&&str| !["needs", "red", "bar"].contains(*c);
    assert_eq!(tabs, ORDER.iter().filter(own).copied().collect::<Vec<_>>());
    assert_eq!(ORDER.last(), Some(&"bar"));
}

/// The card that carries each bar figure: its own, or for a Flow stage the stage's card.
fn home_of(label: &str) -> &'static str {
    match label {
        "Health" => "health",
        "Providers" => "providers",
        "Needs you" => "needs",
        "Inbox" => "inbox",
        "Projects" => "projects",
        "Up next" | "Running" => "queue",
        "CI" => "ci",
        "Done today" => "done",
        "Trader" => "trader",
        other => panic!("{other}: a bar figure with no card, give it a place in ORDER"),
    }
}

#[test]
fn the_card_order_opens_on_the_bars_figures_in_the_bars_order() {
    let bar = crate::cards::bar(&fixture());
    let mut lead: Vec<&str> = bar.parts.iter().map(|p| home_of(p.label.full())).collect();
    lead.dedup();
    assert_eq!(ORDER[..lead.len()], lead);
}

#[test]
fn a_widgets_cards_come_out_in_order_whatever_order_they_were_built_in() {
    let mut cards = grid(&Reads::default());
    cards.push(Card::reading("red", "Main red"));
    cards.push(Card::reading("needs", "Needs you"));
    cards.reverse();
    let tabs: Vec<_> = with_bar(cards).iter().map(|c| c.tab).collect();
    assert_eq!(tabs, ORDER);
}

#[test]
fn opening_strip_and_widget_bar_share_every_value_colour_and_link() {
    let cards = fixture();
    let row = strip(&cards);
    let bar = crate::cards::bar(&cards);
    assert_eq!(row.len(), 9);
    assert!(
        row.iter().all(|p| p.link.is_some()),
        "every figure opens its home"
    );
    assert_eq!(&bar.parts[..row.len()], row.as_slice());
    assert_eq!(bar.parts.last().unwrap().label, "Trader");
    assert_eq!(row[1].link.as_ref().unwrap().href(), "#infra/providers");
    let figures = crate::widget_doc::figures(&cards);
    assert_eq!(
        figures["providers_headline"].to_string(),
        row[1].value.full()
    );
    assert_eq!(
        row[1].level,
        cards.iter().find(|c| c.tab == "providers").unwrap().level
    );
}

#[test]
fn the_cards_that_stand_in_for_flow_figures_say_the_bars_numbers() {
    use crate::flow::{tests as flow, Rail};
    const NOW: i64 = 1_800_000_000;
    let q = flow::shipped(flow::queue(), NOW);
    let (st, read) = (flow::stages(), Ok(Some(flow::pipe(0.5))));
    let rail = Rail::build(Some(&q), Some(&read), flow::fed(), &st, NOW);
    let bar = crate::cards::bar(&[crate::cards::flow(&rail, Some(0))]);
    let pill = |l: &str| {
        bar.parts
            .iter()
            .find(|p| p.label == l)
            .unwrap()
            .value
            .full()
    };
    let queue = queue(&q, None, NOW);
    let on_deck = queue.parts.iter().find(|p| p.label == "On deck").unwrap();
    let done = done(crate::phone::Done::read(Some(&q), None, NOW).as_ref(), None);
    assert_eq!(pill("Inbox"), crate::cards::inbox(&rail).big.full());
    assert_eq!(pill("Up next"), on_deck.value.full());
    assert_eq!(pill("Running"), queue.big.full());
    assert_eq!(pill("Done today"), done.big.full());
}
