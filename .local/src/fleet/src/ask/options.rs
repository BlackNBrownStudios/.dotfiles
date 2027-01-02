//! An ask's options as `slug=meaning` specs, as post reads them.

use fleet_store::store::text::oneline;

/// Each `slug=meaning` of a pipe-separated option spec as a (slug, meaning) pair, both one line;
/// Err names the slugs with no meaning, comma-separated.
pub(crate) fn option_pairs(raw: &str) -> Result<Vec<(String, String)>, String> {
    let (mut pairs, mut bare) = (Vec::new(), Vec::new());
    for o in raw.split('|') {
        let (slug, note) = o.split_once('=').unwrap_or((o, ""));
        let (slug, note) = (oneline(slug), oneline(note));
        if note.is_empty() {
            bare.push(slug.clone());
        }
        pairs.push((slug, note));
    }
    if bare.is_empty() {
        Ok(pairs)
    } else {
        Err(bare.join(", "))
    }
}
