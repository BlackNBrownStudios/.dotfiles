//! The title prefixes fleet-triage keys its board rows by, one ERE each, and a key's cause. Every reader takes
//! them from here: triage, the red routes (bench), dispatch's fill, which leaves a keyed row to triage's route
//! (ar-6265), and the shepherd's infra sample. A new key shape is added here.

use fleet_base::ere::Ere;
use fleet_base::var;

/// The board fleet-triage files its keyed rows on.
pub const KPI_BOARD: &str = "agent-runtime"; // mechanism: the default; the environment's KPI_BOARD wins

/// KPI_BOARD as the environment sets it, else its default: a timer sets none, and read bare it was no board, so the
/// fill took triage's reds with no cause tag (ar-13060).
pub fn kpi_board() -> String {
    Some(var("KPI_BOARD"))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| KPI_BOARD.to_string())
}

/// Where a key holds a manifest's `row:`: one `x(y)` word. Whether it is a row type and area is the row
/// grammar's to say (`agent_core::md`), once, when `fleet-bench store watch-row` admits the value.
macro_rules! watch_row_ere {
    () => {
        r"[^ :()]+\([^ :()]+\)"
    };
}
/// A watch red's title, in either shape: `check(watch): <name> ...`, or, for a manifest with a `row:`,
/// `<type>(<area>): <name> flipped red <day>`, whose day makes each trip its own row (ar-6249). Group 2 or 3
/// is the name.
pub const WATCH_KEY_ERE: &str = concat!(
    r"^(check\(watch\): ([A-Za-z0-9._-]+)|",
    watch_row_ere!(),
    ": ([A-Za-z0-9._-]+) flipped red [0-9]{4}-[0-9]{2}-[0-9]{2})"
);
/// The prefixes other row kinds own (triage/retire.rs closes each on its own signal), which a `row:` may not take.
pub const WATCH_ROW_RESERVED_ERE: &str = r"^(check\([a-z0-9-]+\)|fix\((hold|logs|unit|runner)\))$";
/// The start of a row's text (no checkbox) when fleet-triage filed it by a key. Group 1 is the key (a runner's
/// carries the space after `is`): the upsert finds a row by it to refresh or reopen it, and retire closes it by
/// the same once its red is gone.
pub const BOARD_KEY_ERE: &str = concat!(
    r"^(check\(watch\): [^ ]+ tripped since|check\(watch\): [^ ]+ errored since|",
    watch_row_ere!(),
    ": [^ ]+ flipped red [0-9]{4}-[0-9]{2}-[0-9]{2}|",
    r"check\(alert\): [^ ]+ [^ ]+ firing|check\(red\): [^ ]+( [^ ]+)? is red|",
    r"check\(lesson\): guard [0-9a-f]{8}:|fix\(hold\): [^ ]+ went red|",
    r"fix\(logs\): [^ ]+ error [0-9a-f]{8}:|fix\(unit\): [^ ]+\.[a-z]+ failed|",
    r"fix\(runner\): [^ ]+ is )"
);
/// The leading #tags of a row's text, a writer's `#from/fleet-bench` or a person's `#high`. Every reader of a
/// row's key cuts them first, so all agree on which row is a key's (ar-8618, ar-8987).
pub const BOARD_TAGS_ERE: &str = "^(#[^[:space:]]+[[:space:]]+)+";
/// An Inbox line too big for one row (size L or XL, or #plan): dispatch queues its shaping session, so no
/// refusal drops it. Lowercase: a reader lowercases the line first.
pub const SHAPE_TAG_ERE: &str = "(^|[[:space:]])#(size/x?l|plan)([[:space:]]|$)";

/// What `notes ptask add` exits with when it wrote no row on the board itself: a twin of an open row
/// (or of a live item's cause), a line sent to the outbox for triage, a row held by the board's daily cap.
pub const NOTES_ADD_TWIN: i32 = 3; // mechanism: notes ptask add
pub const NOTES_ADD_OUTBOX: i32 = 4; // mechanism: notes ptask add
pub const NOTES_ADD_GATED: i32 = 6; // mechanism: notes ptask add

/// The words between a watch's name and the day in its ERROR row's title (bench routes watch_error_title).
pub const WATCH_ERROR: &str = "errored since";

/// Whether a row key or title is a watch's ERROR row (bench routes watch_error_title); here so triage and the queue's
/// red close read one spelling.
pub fn is_error_key(key: &str) -> bool {
    key.strip_prefix("check(watch): ")
        .and_then(|r| r.split_once(' '))
        .is_some_and(|(_, rest)| rest.starts_with(WATCH_ERROR))
}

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

/// The longest cause notes takes (notes-cli project_tasks/cause.rs MAX_LEN).
pub const CAUSE_MAX: usize = 128; // limit(fact): notes refuses a longer cause (project_tasks/cause.rs MAX_LEN)

