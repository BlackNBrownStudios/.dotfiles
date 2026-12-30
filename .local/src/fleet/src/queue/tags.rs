//! The hold tags of a queue item and the gates of a board row, as pure functions: the item gates a
//! row gate means and the row gate an item gate goes back as (`item_gates`, `row_gate`), and the
//! refusal of a tag the queue could not read (`check`), so a gate is never silently open or shut. What the ask tags
//! read of the world comes in through `Asks`, so each rule is tested on strings.

use super::asks;
use super::gatetag::Gate;
use super::glob::matches as glob;

/// requested: the tags of a row the human asked for.
pub fn requested(tags: &str) -> bool {
    super::hold::has_word(tags, "requested")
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

/// The item tags a board row's gate tag means, space-separated; None when it is no gate an item
/// reads. `after/` and `outbox/` have none: the gate verb reads the board for them. An `ask/<id>` naming no option,
/// on an ask that offers some, names them all but its wait options: any other answer releases it.
/// An `ask/<id>/<option>/...` names only the options that release the row: a wait option (`hold`,
/// `asks::releasing`) is left out.
pub fn item_gates(row_tag: &str, options: &dyn Fn(&str) -> Vec<String>) -> Option<String> {
    let t = row_tag.strip_prefix('#').unwrap_or(row_tag);
    let g = match Gate::parse(t)? {
        Gate::Rbw(v) if v.ends_with('/') => return None,
        Gate::Ask(spec) => {
            let (id, named) = spec.split_once('=').unwrap_or((&spec, ""));
            let words: Vec<String> = if named.is_empty() {
                options(id)
                    .iter()
                    .filter(|o| !o.is_empty())
                    .map(|o| word(o).to_string())
                    .collect()
            } else {
                named.split('+').map(str::to_string).collect()
            };
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            Gate::Ask(if words.is_empty() {
                id.to_string()
            } else {
                format!("{id}={}", asks::releasing(&words).join("+"))
            })
        }
        g => g,
    };
    Some(g.board())
}

/// The board row gate (no `#`) an item's gate tag goes back to its row as; None when it has none: no gate, or a value
/// a hashtag cannot carry (letters, digits and `_ . / -`, not ending in `/`, `-` or `.`). An ask gate
/// goes to the row as its releasing options only (`asks::releasing`), so a wait option is never
/// written.
pub fn row_gate(t: &str) -> Option<String> {
    let gb = match Gate::parse(t)? {
        Gate::Ask(spec) => match spec.split_once('=') {
            Some((id, opts)) => {
                let words: Vec<&str> = opts.split('+').collect();
                format!("ask/{id}/{}", asks::releasing(&words).join("/"))
            }
            None => format!("ask/{spec}"),
        },
        g => g.board(),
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

/// `HH:MM` or `YYYY-MM-DDTHH:MM`, a real clock time and calendar day.
fn valid_when(v: &str) -> bool {
    let b = v.as_bytes();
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

/// The time gate (`at/HHMM`, `at/YYYY-MM-DD/HHMM`) of a time written `HH:MM` or
/// `YYYY-MM-DDTHH:MM`, as a plan's `(at ...)` and a PR body's `After deploy: at:` hold write it;
/// None when it names no real time.
pub(crate) fn time_gate(when: &str) -> Option<String> {
    if !valid_when(when) {
        return None;
    }
    Some(
        if when.len() == 5 {
            Gate::Clock(when.to_string())
        } else {
            Gate::Moment(when.to_string())
        }
        .board(),
    )
}

fn name_char(b: u8, extra: &[u8]) -> bool {
    b.is_ascii_alphanumeric() || extra.contains(&b)
}

/// A non-empty run of name characters (`[A-Za-z0-9` plus `extra`]).
fn name(s: &str, extra: &[u8]) -> bool {
    !s.is_empty() && s.bytes().all(|b| name_char(b, extra))
}

/// `<owner>/<repo>#<N>`.
fn pr_ok(r: &str) -> bool {
    let Some((repo, n)) = r.rsplit_once('#') else {
        return false;
    };
    // The regex's `#` is the last one: owner and repo take no `#`.
    let Some((owner, r)) = repo.split_once('/') else {
        return false;
    };
    name(owner, b"_.-") && name(r, b"_.-") && !n.is_empty() && digits(n.as_bytes())
}

/// `<id>[=<option>[+<option>]]`.
fn ask_ok(s: &str) -> bool {
    let (id, opts) = match s.split_once('=') {
        Some((i, o)) => (i, Some(o)),
        None => (s, None),
    };
    name(id, b"_-") && opts.is_none_or(|o| !o.is_empty() && !o.chars().any(char::is_whitespace))
}

/// `<folder>/<name>`.
fn rbw_ok(v: &str) -> bool {
    let Some((folder, entry)) = v.split_once('/') else {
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

/// Every word an item's tags may be besides its gates, `desk:` and `needs:`, each with the file under
/// `fleet/src` that reads it. A new tag comes with its reader; one whose reader goes leaves with it
/// (`every_word_has_its_reader`). Why closed: any word was taken, and 45 of 87 kinds had no use left (ar-12335).
const WORDS: [(&str, &str); 24] = [
    ("adopt", "queue/redclose.rs"),
    ("alert", "queue/redclose.rs"),
    ("auth-pr", "dispatch/promote.rs"),
    ("cause", "dispatch/brief.rs"),
    ("cleanup", "queue/order.rs"),
    ("cloud-ok", "dispatch/routing.rs"),
    ("escalate", "dispatch/brief.rs"),
    ("final", "dispatch/brief.rs"),
    ("interrupt", "queue/storyfile.rs"),
    ("legal-pr", "dispatch/promote.rs"),
    ("measure", "dispatch/brief.rs"),
    ("past-files", "dispatch/locks.rs"),
    ("red", "queue/order.rs"),
    ("requested", "queue/hold.rs"),
    ("shaping", "dispatch/locks.rs"),
    ("sprint", "dispatch/marks.rs"),
    ("tier1", "dispatch/reads.rs"),
    ("tier2", "dispatch/reads.rs"),
    ("tier3", "dispatch/reads.rs"),
    ("trainee-batch", "dispatch/brief.rs"),
    ("trainee-review", "dispatch/brief.rs"),
    ("validate", "dispatch/locks.rs"),
    ("verify", "dispatch/brief.rs"),
    ("watch", "dispatch/runnow.rs"),
];

/// The tags that carry a value, each with its reader as in `WORDS`. `retry:` names its items with `/` between them:
/// `--tags` splits on a comma.
const VALUED: [(&str, &str); 3] = [
    ("cause:", "dispatch/brief.rs"),
    ("retry:", "dispatch/brief.rs"),
    ("size/", "queue/planrun.rs"),
];

/// A word no code reads, and what to write instead.
fn unread_word(tag: &str) -> Result<(), String> {
    let valued = |p: &str| tag.strip_prefix(p).is_some_and(|v| !v.is_empty());
    if WORDS.iter().any(|(w, _)| *w == tag) || VALUED.iter().any(|(p, _)| valued(p)) {
        return Ok(());
    }
    let kind = tag.split([':', '/']).next().unwrap_or(tag);
    let instead = match kind {
        k if k.starts_with('#') => format!("write it with no #: {}", tag.trim_start_matches('#')),
        "epic" => "name the epic with --epic".into(),
        "area" => "the area belongs on its board row".into(),
        "nightly" => "wait on a night with at/YYYY-MM-DD/HHMM".into(),
        _ => {
            let all = WORDS.iter().map(|(w, _)| w.to_string());
            let valued = VALUED.iter().map(|(p, _)| format!("{p}<value>"));
            format!(
                "an item tag is a gate, desk:<class>, needs:<what> or one of: {}",
                all.chain(valued).collect::<Vec<_>>().join(" ")
            )
        }
    };
    Err(format!("no code reads the item tag {tag}: {instead}"))
}

/// The gate kinds whose colon spelling (`ask:<id>=<opt>`) is retired (ar-12177), each with the
/// form to write instead, so a caller still writing it is told the one spelling.
const RETIRED_COLON: [(&str, &str); 5] = [
    ("at:", "at/HHMM or at/YYYY-MM-DD/HHMM"),
    ("pr:", "pr/<owner>/<repo>/<N>"),
    ("ask:", "ask/<id>[/<option>[/<option>]]"),
    ("hold:", "hold/<resource>"),
    ("rbw:", "rbw/<folder>/<name>"),
];

/// The refusal of `tag` when it spells a gate the retired colon way.
pub fn retired_colon(tag: &str) -> Option<String> {
    let (_, form) = RETIRED_COLON.iter().find(|(p, _)| tag.starts_with(p))?;
    Some(format!(
        "{tag} is the retired colon spelling of a gate, which nothing reads: write {form}"
    ))
}

/// One tag's refusal, if the queue could not read it.
fn check_one(tag: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    if let Some(why) = retired_colon(tag) {
        return Err(why);
    }
    let refuse = |ok: bool, msg: &str| {
        if ok {
            Ok(())
        } else {
            Err(msg.replace("{tag}", tag))
        }
    };
    match Gate::parse(tag).filter(|g| g.board() == tag) {
        Some(Gate::Clock(v) | Gate::Moment(v)) => refuse(
            valid_when(&v),
            "a time tag is at/HHMM or at/YYYY-MM-DD/HHMM, not {tag}",
        ),
        Some(Gate::Pr(r)) => check_pr(tag, &r, ctx),
        Some(Gate::Ask(spec)) => check_ask(tag, &spec, ctx, asks),
        Some(Gate::Hold(r)) => refuse(
            resource(&r),
            "a hold tag is hold/<resource>, an agent-hold name (letters, digits, . _ -), not {tag}",
        ),
        Some(Gate::Rbw(v)) => refuse(
            rbw_ok(&v),
            "an rbw tag is rbw/<folder>/<name>: a top-level folder (empty for an entry in no folder: rbw//<name>), then the entry name after the first /, no spaces in either, not {tag}",
        ),
        None if tag.starts_with("desk:") => check_desk(tag, ctx),
        None if tag.starts_with("needs:") => refuse(
            tag == "needs:cluster" || tag == "needs:workflow-scope" || tag == "needs:fleet-ssh",
            "a needs tag is needs:cluster (an item that needs the cluster login stays on the workstation), needs:workflow-scope (an item whose PR changes .github/workflows stays on a host whose gh token holds the workflow scope) or needs:fleet-ssh (an item that ssh-es to a host that trusts only fleet clients, such as the mac-mini, or to the fleet lease holder, starts only on the tools lease holder), not {tag}",
        ),
        // A row gate no item tag spells (after/, a misshapen one).
        None if BOARD_FORMS.iter().any(|p| tag.starts_with(p)) => {
            Err(match item_gates(tag, asks.options) {
                Some(q) => format!(
                    "{tag} is a board row's gate, which an item carries as {}",
                    q.replace(' ', ",")
                ),
                None => format!("{tag} is a board row's gate form, which an item does not read"),
            })
        }
        _ => unread_word(tag),
    }
}

/// Why board tag `t` (bare, as `at/...`) is an `#at/` gate in neither form [`item_gates`] reads, so it
/// never opens: the gate verb calls it dead, and dispatch does not start the row. None for any other
/// tag. notes refuses the same tag where a row is written (notes-cli `at_gate::refusal`);
/// `tests/fixtures/at-gates.tsv` holds both to it (ar-10069: a date-only `#at/2026-12-23` read as
/// no gate, and the row started a week early).
pub fn unread_at(t: &str) -> Option<String> {
    let rest = t.strip_prefix("at/")?;
    if item_gates(t, &|_| Vec::new()).is_some() {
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
const BOARD_FORMS: [&str; 6] = ["at/", "rbw/", "ask/", "pr/", "hold/", "after/"];

/// A PR gate's shape, and that it is not the item's own PR (a gate on it never releases).
fn check_pr(tag: &str, r: &str, ctx: &Ctx) -> Result<(), String> {
    if !pr_ok(r) {
        return Err(format!("a PR tag is pr/<owner>/<repo>/<N>, not {tag}"));
    }
    let pr = r.to_lowercase();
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

/// The ask gate's own checks on its `spec` (`<id>[=<option>+...]`), apart so `check` reads as one
/// arm a tag.
fn check_ask(tag: &str, spec: &str, ctx: &Ctx, asks: &Asks) -> Result<(), String> {
    if !ask_ok(spec) {
        return Err(format!(
            "an ask tag is ask/<id>[/<option>[/<option>]], not {tag}"
        ));
    }
    let routed = ask_standing(tag, &(asks.pending)(spec))?;
    // A board gate names a decision sheet's line on purpose: no option, but the human's.
    let last = spec.rsplit('=').next().unwrap_or(spec);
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
    let Some((_, named)) = spec.split_once('=') else {
        return if routed {
            Ok(())
        } else {
            Err(format!(
            "{tag}: that ask offers {}; name the answers that release the item: {tag}/<option>[/<option>]",
            join_lines(&opts),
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
    use crate::json;

    fn opts_of(id: &str) -> Vec<String> {
        match id {
            "A1" | "Routed" => vec!["go. now".into(), "stop".into()],
            "BLANK" => vec![String::new()],
            _ => Vec::new(),
        }
    }

    fn q(t: &str) -> Option<String> {
        item_gates(t, &opts_of)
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
    fn a_board_gate_becomes_its_item_gates() {
        for (board, item) in [
            ("at/0900", "at/0900"),
            ("#at/0900", "at/0900"),
            ("at/2026-12-05/0930", "at/2026-12-05/0930"),
            ("rbw/dev/key", "rbw/dev/key"),
            ("rbw//key", "rbw//key"),
            ("ask/A1/go/stop", "ask/A1/go/stop"),
            ("ask/A1", "ask/A1/go/stop"),
            ("ask/Zz", "ask/Zz"),
            ("ask/BLANK", "ask/BLANK"),
            ("pr/o/r/12", "pr/o/r/12"),
            ("hold/mac", "hold/mac"),
        ] {
            assert_eq!(q(board).as_deref(), Some(item), "{board}");
        }
    }

    #[test]
    fn a_tag_that_is_no_gate_reads_as_none() {
        for t in [
            "after/ar-1",
            "outbox/x",
            "at/090",
            "at/09000",
            "rbw/dev/",
            "pr/o/r/x",
            "ask/",
            "size/s",
            "ask:A1=go",
            "nightly/ci",
            "",
        ] {
            assert_eq!(q(t), None, "{t}");
        }
    }

    #[test]
    fn an_item_gate_goes_back_to_its_row_and_a_value_a_hashtag_cannot_carry_has_none() {
        for t in [
            "at/0900",
            "at/2026-12-05/0930",
            "rbw/dev/key",
            "ask/A1",
            "ask/A1/go/stop",
            "pr/o/r/12",
            "hold/mac",
        ] {
            assert_eq!(row_gate(t).as_deref(), Some(t), "{t}");
        }
        for t in ["rbw/dev/key.", "hold:mac", "after/x", "at/900", "desk:auth"] {
            assert_eq!(row_gate(t), None, "{t}");
        }
    }

    #[test]
    fn a_wait_option_is_no_part_of_a_rows_ask_gate_either_way() {
        // read: a row written #ask/<id>/hold/now waits on now alone (ar-9073)
        assert_eq!(q("ask/A1/hold/now").as_deref(), Some("ask/A1/now"));
        assert_eq!(q("ask/A1/go/stop").as_deref(), Some("ask/A1/go/stop"));
        assert_eq!(q("ask/A1/hold").as_deref(), Some("ask/A1/hold"));
        // a bare gate on an ask offering go|stop is unchanged; one offering approve|hold waits on approve
        assert_eq!(q("ask/A1").as_deref(), Some("ask/A1/go/stop"));
        let opts = |_: &str| vec!["approve".to_string(), "hold".to_string()];
        assert_eq!(
            item_gates("ask/Y3", &opts).as_deref(),
            Some("ask/Y3/approve")
        );
        // write: an item's every-option gate goes to its row as the releasing options
        assert_eq!(row_gate("ask/A1/hold/now").as_deref(), Some("ask/A1/now"));
        assert_eq!(
            row_gate("ask/A1/go/stop").as_deref(),
            Some("ask/A1/go/stop")
        );
        assert_eq!(
            row_gate("ask/A1/hold/wait").as_deref(),
            Some("ask/A1/hold/wait")
        );
    }

    #[test]
    fn a_read_gate_round_trips_to_itself() {
        for board in [
            "at/0900",
            "at/2026-12-05/0930",
            "rbw/dev/key",
            "pr/o/r/12",
            "hold/mac",
            "ask/Zz",
            "ask/A1/go/stop",
        ] {
            let item = q(board).unwrap();
            assert_eq!(row_gate(&item).as_deref(), Some(board), "{board}");
        }
    }

    #[test]
    fn a_time_gate_is_written_from_a_real_time_only() {
        assert_eq!(time_gate("09:30").as_deref(), Some("at/0930"));
        assert_eq!(
            time_gate("2027-01-21T09:30").as_deref(),
            Some("at/2027-01-21/0930")
        );
        for t in ["24:00", "9:30", "2027-13-01T09:00", "2027-01-21", ""] {
            assert_eq!(time_gate(t), None, "{t}");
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
            "at/0900 at/2026-12-05/2359 pr/o/r/7 hold/mac-desk desk:auth needs:cluster needs:workflow-scope needs:fleet-ssh rbw//key rbw/dev/a/b ask/Zz ask/A1/go/stop size/s validate",
            &ctx,
        )
        .unwrap();
        assert_eq!(check_with("", &Ctx::default()), Ok(()));
    }

    /// The code of `file` under `src/`, without its tests.
    fn code_of(file: &str) -> String {
        let src = std::fs::read_to_string(format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR")));
        let src = src.unwrap_or_else(|e| panic!("{file}: {e}"));
        src.split("#[cfg(test)]").next().unwrap().to_string()
    }

    /// ar-12335: a tag stays on the list only while the file it names reads it.
    #[test]
    fn every_word_has_its_reader() {
        for (word, file) in WORDS.iter().chain(&VALUED) {
            let needle = match *word {
                "tier1" | "tier2" | "tier3" => "\" tier\"".to_string(),
                "requested" => "tags::requested(".to_string(),
                // A value is read as `tag_value(tags, "cause")`.
                w if w.ends_with(':') => {
                    format!("tag_value(tags, \"{}\")", w.trim_end_matches(':'))
                }
                w => format!("\"{w}\""),
            };
            assert!(
                code_of(file).contains(&needle),
                "{word}: {file} does not read it, so take it off the list or name its reader"
            );
        }
    }

    /// The class rules match item tags too, so a tag they name must be one an item can carry.
    #[test]
    fn a_class_rule_names_only_tags_an_item_can_carry() {
        const CLASSES: &str = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/fleet-dispatch/classes.json"
        );
        const SPEND: &str = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/spend-work/classes"
        );
        let classes = json::parse(&std::fs::read_to_string(CLASSES).unwrap()).unwrap();
        let mut named: Vec<String> = classes
            .at("classes")
            .items()
            .iter()
            .flat_map(|c| c.at("tags").items())
            .map(|t| t.as_str().unwrap().to_string())
            .collect();
        let spend = std::fs::read_to_string(SPEND).unwrap();
        named.extend(
            spend
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split_whitespace().next())
                .flat_map(|rule| rule.split(','))
                .filter_map(|r| r.strip_prefix("tag:"))
                .map(str::to_string),
        );
        assert!(named.len() >= 4, "{named:?}");
        for t in named {
            assert_eq!(unread_word(&t), Ok(()), "{t}");
        }
    }

    #[test]
    fn a_tag_no_code_reads_is_refused_with_what_to_write() {
        for (tag, says) in [
            ("night", "one of: adopt"),
            ("ui", "size/<value>"),
            ("ar-9703", "one of:"),
            ("tier/3", "tier3"),
            ("cause:", "cause:<value>"),
            ("#requested", "write it with no #: requested"),
            ("nightly/x", "at/YYYY-MM-DD/HHMM"),
            ("epic:ar-1", "--epic"),
            ("area:fleet", "on its board row"),
        ] {
            let why = refuse(tag);
            assert!(
                why.starts_with(&format!("no code reads the item tag {tag}: ")),
                "{why}"
            );
            assert!(why.contains(says), "{tag}: {why}");
        }
        assert!(refuse("tier3 night").contains("item tag night"));
        check_with(
            "tier3 red cause:ab12 retry:ar-1/ar-2 size/m",
            &Ctx::default(),
        )
        .unwrap();
    }

    #[test]
    fn the_retired_colon_spelling_is_refused_with_the_form_to_write() {
        for (t, form) in [
            ("at:09:00", "at/HHMM or at/YYYY-MM-DD/HHMM"),
            ("pr:o/r#7", "pr/<owner>/<repo>/<N>"),
            ("ask:A1=go", "ask/<id>[/<option>[/<option>]]"),
            ("hold:gpu", "hold/<resource>"),
            ("rbw:dev/key", "rbw/<folder>/<name>"),
        ] {
            assert_eq!(
                refuse(t),
                format!("{t} is the retired colon spelling of a gate, which nothing reads: write {form}"),
                "{t}"
            );
        }
        // NEGATIVE CONTROL: the colon tags that are no gate stay readable.
        let ctx = Ctx {
            desk_classes: vec!["auth".into()],
            ..Ctx::default()
        };
        check_with("desk:auth needs:cluster cause:x retry:ar-1", &ctx).unwrap();
    }

    #[test]
    fn a_time_tag_refuses_every_malformed_time() {
        for t in [
            "at/2400",
            "at/0960",
            "at/2026-13-01/0900",
            "at/2026-12-32/0900",
            "at/2026-12-00/0900",
        ] {
            assert_eq!(
                refuse(t),
                format!("a time tag is at/HHMM or at/YYYY-MM-DD/HHMM, not {t}"),
                "{t}"
            );
        }
        for t in ["at/900", "at/2026-12-05/900"] {
            assert_eq!(
                refuse(t),
                format!("{t} is a board row's gate form, which an item does not read"),
                "{t}"
            );
        }
    }

    #[test]
    fn pr_hold_needs_and_rbw_tags_refuse_the_wrong_shape() {
        assert!(refuse("pr/o/r").starts_with("pr/o/r is a board row's gate form"));
        assert!(refuse("pr/o/r/x").starts_with("pr/o/r/x is a board row's gate form"));
        assert!(refuse("hold/..").starts_with("a hold tag"));
        assert!(refuse("hold/a/b").starts_with("hold/a/b is a board row's gate form"));
        assert!(refuse("needs:gpu").starts_with("a needs tag"));
        // deleted in ar-12139: only one machine could start such an item, so it sat while others had room
        assert!(refuse("needs:lease").starts_with("a needs tag"));
        assert!(refuse("rbw/nokey").starts_with("rbw/nokey is a board row's gate form"));
        assert!(refuse("rbw/dev/").starts_with("an rbw tag"));
    }

    #[test]
    fn a_pr_tag_on_the_items_own_pr_is_refused_with_the_case_blind_forge_names() {
        let ctx = Ctx {
            slug: Some("it-1".into()),
            own_prs: vec!["O/R#5".into()],
            ..Ctx::default()
        };
        let e = check_with("pr/o/r/5", &ctx).unwrap_err();
        assert!(
            e.starts_with("pr/o/r/5 is the PR it-1 opened itself"),
            "{e}"
        );
        check_with("pr/o/r/6", &ctx).unwrap();
        // no slug, no own PR to compare with: the add's tags
        check_with("pr/o/r/5", &Ctx::default()).unwrap();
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
        assert!(refuse("ask/a!b").starts_with("an ask tag is ask/<id>"));
        assert_eq!(
            refuse("ask/Gone"),
            "ask/Gone: no agent-ask has that id; post the ask first"
        );
        assert_eq!(
            refuse("ask/Off"),
            "ask/Off: its ask could not be read here (asks unreadable); try again once the asks are readable"
        );
        assert!(refuse("ask/Hm").contains("option unreadable); try again"));
        assert_eq!(
            refuse("ask/Dead"),
            "ask/Dead: that ask can never release it (cancelled); post a new one with agent-ask post"
        );
        check_with("ask/Wait", &Ctx::default()).unwrap();
        // ar-10567: an answer naming reopen holds until its delivery ran; it is no dead ask.
        check_with("ask/Reopening", &Ctx::default()).unwrap();
    }

    #[test]
    fn a_routed_ask_gates_bare_and_a_named_option_is_still_one_it_offers() {
        // The human's act releases it, not an option (ar-8849).
        check_with("ask/Routed", &Ctx::default()).unwrap();
        check_with("ask/Routed/go/stop", &Ctx::default()).unwrap();
        // one whose row a sheet has names it, and stands all the same (ar-10523)
        check_with("ask/RoutedRow", &Ctx::default()).unwrap();
        assert!(refuse("ask/Routed/bogus").ends_with("those are what an answer can match"));
    }

    #[test]
    fn an_ask_that_offers_options_wants_them_named_and_only_the_ones_it_offers() {
        assert_eq!(
            refuse("ask/A1"),
            "ask/A1: that ask offers go. now,stop; name the answers that release the item: ask/A1/<option>[/<option>]"
        );
        check_with("ask/A1/go", &Ctx::default()).unwrap();
        check_with("ask/A1/STOP/go", &Ctx::default()).unwrap();
        assert_eq!(
            refuse("ask/A1/go/wait"),
            "ask/A1/go/wait: that ask offers go. now,stop, and those are what an answer can match"
        );
        // an ask that offers none takes any name
        check_with("ask/Zz/whatever", &Ctx::default()).unwrap();
    }

    #[test]
    fn a_board_gate_may_name_a_sheets_line_and_an_item_may_not() {
        let ctx = Ctx {
            board_gate: true,
            ..Ctx::default()
        };
        check_with("ask/A1/line", &ctx).unwrap();
        for gone in ["lines", "project", "left"] {
            assert!(check_with(&format!("ask/A1/{gone}"), &ctx).is_err());
        }
        assert!(check_with("ask/A1/line", &Ctx::default()).is_err());
    }

    #[test]
    fn a_row_only_gate_form_is_refused() {
        assert_eq!(
            refuse("after/ar-1"),
            "after/ar-1 is a board row's gate form, which an item does not read"
        );
    }

    #[test]
    fn the_first_bad_tag_is_the_one_refused() {
        assert!(refuse("at/0900 hold/.. needs:gpu").starts_with("a hold tag"));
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
