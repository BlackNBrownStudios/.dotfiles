//! A rail over the fixtures, for a reader of the rail outside the Flow tab (the Flow card).
use super::*;

pub(crate) fn fixture() -> Rail {
    Rail::build(
        Some(&queue()),
        Some(&Ok(Some(pipe(0.5)))),
        fed(),
        &stages(),
        0,
    )
}
