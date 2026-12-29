//! notes and the fleet fronts resolve one fleet lib. autopull builds them in separate cargo runs at the incoming head, and
//! cargo hashes a unit with the features of its whole dependency tree, so any feature notes adds to a crate below fleet
//! (fleet's own `front`, agent-core's `cli`, chrono's defaults) compiles the fleet lib a second time in the same staged pass.
//! Why: on ctl-hel1 that second compile was 5 min of a 12.5 min pass and cut passes at the 900s budget (ar-11204).

use std::collections::BTreeSet;
use std::path::Path;

type Spec = (bool, BTreeSet<String>);

fn manifest(rel: &str) -> toml::Table {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.parse()
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// Every normal dependency of a manifest, the target-specific ones included, as (default features on, features).
fn deps(m: &toml::Table) -> Vec<(String, Spec)> {
    let mut tables: Vec<&toml::Table> = m
        .get("dependencies")
        .and_then(|d| d.as_table())
        .into_iter()
        .collect();
    if let Some(targets) = m.get("target").and_then(|t| t.as_table()) {
        for t in targets.values() {
            tables.extend(t.get("dependencies").and_then(|d| d.as_table()));
        }
    }
    let mut out = Vec::new();
    for table in tables {
        for (name, v) in table {
            let spec = match v {
                toml::Value::Table(t) => (
                    t.get("default-features")
                        .and_then(|d| d.as_bool())
                        .unwrap_or(true),
                    t.get("features")
                        .and_then(|f| f.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|f| f.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                _ => (true, BTreeSet::new()),
            };
            out.push((name.clone(), spec));
        }
    }
    out
}

#[test]
fn fleet_unit_is_shared() {
    let notes = deps(&manifest("Cargo.toml"));
    let spec = |name: &str| {
        notes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| s.clone())
    };
    assert_eq!(
        spec("fleet"),
        Some((true, BTreeSet::new())),
        "notes takes fleet with its default features only, the ones the fronts build"
    );
    for below in [
        "../fleet/Cargo.toml",
        "../agent-core/Cargo.toml",
        "../project-map/Cargo.toml",
    ] {
        for (name, theirs) in deps(&manifest(below)) {
            if let Some(ours) = spec(&name) {
                assert_eq!(
                    ours, theirs,
                    "notes must ask for {name} exactly as {below} does, or fleet builds twice"
                );
            }
        }
    }
}
