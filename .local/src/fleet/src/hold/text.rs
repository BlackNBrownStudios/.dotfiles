//! The hold store's rules on text alone: names, scopes, words, kinds and classes, so each is tested
//! without a file or a clock.

/// Desk classes, best first, `class<TAB>rank<TAB>meaning`: why a session needs a claimed resource,
/// and so who takes it next once it is free (agent-queue starts the best-ranked `desk:<class>`
/// waiter). auth ranks first only while the human is here, since a 2FA prompt with nobody to answer
/// it holds the desktop for nothing. A live claim is never taken over: preempting a session
/// mid-form breaks both forms. Release builds are not here: they run over ssh and never claim the
/// desktop.
pub const DESK_CLASSES: &str = include_str!("classes.tsv");

/// Desks, one a line: resources a session claims for its own use, one at a time, so agent-queue
/// hands each to one waiter per release (desk turn, by class above). Any other resource's hold is
/// a pause, and all its waiters start on release: 38 items requeued behind the dispatch pause on
/// 2026-12-24 started one per turn behind a head dispatch never started (ar-11679).
pub const DESK_RESOURCES: &str = "mac-desktop\n";

/// The help: the verbs and the why, printed by `help` and on a bad verb.
pub const HOLD_USAGE: &str = include_str!("usage.txt");

/// A class's rank, `None` for a class the table does not have.
pub fn class_rank(class: &str) -> Option<u32> {
    DESK_CLASSES.lines().find_map(|l| {
        let mut f = l.split('\t');
        (f.next() == Some(class)).then(|| f.next()?.parse().ok())?
    })
}

/// A resource is one path segment of letters, digits, `.`, `_` and `-`, never `.` or `..`:
/// anything else could escape the hold directory.
pub fn valid_resource(r: &str) -> bool {
    !matches!(r, "" | "." | "..") && r.bytes().all(resource_byte)
}

fn resource_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

/// The kind a set with no --kind gets: resource for dispatch and the runners holds, which stop a
/// workflow and are never load, so a hand set is not lifted when the machine reads CLEAR and does
/// not drop fleet-assess's trip line (fleet-thermal paged high 36 times in 8 hours on one), load
/// for the rest.
pub fn default_kind(resource: &str) -> &'static str {
    if resource == "dispatch" || resource == "runners" || resource.starts_with("runners.") {
        "resource"
    } else {
        "load"
    }
}

/// `text` has `word` as a whole word: a hyphen or underscore joins a word, so hc-1 is not in
/// hc-10; case-blind, every character literal.
pub fn names_word(word: &str, text: &str) -> bool {
    let (word, text) = (word.to_lowercase(), text.to_lowercase());
    if word.is_empty() {
        return true;
    }
    let joins = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    // Every start, overlapping ones too: `aa` is a word of `aaa aa` at its last two.
    text.char_indices().any(|(i, _)| {
        text[i..].starts_with(&word)
            && !joins(text[..i].chars().next_back())
            && !joins(text[i + word.len()..].chars().next())
    })
}

/// `name` is one of the comma-separated `list`.
pub fn in_list(name: &str, list: &str) -> bool {
    format!(",{list},").contains(&format!(",{name},"))
}

/// A hold with `until` (its value, `None` for no line) is over at `now`: an until no date reads
/// has passed, since a hold whose end cannot be read is not kept in force on that.
pub fn expired_at(until: &str, end: Option<i64>, now: i64) -> bool {
    !until.is_empty() && end.is_none_or(|u| now >= u)
}

