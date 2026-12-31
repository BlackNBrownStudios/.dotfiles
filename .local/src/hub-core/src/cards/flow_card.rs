//! The Flow card.

use super::*;

/// Flow: the agent work chain on one card, the phone's Flow widget. The big number is Home's
/// Needs you count (the Needs you card's, which keeps the list), the parts are the Flow rail's main
/// states in flow order with the counts the Flow tab draws (`flow::Rail`), and the one row is the
/// rail's head, its worst thing, else Flowing. `needs` None is a Home not read yet: the Needs you
/// card says why, so this one shows a dash, no data, and keeps the rail's parts and figures.
pub fn flow(rail: &crate::flow::Rail, needs: Option<usize>) -> Card {
    let mut c = Card::new(
        "flow",
        "Flow",
        "Home's Needs you, then each main state of the Flow rail with its count",
    );
    c.unit = "need you".into();
    let mut levels = vec![];
    match needs {
        Some(n) => {
            c.big = Shown::note(&n.to_string());
            levels.push(lvl(n, Level::Warn));
        }
        // Unknown, never a 0 (rule 6), and never green.
        None => {
            c.big = Shown::note("-");
            levels.push(Level::Nodata);
        }
    }
    for n in &rail.nodes {
        let level = node_level(n);
        let value = n.count.clone().unwrap_or_else(|| NO_DATA.into());
        levels.push(level);
        // Under a deliberate hold the count is drawn grey, and the card is not judged by it.
        let drawn = if n.calm && level == Level::Ok {
            Level::Nodata
        } else {
            level
        };
        let link = Some(c.link.clone());
        c = c.part_to(
            &crate::reading::upper_first(n.label.full()),
            value,
            drawn,
            link,
        );
    }
    // The stage registry or the snapshot unread is said, never Flowing.
    let unread = rail.error.as_ref().or(rail.stages_error.as_ref());
    let head = match (&rail.head, unread) {
        // A deliberate hold is said and is no fault: a neutral row would read as no data.
        (Some(h), _) if h.tone.calm() => Some(row(h.text.full(), "", Level::Ok, None)),
        (Some(h), _) => Some(row(h.text.full(), "", h.tone.into(), None)),
        (None, Some(e)) => Some(row(
            format!("Flow not read: {}", e.full()),
            "",
            Level::Warn,
            None,
        )),
        (None, None) if rail.reading => None,
        (None, None) => Some(row("Flowing", "", Level::Ok, None)),
    };
    levels.extend(head.iter().map(|h| h.level));
    c.level = worst_of(&levels);
    c.rows("Flow", head.into_iter().collect())
}

fn node_level(n: &crate::flow::Node) -> Level {
    match &n.count {
        None => Level::Nodata,
        Some(_) if n.stopped => Level::Red,
        Some(_) if n.hot => Level::Warn,
        Some(_) => Level::Ok,
    }
}

/// Inbox: the rail's inbox node as a card, the phone's Chain view (the top bar's inbox chip, which
/// reads the same node through `chain.rs`). The big number is the node's count, `-` when unread;
/// the rows are the node's own lines, the ones the chip's dropdown shows. A rail with no inbox
/// node, or one not read, says why and is never green.
pub fn inbox(rail: &crate::flow::Rail) -> Card {
    let mut c = Card::new(
        "inbox",
        "Inbox",
        "The Flow rail's inbox node: lines waiting for triage",
    );
    c.unit = "waiting".into();
    let unread = rail.error.as_ref().or(rail.stages_error.as_ref());
    let Some(n) = rail.nodes.iter().find(|n| n.key == "inbox") else {
        c.big = Shown::note("-");
        c.level = if rail.reading {
            Level::Nodata
        } else {
            Level::Warn
        };
        if !rail.reading {
            let why = unread.map_or_else(
                || "no inbox state on the rail".into(),
                |e| e.full().to_string(),
            );
            c.error = Some(Shown::note(&why));
        }
        return c;
    };
    c.big = Shown::note(n.count.as_deref().unwrap_or("-"));
    // The chip's own tone (`chain::tone_of`), so card and chip agree: unread, stopped or held, or
    // past its bound. An unread count is no data on a card, never red.
    let (held, calm) = crate::chain::rail_hold(rail, "inbox").unzip();
    let (tone, why) = crate::chain::tone_of(n, held, calm.unwrap_or(false));
    c.level = match n.count {
        None => Level::Nodata,
        Some(_) => tone.into(),
    };
    if let Some(e) = unread {
        c.error = Some(Shown::note(e.full()));
        if matches!(c.level, Level::Ok | Level::Nodata) {
            c.level = Level::Warn;
        }
    }
    // The why leads the rows, except the stop, which is its own row, and the unread, which the
    // dash already says.
    let why = why.filter(|_| n.count.is_some() && n.stop.is_none());
    let level = c.level;
    let stop_level = if n.calm { level } else { Level::Red };
    let lines = n
        .stop
        .iter()
        .map(|s| row(s.full(), "", stop_level, None))
        .chain(why.map(|w| row(w, "", level, None)))
        .chain(
            n.facts
                .iter()
                .map(|f| row(f.label.full(), f.value.full(), Level::Ok, None)),
        );
    c.list("Inbox", lines)
}

/// The worst of `levels`: red, then amber, then no data, then green; no data when there are none.
pub(super) fn worst_of(levels: &[Level]) -> Level {
    let rank = |l: &Level| match l {
        Level::Red => 0,
        Level::Warn => 1,
        Level::Nodata => 2,
        Level::Ok => 3,
    };
    levels
        .iter()
        .copied()
        .min_by_key(rank)
        .unwrap_or(Level::Nodata)
}
