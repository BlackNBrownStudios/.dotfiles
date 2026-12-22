//! kinds.json: which kinds a trainee is offered. One rule, read by dispatch (`store trainee-kind-ok`,
//! the floor's row filter) and by fleet-bench's nearest-promotion line, so the scorecard never names
//! a pair the floor cannot feed.

use fleet_base::json::{self, Value};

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
            Value::Null => entry.at("human_only") != &Value::Bool(true),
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
}
