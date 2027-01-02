//! What an answer on a dead gate's ask does to its row (reconcile.rs other_answer): the words and option slugs that
//! skip, hold or refuse, the verdict they give, and the why the row's drop or sheet line says.

use super::reconcile::{field, plain};
use crate::queue::asks;
use crate::queue::cancel::is_cancel_answer;
use fleet_base::ere::Ere;

/// An answer or cancel that says to skip the work; the human's alone drops a row.
pub(super) const SETTLE_SKIP: &str =
    r"\b(skip|skipped|drop|cancel|cancelled|abandon|scrap|not needed|no longer needed)\b";

/// An opening (`opening`) that defers the work: it starts with a hold, or ends on one ("b not yet", "do it later").
/// keep alone is no hold: "keep the new name" is work to do.
const SETTLE_HOLD: &str = r"^(hold|held|wait|parked?|defer|postpone|paused?|later|not yet|not now|keep (it|this|that|them) (held|on hold|parked|waiting|as is))\b|\b(later|not yet|not now|on hold)$";

/// An option slug that is a hold whatever its meaning says, the whole slug: keep-going and no-wait are work.
const HOLD_SLUG: &str = "^(hold|held|later|keep|wait|park|defer|postpone|pause|not-yet|not-now)$";

/// An opening that refuses the work: as settled as a hold.
const SETTLE_NO: &str =
    r"^(no|nope|reject|deny|decline|refuse|stop|do not|don[^ ]*t|never|neither|none|abort)\b";

/// An opening that reads as a no and is a go.
const SETTLE_GO: &str =
    r"^(no[ -]need|no-wait|no (problem|rush|objection)|(do not|don[^ ]*t) (wait|hold))";

/// Whether the row gate `g` names the drop its ask was answered with (asks::drops); `pick` is agent-ask answer-names'
/// output, an option a line.
pub(super) fn names_drop(g: &str, pick: &str) -> bool {
    let named: Vec<String> = pick.lines().map(str::to_lowercase).collect();
    asks::drops(g, &named)
}

/// The answer that settles a row on a dead gate, as its drop or its sheet line says it.
pub(super) fn answered_why(g: &str, aid: &str, pick: &str, who: &str, ans: &str) -> String {
    let waited = if names_drop(g, pick) {
        format!("which #{g} waited on")
    } else {
        format!("and #{g} waited on another answer")
    };
    format!("{who} answered \"{ans}\" to ask {aid}, {waited}")
}

/// What an answer on a dead gate's ask that is no decision sheet does to its row.
#[derive(Debug)]
pub(super) enum Other {
    /// The human's skip, or their pick of a drop or cancel option: the row drops.
    Drop,
    /// An answer that defers the work, or the human's no: the row stays with agents, dated, and nothing asks again
    /// (held).
    Held,
    /// Any other answer of the human's: the answer clears the gate and an agent does what it says (start).
    Start,
    /// Any other answer of the judge's or an agent's: the row goes on the decision sheet (sheet_dead).
    Sheet,
}

/// Where a decision is said: the first clause of an answer or of an option's meaning, lower case, past the option it
/// picks. "b: it is pushed. Keep the switch off" opens with "it is pushed", which is no hold.
fn opening(s: &str, pick: &str) -> String {
    let mut rest = s.to_lowercase().trim().to_string();
    for lead in ["in session:", pick, "ok", "please"] {
        let after = rest
            .strip_prefix(lead)
            .filter(|r| !r.starts_with(|c: char| c.is_alphanumeric()));
        let after = after.map(|r| r.trim_start_matches(|c: char| !c.is_alphanumeric()));
        if let Some(r) = after.filter(|r| !r.is_empty()) {
            rest = r.to_string();
        }
    }
    let clause = rest.split(['.', ',', ';', ':', '!', '(']).next();
    clause.unwrap_or_default().trim().to_string()
}

