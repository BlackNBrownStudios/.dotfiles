//! `own-stamps FILE SID`: what agent-queue's own claim stamps on an item (handverbs.rs claim),
//! as `key value` words for fm_set on one line, empty for none.

use super::{addops, store};
use fleet_base::call::Call;
use std::path::Path;

pub(crate) const OPS: [(&str, &[&str]); 1] = [("own-stamps", &[])];

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let file = Path::new(c.word(0, "the item file")?);
    println!(
        "{}",
        own_stamps(file, c.word(1, "the session id")?).join(" ")
    );
    Ok(0)
}

/// `own-stamps FILE SID`: what an own claim stamps on item FILE, as `key value` words for fm_set:
/// the caller's account and session SID's model, each only where the header has none. An item
/// another harness worked (agent codex, claude-cloud) gets neither: a Claude session landing it
/// did not do its work.
pub(super) fn own_stamps(file: &Path, sid: &str) -> Vec<String> {
    let h = |k| store::header(file, k).unwrap_or_default();
    if !matches!(h("agent").as_str(), "" | "claude") {
        return Vec::new();
    }
    let mut kv = Vec::new();
    if h("account").is_empty() {
        kv.push(("account", addops::account("", sid)));
    }
    if h("model").is_empty() {
        kv.push(("model", addops::model("", sid)));
    }
    kv.into_iter()
        .filter(|(_, v)| !v.is_empty())
        .flat_map(|(k, v)| [k.to_string(), v])
        .collect()
}

#[cfg(test)]
mod tests {
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn an_own_claim_stamps_nothing_on_another_harness_or_a_header_that_has_both() {
        let s = Scratch::new("own-stamps");
        let f = s.0.join("running/1-a.md");
        write(&f, "slug: a\nagent: codex\n---\nx\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
        write(&f, "slug: a\naccount: main\nmodel: opus\n---\nx\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
    }
}
