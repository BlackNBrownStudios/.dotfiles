//! The Unity pool: each Unity scale set's jobs running, and the ceiling its warm trees set.

use super::*;

/// The prefix of the Unity scale sets (`arc-unity-test`); the rest of the name is its group.
const UNITY_SETS: &str = "arc-unity-";

/// The warm-tree resource each Unity scale set's pod requests (home-config
/// `apps/actions-runner-controller/unity-scale-sets.yaml`): test pods take a `unity-tree`, build
/// and wide pods share the `unity-build-tree`s. Matched by the end of the name kube-state-metrics
/// gives it (`<domain>_unity_tree`), so the lab's domain stays out of this public repo. A set not
/// listed requests no tree, so its maxRunners is its ceiling.
pub(super) const UNITY_TREES: &[(&str, &str, &str)] = &[
    ("test", "_unity_tree", "trees"),
    ("build", "_unity_build_tree", "build trees"),
    ("wide", "_unity_build_tree", "build trees"),
];

/// The Unity pool now: each Unity scale set's jobs running, and what it can really run. A set
/// runs at most its maxRunners (`ci_runner_pool`'s value) and at most the warm trees its pods
/// request (`unity_trees`, the CI nodes' allocatable trees); sets on one tree resource share
/// those trees. So the pool's ceiling is the trees, never the maxRunners summed (2026-12-02:
/// "11 of 20 max" while 10 test trees and 4 build trees could run 14).
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Unity {
    pub running: u32,
    /// What the pool can run at once: per tree resource the lower of its sets' maxRunners and its
    /// trees, summed. None while the trees are unread: maxRunners alone is not the ceiling.
    pub ceiling: Option<u32>,
    pub sets: Vec<UnitySet>,
    /// The pool worded once, for the surfaces that only draw it.
    pub line: Shown,
}

/// One Unity scale set: `test`, `build`, `wide`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct UnitySet {
    #[serde(rename = "name")]
    pub set: String,
    pub running: u32,
    /// Its maxRunners.
    pub max: u32,
    /// The end of the tree resource name its pods request (`UNITY_TREES`), none for a set that
    /// requests none.
    pub tree: Option<&'static str>,
}

/// One tree resource and the sets that share it, for the ceiling and the line.
struct TreeGroup<'a> {
    word: &'static str,
    sets: Vec<&'a UnitySet>,
    /// The trees the nodes offer; None when unread, or for sets that request no tree.
    trees: Option<u32>,
}

impl TreeGroup<'_> {
    fn max(&self) -> u32 {
        self.sets.iter().map(|s| s.max).sum()
    }
    fn running(&self) -> u32 {
        self.sets.iter().map(|s| s.running).sum()
    }
    fn ceiling(&self) -> Option<u32> {
        match (self.sets[0].tree, self.trees) {
            (None, _) => Some(self.max()),
            (Some(_), Some(t)) => Some(t.min(self.max())),
            (Some(_), None) => None,
        }
    }
    /// `test 10/10 trees (maxRunners 12)`, `build+wide 1/4 build trees`, `test 10/- trees unread`.
    fn line(&self) -> String {
        let names: Vec<&str> = self.sets.iter().map(|s| s.set.as_str()).collect();
        let head = format!("{} {}", names.join("+"), self.running());
        match self.ceiling() {
            None => format!("{head}/- {} unread (maxRunners {})", self.word, self.max()),
            Some(c) if self.sets[0].tree.is_none() => format!("{head}/{c} max"),
            Some(c) if c == self.max() => format!("{head}/{c} {}", self.word),
            Some(c) => format!("{head}/{c} {} (maxRunners {})", self.word, self.max()),
        }
    }
}

/// The Unity pool now (`Unity`), None with no Unity scale set.
pub(super) fn unity(infra: &Infra) -> Option<Unity> {
    let mut sets: Vec<UnitySet> = infra
        .get("pools")
        .iter()
        .filter_map(|s| {
            let name = s.label("name");
            let group = name.strip_prefix(UNITY_SETS)?;
            Some(UnitySet {
                set: group.into(),
                running: infra.ci.rows.iter().filter(|r| r.set == name).count() as u32,
                max: s.value.unwrap_or(0.0).max(0.0) as u32,
                tree: UNITY_TREES.iter().find(|t| t.0 == group).map(|t| t.1),
            })
        })
        .collect();
    if sets.is_empty() {
        return None;
    }
    sets.sort_by(|a, b| a.set.cmp(&b.set));
    Some(Unity::of(sets, |end| unity_trees(infra, end)))
}

/// The trees the CI nodes offer of the tree resource whose name ends `end`. None when the read
/// failed or returned no series for it: no node reporting a resource is not zero trees, and
/// reading it as zero would show a ceiling the pool does not have.
pub(super) fn unity_trees(infra: &Infra, end: &str) -> Option<u32> {
    if infra.unread.iter().any(|(n, _)| *n == "unity_trees") {
        return None;
    }
    let v: Vec<f64> = infra
        .get("unity_trees")
        .iter()
        .filter(|s| s.label("resource").ends_with(end))
        .filter_map(|s| s.value)
        .collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>().max(0.0) as u32)
}

impl Unity {
    /// The pool of these sets, given the trees each tree resource offers (`unity_trees`).
    fn of(sets: Vec<UnitySet>, trees: impl Fn(&str) -> Option<u32>) -> Unity {
        let groups = TreeGroup::of(&sets, trees);
        let ceiling = groups.iter().map(TreeGroup::ceiling).sum::<Option<u32>>();
        let lines: Vec<String> = groups.iter().map(TreeGroup::line).collect();
        let running = sets.iter().map(|s| s.running).sum();
        let line = format!(
            "Unity {running} running of {}: {}",
            ceiling.map_or("-".into(), |c| c.to_string()),
            lines.join(", ")
        );
        Unity {
            running,
            ceiling,
            sets,
            line: Shown::note(&line),
        }
    }
}

impl<'a> TreeGroup<'a> {
    /// The sets grouped by the tree resource they share, in their order; a set that requests no
    /// tree is a group of its own.
    fn of(sets: &'a [UnitySet], trees: impl Fn(&str) -> Option<u32>) -> Vec<TreeGroup<'a>> {
        let mut groups: Vec<TreeGroup> = Vec::new();
        for s in sets {
            match groups
                .iter_mut()
                .find(|g| s.tree.is_some() && g.sets[0].tree == s.tree)
            {
                Some(g) => g.sets.push(s),
                None => groups.push(TreeGroup {
                    word: UNITY_TREES
                        .iter()
                        .find(|t| Some(t.1) == s.tree)
                        .map_or("max", |t| t.2),
                    sets: vec![s],
                    trees: s.tree.and_then(&trees),
                }),
            }
        }
        groups
    }
}