/// Each byte outside `ok`, a `-` after a `-`, and a space when `ok`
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

/// The cause marker a fleet-bench row of `key` is filed with,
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
    use fleet_base::test_util::calls;

    /// A timer sets no KPI_BOARD, and dispatch read that as no board at all (ar-13060).
    #[test]
    fn the_board_is_its_default_when_the_environment_has_none() {
        let s = calls::Script::new();
        s.env("KPI_BOARD", "");
        assert_eq!(kpi_board(), "agent-runtime");
        // NEGATIVE CONTROL: a board the environment names is the board
        s.env("KPI_BOARD", "game");
        assert_eq!(kpi_board(), "game");
    }

    /// Group 1 of BOARD_KEY_ERE in `row`, the key the upsert and the retire pass find a row by.
    fn key_of(row: &str) -> Option<String> {
        let ere = Ere::new(BOARD_KEY_ERE).unwrap();
        let g = ere.captures(row)?;
        g.get(1)
            .copied()
            .flatten()
            .map(|(a, b)| row[a..b].to_string())
    }

    #[test]
    fn each_keyed_row_kind_has_its_key() {
        for (row, key) in [
            (
                "check(watch): spend tripped since 2026-11-01, expected: spend is healthy. #high",
                "check(watch): spend tripped since",
            ),
            (
                "check(alert): NodeDown hp-victus firing, alertmanager-fleet tripped since 2026-11-01",
                "check(alert): NodeDown hp-victus firing",
            ),
            (
                "check(alert): NodeDown hp-victus firing since 2026-10-31, alertmanager-fleet tripped",
                "check(alert): NodeDown hp-victus firing",
            ),
            (
                "check(red): watch voice-puck is red since 2026-12-14 #low",
                "check(red): watch voice-puck is red",
            ),
            (
                "check(red): voice-puck is red",
                "check(red): voice-puck is red",
            ),
            (
                "fix(tests): flake-json-stale flipped red 2026-11-30, expected: flake.json is fresh.",
                "fix(tests): flake-json-stale flipped red 2026-11-30",
            ),
            (
                "check(lesson): guard 0a1b2c3d: lesson \"x\" (a.md) was found again",
                "check(lesson): guard 0a1b2c3d:",
            ),
            (
                "fix(hold): liveness-179 went red after cleanup merges nc-76 (pr 1 at abc)",
                "fix(hold): liveness-179 went red",
            ),
            (
                "fix(logs): alpha error 8b645240: alpha: queue item x may not spill",
                "fix(logs): alpha error 8b645240:",
            ),
            (
                "fix(unit): foo.service failed: exit-code #high",
                "fix(unit): foo.service failed",
            ),
            (
                "fix(runner): beta is FAILED: 2026-10-30 why: no answer block #high",
                "fix(runner): beta is ",
            ),
        ] {
            assert_eq!(key_of(row).as_deref(), Some(key), "{row}");
        }
    }

    /// A typed row someone wrote is no key, so the triager may rewrite it.
    #[test]
    fn a_typed_row_someone_wrote_has_no_key() {
        for row in [
            "fix(logs): rotate the dream logs weekly #size/s",
            "fix(unit): the pane timer misses a beat",
            "fix(unit): tests failed on CI and nobody noticed",
        ] {
            assert_eq!(key_of(row), None, "{row}");
        }
    }

    #[test]
    fn key_watch_names_the_watch_in_either_shape() {
        let ere = Ere::new(WATCH_KEY_ERE).unwrap();
        let watch = |k: &str| key_watch(&ere, k);
        assert_eq!(
            watch("check(watch): spend tripped since 2026-11-01, expected: -").as_deref(),
            Some("spend")
        );
        assert_eq!(
            watch("fix(tests): playground-false-red flipped red 2026-11-30, expected: -")
                .as_deref(),
            Some("playground-false-red")
        );
        assert_eq!(
            watch("fix(hold): liveness-179 went red after cleanup merges nc-76"),
            None
        );
    }

    #[test]
    fn key_cause_escapes_every_byte_notes_refuses() {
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
        // a byte past ASCII is escaped byte by byte and never lowercased; no cause carries the "--" that ends a marker
        assert_eq!(
            key_cause("check(alert): \u{c9}t x--y firing").as_deref(),
            Some("check.alert:=C3=89t+x-=2Dy+firing")
        );
        // negative controls: no shape, an empty type or area, a backslash in the type
        assert_eq!(key_cause("no shape here"), None);
        assert_eq!(key_cause("(b): x"), None);
        assert_eq!(key_cause("a(): x"), None);
        assert_eq!(key_cause("a\\b(c): x"), None);
        assert_eq!(key_cause("a(b):x"), None);
        assert_eq!(key_cause(&format!("a(b): {}", "x".repeat(CAUSE_MAX))), None);
        assert!(key_cause(&format!("a(b): {}", "x".repeat(CAUSE_MAX - 4))).is_some());
    }
}
