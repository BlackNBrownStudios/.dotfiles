//! The Needs you card.

use super::*;

/// Needs you: a count of Home's Needs you, which stays the one list of asks: the card links
/// there and lists no copy of its rows; the one line it adds is when the soonest parked ask is
/// back. The count and the kind split are Home's own (`Home::waiting`, `Home::split`), the same
/// numbers the phone, the badge and the briefing show.
pub fn needs(home: &crate::home::Home) -> Card {
    let count = home.waiting().count;
    let mut c = Card::new(
        "needs",
        "Needs you",
        "Home's Needs you: what only the human can do; agent work is routed, not listed",
    );
    c.big = count.to_string();
    c.unit = "waiting on you".into();
    for (label, n) in home.parts() {
        c = if label == crate::home::ONLY_YOU || label == crate::home::SESSIONS {
            // Not a kind, so no list to filter to: a count of the rows already listed.
            c.part(label, n, Level::Nodata)
        } else if label == crate::home::DECIDE {
            // The day's decisions wait on the human but not now: counted, never in the headline.
            c.part(label, n, lvl(n, Level::Warn))
        } else if label == crate::home::PARKED {
            c.part(label, n, Level::Ok)
        } else {
            let to = Link::to(crate::links::Kind::Needs, label);
            c.part_to(label, n, lvl(n, Level::Warn), Some(to))
        };
    }
    // The bar: the rows to act on now (red), the day's decisions (amber), the parked asks (green).
    // With neither, one segment would only repeat the big number.
    if !home.decisions.is_empty() || !home.parked.is_empty() {
        c = c.bar(home.parked.len(), home.decisions.len(), count);
    }
    if let Some(next) = home.parked_next() {
        let head = format!("{} parked", home.parked.len());
        c = c.rows(
            "Parked",
            vec![row(head, format!("next back {next}"), Level::Ok, None)],
        );
    }
    // Nothing waiting is a green zero, never no data: Home answered.
    c.level = lvl(count, Level::Warn);
    if !home.errors.is_empty() {
        c.error = Some(
            home.errors
                .iter()
                .map(Shown::full)
                .collect::<Vec<_>>()
                .join("; "),
        );
        if c.level == Level::Ok {
            c.level = Level::Warn;
        }
    }
    c
}
