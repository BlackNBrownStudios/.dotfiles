//! Which pending job pods wait for a warm Unity tree rather than for room: the trees each pod
//! requests (`jobpods::JobPod::tree`) against the trees the CI nodes offer (`unity_trees`).

use super::*;

/// The end of the warm tree resource named `resource` (`UNITY_TREES`), none for any other.
pub(crate) fn tree_end(resource: &str) -> Option<&'static str> {
    UNITY_TREES
        .iter()
        .map(|t| t.1)
        .find(|end| resource.ends_with(end))
}

/// The job pods no node has taken (`jobpods::pending`), each told whether every tree it
/// requests is taken (`trees_taken`). The nodes that offer trees are the ones `unity_trees`
/// sums: the CI nodes (`ci_alloc`) in none of `jobpods::node_states`.
pub(super) fn waiting_pods(infra: &Infra) -> Vec<Pending> {
    let alias = infra.aliases();
    let states = crate::jobpods::node_states(infra);
    let offering: HashSet<String> = infra
        .get("ci_alloc")
        .iter()
        .map(|s| crate::infra::host(&alias, s.label("node")))
        .filter(|h| !states.contains_key(h))
        .collect();
    crate::jobpods::pending(&infra.pods, |end| trees_taken(infra, &offering, end))
}

/// `10/10 trees taken` while every tree of the resource ending `end` is taken: as many job pods
/// placed on the `offering` nodes request one as those nodes offer; `no trees offered` while no
/// node offers one. None while a tree is free or the trees are unread, so a pending pod reads
/// as waiting for a tree only when no tree could take it.
fn trees_taken(infra: &Infra, offering: &HashSet<String>, end: &str) -> Option<String> {
    let of = unity_trees(infra, end)?;
    let word = UNITY_TREES
        .iter()
        .find(|t| t.1 == end)
        .map_or("trees", |t| t.2);
    if of == 0 {
        return Some(format!("no {word} offered"));
    }
    let taken = infra
        .pods
        .iter()
        .filter(|p| p.tree == Some(end) && offering.contains(&p.node))
        .count() as u32;
    (taken >= of).then(|| format!("{taken}/{of} {word} taken"))
}
