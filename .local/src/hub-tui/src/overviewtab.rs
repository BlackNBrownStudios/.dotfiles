//! The Overview tab, the first page of the first site (`hub_core::layout::SITES`): is everything
//! OK. Work's, the agents' and ops' headline cards (`hub_core::cards::overview`), drawn as Home's
//! cards are, with the vitals, fleet-bench's KPIs against their targets, under AGENTS as on the web.
//! The vitals read is Prometheus's, the one Infra and Home's cards already hold. Last, the
//! Directory (`hub_core::sites::List::directory`), every system the site list names by section,
//! from agent-web's kept copy of the list (`hub_core::sites::read_copy`). That copy is one small
//! local file, so the page reads it each time it draws and always shows the copy agent-web kept last.

use hub_core::cards::Card;
use hub_core::display::Shown;
use hub_core::home::Level;
use hub_core::infra::Infra;
use hub_core::sites::Directory;
use hub_core::vitals::Vitals;
use ratatui::text::{Line, Span};

use crate::fit::clip_line;
use crate::fmt::Palette;

/// The Overview as lines, with the Directory read from agent-web's kept site list.
pub fn page(infra: Option<&Infra>, cards: Vec<Card>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let dir = hub_core::sites::read_copy().map(|l| l.directory());
    page_of(infra, cards, &dir, p, w)
}

/// A site root's page (the Agents and Ops tabs): the site's headline cards (`hub_core::cards::site`),
/// red first, under the site's category headings when it has them (`hub_core::cards::groups`: Ops
/// reads Infra, then Alerts, then Delivery). On Agents the vitals, or why there are none, lead,
/// where the vitals line starts. A site with no card says so.
pub fn site_page(
    site: &str,
    infra: Option<&Infra>,
    cards: Vec<Card>,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
    let mut out = vec![];
    let mut at = vec![];
    if site == "agents" {
        at.push(("vitals", out.len()));
        out.extend(vitals_or_why(infra, p, w));
        out.push(Line::raw(""));
    }
    let cards = hub_core::cards::site(&cards, site);
    if cards.is_empty() {
        out.push(Line::styled(hub_core::reading::NO_DATA, p.dim()));
    } else {
        let groups = hub_core::cards::groups(&cards, site);
        if groups.is_empty() {
            out.extend(crate::hometab::cards(&cards, p, w));
        }
        for g in groups {
            out.push(Line::styled(g.title.to_uppercase(), p.head()));
            let under: Vec<Card> = g
                .cards
                .iter()
                .filter_map(|id| cards.iter().find(|c| c.tab == *id).cloned())
                .collect();
            out.extend(crate::hometab::cards(&under, p, w));
        }
    }
    (out, at)
}

/// Each section of `cards` (`hub_core::cards::overview`) with its heading, the vitals' one-line
/// head under AGENTS (the whole vitals are the Agents tab's); a section with no card says so.
/// Then the Directory, or why there is none.
fn page_of(
    infra: Option<&Infra>,
    cards: Vec<Card>,
    dir: &Result<Directory, String>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    for s in hub_core::cards::overview(cards) {
        out.push(Line::raw(""));
        out.push(Line::styled(s.title.to_uppercase(), p.head()));
        if s.site == "agents" {
            out.extend(vitals_or_why(infra, p, w).into_iter().take(1));
        }
        if s.cards.is_empty() {
            out.push(Line::styled(hub_core::reading::NO_DATA, p.dim()));
        } else {
            out.extend(crate::hometab::cards(&s.cards, p, w));
        }
    }
    out.push(Line::raw(""));
    out.extend(directory(dir, p, w));
    out
}

/// The width of a system's name column in the Directory.
// mechanism: a display width, the Directory's name column, not an operator choice.
const NAME_W: usize = 22;

