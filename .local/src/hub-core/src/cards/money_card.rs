//! The Money card: what yesterday's stores and trader accounts made, from the one `money::read`.

use super::{row, Card, First, Level, Part, NO_DATA};
use crate::money::{Read, Source, PNL};

const COUNTED: &str = "yesterday's store sales and the trader's paper P&L, USD, from the read \
     the briefing's Money section words; AI spend is the Costs card";

/// Money, the Overview's own card (it is in no `ORDER`: Home asks what needs the human, and the
/// widget names Home's cards): what yesterday's stores and trader accounts made, from the one
/// `money::read` the briefing's Money section words. The headline sums the USD that was read, and
/// the stores' and the trader's own parts say which half is off when a source was not read; each
/// source's line is the briefing's (`money::line`). AI spend stays the Costs card's number (rule 8)
/// and the budget is finance in the Directory.
pub fn money_card(m: &Read) -> Card {
    let sources: Vec<&Source> = m.sales.iter().flatten().chain(&m.trader).collect();
    let mut why = m.unread();
    why.extend(foreign(&sources));
    let read: Vec<f64> = sources.iter().filter_map(|s| usd_of(s)).collect();
    if read.is_empty() && sources.iter().all(|s| s.error.is_some()) {
        let why = if why.is_empty() {
            "no source answered".to_string()
        } else {
            why.join("; ")
        };
        return Card::failed("money", "Money", COUNTED, why);
    }
    let mut c = Card::new("money", "Money", COUNTED);
    c.big = signed(read.iter().sum());
    c.unit = "made yesterday".into();
    c.level = if why.is_empty() {
        Level::Ok
    } else {
        Level::Warn
    };
    if !why.is_empty() {
        c.error = Some(why.join("; "));
    }
    c.parts = [
        part("Stores", &sources, false, m.sales.is_err()),
        part("Trader", &sources, true, false),
    ]
    .into_iter()
    .flatten()
    .collect();
    c.rows("Yesterday", sources.iter().map(|s| source_row(s)).collect())
}

/// A note when a read source made money in a currency the headline does not sum.
fn foreign(sources: &[&Source]) -> Option<String> {
    let mut cur: Vec<&str> = sources
        .iter()
        .filter(|s| s.error.is_none())
        .flat_map(|s| s.made.iter().flatten())
        .map(|a| a.currency.as_str())
        .filter(|c| *c != "USD")
        .collect();
    cur.sort_unstable();
    cur.dedup();
    (!cur.is_empty()).then(|| format!("{} is not in the USD sum", cur.join(", ")))
}

/// The USD a source made, or none when it was not read.
fn usd_of(s: &Source) -> Option<f64> {
    let made = s.made.as_ref().filter(|_| s.error.is_none())?;
    Some(
        made.iter()
            .filter(|a| a.currency == "USD")
            .map(|a| a.amount)
            .sum(),
    )
}

/// One half's part: the USD of its read sources, amber when one was not read, no data when none.
fn part(label: &str, sources: &[&Source], pnl: bool, down: bool) -> Option<Part> {
    let group: Vec<&&Source> = sources.iter().filter(|s| (s.basis == PNL) == pnl).collect();
    if group.is_empty() && !down {
        return None;
    }
    let got: Vec<f64> = group.iter().filter_map(|s| usd_of(s)).collect();
    let off = down || got.len() < group.len();
    let (value, level) = match (got.is_empty(), off) {
        (true, _) => (NO_DATA.to_string(), Level::Nodata),
        (false, true) => (signed(got.iter().sum()), Level::Warn),
        (false, false) => (signed(got.iter().sum()), Level::Ok),
    };
    Some(Part {
        label: label.into(),
        value,
        level,
        link: None,
    })
}

fn source_row(s: &Source) -> First {
    let lvl = if s.error.is_some() {
        Level::Warn
    } else {
        Level::Ok
    };
    row(crate::money::line(s), "", lvl, None)
}

/// A dollar amount with its sign: a trader's loss reads `-$3.00`, a gain `+$1.20`, a flat day `$0.00`.
fn signed(d: f64) -> String {
    match d {
        d if d.abs() < 0.005 => agent_core::fmt::usd(0.0),
        d if d > 0.0 => format!("+{}", agent_core::fmt::usd(d)),
        d => format!("-{}", agent_core::fmt::usd(-d)),
    }
}
