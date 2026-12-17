//! The CI card with GitHub's reads failed (`Glance::unread`): no job count, so the headline and
//! the Queued part say NOT READ with why, never a 0 (the waybar and the phone row say the same).

use super::Card;
use crate::ci::Glance;
use crate::display::Shown;
use crate::home::Level;
use crate::reading::NOT_READ;

/// The headline: the jobs running, or NOT READ in amber (red stays red) with the glance's words
/// as its unit; the Queued part says NOT READ too.
pub(super) fn headline(mut c: Card, g: &Glance) -> Card {
    let Some(why) = &g.unread else {
        c.big = Shown::note(&g.busy.to_string());
        c.unit = "CI running".into();
        return c;
    };
    c.big = Shown::note(&NOT_READ.to_uppercase());
    c.unit = why.full().to_string();
    if c.level != Level::Red {
        c.level = Level::Warn;
    }
    for p in c.parts.iter_mut().filter(|p| p.label == "Queued") {
        p.value = Shown::note(NOT_READ);
        p.level = Level::Nodata;
    }
    c
}
