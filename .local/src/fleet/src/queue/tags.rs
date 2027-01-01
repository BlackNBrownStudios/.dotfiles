//! The hold tags of a queue item and the gates of a board row, as pure functions: the board gate a
//! queue tag becomes and back (`queue_tag`, `board_tag`), and the refusal of a tag the
//! queue could not read (`check_tags`), so a gate is never silently open or shut. What the ask tags
//! read of the world comes in through `Asks`, so each rule is tested on strings.

use super::asks;
use super::gatetag::{self, Gate};
use super::glob::matches as glob;

/// requested: the tags of a row the human asked for (#requested).
pub fn requested(tags: &str) -> bool {
    super::hold::has_word(tags, "requested") || super::hold::has_word(tags, "#requested")
}

/// What a tag check reads of the asks: the why of `ask_pending` for a spec, and an ask's options.
pub struct Asks<'a> {
    pub pending: &'a dyn Fn(&str) -> String,
    pub options: &'a dyn Fn(&str) -> Vec<String>,
}

/// The first word of an option line without a trailing sentence mark (the word an answer matches).
fn word(opt: &str) -> &str {
    asks::option_word(opt)
}

fn after<'a>(t: &'a str, prefix: &str) -> &'a str {
    t.strip_prefix(prefix).unwrap_or(t)
}

/// The queue tags a board gate tag means, space-separated; None when it is no gate. `after/` and
/// `outbox/` have none: the gate verb reads the board for them. An `ask/<id>` naming no option, on
/// an ask that offers some, names them all but its wait options: any other answer releases it. An
/// `ask/<id>/<option>/...` names only the options that release the row: a wait option (`hold`,
/// `asks::releasing`) is left out.
pub fn queue_tag(board_tag: &str, options: &dyn Fn(&str) -> Vec<String>) -> Option<String> {
    let t = board_tag.strip_prefix('#').unwrap_or(board_tag);
    if glob("at/[0-9][0-9][0-9][0-9]", t) {
        return Some(format!("at:{}:{}", &t[3..5], &t[5..7]));
    }
    if glob(
        "at/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]/[0-9][0-9][0-9][0-9]",
        t,
    ) {
        return Some(format!("at:{}T{}:{}", &t[3..13], &t[14..16], &t[16..18]));
    }
    if glob("rbw/?*/?*", t) || glob("rbw//?*", t) {
        return Some(format!("rbw:{}", after(t, "rbw/")));
    }
    if glob("ask/?*/?*", t) {
        let rest = after(t, "ask/");
        let (id, opt) = rest.split_once('/')?;
        let words: Vec<&str> = opt.split('/').collect();
        return Some(format!("ask:{id}={}", asks::releasing(&words).join("+")));
    }
    if glob("ask/?*", t) {
        let id = after(t, "ask/");
        let words: Vec<String> = options(id)
            .iter()
            .filter(|o| !o.is_empty())
            .map(|o| word(o).to_string())
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        return Some(if words.is_empty() {
            format!("ask:{id}")
        } else {
            format!("ask:{id}={}", asks::releasing(&words).join("+"))
        });
    }
    if glob("pr/?*/?*/[0-9]*", t) {
        let (repo, n) = after(t, "pr/").rsplit_once('/')?;
        return Some(format!("pr:{repo}#{n}"));
    }
    if glob("hold/?*", t) {
        return Some(format!("hold:{}", after(t, "hold/")));
    }
    if glob("nightly/?*/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]", t) {
        let (repo, day) = after(t, "nightly/").split_once('/')?;
        return Some(format!("at:{day}T00:00 nightly:{repo}"));
    }
    if glob("nightly/?*", t) {
        return Some(format!("nightly:{}", after(t, "nightly/")));
    }
    if glob("ci/?*", t) {
        return Some(format!("ci:{}", after(t, "ci/")));
    }
    None
}

