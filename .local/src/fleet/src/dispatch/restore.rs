//! restore.sh's depth 0: which item a restored Claude conversation still owns.

use crate::json::Value;

/// True when `id` is the item's newest Claude (the last word of `sessions`). An item dispatch
/// restarted after a server death has a later Claude, so its earlier conversation on the lost record
/// is not its own: restore reopens that one in the item's mode but unprompted, so it does not carry
/// on beside the item's session (restoring's rule in settle.sh).
pub fn newest_owner(it: &Value, id: &str) -> bool {
    let s = it.at("sessions");
    let words = match s {
        _ if !s.truthy() => "",
        Value::Str(w) => w.as_str(),
        _ => return false,
    };
    matches!(it, Value::Obj(_) | Value::Null)
        && words.split(' ').rfind(|w| !w.is_empty()) == Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn the_owner_is_the_last_session_word_only() {
        let it = parse(r#"{"sessions":"aaa  bbb ","slug":"x"}"#).unwrap();
        assert!(newest_owner(&it, "bbb"));
        // NEGATIVE CONTROL: an earlier session, an item with none and a sessions that is no text own nothing
        assert!(!newest_owner(&it, "aaa"));
        assert!(!newest_owner(&parse(r#"{"sessions":""}"#).unwrap(), ""));
        assert!(!newest_owner(&Value::Null, "bbb"));
        assert!(!newest_owner(&parse(r#"{"sessions":5}"#).unwrap(), "5"));
    }
}
