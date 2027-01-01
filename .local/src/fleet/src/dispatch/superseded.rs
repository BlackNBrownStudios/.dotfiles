//! The merged PRs that landed an item's work when its own PR was closed as superseded (ar-13462). The land brief
//! tells a lander to close such a PR with "superseded by #<n>" and end, so that close is its work done, not a
//! failure: ar-12468's run af601ec5 closed #7696 for the merged #7841 and was stamped failed. A replacement still
//! open or itself closed landed nothing, so the item fails as before (ar-13211: #8158 for the open #8173).
//! settle_state.rs `superseded` closes the item on what [`replaced`] finds.

use super::closers::{pr_line, state_of};
use super::key_text;
use super::reapclose::{close_text, is_adopt, Unread};
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use fleet_store::queue::cancelverbs::{pull_ref, PR_URL};

/// The PRs that hold the item's work, each merged, `oids` their merge commits in step.
#[derive(Debug, PartialEq)]
pub(super) struct Replaced {
    /// The first PR that replaced one of the item's own.
    pub(super) first: String,
    pub(super) prs: Vec<String>,
    pub(super) oids: Vec<String>,
}

/// The merged PRs in place of `pr`, the item's PRs of which one closed unmerged: each one merged itself, or the
/// merged PR its close comment (made at most `window` seconds before the close) says superseded it. None when a
/// closed one names no PR or one that has not merged, and for an adopt item, whose close is judged by the decision
/// it cites (reapclose.rs adopt_close_decision).
pub(super) fn replaced(it: &Value, pr: &str, window: i64) -> Result<Option<Replaced>, Unread> {
    if is_adopt(it) {
        return Ok(None);
    }
    let project = key_text(it, "project");
    let (mut first, mut prs, mut oids) = (String::new(), vec![], vec![]);
    for own in pr.split_whitespace() {
        let (landed, oid) = match merge_commit(own, &project)? {
            Some(oid) => (own.to_string(), oid),
            None => {
                let Some(by) = superseded_by(&close_text(it, own, window)?, own) else {
                    return Ok(None);
                };
                let Some(oid) = merge_commit(&by, &project)? else {
                    return Ok(None);
                };
                if first.is_empty() {
                    first.clone_from(&by);
                }
                (by, oid)
            }
        };
        if !prs.contains(&landed) {
            prs.push(landed);
            oids.push(oid);
        }
    }
    // Every PR reads merged now, though one read closed a moment ago: the next pass settles it by its merge.
    if first.is_empty() {
        return Err(Unread);
    }
    Ok(Some(Replaced { first, prs, oids }))
}

/// The PR's merge commit, None while it is not merged or its forge knows no such PR.
fn merge_commit(pr: &str, project: &str) -> Result<Option<String>, Unread> {
    let line = match pr_line(pr, project, "state,mergeCommit", ".") {
        Ok(line) => line,
        Err(3) => return Ok(None),
        Err(_) => return Err(Unread),
    };
    match state_of(&line) {
        (state, oid) if state == "MERGED" && !oid.is_empty() => Ok(Some(oid)),
        (state, _) if state == "OPEN" || state == "CLOSED" => Ok(None),
        _ => Err(Unread),
    }
}

