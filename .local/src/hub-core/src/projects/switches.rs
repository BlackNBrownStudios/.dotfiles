//! The project switches the Settings tab writes, and the words each takes.

/// The project switches the Settings tab writes: a field, and the words it takes. `share` also
/// takes a whole percent, 1 to 100.
pub const SWITCHES: &[(&str, &[&str])] = &[
    ("intake", &["paused", "open"]),
    ("inbox", &["on", "off"]),
    ("dispatch", &["on", "core", "backfill", "off"]),
    ("share", &["none"]),
];

fn switch_words(field: &str) -> &'static [&'static str] {
    SWITCHES
        .iter()
        .find(|(f, _)| *f == field)
        .map_or(&[], |(_, w)| *w)
}

/// The dispatch switch's words, `on` first: the one list this crate reads them from.
pub fn dispatch_words() -> &'static [&'static str] {
    switch_words("dispatch")
}

pub(super) fn switch_value_ok(field: &str, value: &str) -> bool {
    switch_words(field).contains(&value)
        || (field == "share" && value.parse::<u32>().is_ok_and(|n| (1..=100).contains(&n)))
}