/// DIRECTORY and its count, then each section's title over its systems, name then host; a host
/// left out for its URL is named on a warn line. With no list, one line says why.
fn directory(dir: &Result<Directory, String>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let d = match dir {
        Err(e) => {
            return vec![
                Line::styled("DIRECTORY", p.head()),
                clip_line(Line::styled(e.clone(), p.warn()), w),
            ]
        }
        Ok(d) => d,
    };
    let mut out = vec![Line::from(vec![
        Span::styled("DIRECTORY", p.head()),
        Span::styled(format!("  {}", d.rows.len()), p.dim()),
    ])];
    if d.rows.is_empty() {
        out.push(Line::styled(hub_core::reading::NO_DATA, p.dim()));
    }
    // The rows come in the list's section order, so each run of one section is that section.
    for hosts in d.rows.chunk_by(|a, b| a.section == b.section) {
        out.push(Line::from(vec![
            Span::raw(format!("  {}", hosts[0].section.full())),
            Span::styled(format!("  {}", hosts.len()), p.dim()),
        ]));
        for h in hosts {
            out.push(clip_line(
                Line::from(vec![
                    Span::raw(format!("    {:<NAME_W$} ", h.name.full())),
                    Span::styled(h.host.clone(), p.dim()),
                ]),
                w,
            ));
        }
    }
    if !d.skipped.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!(
                    "Left out, no URL to open: {}",
                    Shown::joined(&d.skipped, ", ")
                ),
                p.warn(),
            ),
            w,
        ));
    }
    if !d.unlisted.is_empty() {
        let line = format!(
            "No host in the site list, {}: {}",
            hub_core::reading::NOT_READ,
            Shown::joined(&d.unlisted, ", ")
        );
        out.push(clip_line(Line::styled(line, p.warn()), w));
    }
    out
}

/// The vitals, or the one line saying why there are none.
fn vitals_or_why(infra: Option<&Infra>, p: Palette, w: usize) -> Vec<Line<'static>> {
    match infra {
        None => vec![Line::styled("Reading Prometheus...", p.dim())],
        Some(i) => match hub_core::vitals::read(i) {
            Some(v) => {
                let mut out = vitals(&v, p, w);
                out.extend(graph(i, p, w));
                out
            }
            None => vec![Line::styled(
                format!(
                    "VITALS    not read: Prometheus {}",
                    i.error.as_ref().map_or("did not answer", |e| e.full())
                ),
                p.warn(),
            )],
        },
    }
}

/// The vitals' trends: Grafana's Agents / Overview, as the web's `graph` link beside them; no line
/// when no Grafana is set.
fn graph(i: &Infra, p: Palette, w: usize) -> Option<Line<'static>> {
    let u = i.board(hub_core::costs::DASHBOARD)?;
    let l = Line::from(vec![Span::styled("  graph   ", p.dim()), Span::raw(u)]);
    Some(clip_line(l, w))
}

