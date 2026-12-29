//! The project page's Stage and Activity inner tabs described once (`crate::view`): Next stage,
//! Shipped and Timeline from the page read, Agent note from the card. hub-tui `projtab.rs` and
//! agent-web `projects.js` draw these sections with their one drawer each, so a word here is the
//! only copy of it.

use crate::display::Shown;
use crate::projects::{self, Card};
use crate::view::{Head, Part, Run, Section, Tone};
use crate::vocab::Level;

use super::Page;

/// The sections the page read alone builds, by layout id: agent-web gets them in the page JSON.
pub const PAGE_SECTIONS: [&str; 3] = ["p-stage", "p-shipped", "p-timeline"];

/// The card's own section, served on each card: its note changes with the card, not the page.
pub const NOTE: &str = "p-note";

/// One section of the project page by its layout id (`layout::PROJECT_PAGE`), None for an id
/// this file does not build or a timeline the page could not read. The note needs its card.
pub fn section(pg: &Page, c: Option<&Card>, id: &str) -> Option<Section> {
    match id {
        "p-stage" => Some(stage(pg)),
        "p-shipped" => Some(shipped(pg)),
        "p-timeline" => pg.timeline.as_ref().map(timeline),
        NOTE => c.map(note),
        _ => None,
    }
}

/// The sections of inner tab `inner` that this file builds, in the layout's order.
pub fn inner(pg: &Page, c: &Card, inner: &str) -> Vec<Section> {
    crate::layout::PROJECT_PAGE
        .iter()
        .find(|i| i.id == inner)
        .map_or(&[][..], |i| i.sections)
        .iter()
        .filter_map(|id| section(pg, Some(c), id))
        .collect()
}

/// The page sections agent-web draws from the page JSON, keyed by their id.
pub fn page_json(pg: &Page) -> serde_json::Value {
    PAGE_SECTIONS
        .iter()
        .filter_map(|id| {
            Some((
                id.to_string(),
                serde_json::to_value(section(pg, None, id)?).ok()?,
            ))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn head(name: &str, count: Option<String>, tone: Tone, says: &str) -> Option<Head> {
    Some(Head {
        name: Shown::title(name),
        count,
        tone,
        says: (!says.is_empty()).then(|| Shown::note_kept(says)),
        fold: None,
    })
}

/// A level as a line's tone: green and grey draw plain and muted.
fn tone_of(l: Level) -> Tone {
    match l {
        Level::Bad => Tone::Bad,
        Level::Warn => Tone::Warn,
        Level::Ok => Tone::Plain,
        Level::Neutral => Tone::Dim,
    }
}

/// Next stage: its checks met of all, then each one not met, failing first (the page's order).
fn stage(pg: &Page) -> Section {
    let g = pg.gate.as_ref();
    let failing = g.is_some_and(|g| g.fail > 0);
    let parts = pg
        .next_rows
        .iter()
        .map(|r| {
            let tone = Tone::warn_if(r.result == "FAIL", Tone::Plain);
            Part::Line {
                runs: vec![
                    Run::new(&r.result, tone),
                    Run::new(r.requirement.full(), tone),
                    Run::new(&format!("({})", r.stage), Tone::Dim),
                ],
            }
        })
        .collect();
    Section {
        id: "p-stage",
        head: head(
            "Next stage",
            g.map(|g| format!("{} of {}", g.met, g.total)),
            Tone::warn_if(failing, Tone::Plain),
            pg.next_says.full(),
        ),
        parts,
    }
}

/// Shipped: one line per closed version, newest first.
fn shipped(pg: &Page) -> Section {
    let says = pg.shipped_says.full();
    Section {
        id: "p-shipped",
        head: head("Shipped", None, Tone::Plain, says),
        parts: Part::lines(pg.shipped.iter().map(Shown::full), Tone::Plain),
    }
}

/// Timeline: its notes, then one line per event newest first in its level's tone, linked to its
/// PR, run or deploy, then how many older ones the cap left out.
fn timeline(t: &crate::timeline::Timeline) -> Section {
    let mut parts = Part::lines(t.notes.iter().map(Shown::full), Tone::Dim);
    parts.extend(t.lines.iter().map(|l| {
        // The read's own words, its column spacing kept; only a web address links.
        let web = l.url.starts_with("http://") || l.url.starts_with("https://");
        let run = Run {
            text: l.line.clone(),
            tone: tone_of(l.level),
            href: web.then(|| l.url.clone()),
        };
        Part::Line { runs: vec![run] }
    }));
    if t.older > 0 {
        parts.push(Part::line(&format!("+{} older", t.older), Tone::Dim));
    }
    Section {
        id: "p-timeline",
        head: head(
            "Timeline",
            Some((t.lines.len() + t.older).to_string()),
            Tone::Plain,
            t.says.full(),
        ),
        parts,
    }
}

/// Agent note: who wrote it and when, its headline, then each labelled line.
pub fn note(c: &Card) -> Section {
    let s = &c.status;
    let mut parts: Vec<Part> = s
        .headline
        .iter()
        .map(|h| Part::line(h.full(), Tone::Plain))
        .collect();
    parts.extend(
        s.rows
            .iter()
            .map(|f| Part::labelled(f.label.full(), f.value.full(), Tone::Plain)),
    );
    Section {
        id: NOTE,
        head: head("Agent note", None, Tone::Plain, &projects::note_says(c)),
        parts,
    }
}

#[cfg(test)]
mod tests;
