//! The web opening page: one strip over the cards' full values, then each site's drawn cards.
//! A site's lead (Work's Needs you, Agents' vitals) is drawn by its own script between the two.

use serde::Serialize;

use crate::cards::{self, Card};
use crate::home::Level;
use crate::view::{Tile, Tone};

#[derive(Debug, Serialize)]
pub struct Page {
    pub strip: Vec<Tile>,
    pub sections: Vec<cards::Section>,
}

/// The card a site's lead draws in full, so its own section leaves it out: Work's Needs you table
/// is the Needs you card's breakdown, on the page that card opens.
pub const LEAD_CARD: &[(&str, &str)] = &[("work", "needs")];

/// Build the glance before `drawn` omits zero parts and caps card lists.
pub fn page(site: &str, all: Vec<Card>) -> Page {
    let strip = cards::strip(&all)
        .into_iter()
        .map(|p| Tile {
            label: p.label,
            value: p.value,
            hue: "c-other",
            tone: match p.level {
                Level::Ok => Tone::Ok,
                level => Tone::level(level.into()),
            },
            href: p.link.map(|l| l.href()),
            ..Tile::default()
        })
        .collect();
    let mut sections = cards::overview(all.into_iter().map(Card::drawn).collect());
    if site != "kblab" {
        sections.retain(|s| s.site == site);
        for s in &mut sections {
            s.cards.retain(|c| !LEAD_CARD.contains(&(site, c.tab)));
        }
    }
    Page { strip, sections }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Card> {
        let mut all = vec![cards::needs(&crate::home::Home::default())];
        all.extend(cards::grid(&cards::Reads::default()));
        all
    }

    #[test]
    fn every_opening_has_the_same_nine_figures_as_the_widget_bar() {
        let all = all();
        let bar = cards::bar(&all);
        for site in ["kblab", "work", "agents", "ops"] {
            let p = page(site, all.clone());
            assert_eq!(p.strip.len(), 9);
            assert!(p.strip.iter().all(|t| t.href.is_some()));
            for (tile, part) in p.strip.iter().zip(&bar.parts) {
                assert_eq!(tile.label, part.label);
                assert_eq!(tile.value, part.value);
                assert_eq!(tile.href, part.link.as_ref().map(|l| l.href()));
                let expected = match part.level {
                    Level::Ok => Tone::Ok,
                    level => Tone::level(level.into()),
                };
                assert_eq!(tile.tone, expected);
            }
        }
    }

    #[test]
    fn overview_keeps_every_site_and_site_homes_keep_only_their_cards() {
        let all = all();
        let expected = cards::overview(all.clone());
        let p = page("kblab", all.clone());
        assert_eq!(p.sections.len(), 3);
        for (actual, expected) in p.sections.iter().zip(expected) {
            assert_eq!(actual.site, expected.site);
            assert_eq!(actual.cards.len(), expected.cards.len());
        }
        for site in ["work", "agents", "ops"] {
            let p = page(site, all.clone());
            assert_eq!(p.sections.len(), 1);
            assert_eq!(p.sections[0].site, site);
            assert!(!p.sections[0].cards.is_empty());
        }
    }

    #[test]
    fn work_leaves_out_the_needs_card_its_lead_draws_and_the_overview_keeps_it() {
        let all = all();
        let tabs = |site| -> Vec<&str> {
            page(site, all.clone())
                .sections
                .iter()
                .filter(|s| s.site == "work")
                .flat_map(|s| s.cards.iter().map(|c| c.tab))
                .collect()
        };
        assert!(!tabs("work").contains(&"needs"), "{:?}", tabs("work"));
        assert!(tabs("kblab").contains(&"needs"), "{:?}", tabs("kblab"));
    }
}
