//! board-keys.sh's watch-key facts, shared by the red routes (bench) and the shepherd's infra
//! sample.

use crate::ere::Ere;

/// board-keys.sh's WATCH_KEY_ERE and WATCH_ROW_RESERVED_ERE, read from it at build time (build.rs).
pub const WATCH_KEY_ERE: &str = env!("FLEET_WATCH_KEY_ERE");
pub const WATCH_ROW_RESERVED_ERE: &str = env!("FLEET_WATCH_ROW_RESERVED_ERE");
/// Its BOARD_KEY_ERE (a row fleet-triage filed by key) and BOARD_TAGS_ERE (a row's leading #tags).
pub const BOARD_KEY_ERE: &str = env!("FLEET_BOARD_KEY_ERE");
pub const BOARD_TAGS_ERE: &str = env!("FLEET_BOARD_TAGS_ERE");
/// Its SHAPE_TAG_ERE: an Inbox line too big for one row (size L or XL, or #plan), which a shaping session takes.
pub const SHAPE_TAG_ERE: &str = env!("FLEET_SHAPE_TAG_ERE");

/// Its CAUSE_MAX: the longest cause marker a row is filed with.
const CAUSE_MAX: usize = digits(env!("FLEET_CAUSE_MAX")); // limit(fact): board-keys.sh CAUSE_MAX, the longest cause marker a row is filed with

/// A decimal setting read at compile time, so a bad CAUSE_MAX fails the build rather than every key.
const fn digits(s: &str) -> usize {
    let b = s.as_bytes();
    assert!(!b.is_empty(), "CAUSE_MAX is empty");
    let (mut i, mut n) = (0, 0);
    while i < b.len() {
        assert!(b[i].is_ascii_digit(), "CAUSE_MAX is not a number");
        n = n * 10 + (b[i] - b'0') as usize;
        i += 1;
    }
    n
}

/// board-keys.sh cause_esc: each byte outside `ok`, a `-` after a `-`, and a space when `ok` keeps
/// none, as `=XX`; a space as `+` when it does.
fn cause_esc(s: &str, ok: &str) -> String {
    let mut out = String::new();
    for &c in s.as_bytes() {
        let ch = char::from(c);
        if c == b' ' && ok.contains(' ') {
            out.push('+');
        } else if c.is_ascii() && ok.contains(ch) && !(c == b'-' && out.ends_with('-')) {
            out.push(ch);
        } else {
            out.push_str(&format!("={c:02X}"));
        }
    }
    out
}

/// board-keys.sh key_cause: a key `<t>(<a>): <r>` as the cause marker its row is filed with,
/// lowercased first; None for a key of another shape or a cause past CAUSE_MAX.
pub fn key_cause(key: &str) -> Option<String> {
    let k = key.to_ascii_lowercase();
    let (t, rest) = k.split_once('(')?;
    let (a, r) = rest.split_once(')')?;
    let r = r.strip_prefix(": ")?;
    if t.is_empty() || a.is_empty() {
        return None;
    }
    const OK: &str = "abcdefghijklmnopqrstuvwxyz0123456789-";
    let c = format!(
        "{}.{}:{}",
        cause_esc(t, OK),
        cause_esc(a, OK),
        cause_esc(r, &format!("{OK}._:/@ "))
    );
    (c.len() <= CAUSE_MAX).then_some(c)
}

/// What `notes ptask add` exits with when it wrote no row on the board itself: a twin of an open row
/// (or of a live item's cause), a line sent to the outbox for triage, a row held by the board's daily cap.
pub const NOTES_ADD_TWIN: i32 = 3; // mechanism: notes ptask add
pub const NOTES_ADD_OUTBOX: i32 = 4; // mechanism: notes ptask add
pub const NOTES_ADD_GATED: i32 = 6; // mechanism: notes ptask add

/// key_watch by `ere` (WATCH_KEY_ERE), for a caller with no Routes: group 2, else 3.
pub fn key_watch(ere: &Ere, key: &str) -> Option<String> {
    let g = ere.captures(key)?;
    let at = |i: usize| {
        g.get(i)
            .copied()
            .flatten()
            .and_then(|(a, b)| key.get(a..b))
            .unwrap_or_default()
    };
    Some(if at(2).is_empty() { at(3) } else { at(2) }.to_string())
}

