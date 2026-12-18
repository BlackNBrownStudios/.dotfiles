//! The Trader card.

use super::*;
use crate::money::Source;

/// Trader: what the trader's paper accounts made since local midnight (`money::trader_today`).
/// The big number is their sum and each account is a part. An account not read says no data on
/// its part and leaves the sum unknown (`-`, amber), never a sum of the ones that answered; none
/// read is NO DATA. A loss is not a fault, so a read card is green whatever its sign.
pub fn trader(sources: &[Source]) -> Card {
    let mut c = Card::new(
        "trader",
        "Trader",
        "the trader's paper accounts: change in equity since local midnight, from Prometheus",
    );
    c.unit = "P&L today".into();
    let mut sum = 0.0;
    let mut unread = vec![];
    for s in sources {
        match (&s.made, &s.error) {
            (Some(made), None) => {
                let d: f64 = made.iter().map(|a| a.amount).sum();
                sum += d;
                c = c.part(&s.account, signed(d), Level::Ok);
            }
            (_, e) => {
                unread.push(format!(
                    "{}: {}",
                    s.account,
                    e.as_ref().map_or("no amount", |e| e.full())
                ));
                c = c.part(&s.account, NO_DATA, Level::Nodata);
            }
        }
    }
    if sources.is_empty() {
        return Card::failed(
            c.tab,
            c.title,
            c.counted.full(),
            "no trader account is configured",
        );
    }
    if unread.len() == sources.len() {
        return Card::failed(c.tab, c.title, c.counted.full(), unread.join("; "));
    }
    if unread.is_empty() {
        c.big = Shown::note(&signed(sum));
        c.level = Level::Ok;
    } else {
        c.big = Shown::note("-");
        c.level = Level::Warn;
        c.error = Some(Shown::note(&unread.join("; ")));
    }
    c
}

/// An amount with its sign, `+$142`, `-$3.10`; a change under a cent is `$0.00`.
fn signed(d: f64) -> String {
    let usd = agent_core::fmt::usd;
    match d {
        d if d.abs() < 0.005 => usd(0.0),
        d if d > 0.0 => format!("+{}", usd(d)),
        d => format!("-{}", usd(-d)),
    }
}