/// The board gate tag (no `#`) of a queue hold tag, a `nightly:` one dated `day` (the item's `at:`
/// date) when given; None when it has none: no hold tag, or a value a hashtag cannot carry
/// (letters, digits and `_ . / -`, not ending in `/`, `-` or `.`). An `ask:<id>=<options>` goes to
/// the row as its releasing options only (`asks::releasing`), so a wait option is never written.
pub fn board_tag(t: &str, day: Option<&str>) -> Option<String> {
    let gb = if glob("at:[0-9][0-9]:[0-9][0-9]", t) {
        format!("at/{}{}", &t[3..5], &t[6..8])
    } else if glob(
        "at:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]",
        t,
    ) {
        format!("at/{}/{}{}", &t[3..13], &t[14..16], &t[17..19])
    } else if glob("rbw:?*", t) {
        format!("rbw/{}", after(t, "rbw:"))
    } else if glob("ask:?*=?*", t) {
        let (id, opts) = after(t, "ask:").split_once('=')?;
        let words: Vec<&str> = opts.split('+').collect();
        format!("ask/{id}/{}", asks::releasing(&words).join("/"))
    } else if glob("ask:?*", t) {
        format!("ask/{}", after(t, "ask:"))
    } else if glob("pr:?*#?*", t) {
        let (repo, n) = after(t, "pr:").rsplit_once('#')?;
        format!("pr/{repo}/{n}")
    } else if glob("hold:?*", t) {
        format!("hold/{}", after(t, "hold:"))
    } else if glob("nightly:?*", t) {
        match day.filter(|d| !d.is_empty()) {
            Some(d) => format!("nightly/{}/{d}", after(t, "nightly:")),
            None => format!("nightly/{}", after(t, "nightly:")),
        }
    } else if glob("ci:?*", t) {
        format!("ci/{}", after(t, "ci:"))
    } else {
        return None;
    };
    let ok = !gb.is_empty()
        && gb
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        && !gb.ends_with(['/', '.', '-']);
    ok.then_some(gb)
}

/// What a check reads besides the tags: the item whose tags they are (`slug`, with `own_prs`, the
/// PRs it recorded), the desk classes agent-hold knows, and whether the tag is a board row's gate.
#[derive(Default)]
pub struct Ctx {
    pub slug: Option<String>,
    pub own_prs: Vec<String>,
    pub desk_classes: Vec<String>,
    pub board_gate: bool,
}