/// Whether a triage route is an alert or a named owner's: its item's job is the ask or the owner, not the red.
pub fn owned_route(route: &str) -> bool {
    route == "alert" || route.strip_prefix("owned:").is_some_and(|o| !o.is_empty())
}

/// board-keys.sh's CAUSE_MAX: the longest cause notes takes (notes-cli project_tasks/cause.rs MAX_LEN).
pub const CAUSE_MAX: usize = 128; // limit(fact): notes refuses a longer cause (project_tasks/cause.rs MAX_LEN)

/// board-keys.sh's cause_esc: each byte outside `ok`, a `-` after a `-`, and a space when `ok`
/// keeps none, as =XX; a space as + when it does.
fn cause_esc(s: &str, ok: &[u8], out: &mut String) {
    let start = out.len();
    for &c in s.as_bytes() {
        if c == b' ' && ok.contains(&b' ') {
            out.push('+');
        } else if !c.is_ascii_whitespace()
            && c != b'\x0b'
            && ok.contains(&c)
            && !(c == b'-' && out.len() > start && out.ends_with('-'))
        {
            out.push(c as char);
        } else {
            out.push_str(&format!("={c:02X}"));
        }
    }
}

/// board-keys.sh's key_cause: the cause marker a fleet-bench row of `key` is filed with,
/// `<type>.<area>:<rest>` escaped in the C locale, None for a key of no `type(area): ` shape or one
/// whose cause is past [`CAUSE_MAX`].
pub fn key_cause(key: &str) -> Option<String> {
    let k = key.to_ascii_lowercase();
    // ^([^\(]+)\(([^\)]+)\): (.*)$, its bracket classes keeping out the backslash too
    let open = k.find(['(', '\\'])?;
    if open == 0 || k.as_bytes()[open] != b'(' {
        return None;
    }
    let after = &k[open + 1..];
    let close = after.find([')', '\\'])?;
    if close == 0 || after.as_bytes()[close] != b')' {
        return None;
    }
    let rest = after[close + 1..].strip_prefix(": ")?;
    let ok = b"abcdefghijklmnopqrstuvwxyz0123456789-";
    let mut c = String::new();
    cause_esc(&k[..open], ok, &mut c);
    c.push('.');
    cause_esc(&after[..close], ok, &mut c);
    c.push(':');
    cause_esc(rest, b"abcdefghijklmnopqrstuvwxyz0123456789-._:/@ ", &mut c);
    (c.len() <= CAUSE_MAX).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_cause_escapes_as_board_keys_sh_does() {
        assert_eq!(
            key_cause("check(watch): spend tripped since").as_deref(),
            Some("check.watch:spend+tripped+since")
        );
        assert_eq!(
            key_cause("Fix(Runner): gc is").as_deref(),
            Some("fix.runner:gc+is")
        );
        // a doubled dash and a byte outside the class are escaped, a space in the type too
        assert_eq!(
            key_cause("a b(x--y): p#q").as_deref(),
            Some("a=20b.x-=2Dy:p=23q")
        );
        // a tab is whitespace, never kept
        assert_eq!(key_cause("a(b): x\ty").as_deref(), Some("a.b:x=09y"));
        // negative controls: no shape, an empty type or area, a backslash in the type
        assert_eq!(key_cause("no shape here"), None);
        assert_eq!(key_cause("(b): x"), None);
        assert_eq!(key_cause("a(): x"), None);
        assert_eq!(key_cause("a\\b(c): x"), None);
        assert_eq!(key_cause("a(b):x"), None);
        assert_eq!(key_cause(&format!("a(b): {}", "x".repeat(CAUSE_MAX))), None);
        assert!(key_cause(&format!("a(b): {}", "x".repeat(CAUSE_MAX - 4))).is_some());
    }

    #[test]
    fn cause_max_is_board_keys_shs() {
        let sh = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/board-keys.sh"),
        )
        .unwrap();
        assert!(sh.contains(&format!("\nCAUSE_MAX={CAUSE_MAX}\n")));
    }
}
