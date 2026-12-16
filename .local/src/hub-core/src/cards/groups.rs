//! The category headings of a site's root page (`docs/dashboards.md`, the sites).

use super::*;

/// The category headings of a site's root page, in page order: a site, a heading and the cards
/// under it, so the Ops root reads Infra first, then Alerts, then Delivery. Every card of a
/// grouped site sits in exactly one (`every_grouped_card_is_in_one_group`); a site with no row
/// here draws its cards as one run.
pub const GROUPS: &[(&str, &str, &[&str])] = &[
    ("ops", "Infra", &["health", "ci"]),
    ("ops", "Alerts", &["red", "alerts"]),
    ("ops", "Delivery", &["releases", "schedules"]),
];

/// One heading on a site root and the ids of the cards under it, in the order `site` gave them
/// (red first).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub title: &'static str,
    pub cards: Vec<&'static str>,
}

/// The headings of site `id` over `cards` (`site`'s output): each `GROUPS` heading in its order
/// with the cards `cards` has under it, a heading with none left out, and a card no row lists
/// last under "Other" so a new card never drops off the page. Empty for a site with no `GROUPS`
/// row.
pub fn groups(cards: &[Card], id: &str) -> Vec<Group> {
    let rows: Vec<_> = GROUPS.iter().filter(|(s, _, _)| *s == id).collect();
    if rows.is_empty() {
        return vec![];
    }
    let mut out: Vec<Group> = rows
        .iter()
        .map(|(_, title, ids)| Group {
            title,
            cards: cards
                .iter()
                .filter(|c| ids.contains(&c.tab))
                .map(|c| c.tab)
                .collect(),
        })
        .collect();
    out.push(Group {
        title: "Other",
        cards: cards
            .iter()
            .filter(|c| !rows.iter().any(|(_, _, ids)| ids.contains(&c.tab)))
            .map(|c| c.tab)
            .collect(),
    });
    out.retain(|g| !g.cards.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Level;
    #[test]
    fn every_grouped_card_is_in_one_group() {
        // A site with a GROUPS row draws every one of its cards under a heading, none twice.
        let mut sites: Vec<&str> = GROUPS.iter().map(|(s, _, _)| *s).collect();
        sites.dedup();
        for site in sites {
            let mut seen: Vec<&str> = vec![];
            for (s, _, ids) in GROUPS.iter().filter(|(s, _, _)| *s == site) {
                for c in *ids {
                    assert_eq!(section(c), Some(*s), "{c} is in {s}'s section");
                    assert!(!seen.contains(c), "{c} is under two headings");
                    seen.push(c);
                }
            }
            let mut want: Vec<&str> = in_section(site).collect();
            let mut got = seen.clone();
            want.sort();
            got.sort();
            assert_eq!(got, want, "{site}: each card has a heading");
        }
    }

    #[test]
    fn the_ops_root_lists_infra_before_alerts_each_red_first() {
        let mut all = grid(&Default::default());
        let mut red = Card::new("ci", "CI", "");
        red.level = Level::Red;
        all.retain(|c| c.tab != "ci");
        all.push(red);
        let mut red = Card::new("alerts", "Alerts", "");
        red.level = Level::Red;
        all.retain(|c| c.tab != "alerts");
        all.push(red);
        let ops = site(&all, "ops");
        let g = groups(&ops, "ops");
        let titles: Vec<_> = g.iter().map(|g| g.title).collect();
        assert_eq!(titles, ["Infra", "Alerts", "Delivery"]);
        assert_eq!(g[0].cards[0], "ci", "the red card leads its heading");
        assert_eq!(g[1].cards[0], "alerts");
        assert!(groups(&site(&all, "work"), "work").is_empty());
        assert_eq!(overview(all)[2].groups, g);
    }
}