/// other_verdict: an answer of the human's is a decision, so it never puts the row on the sheet: words that open with a
/// hold hold it, over any skip after them; their skip, where their words or the picked option's meaning opens,
/// drops it ("a for the three keys. Drop the codex one" is none), and so does their pick of a drop or cancel option,
/// on an approval too, unless the words refuse it ("don't drop it"); an option that is a hold, a no, or
/// anything but the yes on an approval holds it; any other answer starts it. The judge's or an agent's holds it on a
/// hold option alone, and any other goes to the human on the sheet (P15, ar-7844). `pick` is agent-ask answer-names'
/// slug. Also who answered and the answer as a why quotes it, a bare slug with its meaning.
pub(super) fn other_verdict(ask: &str, pick: &str) -> (Other, String, String) {
    let pick = pick.to_lowercase();
    let pick = if pick.contains('\n') {
        ""
    } else {
        pick.as_str()
    };
    let mut ans = field(ask, "answer").to_string();
    let notes = field(ask, "option_notes")
        .split('|')
        .chain(std::iter::repeat(""));
    let note = field(ask, "options")
        .split('|')
        .zip(notes)
        .find(|(o, n)| !pick.is_empty() && o.to_lowercase() == pick && !n.is_empty())
        .map_or("", |(_, n)| n);
    let (said, means) = (opening(&ans, pick), opening(note, ""));
    let (hold, no, go) = (
        Ere::new(SETTLE_HOLD),
        Ere::new(SETTLE_NO),
        Ere::new(SETTLE_GO),
    );
    let refuses = |s: &str| no.is_match(s) && !go.is_match(s);
    let skip = Ere::icase(&format!("^{SETTLE_SKIP}"));
    // The words as typed, the pick left on: "drop: never worth it" refuses nothing.
    let drops = is_cancel_answer(pick) && !refuses(&opening(&ans, ""));
    let skips = drops || skip.is_match(&said) || skip.is_match(&means);
    let hold_slug = Ere::new(HOLD_SLUG).is_match(pick);
    if !note.is_empty() && ans.to_lowercase() == pick {
        ans = format!("{ans}: {note}");
    }
    // Unset is the human, as the judge reads it (ask/judge.rs).
    let by = field(ask, "answered_by");
    let verdict = if !(by.is_empty() || by == "human") {
        if hold_slug {
            Other::Held
        } else {
            Other::Sheet
        }
    } else if hold.is_match(&said) {
        Other::Held
    } else if skips {
        Other::Drop
    } else if hold_slug
        || hold.is_match(&means)
        || [said.as_str(), means.as_str(), pick]
            .into_iter()
            .any(refuses)
        || field(ask, "kind") == "approval"
    {
        Other::Held
    } else {
        Other::Start
    };
    let who = format!("the {}", if by.is_empty() { "human" } else { by });
    let cut = if ans.chars().count() > 160 { "..." } else { "" };
    (verdict, who, format!("{}{cut}", plain(&ans, 160)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_why_says_whether_the_gate_waited_on_the_drop_or_on_another_answer() {
        let why = |g: &str, pick: &str| answered_why(g, "X1", pick, "the human", "drop");
        assert_eq!(
            why("ask/X1/drop/move", "drop"),
            "the human answered \"drop\" to ask X1, which #ask/X1/drop/move waited on"
        );
        for (g, pick) in [("ask/X1/move", "drop"), ("ask/X1/drop/move", "drop\nmove")] {
            assert!(why(g, pick).ends_with("waited on another answer"), "{g}");
        }
    }

    #[test]
    fn no_answer_of_the_humans_reaches_the_sheet_and_the_judges_reaches_it_unless_it_picks_a_hold()
    {
        // answered_by; answer; options; option_notes; pick; verdict; the answer as the why quotes it. The first three
        // are the 2026-12-31 answers to EcznV6, yXUaBv and 3vmb0q, each put on a new sheet before ar-13135.
        let cases = [
            "human;hold;approve|hold;merges|nothing merges;hold;Held;hold: nothing merges",
            "human;hold;go|hold|later;flip|keep it GitHub-first|park;HOLD;Held;hold: keep it GitHub-first",
            "human;later;done|later;you set it up|keep Play off;later;Held;later: keep Play off",
            "human;keep;go|keep;flip it|skip the flip;keep;Drop;keep: skip the flip",
            "judge;later;go|later;go now|wait;later;Held;later: wait",
            "judge;b;a|b;go|skip it;b;Sheet;b: skip it",
            "human;a;a|b;keep it held until I say now|go;a;Held;a: keep it held until I say now",
            "human;later;done|later;you set it up|keep Play off;;Held;later",
            "human;wait;go|wait;merge it|hold the PR open;wait;Held;wait: hold the PR open",
            "human;No, leave it;a|b;go|stop;;Held;No, leave it",
            "human;b;a|b;use the old key|mint a new key;b;Start;b: mint a new key",
            "human;b;a|b;stop|run it, no need to wait;b;Start;b: run it, no need to wait",
            "human;stop;ship|stop;ship it|do not ship;stop;Held;stop: do not ship",
            "human;b;a|b;ship it|never ship it;b;Held;b: never ship it",
            "human;Neither, billing stays;a|b;go|go on;;Held;Neither, billing stays",
            "human;b not yet, CI is full;a|b;go|go on;b;Held;b not yet, CI is full",
            "human;b: skip it for now;a|b;go|go on;b;Drop;b: skip it for now",
            "human;a for three keys. Drop the codex one;a|b;go|go on;a;Start;a for three keys. Drop the codex one",
            "human;do it later;a|b;go|go on;;Held;do it later",
            "human;hold, do not drop it;a|b;go|go on;;Held;hold, do not drop it",
            "human;b: it is pushed. Keep the switch off;a|b;go|go on;b;Start;b: it is pushed. Keep the switch off",
            "human;b, and keep the old file;a|b;go|go on;b;Start;b, and keep the old file",
            "human;b - run it now, don't wait;a|b;go|go on;b;Start;b - run it now, don't wait",
            "human;no need to wait, go with b;a|b;go|go on;b;Start;no need to wait, go with b",
            "human;keep-new-name;a|keep-new-name;go|use the new name;keep-new-name;Start;keep-new-name: use the new name",
            "human;no-wait;a|no-wait;go|run it now;no-wait;Start;no-wait: run it now",
            "judge;keep-going;a|keep-going;go|carry on;keep-going;Sheet;keep-going: carry on",
            "judge;b;a|b;use the old key|mint a new key;b;Sheet;b: mint a new key",
            "human;drop;drop|move;close it|a new board;drop;Drop;drop: close it",
            "human;drop: never worth it;drop|move;close it|a new board;drop;Drop;drop: never worth it",
            "human;yes, drop it;drop|move;close it|a new board;drop;Drop;yes, drop it",
            "human;cancel: the plan covers it;go|cancel;;cancel;Drop;cancel: the plan covers it",
            "human;don't drop it;drop|move;close it|a new board;drop;Held;don't drop it",
            "human;hold, do not drop it;drop|move;close it|a new board;drop;Held;hold, do not drop it",
            "judge;drop;drop|move;close it|a new board;drop;Sheet;drop: close it",
        ];
        for c in cases {
            let f: Vec<&str> = c.split(';').collect();
            let ask = format!(
                "status: answered\nanswered_by: {}\nanswer: {}\noptions: {}\noption_notes: {}\n",
                f[0], f[1], f[2], f[3]
            );
            let (v, who, why) = other_verdict(&ask, f[4]);
            assert_eq!(
                (format!("{v:?}"), who, why),
                (f[5].to_string(), format!("the {}", f[0]), f[6].to_string()),
                "{c}"
            );
        }
    }

    #[test]
    fn an_answer_the_why_cuts_says_so() {
        let (_, _, why) = other_verdict(&format!("answer: go {}\n", "x".repeat(200)), "");
        assert!(why.ends_with("x...") && why.len() == 163, "{why}");
    }

    #[test]
    fn any_answer_but_the_yes_holds_an_approval() {
        let ask = |kind: &str| format!("kind: {kind}\nanswer: fix the title first\n");
        assert!(matches!(other_verdict(&ask("approval"), "").0, Other::Held));
        let drop = "kind: approval\noptions: approve|drop\nanswer: drop: the plan covers it\n";
        assert!(matches!(other_verdict(drop, "drop").0, Other::Drop));
        // NEGATIVE CONTROL: the same words on a question start the row.
        assert!(matches!(
            other_verdict(&ask("question"), "").0,
            Other::Start
        ));
    }
}