/// The --scope list as the hold file keeps it: comma-separated `<repo>` or `<repo>:<path>`, the
/// path with no leading `./` or `/`, no trailing `/`, and no `.` or `..` segment; else why, naming
/// the bad entry. A repo is the forge's repo name, which agent-land and dispatch both read.
pub fn scope_norm(list: &str) -> Result<String, String> {
    let mut out: Vec<String> = Vec::new();
    for e in list.split(',') {
        let e: String = e.chars().filter(|c| !c.is_whitespace()).collect();
        if e.is_empty() {
            continue;
        }
        let (r, p) = match e.split_once(':') {
            Some((r, p)) => (r, Some(p)),
            None => (e.as_str(), None),
        };
        let p = p.map(|p| {
            let p = p.strip_prefix("./").unwrap_or(p);
            p.trim_start_matches('/').trim_end_matches('/')
        });
        if p == Some("") {
            return Err(format!(
                "agent-hold set: --scope entry '{e}' names no path after the colon (<repo> for the whole repo)"
            ));
        }
        if r.is_empty() || !r.bytes().all(resource_byte) || r == "." || r == ".." {
            return Err(format!(
                "agent-hold set: --scope entry '{e}' names no repo (<repo> or <repo>:<path>)"
            ));
        }
        match p {
            Some(p) if p.split('/').any(|s| matches!(s, "" | "." | "..")) => {
                return Err(format!(
                    "agent-hold set: --scope path '{p}' has an empty, . or .. segment"
                ));
            }
            Some(p) => out.push(format!("{r}:{p}")),
            None => out.push(r.to_string()),
        }
    }
    if out.is_empty() {
        return Err("agent-hold set: --scope names nothing".into());
    }
    Ok(out.join(","))
}

/// The value of `key` in a flat `key: value` text: its first line that starts `<key>: `.
pub fn field_of(text: &str, key: &str) -> String {
    let head = format!("{key}: ");
    text.split('\n')
        .find_map(|l| l.strip_prefix(&head))
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_norm_trims_paths_and_joins_entries() {
        assert_eq!(
            scope_norm(" home-config:./apps/ci/ , dotfiles,x:/a//").unwrap(),
            "home-config:apps/ci,dotfiles,x:a"
        );
    }

    #[test]
    fn scope_norm_refuses_each_bad_entry_by_name() {
        let e = scope_norm("home-config:").unwrap_err();
        assert!(
            e.contains("'home-config:' names no path after the colon"),
            "{e}"
        );
        let e = scope_norm(":apps").unwrap_err();
        assert!(e.contains("':apps' names no repo"), "{e}");
        let e = scope_norm("..").unwrap_err();
        assert!(e.contains("names no repo"), "{e}");
        let e = scope_norm("r:a/../b").unwrap_err();
        assert!(
            e.contains("path 'a/../b' has an empty, . or .. segment"),
            "{e}"
        );
        let e = scope_norm("r:a//b").unwrap_err();
        assert!(e.contains("has an empty"), "{e}");
        assert_eq!(
            scope_norm(" , ").unwrap_err(),
            "agent-hold set: --scope names nothing"
        );
    }

    #[test]
    fn names_word_is_a_whole_case_blind_literal_word() {
        assert!(names_word("hc-1", "release HC-1 now"));
        assert!(!names_word("hc-1", "release hc-10 now"));
        assert!(!names_word("cpu", "the cpu_hold"));
        assert!(names_word("cpu", "cpu"));
        assert!(names_word("a.b", "(a.b)"));
        assert!(!names_word("a.b", "axb"));
        assert!(names_word("aa", "aaa aa"));
        assert!(!names_word("aa", "aaa"));
    }

    #[test]
    fn expired_reads_an_unreadable_until_as_passed() {
        assert!(!expired_at("", None, 10));
        assert!(expired_at("soon", None, 10));
        assert!(expired_at("x", Some(10), 10));
        assert!(!expired_at("x", Some(11), 10));
    }

    #[test]
    fn valid_resource_is_one_plain_segment() {
        for ok in ["cpu", "runners.host-1", "a_b"] {
            assert!(valid_resource(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a b", "a,b", "caf\u{e9}"] {
            assert!(!valid_resource(bad), "{bad}");
        }
    }

    #[test]
    fn kinds_classes_and_lists() {
        assert_eq!(default_kind("runners.razer"), "resource");
        assert_eq!(default_kind("cpu"), "load");
        assert_eq!(class_rank("auth"), Some(1));
        assert_eq!(class_rank("other"), Some(5));
        assert_eq!(class_rank("nope"), None);
        assert!(in_list("b", "a,b,c") && !in_list("b", "abc"));
        assert_eq!(field_of("by: x\ngranted: \nby: y\n", "by"), "x");
        assert_eq!(field_of("granted: \n", "granted"), "");
    }
}
