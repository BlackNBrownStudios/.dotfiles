//! The name index's claims: every spelling the registry gives a project, in the order the index
//! takes them, and the key list both are read against (`agent-core project all-keys`,
//! `project-map doctor`).

use crate::{suffixes, Registry};
use serde_json::{Map, Value};

/// One spelling's claim: `(spelling, key, source)`, source `key`, `names`, `slug` or `path`.
pub(crate) type Claim = (String, String, &'static str);

impl Registry {
    /// Every `(spelling, key, source)` claim the index was built from, first-come order, a
    /// spelling a later key lost included: what the doctor reads for one spelling, two projects.
    pub fn claims(&self) -> &[(String, String, &'static str)] {
        &self.claims
    }

    /// Every project key, sorted: the `paths` names plus the object trackers but `default`
    /// (`agent-core project all-keys`).
    pub fn keys(&self) -> Vec<String> {
        let mut keys = self.path_projects();
        keys.extend(
            self.trackers()
                .map(|(k, _)| k.to_string())
                .filter(|k| k != "default"),
        );
        keys.sort();
        keys.dedup();
        keys
    }
}

/// The object trackers but `default`, sorted by key.
fn object_trackers(raw: &Value) -> Vec<(&String, &Map<String, Value>)> {
    let mut trackers: Vec<_> = raw
        .get("trackers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "default")
        .filter_map(|(k, v)| v.as_object().map(|o| (k, o)))
        .collect();
    trackers.sort_by(|a, b| a.0.cmp(b.0));
    trackers
}

/// The `paths` entries as `(path, key)`, sorted by path here and in the jq index, never map
/// order: serde_json's `preserve_order` feature, which any crate in the build can switch on,
/// would make it insertion order.
fn by_path(raw: &Value) -> Vec<(&String, &str)> {
    let mut by_path: Vec<_> = raw
        .get("paths")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(p, v)| v.as_str().map(|v| (p, v)))
        .collect();
    by_path.sort();
    by_path
}

/// Every claim of `raw`, first-come: keys, then each tracker's `names` and forge slugs, then
/// each path's basename with and without its leading dot.
pub(crate) fn claims_of(raw: &Value) -> Vec<Claim> {
    let mut claims = Vec::new();
    let mut add = |spelling: String, key: &str, source: &'static str| {
        if !spelling.is_empty() {
            claims.push((spelling, key.to_string(), source));
        }
    };
    let trackers = object_trackers(raw);
    let by_path = by_path(raw);
    for key in by_path
        .iter()
        .map(|(_, k)| *k)
        .chain(trackers.iter().map(|(k, _)| k.as_str()))
    {
        add(key.to_lowercase(), key, "key");
    }
    for (key, t) in &trackers {
        for n in t
            .get("names")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            add(n.to_lowercase(), key, "names");
        }
        for slug in ["github", "forgejo"]
            .iter()
            .filter_map(|f| t.get(*f).and_then(Value::as_str))
        {
            for s in suffixes(slug) {
                add(s, key, "slug");
            }
        }
    }
    for (path, key) in by_path {
        let base = path.rsplit('/').next().unwrap_or("").to_lowercase();
        let bare = base.strip_prefix('.').unwrap_or(&base).to_string();
        add(base, key, "path");
        add(bare, key, "path");
    }
    claims
}
