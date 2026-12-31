//! Providers from the kept provider-status answer shared by Infra and the desktop chip.

use super::*;

/// The providers that are not ok, with the same count and colour as `Providers::doc`.
pub fn providers(p: &crate::providers::Providers) -> Card {
    const COUNTED: &str = "providers with an open incident or a status feed not read";
    let link = Link::to(crate::links::Kind::Section, "infra/providers");
    let mut c = if p.error.is_some() || p.rows.is_empty() {
        Card::failed("providers", "Providers", COUNTED, p.says().join("; "))
    } else {
        let mut c = Card::new("providers", "Providers", COUNTED);
        c.big = Shown::note(&p.open().len().to_string());
        c.unit = "not ok".into();
        c.level = p.level().into();
        let mut first = Vec::new();
        for provider in p.open() {
            first.extend(
                provider
                    .says()
                    .into_iter()
                    .map(|s| row(s, "", provider.level().into(), Some(link.clone()))),
            );
        }
        c.first(first)
    };
    c.link = link;
    c
}
