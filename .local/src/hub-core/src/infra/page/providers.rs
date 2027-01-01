//! Infra's Providers section described once (`view`): the head with the count of providers not
//! ok in their worst verdict's tone, a state tile per provider not ok (its incidents under it) and
//! one that counts the ok rest, then one row a provider, problems first. hub-tui's `pagedraw.rs` and agent-web's `page.js` only
//! draw it. No answer, or provider-status not answering, says so and draws no rows, so a missing
//! answer never reads as all clear (dashboards.md rule 6).

use crate::display::Shown;
use crate::providers::{Provider, Providers};
use crate::table::{Row as _, Val, View};
use crate::view::{Cell, Col, Head, Part, Row, Run, Section, Table, Tile, Tone};
use crate::vocab::Level;

use super::{link, pre, table_id};

/// The Providers section from provider-status's answer under view `v`; `None` while it is read.
pub fn providers_section(p: Option<&Providers>, v: &View) -> Section {
    let Some(p) = p else {
        return section(
            Tone::Dim,
            None,
            vec![Part::line("Reading provider-status...", Tone::Plain)],
        );
    };
    let tone = Tone::level(p.level());
    let open = p.open().len();
    // A failed or empty read keeps its reason on a tile, never an empty table.
    let parts = if p.error.is_some() || p.rows.is_empty() {
        vec![Part::Tiles {
            tiles: vec![Tile::figure(
                "Providers",
                if p.error.is_some() {
                    crate::reading::NOT_READ
                } else {
                    crate::reading::NO_DATA
                },
                tone,
            )
            .noted(&p.says().join(" "))],
        }]
    } else {
        vec![
            Part::Tiles {
                tiles: tiles(&p.rows),
            },
            Part::table(table(&p.rows, v)),
        ]
    };
    section(tone, (open > 0).then(|| open.to_string()), parts)
}

/// A tile per provider not ok, worst first, its state word over its incidents and opening the
/// first incident's page (else the provider's status page); then one that counts and names the
/// ok rest.
fn tiles(rows: &[Provider]) -> Vec<Tile> {
    let (ok, mut off): (Vec<&Provider>, Vec<&Provider>) =
        rows.iter().partition(|r| r.level() == Level::Ok);
    off.sort_by_key(|r| r.level());
    let mut tiles: Vec<Tile> = off
        .iter()
        .map(|r| {
            let says: Vec<String> = r
                .incidents
                .iter()
                .map(|i| format!("{} ({})", i.name.full(), i.severity))
                .collect();
            let href = r.incidents.iter().find_map(|i| i.url.clone());
            let page = (!r.page.is_empty()).then(|| r.page.clone());
            let word = match r.state.as_str() {
                "unreachable" => "feed not read",
                s => s,
            };
            Tile {
                sub: (!says.is_empty())
                    .then(|| Run::new(&says.join(", "), Tone::Dim))
                    .into_iter()
                    .collect(),
                href: href.or(page),
                ..Tile::figure(&r.provider, word, Tone::verdict(r.level()))
            }
        })
        .collect();
    if !ok.is_empty() {
        let names: Vec<&str> = ok.iter().map(|r| r.provider.as_str()).collect();
        tiles.push(Tile {
            sub: vec![Run::new(&names.join(", "), Tone::Dim)],
            ..Tile::figure("ok", &ok.len().to_string(), Tone::Ok)
        });
    }
    tiles
}

fn section(tone: Tone, count: Option<String>, parts: Vec<Part>) -> Section {
    Section {
        id: "providers",
        head: Some(Head {
            name: Shown::title("Providers"),
            count,
            tone,
            says: None,
            fold: None,
        }),
        parts,
    }
}

/// The providers table: each row in its verdict's tone, the provider linking its status page and
/// the incident its own page, `-` for none; the incident column takes the room left.
fn table(rows: &[Provider], v: &View) -> Table {
    let (shown, t) = v.summary(rows);
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let tone = Tone::level(r.level());
            let incident = match r.val("incident") {
                Val::Text(s) if !s.is_empty() => s,
                _ => "-".into(),
            };
            let cell = |v: &str, key: &str| Cell {
                href: link(&t, i, key),
                ..Cell::tone(v, tone)
            };
            Row::of(vec![
                cell(&r.provider, "provider"),
                cell(&r.state, "state"),
                cell(&incident, "incident"),
            ])
        })
        .collect();
    Table {
        pre: pre("providers"),
        id: table_id("providers").unwrap_or_default(),
        hint: "search, or state:incident",
        cols: vec![
            Col::new("provider", "provider", false, 0),
            Col::new("state", "state", false, 0),
            Col::new("incident", "incident", false, 1).flex(12),
        ],
        rows,
        empty: Some(Shown::note_kept("No provider matches.")),
        view: Some(t),
        ..Table::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Providers {
        crate::providers::parse(
            1,
            r#"[{"name":"Claude","state":"ok","page":"https://status.claude.com"},
                {"name":"GitHub","state":"incident","page":"https://www.githubstatus.com",
                 "incidents":[{"name":"Actions down","impact":"critical","url":"https://stspg.io/x"}]}]"#,
            0,
        )
    }

    fn table_of(s: &Section) -> &Table {
        s.parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .expect("a table")
    }

    #[test]
    fn an_incident_heads_the_section_and_leads_the_rows_with_its_links() {
        let s = providers_section(Some(&answer()), &View::default());
        let h = s.head.as_ref().unwrap();
        assert_eq!((h.count.as_deref(), h.tone), (Some("1"), Tone::Bad));
        let Part::Tiles { tiles } = &s.parts[0] else {
            panic!("no tiles")
        };
        let shown: Vec<_> = tiles
            .iter()
            .map(|t| (t.label.full(), t.value.full(), t.tone, t.href.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("GitHub", "incident", Tone::Bad, Some("https://stspg.io/x")),
                ("ok", "1", Tone::Ok, None),
            ]
        );
        assert_eq!(tiles[0].sub[0].text.full(), "Actions down (critical)");
        assert_eq!(tiles[1].sub[0].text.full(), "Claude");
        let t = table_of(&s);
        assert_eq!((t.pre, t.id), ("v", "infra-v"));
        let first: Vec<_> = t.rows[0].cells.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(first, ["GitHub", "incident", "Actions down (critical)"]);
        assert_eq!(t.rows[0].cells[0].tone, Tone::Bad);
        assert_eq!(
            t.rows[0].cells[2].href.as_deref(),
            Some("https://stspg.io/x")
        );
        let last: Vec<_> = t.rows[1].cells.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(last, ["Claude", "ok", "-"]);
        assert_eq!(
            t.rows[1].cells[0].href.as_deref(),
            Some("https://status.claude.com")
        );
    }

    #[test]
    fn an_unread_answer_is_a_warn_tile_and_no_table_never_all_clear() {
        let s = providers_section(Some(&crate::providers::parse(127, "", 0)), &View::default());
        assert_eq!(s.head.as_ref().unwrap().tone, Tone::Warn);
        assert_eq!(s.parts.len(), 1);
        assert!(
            matches!(&s.parts[0], Part::Tiles { tiles } if tiles[0].tone == Tone::Warn && tiles[0].sub[0].text.full() == "provider-status not read: provider-status exited 127")
        );
        let reading = providers_section(None, &View::default());
        assert!(
            matches!(&reading.parts[0], Part::Line { runs } if runs[0].text.full().starts_with("Reading"))
        );
    }
}
