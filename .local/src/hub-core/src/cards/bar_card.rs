//! The opening row and phone Bar view, composed from the same source cards.

use super::*;

/// Every card a widget can name, in `ORDER`: the source cards, Home's two included, then the
/// composite over them.
pub fn with_bar(mut cards: Vec<Card>) -> Vec<Card> {
    cards.push(bar(&cards));
    ordered(cards)
}

/// The nine opening figures, in the desktop bar's status order.
pub fn strip(cards: &[Card]) -> Vec<Part> {
    [
        ("health", None),
        ("providers", None),
        ("flow", Some("Inbox")),
        ("needs", None),
        ("projects", None),
        ("flow", Some("Up next")),
        ("flow", Some("Running")),
        ("ci", None),
        ("flow", Some("Done today")),
    ]
    .into_iter()
    .filter_map(|(tab, stage)| figure(cards, tab, stage))
    .collect()
}

/// The opening figures plus desktop Trader, without a second figure roster.
pub fn bar(cards: &[Card]) -> Card {
    let mut c = Card::new("bar", "Bar", "");
    c.parts = strip(cards);
    c.parts.extend(figure(cards, "trader", None));
    c.level = super::flow_card::worst_of(&c.parts.iter().map(|p| p.level).collect::<Vec<_>>());
    c
}

fn figure(cards: &[Card], tab: &str, stage: Option<&str>) -> Option<Part> {
    let src = cards.iter().find(|c| c.tab == tab)?;
    let part = stage.and_then(|label| src.parts.iter().find(|p| p.label == label));
    let (label, value, level, link) = match stage {
        None => (src.title, src.big.full(), src.level, Some(src.link.clone())),
        Some(label) => part.map_or((label, "?", Level::Warn, Some(src.link.clone())), |p| {
            (p.label.full(), p.value.full(), p.level, p.link.clone())
        }),
    };
    let (value, level) = if src.error.is_some() {
        ("?", Level::Warn)
    } else {
        (value, level)
    };
    Some(Part {
        label: Shown::name(label),
        value: Shown::note(value),
        level,
        link,
    })
}
