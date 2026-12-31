//! kinds.json: which kinds a trainee is offered, read by dispatch (the trainee gate,
//! trainee_gate.rs).

use std::path::PathBuf;

use fleet_base::json::{self, Value};

/// kinds.json, the home of the row kinds: DISPATCH_KINDS, else
/// `~/.config/fleet-dispatch/kinds.json`. Dispatch and hub-core's Stages read it here.
pub fn path() -> PathBuf {
    fleet_base::env_set("DISPATCH_KINDS").map_or_else(
        || agent_core::session::home().join(".config/fleet-dispatch/kinds.json"),
        PathBuf::from,
    )
}

/// A kind entry only the human can do: its `human_only` is true.
fn human_only(entry: &Value) -> bool {
    entry.at("human_only") == &Value::Bool(true)
}

/// The kinds a registry's text (`kinds`) marks `human_only`, in its order; none when it does not
/// parse. hub-core's NEEDS YOU asks here, the trainee gate (`kind_ok`) by the same rule.
pub fn human_only_kinds(kinds: &str) -> Vec<String> {
    let reg = json::parse(kinds.trim()).unwrap_or(Value::Null);
    reg.entries()
        .iter()
        .filter(|(_, e)| human_only(e))
        .map(|(k, _)| k.clone())
        .collect()
}

/// Whether kinds.json (`kinds`, its text; None when there is none to read) lets a trainee take a
/// row of `kind`: its `trainee` flag, or with none, the kind is not `human_only`. No kind, a kind
/// the registry lacks, or no registry passes, as load_kinds lets such a row dispatch; a registry
/// that does not parse, or a kind entry that is no object, refuses.
pub fn kind_ok(kinds: Option<&str>, kind: &str) -> bool {
    let Some(text) = kinds.filter(|_| !kind.is_empty()) else {
        return true;
    };
    let Some(reg) = json::parse(text.trim()) else {
        return false;
    };
    let entry = match &reg {
        Value::Obj(_) | Value::Null => reg.at(kind),
        _ => return false,
    };
    match entry {
        Value::Obj(_) => match entry.at("trainee") {
            Value::Null => !human_only(entry),
            t => t == &Value::Bool(true),
        },
        v => !v.truthy(),
    }
}

/// The kind registry at `path`: None when it cannot be opened (no registry, which passes, as `[ -r ]`
/// let it), its text when it opens, empty when it opens but does not read (which refuses).
pub fn read_kinds(path: &str) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut t = String::new();
    Some(std::io::Read::read_to_string(&mut f, &mut t).map_or(String::new(), |_| t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_takes_a_trainee_by_its_flag_else_by_not_being_human_only() {
        let reg = r##"{"fix":{"trainee":true},"docs":{},"ops":{"human_only":true},
            "plan":{"trainee":false,"human_only":false},"odd":"x","off":false}"##;
        for k in ["fix", "docs", "unknown", "off", ""] {
            assert!(kind_ok(Some(reg), k), "{k}");
        }
        assert!(kind_ok(None, "ops"));
        // NEGATIVE CONTROL: a refusing flag, human_only, a broken entry or registry refuse
        for k in ["ops", "plan", "odd"] {
            assert!(!kind_ok(Some(reg), k), "{k}");
        }
        assert!(!kind_ok(Some("{bad"), "fix"));
        assert!(!kind_ok(Some("[1]"), "fix"));
    }

    #[test]
    fn the_human_only_kinds_are_the_entries_whose_flag_is_true() {
        let reg = r##"{"fix":{"trainee":true},"ops":{"human_only":true},"plan":{"human_only":false},
            "buy":{"human_only":true}}"##;
        assert_eq!(human_only_kinds(reg), ["ops", "buy"]);
        // NEGATIVE CONTROL: a registry that does not parse marks none
        assert!(human_only_kinds("{bad").is_empty());
    }
}
