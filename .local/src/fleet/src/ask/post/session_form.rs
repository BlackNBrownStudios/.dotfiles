//! What a session's own post must carry (ar-13076): an approval names the human-only act it is
//! for, and an ask with options names its pick. A post from no session is not checked for either;
//! `--human-yes` is checked on every post.

use super::{no, Post, Res};
use crate::ask::sys::Env;
use crate::ask::{consent, route, EX_BAD_CALL};
use crate::store::text::oneline;
use agent_core::asks::Ask;

/// What `--no-recommend` may say: a choice only the human's taste or a fact only they hold settles.
const NO_RECOMMEND: [&str; 2] = ["taste", "knowledge"];

/// A session's question or gate with options names its pick (`--recommend`), so the judge, the
/// daily batch's `--take` and a reply of "go with your rec" can settle it; only a taste or
/// knowledge question is left open, said with `--no-recommend` (a `--recommend` beside it wins).
/// An approval a session files is the human's own (`session_approval`), and a question with no options
/// has no pick to name.
pub(super) fn session_recommend(p: &Post) -> Res<()> {
    if !p.no_recommend.is_empty() && !NO_RECOMMEND.contains(&p.no_recommend.as_str()) {
        return no(
            &format!(
                "agent-ask post: --no-recommend is one of {} (this is '{}')",
                NO_RECOMMEND.join(" "),
                p.no_recommend
            ),
            EX_BAD_CALL,
        );
    }
    let open = p.owner.is_empty()
        || p.kind == "approval"
        || p.options.is_empty()
        || !p.recommend.is_empty()
        || !p.no_recommend.is_empty();
    if open {
        return Ok(());
    }
    no("agent-ask post: no ask filed: it has options (a gate's default approve|hold counts) and no --recommend, so neither the judge nor the daily batch can settle it and the human answers it one reply at a time. Name the option you would pick with --recommend <option> --why \"<one sentence>\". Only a choice of the human's taste or a fact only they hold goes without one: --no-recommend taste|knowledge.", EX_BAD_CALL)
}

/// A session's approval names why it is the human's: a `capability: <key>` of its context that is
/// a key of the human-only table (capabilities.md) or a go hard gate (`HARD_GATES`). The table
/// unreadable counts as named, as `route::capability_unkeyed` reads it, so a moved doc cannot keep
/// a human-only act from the human.
fn names_human_act(env: &Env, context: &str) -> bool {
    let keys = route::keys_of(env);
    let gates: Vec<&str> = env.ctx.s("HARD_GATES").split_whitespace().collect();
    keys.is_empty()
        || route::named_capabilities(context)
            .iter()
            .any(|k| keys.contains(k) || gates.contains(&k.as_str()))
}

/// A session files an approval only for an act that is the human's alone (capabilities.md's human-only table, or a go hard gate) and names it; any other
/// is a gate, which the judge settles. The consent gate's own ask (`consent::asks_for_one`), an
/// audit (the human's review of the judge) and an approval the human floor raised keep theirs.
pub(super) fn session_approval(env: &Env, p: &Post, raised: bool) -> Res<()> {
    if p.owner.is_empty() || p.kind != "approval" || raised || !p.audit_of.is_empty() {
        return Ok(());
    }
    let stored = Ask::parse(&format!(
        "kind: approval\ncontext: {}\n",
        oneline(&p.context)
    ));
    if consent::asks_for_one(&stored) || names_human_act(env, &p.context) {
        return Ok(());
    }
    let gates = env.ctx.s("HARD_GATES");
    let keys = route::keys_of(env).join(" ");
    no(&format!("agent-ask post: no ask filed: a session's approval is the human's to answer, so it is only for an act that is theirs alone, named on a line of its own in --context: capability: <key>, a key of the human-only table of {} ({keys}) or a go hard gate ({gates}). Anything else is a gate: post it --kind gate with --recommend, and the judge settles it or sends it on.", env.ctx.s("AGENT_ASK_CAPABILITIES_DOC")), EX_BAD_CALL)
}