fn digits(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

fn num_in(b: &[u8], lo: u32, hi: u32) -> bool {
    b.len() == 2
        && digits(b)
        && (lo..=hi).contains(&std::str::from_utf8(b).unwrap().parse().unwrap())
}

/// `HH:MM`, 00:00 to 23:59.
fn clock(b: &[u8]) -> bool {
    b.len() == 5 && b[2] == b':' && num_in(&b[..2], 0, 23) && num_in(&b[3..], 0, 59)
}

/// `at:HH:MM` or `at:YYYY-MM-DDTHH:MM` (agent-land reads an `After deploy:` hold with it too).
pub(crate) fn time_tag(tag: &str) -> bool {
    let b = tag.strip_prefix("at:").unwrap_or("").as_bytes();
    match b.len() {
        5 => clock(b),
        16 => {
            digits(&b[..4])
                && b[4] == b'-'
                && num_in(&b[5..7], 1, 12)
                && b[7] == b'-'
                && num_in(&b[8..10], 1, 31)
                && b[10] == b'T'
                && clock(&b[11..])
        }
        _ => false,
    }
}

fn name_char(b: u8, extra: &[u8]) -> bool {
    b.is_ascii_alphanumeric() || extra.contains(&b)
}

/// A non-empty run of name characters (`[A-Za-z0-9` plus `extra`]).
fn name(s: &str, extra: &[u8]) -> bool {
    !s.is_empty() && s.bytes().all(|b| name_char(b, extra))
}

fn pr_tag(tag: &str) -> bool {
    let Some((repo, n)) = after(tag, "pr:").rsplit_once('#') else {
        return false;
    };
    // The regex's `#` is the last one: owner and repo take no `#`.
    let Some((owner, r)) = repo.split_once('/') else {
        return false;
    };
    name(owner, b"_.-") && name(r, b"_.-") && !n.is_empty() && digits(n.as_bytes())
}

fn ask_tag(tag: &str) -> bool {
    let s = after(tag, "ask:");
    let (id, opts) = match s.split_once('=') {
        Some((i, o)) => (i, Some(o)),
        None => (s, None),
    };
    name(id, b"_-") && opts.is_none_or(|o| !o.is_empty() && !o.chars().any(char::is_whitespace))
}

fn rbw_tag(tag: &str) -> bool {
    let Some((folder, entry)) = after(tag, "rbw:").split_once('/') else {
        return false;
    };
    !folder.chars().any(char::is_whitespace)
        && !entry.is_empty()
        && !entry.chars().any(char::is_whitespace)
}

fn resource(r: &str) -> bool {
    name(r, b"._-") && r != "." && r != ".."
}

fn join_lines(opts: &[String]) -> String {
    asks::options_text(opts).replace('\n', ",")
}

/// The refusal of the first tag of `tags` the queue could not read, as the message `agent-queue`
/// dies with; Ok when every tag is readable or no hold tag.
pub fn check(tags: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    tags.split_whitespace()
        .try_for_each(|t| check_one(t, ctx, asks))
}

/// One tag's refusal, if the queue could not read it. A gate in the board spelling is judged as its
/// colon twin and refused in its own words.
fn check_one(tag: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    if let Some(g) = Gate::parse(tag).filter(|g| g.board() == tag) {
        let twin = g.colon();
        return colon_one(&twin, ctx, asks).map_err(|m| m.replace(&twin, tag));
    }
    colon_one(tag, ctx, asks)
}

/// One colon-spelled tag's refusal (P5 of ar-12172 folds it into check_one in the board spelling).
fn colon_one(tag: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    let refuse = |ok: bool, msg: &str| {
        if ok {
            Ok(())
        } else {
            Err(msg.replace("{tag}", tag))
        }
    };
    if tag.starts_with("at:") {
        refuse(
            time_tag(tag),
            "a time tag is at/HHMM or at/YYYY-MM-DD/HHMM, not {tag}",
        )
    } else if tag.starts_with("pr:") {
        check_pr(tag, ctx)
    } else if tag.starts_with("nightly:") {
        refuse(
            name(after(tag, "nightly:"), b"_.-"),
            "a nightly tag is nightly/<repo>, the repo's name, not {tag}",
        )
    } else if tag.starts_with("ci:") {
        refuse(
            gatetag::ci_parts(after(tag, "ci:")).is_some(),
            &format!("{}, not {{tag}}", gatetag::CI_FORM),
        )
    } else if tag.starts_with("ask:") {
        check_ask(tag, ctx, asks)
    } else if tag.starts_with("hold:") {
        refuse(
            resource(after(tag, "hold:")),
            "a hold tag is hold/<resource>, an agent-hold name (letters, digits, . _ -), not {tag}",
        )
    } else if tag.starts_with("desk:") {
        check_desk(tag, ctx)
    } else if tag.starts_with("needs:") {
        refuse(
            tag == "needs:cluster"
                || tag == "needs:workflow-scope"
                || tag == "needs:fleet-ssh",
            "a needs tag is needs:cluster (an item that needs the cluster login stays on the workstation), needs:workflow-scope (an item whose PR changes .github/workflows stays on a host whose gh token holds the workflow scope) or needs:fleet-ssh (an item that ssh-es to a host that trusts only fleet clients, such as the mac-mini, or to the fleet lease holder, starts only on the tools lease holder), not {tag}",
        )
    } else if tag.starts_with("rbw:") {
        refuse(
            rbw_tag(tag),
            "an rbw tag is rbw/<folder>/<name>: a top-level folder (empty for an entry in no folder: rbw//<name>), then the entry name after the first /, no spaces in either, not {tag}",
        )
    } else if BOARD_FORMS.iter().any(|p| tag.starts_with(p)) {
        // A row gate no item tag spells (a dated nightly/, after/, a misshapen one).
        Err(match queue_tag(tag, asks.options) {
            Some(q) => format!(
                "{tag} is a board row's gate, which an item carries as {}",
                gatetag::item_form(&q).replace(' ', ",")
            ),
            None => format!("{tag} is a board row's gate form, which an item does not read"),
        })
    } else {
        Ok(())
    }
}

/// Why board tag `t` (bare, as `at/...`) is an `#at/` gate in neither form [`queue_tag`] reads, so it
/// never opens: the gate verb calls it dead, and dispatch does not start the row. None for any other
/// tag. notes refuses the same tag where a row is written (notes-cli `at_gate::refusal`);
/// `tests/fixtures/at-gates.tsv` holds both to it (ar-10069: a date-only `#at/2026-12-23` read as
/// no gate, and the row started a week early).
pub fn unread_at(t: &str) -> Option<String> {
    let rest = t.strip_prefix("at/")?;
    if queue_tag(t, &|_| Vec::new()).is_some() {
        return None;
    }
    let form = "a gate is #at/YYYY-MM-DD/HHMM or #at/HHMM, local time";
    Some(
        if glob("[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]", rest) {
            format!("#{t} names no hour, so it never opens: write #{t}/HHMM ({form})")
        } else {
            format!("#{t} is in neither gate form, so it never opens: {form}")
        },
    )
}

/// The prefixes of a board row's gate tags, which an item's tags never carry.
const BOARD_FORMS: [&str; 8] = [
    "at/", "rbw/", "ask/", "pr/", "hold/", "nightly/", "ci/", "after/",
];

/// A pr: tag's shape, and that it is not the item's own PR (a gate on it never releases).
fn check_pr(tag: &str, ctx: &Ctx) -> Result<(), String> {
    if !pr_tag(tag) {
        return Err(format!("a PR tag is pr/<owner>/<repo>/<N>, not {tag}"));
    }
    let pr = after(tag, "pr:").to_lowercase();
    match &ctx.slug {
        Some(slug) if ctx.own_prs.iter().any(|r| r.to_lowercase() == pr) => Err(format!(
            "{tag} is the PR {slug} opened itself: a gate on it waits for the item's own merge and never releases; set tags= without it"
        )),
        _ => Ok(()),
    }
}

/// A desk: tag names one of the agent-hold classes.
fn check_desk(tag: &str, ctx: &Ctx) -> Result<(), String> {
    if ctx.desk_classes.iter().any(|c| c == after(tag, "desk:")) {
        return Ok(());
    }
    Err(format!(
        "a desk tag is desk:<class>, one of: {}, not {tag}",
        ctx.desk_classes.join(" ")
    ))
}

/// Whether the ask's `why` (asks::pending) can still release an item, Ok(true) for a routed ask
/// waiting on its sheet row. An ask answered "reopen" whose delivery is still to run
/// (asks::REOPENING) stands as an open one does. An ask already cancelled, or answered with another
/// option, never can.
fn ask_standing(tag: &str, why: &str) -> Result<bool, String> {
    match why {
        "" | "pending" | asks::REOPENING => Ok(false),
        w if asks::is_routed(w) => Ok(true),
        "no such ask" => Err(format!(
            "{tag}: no agent-ask has that id; post the ask first"
        )),
        w if w == "asks unreadable" || w.ends_with("option unreadable") => Err(format!(
            "{tag}: its ask could not be read here ({w}); try again once the asks are readable"
        )),
        w => Err(format!(
            "{tag}: that ask can never release it ({w}); post a new one with agent-ask post"
        )),
    }
}

/// The ask tag's own checks, apart so `check` reads as one arm a tag.
fn check_ask(tag: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    if !ask_tag(tag) {
        return Err(format!(
            "an ask tag is ask/<id>[/<option>[/<option>]], not {tag}"
        ));
    }
    let spec = after(tag, "ask:");
    let routed = ask_standing(tag, &(asks.pending)(spec))?;
    // A board gate names a decision sheet's line on purpose: no option, but the human's.
    let last = tag.rsplit('=').next().unwrap_or(tag);
    if ctx.board_gate && last == "line" {
        return Ok(());
    }
    let opts = (asks.options)(spec.split('=').next().unwrap_or(spec));
    let text = asks::options_text(&opts);
    if text.is_empty() {
        return Ok(());
    }
    // With no option named, every answer releases the item, a "stop" among them.
    // A routed ask is released by the act its row stands for, which no option names (ar-8849).
    let Some((_, named)) = tag.split_once('=') else {
        return if routed {
            Ok(())
        } else {
            Err(format!(
            "{tag}: that ask offers {}; name the answers that release the item: {}/<option>[/<option>]",
            join_lines(&opts),
            Gate::parse(tag).map_or_else(|| tag.to_string(), |g| g.board())
        ))
        };
    };
    // A name the ask does not offer can never match an answer, so the item would wait for good.
    let mut rest = format!("+{}+", named.to_lowercase());
    for o in text.split('\n') {
        let w = word(o).to_lowercase();
        rest = rest.replace(&format!("+{w}+"), "+");
    }
    if rest != "+" {
        return Err(format!(
            "{tag}: that ask offers {}, and those are what an answer can match",
            join_lines(&opts)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts_of(id: &str) -> Vec<String> {
        match id {
            "A1" | "Routed" => vec!["go. now".into(), "stop".into()],
            "BLANK" => vec![String::new()],
            _ => Vec::new(),
        }
    }

    fn q(t: &str) -> Option<String> {
        queue_tag(t, &opts_of)
    }

    #[test]
    fn an_at_tag_in_neither_form_is_dead_and_names_its_hour() {
        let why = unread_at("at/2026-12-31").expect("dead");
        assert!(why.contains("write #at/2026-12-31/HHMM"), "{why}");
        assert!(unread_at("at/9am")
            .expect("dead")
            .contains("neither gate form"));
        // NEGATIVE CONTROL: both forms read, and a tag that is no at/ gate is not judged here.
        for t in ["at/0900", "at/2026-12-31/0900", "size/s", "after/ar-1"] {
            assert_eq!(unread_at(t), None, "{t}");
        }
    }

    #[test]
    fn a_board_gate_becomes_its_queue_hold() {
        for (board, queue) in [
            ("at/0900", "at:09:00"),
            ("#at/0900", "at:09:00"),
            ("at/2026-12-05/0930", "at:2026-12-05T09:30"),
            ("rbw/dev/key", "rbw:dev/key"),
            ("rbw//key", "rbw:/key"),
            ("ask/A1/go/stop", "ask:A1=go+stop"),
            ("ask/A1", "ask:A1=go+stop"),
            ("ask/Zz", "ask:Zz"),
            ("ask/BLANK", "ask:BLANK"),
            ("pr/o/r/12", "pr:o/r#12"),
            ("hold/mac", "hold:mac"),
            ("nightly/ci/2026-12-05", "at:2026-12-05T00:00 nightly:ci"),
            ("nightly/ci", "nightly:ci"),
            ("ci/o/r/t.yml/0a1b2c3", "ci:o/r/t.yml/0a1b2c3"),
            // a misshapen one is a gate too, which check refuses, so the gate verb calls it dead
            ("ci/o/r", "ci:o/r"),
        ] {
            assert_eq!(q(board).as_deref(), Some(queue), "{board}");
        }
    }

    #[test]
    fn a_tag_that_is_no_gate_has_no_queue_form() {
        for t in [
            "after/ar-1",
            "outbox/x",
            "at/090",
            "at/09000",
            "rbw/dev/",
            "pr/o/r/x",
            "ask/",
            "size/s",
            "",
        ] {
            assert_eq!(q(t), None, "{t}");
        }
    }

    #[test]
    fn a_queue_hold_becomes_its_board_gate_and_a_value_a_hashtag_cannot_carry_has_none() {
        for (queue, board) in [
            ("at:09:00", "at/0900"),
            ("at:2026-12-05T09:30", "at/2026-12-05/0930"),
            ("rbw:dev/key", "rbw/dev/key"),
            ("ask:A1", "ask/A1"),
            ("ask:A1=go+stop", "ask/A1/go/stop"),
            ("pr:o/r#12", "pr/o/r/12"),
            ("hold:mac", "hold/mac"),
            ("nightly:ci", "nightly/ci"),
            ("ci:o/r/t.yml/0a1b2c3", "ci/o/r/t.yml/0a1b2c3"),
        ] {
            assert_eq!(board_tag(queue, None).as_deref(), Some(board), "{queue}");
        }
        assert_eq!(
            board_tag("nightly:ci", Some("2026-12-05")).as_deref(),
            Some("nightly/ci/2026-12-05")
        );
        for t in [
            "rbw:dev/key name",
            "hold:a/",
            "hold:a.",
            "hold:a-",
            "after:x",
            "at:9:00",
            "desk:auth",
        ] {
            assert_eq!(board_tag(t, None), None, "{t}");
        }
    }

    #[test]
    fn a_wait_option_is_no_part_of_a_rows_ask_gate_either_way() {
        // read: a row written #ask/<id>/hold/now waits on now alone (ar-9073)
        assert_eq!(q("ask/A1/hold/now").as_deref(), Some("ask:A1=now"));
        assert_eq!(q("ask/A1/go/stop").as_deref(), Some("ask:A1=go+stop"));
        assert_eq!(q("ask/A1/hold").as_deref(), Some("ask:A1=hold"));
        // a bare gate on an ask offering go|stop is unchanged; one offering approve|hold waits on approve
        assert_eq!(q("ask/A1").as_deref(), Some("ask:A1=go+stop"));
        let opts = |_: &str| vec!["approve".to_string(), "hold".to_string()];
        assert_eq!(
            queue_tag("ask/Y3", &opts).as_deref(),
            Some("ask:Y3=approve")
        );
        // write: an item's every-option tag goes to its row as the releasing options
        assert_eq!(
            board_tag("ask:A1=hold+now", None).as_deref(),
            Some("ask/A1/now")
        );
        assert_eq!(
            board_tag("ask:A1=go+stop", None).as_deref(),
            Some("ask/A1/go/stop")
        );
        assert_eq!(
            board_tag("ask:A1=hold+wait", None).as_deref(),
            Some("ask/A1/hold/wait")
        );
    }

    #[test]
    fn a_gate_that_has_a_queue_form_round_trips_to_itself() {
        for board in [
            "at/0900",
            "at/2026-12-05/0930",
            "rbw/dev/key",
            "pr/o/r/12",
            "hold/mac",
            "ci/o/r/t.yml/0a1b2c3",
            "ask/Zz",
            "ask/A1/go/stop",
        ] {
            let queue = q(board).unwrap();
            assert_eq!(board_tag(&queue, None).as_deref(), Some(board), "{board}");
        }
    }

    fn ask_world() -> (impl Fn(&str) -> String, impl Fn(&str) -> Vec<String>) {
        let pending = |spec: &str| match spec.split('=').next().unwrap() {
            "A1" | "BLANK" | "Open" | "Zz" => String::new(),
            "Wait" => "pending".into(),
            "Reopening" => asks::REOPENING.into(),
            "Gone" => "no such ask".into(),
            "Off" => "asks unreadable".into(),
            "Dead" => "cancelled".into(),
            "Routed" => asks::ROUTED.into(),
            "RoutedRow" => format!("{} ar-8847", asks::ROUTED),
            "Hm" => "answered x, its option unreadable".into(),
            _ => "no such ask".into(),
        };
        (pending, |id: &str| opts_of(id))
    }

    fn check_with(tags: &str, ctx: &Ctx) -> Result<(), String> {
        let (p, o) = ask_world();
        check(
            tags,
            ctx,
            &Asks {
                pending: &p,
                options: &o,
            },
        )
    }

    fn refuse(tags: &str) -> String {
        check_with(tags, &Ctx::default()).unwrap_err()
    }

    #[test]
    fn a_readable_set_of_tags_passes() {
        let ctx = Ctx {
            desk_classes: vec!["auth".into(), "other".into()],
            ..Ctx::default()
        };
        check_with(
            "at:09:00 at:2026-12-05T23:59 pr:o/r#7 nightly:ci hold:mac-desk desk:auth needs:cluster needs:workflow-scope needs:fleet-ssh rbw:/key rbw:dev/a/b ask:Zz ask:A1=go+stop size/s validate",
            &ctx,
        )
        .unwrap();
        assert_eq!(check_with("", &Ctx::default()), Ok(()));
    }

    #[test]
    fn a_time_tag_refuses_every_malformed_time() {
        for t in [
            "at:24:00",
            "at:09:60",
            "at:9:00",
            "at:2026-13-01T09:00",
            "at:2026-12-32T09:00",
            "at:2026-12-00T09:00",
            "at:2026-12-05T9:00",
            "at:",
        ] {
            assert_eq!(
                refuse(t),
                format!("a time tag is at/HHMM or at/YYYY-MM-DD/HHMM, not {t}"),
                "{t}"
            );
        }
    }

    #[test]
    fn pr_nightly_hold_needs_and_rbw_tags_refuse_the_wrong_shape() {
        assert!(refuse("pr:o/r").starts_with("a PR tag is pr/<owner>/<repo>/<N>"));
        assert!(refuse("pr:o/r#x").starts_with("a PR tag"));
        assert!(refuse("pr:o#1").starts_with("a PR tag"));
        assert!(refuse("nightly:").starts_with("a nightly tag"));
        assert!(refuse("nightly:a/b").starts_with("a nightly tag"));
        for bad in ["ci:o/r", "ci:o/r/t.yml/main", "ci/o/r/tests/0a1b2c3", "ci/"] {
            let e = refuse(bad);
            assert!(e.contains(bad), "{e}");
        }
        assert!(refuse("ci/o/r").starts_with("a ci tag is ci/<owner>/<repo>/<workflow file>/<sha>"));
        assert!(refuse("hold:..").starts_with("a hold tag"));
        assert!(refuse("hold:a/b").starts_with("a hold tag"));
        assert!(refuse("needs:gpu").starts_with("a needs tag"));
        // deleted in ar-12139: only one machine could start such an item, so it sat while others had room
        assert!(refuse("needs:lease").starts_with("a needs tag"));
        assert!(refuse("rbw:nokey").starts_with("an rbw tag"));
        assert!(refuse("rbw:dev/").starts_with("an rbw tag"));
        assert!(refuse("rbw:de v/k").starts_with("an rbw tag"));
    }

    #[test]
    fn a_pr_tag_on_the_items_own_pr_is_refused_with_the_case_blind_forge_names() {
        let ctx = Ctx {
            slug: Some("it-1".into()),
            own_prs: vec!["O/R#5".into()],
            ..Ctx::default()
        };
        let e = check_with("pr:o/r#5", &ctx).unwrap_err();
        assert!(
            e.starts_with("pr:o/r#5 is the PR it-1 opened itself"),
            "{e}"
        );
        check_with("pr:o/r#6", &ctx).unwrap();
        // no slug, no own PR to compare with: the add's tags
        check_with("pr:o/r#5", &Ctx::default()).unwrap();
    }

    #[test]
    fn a_desk_tag_names_one_of_the_classes() {
        let ctx = Ctx {
            desk_classes: vec!["auth".into(), "other".into()],
            ..Ctx::default()
        };
        assert_eq!(
            check_with("desk:nope", &ctx).unwrap_err(),
            "a desk tag is desk:<class>, one of: auth other, not desk:nope"
        );
        assert!(check_with("desk:auth", &Ctx::default()).is_err());
    }

    #[test]
    fn an_ask_tag_refuses_an_ask_that_can_never_release_it() {
        assert!(refuse("ask:a!b").starts_with("an ask tag is ask/<id>"));
        assert!(refuse("ask:Zz=").starts_with("an ask tag is ask/<id>"));
        assert_eq!(
            refuse("ask:Gone"),
            "ask:Gone: no agent-ask has that id; post the ask first"
        );
        assert_eq!(
            refuse("ask:Off"),
            "ask:Off: its ask could not be read here (asks unreadable); try again once the asks are readable"
        );
        assert!(refuse("ask:Hm").contains("option unreadable); try again"));
        assert_eq!(
            refuse("ask:Dead"),
            "ask:Dead: that ask can never release it (cancelled); post a new one with agent-ask post"
        );
        check_with("ask:Wait", &Ctx::default()).unwrap();
        // ar-10567: an answer naming reopen holds until its delivery ran; it is no dead ask.
        check_with("ask:Reopening", &Ctx::default()).unwrap();
    }

    #[test]
    fn a_routed_ask_gates_bare_and_a_named_option_is_still_one_it_offers() {
        // The human's act releases it, not an option (ar-8849).
        check_with("ask:Routed", &Ctx::default()).unwrap();
        check_with("ask:Routed=go+stop", &Ctx::default()).unwrap();
        // one whose row a sheet has names it, and stands all the same (ar-10523)
        check_with("ask:RoutedRow", &Ctx::default()).unwrap();
        assert!(refuse("ask:Routed=bogus").ends_with("those are what an answer can match"));
    }

    #[test]
    fn an_ask_that_offers_options_wants_them_named_and_only_the_ones_it_offers() {
        assert_eq!(
            refuse("ask:A1"),
            "ask:A1: that ask offers go. now,stop; name the answers that release the item: ask/A1/<option>[/<option>]"
        );
        check_with("ask:A1=go", &Ctx::default()).unwrap();
        check_with("ask:A1=STOP+go", &Ctx::default()).unwrap();
        assert_eq!(
            refuse("ask:A1=go+wait"),
            "ask:A1=go+wait: that ask offers go. now,stop, and those are what an answer can match"
        );
        // an ask that offers none takes any name
        check_with("ask:Zz=whatever", &Ctx::default()).unwrap();
    }

    #[test]
    fn a_board_gate_may_name_a_sheets_line_and_an_item_may_not() {
        let ctx = Ctx {
            board_gate: true,
            ..Ctx::default()
        };
        check_with("ask:A1=line", &ctx).unwrap();
        for gone in ["lines", "project", "left"] {
            assert!(check_with(&format!("ask:A1={gone}"), &ctx).is_err());
        }
        assert!(check_with("ask:A1=line", &Ctx::default()).is_err());
    }

    #[test]
    fn a_gate_reads_in_either_spelling_and_a_row_only_form_names_the_item_tags() {
        let (p, _) = ask_world();
        let a = Asks {
            pending: &p,
            options: &opts_of,
        };
        let ctx = Ctx::default();
        for ok in [
            "at/0900",
            "at/2026-12-05/0930",
            "pr/o/r/7",
            "rbw/infra/key",
            "hold/gpu",
            "nightly/ci",
            "ci/o/r/t.yml/0a1b2c3",
            "ask/A1/go",
        ] {
            check(ok, &ctx, &a).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        // A board-spelled gate is refused as its colon twin is, in its own words.
        assert_eq!(
            check("ask/A1", &ctx, &a).unwrap_err(),
            "ask/A1: that ask offers go. now,stop; name the answers that release the item: ask/A1/<option>[/<option>]"
        );
        assert_eq!(
            check("ask/A1/wait", &ctx, &a).unwrap_err(),
            "ask/A1/wait: that ask offers go. now,stop, and those are what an answer can match"
        );
        assert_eq!(
            check("at/2599", &ctx, &a).unwrap_err(),
            "a time tag is at/HHMM or at/YYYY-MM-DD/HHMM, not at/2599"
        );
        assert_eq!(
            check("nightly/ci/2026-12-05", &ctx, &a).unwrap_err(),
            "nightly/ci/2026-12-05 is a board row's gate, which an item carries as at/2026-12-05/0000,nightly/ci"
        );
        assert_eq!(
            check("after/ar-1", &ctx, &a).unwrap_err(),
            "after/ar-1 is a board row's gate form, which an item does not read"
        );
    }

    #[test]
    fn the_first_bad_tag_is_the_one_refused() {
        assert!(refuse("at:09:00 hold:.. needs:gpu").starts_with("a hold tag"));
    }

    /// tests/fixtures/requested-tags.tsv: the table human_ask.bats holds the jq `requested` def to.
    #[test]
    fn requested_answers_the_shared_tag_table() {
        let rows = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/requested-tags.tsv"
        ))
        .unwrap();
        let mut n = 0;
        for line in rows
            .lines()
            .filter(|l| !l.starts_with("# ") && !l.is_empty())
        {
            let (tags, want) = line.split_once('\t').unwrap();
            let tags = if tags == "-" { "" } else { tags };
            assert_eq!(requested(tags), want == "true", "tags={tags:?}");
            n += 1;
        }
        assert!(n >= 7, "{n} rows read");
    }
}
