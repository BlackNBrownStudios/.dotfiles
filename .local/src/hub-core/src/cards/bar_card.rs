//! The phone's Bar view, composed from the cards already read.

use super::*;

/// Append the composite after every source card, including Home's Needs you, is built.
pub fn with_bar(mut cards: Vec<Card>) -> Vec<Card> {
    cards.push(bar(&cards));
    cards
}

/// Status pills in waybar's `group/status` order, then desktop Trader. Providers has no card.
pub fn bar(cards: &[Card]) -> Card {
    let mut c = Card::new("bar", "Bar", "");
    for (tab, stage) in [
        ("health", None),
        ("needs", None),
        ("flow", Some("Inbox")),
        ("projects", None),
        ("flow", Some("Up next")),
        ("flow", Some("Running")),
        ("ci", None),
        ("flow", Some("Done today")),
        ("trader", None),
    ] {
        let Some(src) = cards.iter().find(|c| c.tab == tab) else {
            continue;
        };
        let part = stage.and_then(|label| src.parts.iter().find(|p| p.label == label));
        let (label, value, level, link) = match stage {
            None => (
                src.title,
                src.big.as_str(),
                src.level,
                Some(src.link.clone()),
            ),
            Some(label) => part.map_or((label, "?", Level::Warn, Some(src.link.clone())), |p| {
                (p.label.as_str(), p.value.as_str(), p.level, p.link.clone())
            }),
        };
        let (value, level) = if src.error.is_some() {
            ("?", Level::Warn)
        } else {
            (value, level)
        };
        c = c.part_to(label, value, level, link);
    }
    c.level = super::flow_card::worst_of(&c.parts.iter().map(|p| p.level).collect::<Vec<_>>());
    c
}