/// `--human-yes` is read on an approval only: a question or a gate has no reader that takes the
/// human's answer alone, and the judge would answer it with the flag unheard.
pub(super) fn human_yes_kind(p: &Post) -> Res<()> {
    if !p.human_yes || p.kind == "approval" {
        return Ok(());
    }
    no("agent-ask post: no ask filed: --human-yes is for --kind approval; the judge answers a question or a gate", EX_BAD_CALL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    /// A session's approval: refused unless it names a human-only key or a hard gate; the consent
    /// gate's ask, an audit, a floor-raised one and a post from no session pass (ar-13076).
    #[test]
    fn a_sessions_approval_names_a_human_only_act_or_is_refused() {
        let s = Scratch::new("approval-act");
        let doc = s.0.join("capabilities.md");
        write(
            &doc,
            "## The human's\n\n| Key | Action |\n| --- | --- |\n| `pay` | pay anything |\n",
        );
        let doc = doc.to_string_lossy().into_owned();
        let env = Env::for_test(
            s.0.clone(),
            &[
                ("AGENT_ASK_CAPABILITIES_DOC", &doc),
                ("HARD_GATES", "release external-send"),
            ],
        );
        let ask = |owner: &str, context: &str| Post {
            owner: owner.into(),
            kind: "approval".into(),
            context: context.into(),
            ..Post::default()
        };
        let ok = |p: &Post, raised: bool| session_approval(&env, p, raised).is_ok();
        assert!(ok(&ask("sid", "drives for CI.\ncapability: pay"), false));
        assert!(ok(
            &ask("sid", "the week 51 post. capability: external-send"),
            false
        ));
        assert!(ok(
            &ask("sid", "Its lines: x. (change 0123456789ab of o/r#5)"),
            false
        ));
        assert!(ok(&ask("sid", "it drops your row"), true));
        assert!(ok(&ask("", "a dispatch ask"), false));
        let audit = Post {
            audit_of: "q1".into(),
            ..ask("sid", "the judge's answer")
        };
        assert!(ok(&audit, false));
        // Negative controls: no key, a key of neither list, a key inside a word.
        assert!(!ok(
            &ask("sid", "PR 1986 has 2 findings: fix both, then land"),
            false
        ));
        assert!(!ok(&ask("sid", "capability: merge"), false));
        assert!(!ok(&ask("sid", "nocapability: pay"), false));
        // The table unreadable leaves the approval with the human.
        let gone = Env::for_test(
            s.0.clone(),
            &[("AGENT_ASK_CAPABILITIES_DOC", "/nonexistent")],
        );
        assert!(session_approval(&gone, &ask("sid", "no key"), false).is_ok());
    }

    /// A session's question or gate with options names its pick or says why it has none.
    #[test]
    fn a_sessions_ask_with_options_needs_a_recommend_or_a_reason_for_none() {
        let ask = |owner: &str, kind: &str, rec: &str, none: &str| Post {
            owner: owner.into(),
            kind: kind.into(),
            options: "a|b".into(),
            recommend: rec.into(),
            no_recommend: none.into(),
            ..Post::default()
        };
        let ok = |p: Post| session_recommend(&p).is_ok();
        assert!(ok(ask("sid", "question", "a", "")));
        assert!(ok(ask("sid", "question", "a", "taste")));
        assert!(ok(ask("sid", "gate", "", "taste")));
        assert!(ok(ask("sid", "question", "", "knowledge")));
        assert!(ok(ask("sid", "approval", "", "")));
        assert!(ok(ask("", "gate", "", "")));
        assert!(ok(Post {
            options: String::new(),
            ..ask("sid", "question", "", "")
        }));
        // Negative controls: no pick and no reason, an unknown reason.
        assert!(!ok(ask("sid", "question", "", "")));
        assert!(!ok(ask("sid", "gate", "", "")));
        assert!(!ok(ask("sid", "question", "", "lazy")));
        assert!(!ok(ask("", "question", "", "lazy")));
    }

    #[test]
    fn human_yes_is_refused_on_any_kind_but_an_approval() {
        let post = |kind: &str, human_yes: bool| Post {
            kind: kind.into(),
            human_yes,
            ..Post::default()
        };
        assert!(human_yes_kind(&post("approval", true)).is_ok());
        assert!(human_yes_kind(&post("gate", false)).is_ok());
        for kind in ["question", "gate"] {
            assert!(human_yes_kind(&post(kind, true)).is_err(), "{kind}");
        }
    }
}