/// The PR a close comment says superseded `own`, as owner/repo#N: the first after the land brief's words
/// "superseded by", a bare #N in `own`'s repo.
fn superseded_by(text: &str, own: &str) -> Option<String> {
    let named = Ere::icase(&format!(
        "superseded by (PR )?(https?{PR_URL}|([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)?#[0-9]+)"
    ));
    let (a, b) = named.captures(text)?.get(2).copied().flatten()?;
    let named = &text[a..b];
    if let Some((_, rest)) = named.split_once("://") {
        return pull_ref(rest);
    }
    match named.strip_prefix('#') {
        Some(n) => Some(format!("{}#{n}", own.split('#').next()?)),
        None => Some(named.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;
    use fleet_base::test_util::calls::Script;

    fn work() -> Value {
        json::parse(r#"{"slug":"t-sup-1","project":"game","from":"board:game:gm-7"}"#).unwrap()
    }

    /// The forge: o/game#12 closed with `comment`, and each of `lines` the state line of the next PR read.
    fn forge(comment: &str, lines: &[&str]) -> Script {
        let s = Script::new();
        s.ok(
            "closedAt,comments",
            &format!(
                r#"{{"closedAt":"2026-12-31T17:51:41Z","comments":[{{"body":"{comment}","createdAt":"2026-12-31T17:51:41Z"}}]}}"#
            ),
        );
        s.ok("state,mergeCommit", "{}");
        for l in lines {
            s.ok("agent-core pr-ci line", l);
        }
        s.ok("agent-core forge dir", "/tmp");
        s
    }

    #[test]
    fn a_close_comment_names_the_pr_that_superseded_it() {
        let by = |t: &str| superseded_by(t, "O/.dot#12");
        // #7696's comment (ar-12468) and #8158's (ar-13211)
        assert_eq!(
            by("Closing: superseded by #7841 at bde58d6bc612 on main; the current diff is empty"),
            Some("O/.dot#7841".into())
        );
        assert_eq!(
            by("superseded by #8173: the overlay gate there"),
            Some("O/.dot#8173".into())
        );
        assert_eq!(by("Superseded by PR o/other#9."), Some("o/other#9".into()));
        assert_eq!(
            by("superseded by https://github.com/o/other/pull/9, merged"),
            Some("o/other#9".into())
        );
        // NEGATIVE CONTROL: a PR named for any other reason replaced nothing
        assert_eq!(by("no longer wanted, see #9"), None);
        assert_eq!(by("this superseded #9"), None);
    }

    #[test]
    fn a_closed_pr_is_replaced_only_by_a_merged_one() {
        let s = forge("superseded by #13", &["CLOSED -", "MERGED abc123"]);
        let got = replaced(&work(), "o/game#12", 300).ok().unwrap().unwrap();
        assert_eq!(
            got,
            Replaced {
                first: "o/game#13".into(),
                prs: vec!["o/game#13".into()],
                oids: vec!["abc123".into()]
            }
        );
        assert_eq!(s.count("forge view o/game#13"), 1, "{:?}", s.log());
        drop(s);
        // NEGATIVE CONTROL: a replacement open or closed, or none named, leaves the item to fail
        for (comment, lines) in [
            ("superseded by #13", ["CLOSED -", "OPEN -"]),
            ("superseded by #13", ["CLOSED -", "CLOSED -"]),
            ("went stale", ["CLOSED -", "MERGED abc123"]),
        ] {
            let _s = forge(comment, &lines);
            let got = replaced(&work(), "o/game#12", 300).ok().unwrap();
            assert_eq!(got, None, "{comment} {lines:?}");
        }
    }

    #[test]
    fn every_pr_of_a_split_item_merged_or_was_replaced() {
        let s = forge(
            "superseded by #13",
            &["MERGED aaa111", "CLOSED -", "MERGED bbb222"],
        );
        let got = replaced(&work(), "o/priv#3 o/game#12", 300)
            .ok()
            .unwrap()
            .unwrap();
        assert_eq!(got.first, "o/game#13");
        assert_eq!(got.prs, ["o/priv#3", "o/game#13"]);
        assert_eq!(got.oids, ["aaa111", "bbb222"]);
        drop(s);
    }

    #[test]
    fn an_unread_forge_is_unread_and_an_adopt_item_is_not_asked() {
        let s = Script::new();
        s.on("agent-core forge view", 1, "", "no answer");
        s.ok("agent-core forge dir", "/tmp");
        assert!(replaced(&work(), "o/game#12", 300).is_err());
        drop(s);
        let s = forge("superseded by #13", &["CLOSED -", "MERGED abc123"]);
        let adopt = json::parse(r#"{"slug":"t-sup-1","project":"game","tags":"adopt"}"#).unwrap();
        assert_eq!(replaced(&adopt, "o/game#12", 300).ok().unwrap(), None);
        assert_eq!(s.count("forge view"), 0);
    }
}