/// VITALS: the head, then a row per question unless all are on target (dashboards rule 4). A row
/// too wide for the screen stacks its clauses under the question.
pub fn vitals(v: &Vitals, p: Palette, w: usize) -> Vec<Line<'static>> {
    let head = if v.all_ok { p.good() } else { p.warn() };
    let mut out = vec![Line::from(vec![
        Span::styled("VITALS    ", p.head()),
        Span::styled(v.head.full().to_string(), head),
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
        let lead = format!("  {:<8}{}  ", r.question.text(), r.mark());
        let room = w.saturating_sub(lead.len());
        let parts = if r.text().len() <= room {
            vec![r.text()]
        } else {
            r.parts.iter().map(|s| s.full().to_string()).collect()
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
            question: Shown::name(q),
            level,
            parts: Shown::notes(parts),
        };
        Vitals {
            head: Shown::sub("1 of 2 off target"),
            line: Shown::note("1 of 2 off target: Outcome"),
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

    const NO_LIST: Result<Directory, String> = Err(String::new());

    #[test]
    fn the_ops_root_heads_infra_before_alerts() {
        let cards = hub_core::cards::grid(&Default::default());
        let (lines, _) = site_page("ops", None, cards, Palette { no_color: true }, 100);
        let text = lines.iter().map(plain).collect::<Vec<_>>().join("\n");
        let at = |h: &str| text.lines().position(|l| l == h);
        let (infra, alerts, delivery) = (at("INFRA"), at("ALERTS"), at("DELIVERY"));
        let (infra, alerts, delivery) = (
            infra.expect(&text),
            alerts.expect(&text),
            delivery.expect(&text),
        );
        assert!(
            infra < alerts && alerts < delivery,
            "Infra, Alerts, Delivery: {text}"
        );
    }

    fn dir_text(dir: &Result<Directory, String>) -> String {
        directory(dir, Palette { no_color: true }, 80)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_directory_lists_each_section_and_its_systems() {
        let d = hub_core::sites::List::parse(hub_core::sites::TEST_LIST)
            .unwrap()
            .directory();
        let t = dir_text(&Ok(d));
        assert!(t.starts_with("DIRECTORY  5\n  Public  1\n    Front"), "{t}");
        assert!(
            t.contains("  Ops  2\n    Ops                    ops.example\n    Status"),
            "{t}"
        );
        assert!(!t.contains("Ntfy"), "an api host is not listed: {t}");
    }

    #[test]
    fn a_directory_not_read_says_why() {
        let t = dir_text(&Err("no site list on this machine".into()));
        assert_eq!(t, "DIRECTORY\nno site list on this machine");
        let skipped = Directory {
            skipped: vec![Shown::name("Status")],
            unlisted: vec![Shown::name("Ops")],
            ..Directory::default()
        };
        assert!(dir_text(&Ok(skipped)).contains(
            "no data\nLeft out, no URL to open: Status\nNo host in the site list, not read: Ops"
        ));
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
            head: Shown::sub("2 of 2 on target"),
            all_ok: true,
            ..fleet_vitals()
        };
        assert_eq!(drawn(&v, 80), "VITALS    2 of 2 on target");
    }

    #[test]
    fn no_prometheus_read_says_so_never_an_all_clear() {
        let p = Palette { no_color: true };
        let none = |l: Vec<Line<'static>>| l.iter().map(plain).collect::<Vec<_>>().join("\n");
        assert!(none(page_of(None, vec![], &NO_LIST, p, 80))
            .contains("\nAGENTS\nReading Prometheus...\n"));
        let down = Infra {
            error: Some(hub_core::display::Shown::note("timed out")),
            ..Default::default()
        };
        assert!(none(page_of(Some(&down), vec![], &NO_LIST, p, 80))
            .contains("\nAGENTS\nVITALS    not read: Prometheus timed out"));
    }

    #[test]
    fn the_vitals_graph_links_agents_overview_and_is_gone_with_no_grafana() {
        let p = Palette { no_color: true };
        let with = Infra {
            grafana: Some("https://grafana.example/".into()),
            ..Default::default()
        };
        assert_eq!(
            graph(&with, p, 80).map(|l| plain(&l)).as_deref(),
            Some("  graph   https://grafana.example/d/kb-agents-overview")
        );
        // NEGATIVE CONTROL: no Grafana set draws no line.
        assert!(graph(&Infra::default(), p, 80).is_none());
    }

    #[test]
    fn the_sections_are_work_agents_then_ops_and_no_money() {
        let p = Palette { no_color: true };
        let mut cards = vec![hub_core::cards::needs(&Default::default())];
        cards.extend(hub_core::cards::grid(&Default::default()));
        let text = page_of(None, cards, &NO_LIST, p, 100)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n");
        let (w, a, o) = (
            text.find("WORK").unwrap(),
            text.find("AGENTS").unwrap(),
            text.find("OPS").unwrap(),
        );
        assert!(w < a && a < o, "{text}");
        assert!(
            text.find("DIRECTORY").unwrap() > o,
            "the Directory comes last: {text}"
        );
        let vitals = text.find("Reading Prometheus").unwrap();
        assert!(
            a < vitals && vitals < o,
            "the vitals sit under AGENTS: {text}"
        );
        assert!(
            text[w..a].contains("NEEDS YOU")
                && text[a..o].contains("SESSIONS")
                && text[o..].contains("ALERTS"),
            "{text}"
        );
        assert!(!text.contains("MONEY"), "{text}");
    }
}
