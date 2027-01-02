//! The human's word on a hold: `--by human` from their own shell, or their words a session relays
//! (--quote, checked by `agent-ask said`), and the ask they answered that a grant cites.
//!
//! A hold by: human takes the human's words and ends within a day. Before this, `set --by human`
//! checked nothing, so any session could write the stamp: the 2026-11-20 critical lockdown was re-set
//! 5 times as human from the CLI, and stood 5 days on a `keep` answer whose relayed words never said
//! keep (ask M0yWLL). Now the words are checked against the session's transcript, and the hold ends
//! by its until, so nothing asks the human to keep it (ar-6059).

use super::{die, field, text, Ctx, HUMAN_QUOTE_SECS};
use std::path::Path;
use std::process::{Command, Stdio};

fn agent_ask() -> String {
    crate::var_or("AGENT_ASK", "agent-ask")
}

/// Exit unless the quote, relayed by an agent session, names `res` and is words the human typed in
/// this session in the last HUMAN_QUOTE_SECS (agent-ask said, the relay's check). A group's run
/// takes words that name the group ("hold the fleet") for each of its members.
fn quote_is_human(verb: &str, res: &str, group: &str, quote: &str, now: i64) -> Result<(), i32> {
    // The words must be about this hold, so a stray "the" or "yes" from any message cannot stand for it.
    if !text::names_word(res, quote) && (group.is_empty() || !text::names_word(group, quote)) {
        return Err(die(
            1,
            format!("agent-hold {verb}: the quote does not name {res}; quote the human's words that {verb} it"),
        ));
    }
    let since = format!("@{}", now - HUMAN_QUOTE_SECS);
    let out = fleet_base::output(
        Command::new(agent_ask())
            .args(["said", "--since", &since, quote])
            .stdin(Stdio::null()),
    );
    match out {
        Ok(o) if o.status.success() => Ok(()),
        r => {
            let why = r.map_or_else(
                |_| String::new(),
                |o| {
                    let mut b = o.stdout;
                    b.extend_from_slice(&o.stderr);
                    String::from_utf8_lossy(&b)
                        .trim_end_matches('\n')
                        .to_string()
                },
            );
            let why = if why.is_empty() {
                "agent-ask said failed".into()
            } else {
                why
            };
            Err(die(
                1,
                format!("agent-hold {verb}: cannot {verb} {res} as the human's: {why}"),
            ))
        }
    }
}

/// `--by human` is the human's word. Outside a session the caller must be the human: an unknown
/// one may be an agent whose ancestors a sandbox hides (ar-11252), and a timer's unit is nobody's
/// hand. Exits 1 or 2 with why on stderr when it is refused.
pub(super) fn human_word(
    ctx: &Ctx,
    verb: &str,
    res: &str,
    quote: &str,
    now: i64,
) -> Result<(), i32> {
    if !ctx.in_session() {
        if !ctx.caller().human() {
            return Err(die(
                1,
                format!(
                    "agent-hold {verb}: --by human is refused, since the caller is {} and not the human (agent-panel caller): run it from their own shell or the Flow tab",
                    ctx.caller().kind
                ),
            ));
        }
        return Ok(());
    }
    if quote.is_empty() {
        return Err(die(
            2,
            format!("agent-hold {verb}: an agent session runs {verb} --by human only with --quote '<their words>', typed in this session; a hold of its own goes under its own name"),
        ));
    }
    quote_is_human(verb, res, &ctx.group, quote, now)
}

/// --pause-ask: `agent-ask paused <id> <res>` judges the ask (an answer of pause, hold or stop in the
/// last day, used once by its asker or relayer) and stamps it before the hold is written, so a write
/// that fails after it leaves the ask spent (ar-12182). Its refusal reaches stderr; exit 1.
pub(super) fn pause_ask(id: &str, res: &str) -> Result<(), i32> {
    let st = fleet_base::status(
        Command::new(agent_ask())
            .args(["paused", id, res])
            .stdin(Stdio::null())
            .stdout(Stdio::null()),
    );
    match st {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(1),
        Err(e) => Err(die(
            1,
            format!("agent-hold set: cannot run {}: {e}", agent_ask()),
        )),
    }
}

/// Ask `id`'s answered_at when the human answered it `verb` after the hold's since and it names
/// the resource and each name as a word in its question or context; else why on stderr, exit 1.
/// The ask is the proof, not the caller's word: an empty answered_by is refused, and the names are
/// a text match (asks carry no hold field).
pub(super) fn human_answer(
    verb: &str,
    res: &str,
    id: &str,
    f: &Path,
    names: &[String],
) -> Result<String, i32> {
    let out = fleet_base::output(
        Command::new(agent_ask())
            .args(["show", id])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let ask = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => return Err(die(1, format!("agent-hold {verb}: no ask {id}"))),
    };
    let askf = |k: &str| agent_core::line_value(&ask, k).to_string();
    if askf("answer") != verb || askf("answered_by") != "human" {
        return Err(die(
            1,
            format!("agent-hold {verb}: ask {id} is not answered {verb} by the human"),
        ));
    }
    let said = format!("{} {}", askf("question"), askf("context"));
    for w in std::iter::once(res).chain(names.iter().map(String::as_str)) {
        if !text::names_word(w, &said) {
            return Err(die(
                1,
                format!("agent-hold {verb}: ask {id} does not name {w}"),
            ));
        }
    }
    let at = askf("answered_at");
    let Some(t) = fleet_base::clock::epoch_of(&at).filter(|_| !at.is_empty()) else {
        return Err(die(
            1,
            format!("agent-hold {verb}: ask {id} has no readable answered_at"),
        ));
    };
    // An empty since is no time: `date -d ""` alone reads as today's midnight.
    let since = field(f, "since");
    let s = if since.is_empty() {
        None
    } else {
        fleet_base::clock::epoch_of(&since)
    };
    if t <= s.unwrap_or(0) {
        return Err(die(
            1,
            format!(
                "agent-hold {verb}: ask {id} was answered before the hold's since, nothing changed"
            ),
        ));
    }
    Ok(at)
}
