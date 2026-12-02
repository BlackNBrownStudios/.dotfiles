//! The Overview tab, the first page of the first site (`hub_core::layout::SITES`): is everything
//! OK. Today it is the vitals, fleet-bench's KPIs against their targets (they were Home's until
//! 2026-12-02); each section's headline cards follow (`hub_core::cards::SECTION`). The read is
//! Prometheus's, the one Infra and Home's cards already hold.

use hub_core::home::Level;
use hub_core::infra::Infra;
use hub_core::vitals::Vitals;
use ratatui::text::{Line, Span};

use crate::fit::clip_line;
use crate::fmt::Palette;

/// The Overview as lines: the vitals, or why there are none (Prometheus unread or silent), then
/// Money as the card it is on the web, or that it is still being read.
pub fn page(
    infra: Option<&Infra>,
    money: Option<&hub_core::money::Read>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = match infra {
        None => vec![Line::styled("Reading Prometheus...", p.dim())],
        Some(i) => match hub_core::vitals::read(i) {
            Some(v) => vitals(&v, p, w),
            None => vec![Line::styled(
                format!(
                    "VITALS    not read: Prometheus {}",
                    i.error.as_deref().unwrap_or("did not answer")
                ),
                p.warn(),
            )],
        },
    };
    out.push(Line::raw(""));
    out.extend(money_section(money, p, w));
    out
}

/// MONEY: `hub_core::cards::money` over yesterday's read, drawn as Home's cards are.
pub fn money_section(
    money: Option<&hub_core::money::Read>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let Some(m) = money else {
        return vec![Line::styled("MONEY     reading...", p.dim())];
    };
    let mut out = vec![Line::styled("MONEY", p.head())];
    out.extend(crate::hometab::cards(&[hub_core::cards::money(m)], p, w));
    out
}

/// VITALS: the head, then a row per question unless all are on target (dashboards rule 4). A row
/// too wide for the screen stacks its clauses under the question.
pub fn vitals(v: &Vitals, p: Palette, w: usize) -> Vec<Line<'static>> {
    let head = if v.all_ok { p.good() } else { p.warn() };
    let mut out = vec![Line::from(vec![
        Span::styled("VITALS    ", p.head()),
        Span::styled(v.head.clone(), head),
    ])];
    if v.all_ok {
        return out;
    }
    for r in &v.rows {
        let style = if r.level == Level::Warn {
            p.warn()
        } else {
            p.dim()
        };
        let lead = format!("  {:<8}{}  ", r.question, r.mark());
        let room = w.saturating_sub(lead.len());
        let parts = if r.text().len() <= room {
            vec![r.text()]
        } else {
            r.parts.clone()
        };
        for (i, part) in parts.into_iter().enumerate() {
            let label = if i == 0 {
                lead.clone()
            } else {
                " ".repeat(lead.len())
            };
            out.push(clip_line(
                Line::from(vec![Span::styled(label, style), Span::raw(part)]),
                w,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;

    fn fleet_vitals() -> Vitals {
        use hub_core::vitals::Row;
        let row = |q: &str, level, parts: &[&str]| Row {
            question: q.into(),
            level,
            parts: parts.iter().map(|s| s.to_string()).collect(),
        };
        Vitals {
            head: "1 of 2 off target".into(),
            line: "1 of 2 off target: Outcome".into(),
            all_ok: false,
            rows: vec![
                row("Cost", Level::Ok, &["$12.54 per merged item"]),
                row(
                    "Outcome",
                    Level::Warn,
                    &["Oldest request 340h, limit 72h", "12 unverified, limit 0"],
                ),
            ],
        }
    }

    fn drawn(v: &Vitals, w: usize) -> String {
        vitals(v, Palette { no_color: true }, w)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn vitals_is_the_mockup_at_80_columns() {
        assert_eq!(
            drawn(&fleet_vitals(), 80),
            "VITALS    1 of 2 off target\n  \
             Cost       $12.54 per merged item\n  \
             Outcome !  Oldest request 340h, limit 72h; 12 unverified, limit 0"
        );
    }

    #[test]
    fn a_vitals_row_too_wide_stacks_its_clauses_and_loses_none() {
        let out = drawn(&fleet_vitals(), 50);
        assert!(
            out.contains("  Outcome !  Oldest request 340h, limit 72h\n"),
            "{out}"
        );
        assert!(
            out.ends_with("\n             12 unverified, limit 0"),
            "{out}"
        );
    }

    #[test]
    fn vitals_all_on_target_is_one_line() {
        let v = Vitals {
            head: "2 of 2 on target".into(),
            all_ok: true,
            ..fleet_vitals()
        };
        assert_eq!(drawn(&v, 80), "VITALS    2 of 2 on target");
    }

    #[test]
    fn no_prometheus_read_says_so_never_an_all_clear() {
        let p = Palette { no_color: true };
        let none = |l: Vec<Line<'static>>| l.iter().map(plain).collect::<Vec<_>>().join("\n");
        assert_eq!(
            none(page(None, None, p, 80)),
            "Reading Prometheus...\n\nMONEY     reading..."
        );
        let down = Infra {
            error: Some("timed out".into()),
            ..Default::default()
        };
        assert!(none(page(Some(&down), None, p, 80))
            .starts_with("VITALS    not read: Prometheus timed out\n"));
    }

    fn made(name: &str, basis: &str, usd: f64) -> hub_core::money::Source {
        hub_core::money::Source {
            name: name.into(),
            basis: basis.into(),
            made: Some(vec![hub_core::money::Amount {
                currency: "USD".into(),
                amount: usd,
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn money_is_the_card_over_the_read_and_an_unread_source_is_not_zero() {
        let p = Palette { no_color: true };
        let text = |m: &hub_core::money::Read| {
            money_section(Some(m), p, 100)
                .iter()
                .map(plain)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut m = hub_core::money::Read {
            day: "2026-12-01".into(),
            sales: Ok(vec![]),
            trader: vec![made("Alpaca (paper)", hub_core::money::PNL, 1.2)],
        };
        let ok = text(&m);
        assert!(
            ok.starts_with("MONEY\nMONEY  +$1.20 made yesterday"),
            "{ok}"
        );
        m.sales = Err("store-sales: not found".into());
        let down = text(&m);
        assert!(down.contains("Stores no data"), "{down}");
        assert!(down.contains("store-sales: not found"), "{down}");
    }
}
