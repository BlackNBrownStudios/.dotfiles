//! agent-queue `tag`: add or take off single tags under the queue lock. It is set (setlink.rs) with one
//! tags= word made from the item's tags as they read under the lock, so two tags at once both land, where
//! two `set tags="<read> <new>"` each wrote over the other's (14 fix-red hand-overs to hc-2121 on
//! 2026-12-28, ar-11809). Its checks and refusals are set tags='s: a cause: another live item owns, a hold
//! tag that is not clear.

use super::add::Setting;
use super::addops::die;
use super::gatetag::item_form;
use super::hold;
use super::setlink::{set_run, target_item, SetCall};
use super::setverbs::synced;

const TAG_USAGE: &str = "usage: agent-queue tag <slug> +<tag>|-<tag>...";

/// `agent-queue tag <slug> +<tag>|-<tag>...`.
pub fn tag(args: &[String]) -> i32 {
    synced(|s| match tag_call(args) {
        Ok(c) => set_run(s, &c).map_or_else(|rc| rc, |()| 0),
        Err(e) => die(e),
    })
}

/// One `tag` call: its slug and its words, each +<tag> or -<tag>, one tag with no blank in it.
fn tag_call(args: &[String]) -> Result<SetCall, String> {
    let Some((slug, edits)) = args
        .split_first()
        .filter(|(s, e)| !s.is_empty() && !e.is_empty())
    else {
        return Err(TAG_USAGE.into());
    };
    let edit = |e: &str| {
        e.len() > 1
            && (e.starts_with('+') || e.starts_with('-'))
            && !e.contains(char::is_whitespace)
    };
    if let Some(bad) = edits.iter().find(|e| !edit(e.as_str())) {
        return Err(format!("{bad}: each word is +<tag> or -<tag>; {TAG_USAGE}"));
    }
    Ok(SetCall {
        slug: slug.clone(),
        file: String::new(),
        kvs: Vec::new(),
        edits: edits.to_vec(),
    })
}

/// The tag string `old` with each +tag added after the rest (once) and each -tag taken off, in order,
/// gates compared in the board spelling the queue writes (so `-ask:A1` takes off an `ask/A1`).
fn edit_tags(old: &str, edits: &[String]) -> String {
    let old = item_form(old);
    let mut tags: Vec<&str> = old.split_whitespace().collect();
    for e in edits {
        let (op, t) = e.split_at(1);
        if op == "-" {
            tags.retain(|w| *w != t);
        } else if !tags.contains(&t) {
            tags.push(t);
        }
    }
    tags.join(" ")
}

/// The call with its gates in the board spelling the queue writes: each `tags=` value and each edit's
/// tag (`gatetag::item_form`), so a caller that still spells a gate `ask:<id>` writes `ask/<id>`.
pub(super) fn board_spelled(c: &SetCall) -> SetCall {
    let kvs = c
        .kvs
        .iter()
        .map(|kv| match kv.strip_prefix("tags=") {
            Some(v) => format!("tags={}", item_form(v)),
            None => kv.clone(),
        })
        .collect();
    let edits = c
        .edits
        .iter()
        .map(|e| {
            let (op, t) = e.split_at(1);
            format!("{op}{}", item_form(t))
        })
        .collect();
    SetCall {
        kvs,
        edits,
        ..c.clone()
    }
}

/// The call set writes to the item file `f`: a tag call becomes one tags= of `f`'s tags with its edits
/// applied, a set call is itself. set_locked calls it under the lock, which is what keeps a concurrent add.
pub(super) fn resolved(c: &SetCall, f: &str) -> SetCall {
    if c.edits.is_empty() {
        return c.clone();
    }
    SetCall {
        kvs: vec![format!(
            "tags={}",
            edit_tags(&hold::head(f, "tags"), &c.edits)
        )],
        ..c.clone()
    }
}

/// The call set's checks before the lock read: a tag call resolved on the item as it reads now, so they
/// judge the whole string (set_locked resolves it again under the lock).
pub(super) fn early(s: &Setting, c: &SetCall) -> Result<SetCall, i32> {
    if c.edits.is_empty() {
        return Ok(c.clone());
    }
    Ok(resolved(c, &target_item(s, &c.slug, "")?.to_string_lossy()))
}

/// What set prints after its write: a set call's words, a tag call's tags as the item `f` holds them.
pub(super) fn said(c: &SetCall, f: &str) -> String {
    if c.edits.is_empty() {
        c.kvs.join(" ")
    } else {
        format!("tags={}", hold::head(f, "tags"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn tag_adds_once_and_takes_off_each_word_in_order() {
        let e = |old: &str, w: &str| edit_tags(old, &words(w));
        assert_eq!(e("red cause:a", "+cause:b"), "red cause:a cause:b");
        assert_eq!(e("red cause:a", "+cause:a"), "red cause:a", "added once");
        assert_eq!(e("red cause:a", "-red +x"), "cause:a x");
        assert_eq!(e("", "+cause:b"), "cause:b");
        assert_eq!(e("a", "+b -b"), "a", "in order");
        let c = tag_call(&words("ar-1 +cause:b -red")).unwrap();
        assert_eq!(c.edits, words("+cause:b -red"));
        assert!(c.kvs.is_empty() && c.file.is_empty());
        // Negative controls: no words, a bare tag, a lone sign, a key=value.
        for bad in ["ar-1", "ar-1 cause:b", "ar-1 +", "ar-1 tags=x"] {
            assert!(tag_call(&words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn set_and_tag_write_gates_in_the_board_spelling_and_take_off_either() {
        let c = SetCall {
            slug: "ar-1".into(),
            file: String::new(),
            kvs: vec![
                "tags=size/s ask:A1=go hold:gpu".into(),
                "priority=high".into(),
            ],
            edits: words("+at:09:30 -hold:gpu"),
        };
        let b = board_spelled(&c);
        assert_eq!(
            b.kvs,
            vec!["tags=size/s ask/A1/go hold/gpu", "priority=high"]
        );
        assert_eq!(b.edits, words("+at/0930 -hold/gpu"));
        // An item written before P4 keeps its colon tags until an edit, which takes either off.
        assert_eq!(edit_tags("x hold:gpu ask:A1", &b.edits), "x ask/A1 at/0930");
    }
}
