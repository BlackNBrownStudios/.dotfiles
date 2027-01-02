//! The PRs a question names, and whether their forge is done with them. `post` records the one PR a
//! question is about; the due pass withdraws an ask once every PR it names has merged or closed
//! (ar-12903).

use crate::child::{self, Opt};
use crate::schedules;
use fleet_base::{clock, json};
use std::collections::HashMap;

/// Whether `word` names a project or a registered checkout (`platform`, `dotfiles`).
pub(super) fn registered(word: &str) -> bool {
    project_map::cached().is_some_and(|r| {
        r.known(word)
            || r.checkout_paths()
                .iter()
                .any(|p| repo_word(p).eq_ignore_ascii_case(word))
    })
}

/// A repo or checkout path's last name with no leading dot, as a question spells it.
fn repo_word(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_start_matches('.')
}

/// The repo a question puts a PR number in.
enum Repo<'a> {
    /// A bare `#<N>`: the asker's.
    Here,
    /// A bare `#<N>` beside this other repo's name (`elsewhere`).
    Beside(&'a str),
    /// `<repo>#<N>`, as written.
    Written(&'a str),
}

/// Each `#` reference in the question: its repo, and what follows the `#`, which need not be a number.
fn refs<'a>(
    question: &'a str,
    here: &str,
    registered: impl Fn(&str) -> bool,
) -> Vec<(Repo<'a>, &'a str)> {
    let words: Vec<&str> = question
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && !"#._".contains(c)))
        .collect();
    let other = |w: &str| !w.eq_ignore_ascii_case(repo_word(here)) && registered(w);
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let w = w
            .trim_end_matches("'s")
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let Some((repo, n)) = w.split_once('#').filter(|(_, n)| !n.is_empty()) else {
            continue;
        };
        let repo = if !repo.is_empty() {
            Repo::Written(repo)
        } else if let Some(name) = elsewhere(&words, i, other) {
            Repo::Beside(name)
        } else {
            Repo::Here
        };
        out.push((repo, n));
    }
    out
}

/// The one PR a question names, as `<owner>/<repo>#<N>`. A bare `#<N>` is in `here`, the asker's repo,
/// unless it is another repo's (`elsewhere`). None for no PR, or more than one: the ask is then about no
/// single item.
pub(super) fn question_pr(
    question: &str,
    here: &str,
    registered: impl Fn(&str) -> bool,
) -> Option<String> {
    let mut prs: Vec<String> = Vec::new();
    for (repo, n) in refs(question, here, registered) {
        let full = match repo {
            Repo::Beside(_) => return None,
            Repo::Here => format!("{here}#{n}"),
            Repo::Written(r) => format!("{r}#{n}"),
        };
        if agent_core::md::is_pr_ref(&full) && !prs.contains(&full) {
            prs.push(full);
        }
    }
    (prs.len() == 1).then(|| prs.remove(0))
}

/// Every PR a question names, as `(repo as named, number)`. None when it names none, or when one
/// reference cannot be read as a PR: what is not known to be done is not done.
fn question_prs(
    question: &str,
    here: &str,
    registered: impl Fn(&str) -> bool,
) -> Option<Vec<(String, u64)>> {
    if question.contains("://") || question.contains("/pull") {
        return None; // a link may name a PR, and refs does not read one
    }
    let prs = refs(question, here, registered)
        .into_iter()
        .map(|(repo, n)| {
            let repo = match repo {
                Repo::Here => here,
                Repo::Beside(r) | Repo::Written(r) => r,
            };
            let n = n.parse().ok()?;
            (!repo.is_empty()).then(|| (repo.to_string(), n))
        })
        .collect::<Option<Vec<_>>>()?;
    (!prs.is_empty()).then_some(prs)
}

/// Words that make a merge wait on something a landing cannot see done, so a yes to the question is not yet one to merge.
const WAITS: [&str; 8] = [
    "after", "before", "if", "once", "provided", "unless", "until", "when",
];

/// The number of the PR a question asks to merge: its first word is Merge or Land and the PR is what follows, only
/// "the", "PR" and a repo's name between them. None for a question that names another PR beside it ("Land the fix once
/// #7 merges?" is no yes to #7), one that merges on a condition (`WAITS`), or a link.
pub(super) fn merge_number(question: &str, registered: impl Fn(&str) -> bool) -> Option<u64> {
    if question.contains("://") || question.contains("/pull") {
        return None; // as question_prs: a link may name a second PR
    }
    let low = question.to_lowercase();
    let waits = |w: &str| WAITS.contains(&w.trim_matches(|c: char| !c.is_ascii_alphanumeric()));
    if low.split_whitespace().any(waits) {
        return None;
    }
    let mut words = question.split_whitespace();
    let verb = words.next()?;
    if !["merge", "land"]
        .iter()
        .any(|v| verb.eq_ignore_ascii_case(v))
    {
        return None;
    }
    let small = |w: &str| ["pr", "the"].iter().any(|s| w.eq_ignore_ascii_case(s));
    let named = words.find(|w| !small(w) && !registered(w))?;
    let n = pr_number(named)?;
    words
        .filter(|w| w.contains('#'))
        .all(|w| pr_number(w) == Some(n))
        .then_some(n)
}

/// The number of a word that is a PR, `#7` or `<repo>#7`, bar the punctuation around it.
fn pr_number(word: &str) -> Option<u64> {
    let word = word.trim_matches(|c: char| "(),.:;?!".contains(c));
    word.split_once('#')?.1.parse().ok()
}

/// The PR a question asks to merge (`merge_number`), as `<owner>/<repo>#<N>`. A repo named without its owner is the one
/// `full` gives for that name.
pub(super) fn merge_pr(
    question: &str,
    here: &str,
    registered: impl Fn(&str) -> bool,
    full: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let n = merge_number(question, &registered)?;
    let mut prs = question_prs(question, here, &registered)?
        .into_iter()
        .map(|(repo, n)| {
            let repo = if repo.contains('/') {
                Some(repo)
            } else {
                full(&repo)
            };
            repo.map(|r| format!("{r}#{n}"))
        })
        .collect::<Option<Vec<_>>>()?;
    prs.dedup();
    let [pr] = &prs[..] else { return None };
    (agent_core::md::is_pr_ref(pr) && pr.ends_with(&format!("#{n}"))).then(|| pr.clone())
}

/// `<owner>/<repo>` of the registered checkout a question calls `name`; None when two repos fit.
pub(super) fn repo_named(name: &str) -> Option<String> {
    let mut repos: Vec<String> = project_map::cached()?
        .checkout_paths()
        .iter()
        .filter(|p| repo_word(p).eq_ignore_ascii_case(name.trim_start_matches('.')))
        .map(|p| agent_core::paths::expand_home(p).display().to_string())
        .map(|dir| agent_core::forge::remote::origin_repo(&dir))
        .filter(|r| !r.is_empty())
        .collect();
    repos.sort();
    repos.dedup();
    (repos.len() == 1).then(|| repos.remove(0))
}

/// The other repo a bare number at `words[i]` belongs to: its name stands right before it ("home-config
/// #2350", "home-config PR #2350", "the home-config repo's #2350") or right after an "in", "of" or "on" ("#2350 in home-config"). A name
/// elsewhere in the question is a plain word ("or send it to the lab first").
fn elsewhere<'a>(words: &[&'a str], i: usize, other: impl Fn(&str) -> bool) -> Option<&'a str> {
    let is = |w: &&str, any: &[&str]| any.iter().any(|a| w.eq_ignore_ascii_case(a));
    let before = words[..i]
        .iter()
        .rev()
        .find(|w| !is(w, &["pr", "repo", "repo's"]));
    let mut after = words[i + 1..].iter();
    let after = after
        .next()
        .filter(|w| is(w, &["in", "of", "on"]))
        .and_then(|_| after.find(|w| !is(w, &["the"])));
    [before, after]
        .into_iter()
        .flatten()
        .map(|w| w.trim_end_matches("'s").trim_matches('.'))
        .find(|w| other(w))
}

/// A finished PR: `merged` or `closed`, and when.
type Done = (&'static str, i64);

/// The PR store as one due pass reads it: each repo once, and only when an ask names it.
#[derive(Default)]
pub(super) struct Store {
    /// The store's repo keys; None inside when it could not list them.
    keys: Option<Option<Vec<String>>>,
    /// Each repo's finished PRs by number, empty when the store could not answer in full.
    done: HashMap<String, HashMap<u64, Done>>,
}

impl Store {
    /// The PRs the question names and how each ended, when all of them have merged or closed and the
    /// last did so after `born`. A question asked once they were all done is about what comes next.
    pub(super) fn settled(&mut self, question: &str, here: &str, born: i64) -> Option<String> {
        if !question.contains('#') {
            return None;
        }
        let mut ends = Vec::new();
        let mut last = i64::MIN;
        for (repo, n) in question_prs(question, here, registered)? {
            let key = self.key(&repo)?;
            let (how, at) = *self.finished(&key).get(&n)?;
            last = last.max(at);
            let end = format!("{key}#{n} {how}");
            if !ends.contains(&end) {
                ends.push(end);
            }
        }
        (last > born).then(|| ends.join(", "))
    }

    /// The store's key of the repo a question names.
    fn key(&mut self, name: &str) -> Option<String> {
        let keys = self.keys.get_or_insert_with(|| {
            let rows = read(&["repos"])?;
            let key = |r: &json::Value| r.at("repo").as_str().map(str::to_string);
            Some(rows.items().iter().filter_map(key).collect())
        });
        key_of(keys.as_ref()?, name)
    }

    fn finished(&mut self, key: &str) -> &HashMap<u64, Done> {
        self.done.entry(key.to_string()).or_insert_with(|| {
            let rows = read(&["prs", key, "--state", "all"]);
            rows.iter()
                .flat_map(|v| v.items())
                .filter_map(finished)
                .collect()
        })
    }
}

/// The one key `name` stands for: the key itself, its `<owner>/<repo>` with no host, or its last
/// name with or without the leading dot. None when two repos fit.
fn key_of(keys: &[String], name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let mut fit = keys.iter().filter(|k| {
        let k = k.to_lowercase();
        k == name
            || k.ends_with(&format!("/{name}"))
            || (!name.contains('/') && repo_word(&k) == repo_word(&name))
    });
    let one = fit.next()?;
    fit.next().is_none().then(|| one.clone())
}

/// A store row's number and end; None for an open PR.
fn finished(row: &json::Value) -> Option<(u64, Done)> {
    let (how, at) = match row.at("state").as_str()? {
        "MERGED" => ("merged", "merged_at"),
        "CLOSED" => ("closed", "closed_at"),
        _ => return None,
    };
    let at = clock::stamp_epoch(row.at(at).as_str()?)?;
    Some((row.at("number").as_f64()? as u64, (how, at)))
}

/// A schedules-sync read; None unless it answered in full (a stale store exits 1 with its rows).
fn read(args: &[&str]) -> Option<json::Value> {
    let program = schedules::program();
    let mut cmd = vec![program.as_str()];
    cmd.extend_from_slice(args);
    let got = child::run(&cmd, &Opt::quiet());
    got.ok().then(|| json::parse(&got.out)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_naming_one_pr_gives_its_full_ref_and_any_other_none() {
        let of = |q: &str| question_pr(q, "o/.dots", |w| ["dots", "infra"].contains(&w));
        let dots = Some("o/.dots#8053".to_string());
        assert_eq!(of("Rework phase 3, or merge PR #8053 as built?"), dots);
        assert_eq!(of("Merge #8053?"), dots);
        assert_eq!(of("Merge o/.dots#8053 (#8053) now?"), dots);
        assert_eq!(of("Merge x/y#7 now?"), Some("x/y#7".into()));
        // NEGATIVE CONTROLS: two PRs, a repo with no owner, a heading mark, no PR, no repo here
        assert_eq!(of("Merge #1 or #2?"), None);
        assert_eq!(of("Merge dots#8053?"), None);
        assert_eq!(of("Keep the # mark?"), None);
        assert_eq!(of("Which one?"), None);
        assert_eq!(question_pr("Merge #1?", "", |_| false), None);
        // a bare number beside another repo's name is that repo's, not the asker's
        assert_eq!(of("Merge dots PR #8053 now?"), dots);
        assert_eq!(of("Merge infra #8053 now?"), None);
        assert_eq!(of("Merge infra PR #8053 now?"), None);
        assert_eq!(of("Merge #8053 in the infra?"), None);
        assert_eq!(of("Should infra's #8053 wait?"), None);
        assert_eq!(of("Should the infra repo's #8053 wait?"), None);
        // a repo's name elsewhere in the question is a plain word
        assert_eq!(of("Merge #8053 now, or tell infra first?"), dots);
        assert_eq!(of("Merge x/y#7 in infra?"), Some("x/y#7".into()));
    }

    #[test]
    fn a_question_gives_every_pr_it_names_or_none_when_one_cannot_be_read() {
        let of = |q: &str| {
            question_prs(q, "o/.dots", |w| ["dots", "infra"].contains(&w)).map(|v| {
                v.iter()
                    .map(|(r, n)| format!("{r}#{n}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        };
        let is = |s: &str| Some(s.to_string());
        assert_eq!(
            of("Did you pull PR #7770 (asks) on purpose?"),
            is("o/.dots#7770")
        );
        assert_eq!(of("Land dots#7819 by bypassing its gate?"), is("dots#7819"));
        assert_eq!(of("Merge h.me/o/infra#5?"), is("h.me/o/infra#5"));
        assert_eq!(of("Merge infra PR #5?"), is("infra#5"));
        assert_eq!(of("Merge #1 or x/y#2?"), is("o/.dots#1 x/y#2"));
        // NEGATIVE CONTROLS: no PR, a range, a tag, a URL beside a ref, a bare number with no repo
        assert_eq!(of("Which one?"), None);
        assert_eq!(of("Merge #1-#3?"), None);
        assert_eq!(of("Merge #1 once #ask/a1 is in?"), None);
        assert_eq!(of("Merge #1 after https://h/o/r/pull/2?"), None);
        assert_eq!(of("Merge #1, given https://h/o/r/issues/9#c-5?"), None);
        // a number with letters after it is a colour or a log mark, not a PR; a possessive is one
        assert_eq!(of("Use #333fff for the border?"), None);
        assert_eq!(of("Is #7's gate wrong?"), is("o/.dots#7"));
        assert_eq!(question_prs("Merge #1?", "", |_| false), None);
    }

    #[test]
    fn a_question_to_merge_gives_the_one_pr_that_follows_the_verb() {
        let of = |q: &str| {
            let known = |w: &str| ["dots", "infra"].contains(&w);
            merge_pr(q, "o/.dots", known, |r| {
                (r == "infra").then(|| "k/infra".to_string())
            })
        };
        let is = |s: &str| Some(s.to_string());
        assert_eq!(of("Merge o/r#7?"), is("o/r#7"));
        assert_eq!(of("Merge PR o/r#7?"), is("o/r#7"));
        assert_eq!(
            of("Land #8 (hub build preempt), or close it?"),
            is("o/.dots#8")
        );
        assert_eq!(of("merge the infra PR #5, the disk fix?"), is("k/infra#5"));
        assert_eq!(of("Merge infra#5?"), is("k/infra#5"));
        // NEGATIVE CONTROLS: the PR is not what is merged, another PR beside it, a condition, a link, a repo with no
        // known owner, a range, a PR's revert
        for q in [
            "Land the fix once #7 merges?",
            "Merge the green waybar PR #7?",
            "Rework it, or merge #7?",
            "Close #7?",
            "Merge or close #7?",
            "Merge #7 and #8?",
            "Merge #7 into #8?",
            "Merge dots#7 past nope#8?",
            "Merge nope#7?",
            "Land #7 once the race is fixed?",
            "Merge #7, after the rollback?",
            "Merge #7 as https://h/o/r/pull/8 asks?",
            "Merge #1-#3?",
            "Merge #7's revert?",
            "Merge it?",
        ] {
            assert_eq!(of(q), None, "{q}");
        }
    }

    #[test]
    fn a_repo_is_named_by_its_key_its_owner_and_name_or_its_name() {
        let keys: Vec<String> = [
            "Org/.dots",
            "h.me/k/.dots-private",
            "h.me/k/infra",
            "Org/twin",
            "h.me/k/twin",
        ]
        .map(String::from)
        .to_vec();
        let of = |n: &str| key_of(&keys, n);
        assert_eq!(of("org/.dots"), Some("Org/.dots".into()));
        assert_eq!(of("dots"), Some("Org/.dots".into()));
        assert_eq!(of("k/infra"), Some("h.me/k/infra".into()));
        assert_eq!(of("h.me/k/infra"), Some("h.me/k/infra".into()));
        assert_eq!(of("k/twin"), Some("h.me/k/twin".into()));
        // NEGATIVE CONTROLS: two repos of one name, another owner's repo, an unlisted one
        assert_eq!(of("twin"), None);
        assert_eq!(of("x/infra"), None);
        assert_eq!(of("fra"), None);
    }

    /// A store that holds `o/r` with #1 merged at 100, #2 closed at 200 and #3 open.
    fn store() -> Store {
        let rows = r#"[
            {"number":1,"state":"MERGED","merged_at":"1970-01-01T00:01:40Z","closed_at":"1970-01-01T00:01:40Z"},
            {"number":2,"state":"CLOSED","merged_at":null,"closed_at":"1970-01-01T00:03:20Z"},
            {"number":3,"state":"OPEN","merged_at":null,"closed_at":null}]"#;
        let rows = json::parse(rows).unwrap();
        Store {
            keys: Some(Some(vec!["o/r".into()])),
            done: HashMap::from([(
                "o/r".to_string(),
                rows.items().iter().filter_map(finished).collect(),
            )]),
        }
    }

    #[test]
    fn a_question_is_settled_once_every_pr_it_names_ended_after_it_was_asked() {
        let of = |q: &str, born: i64| store().settled(q, "o/r", born);
        assert_eq!(of("Merge o/r#1?", 50), Some("o/r#1 merged".into()));
        assert_eq!(of("Rework #2?", 50), Some("o/r#2 closed".into()));
        assert_eq!(
            of("#1 or #2?", 50),
            Some("o/r#1 merged, o/r#2 closed".into())
        );
        // one was done when asked, the other ended since
        assert_eq!(
            of("#2, now #1 is in?", 150),
            Some("o/r#2 closed, o/r#1 merged".into())
        );
        // NEGATIVE CONTROLS: open, one of two open, a number the store has no PR for, a repo it does
        // not list, all done before it was asked, a store that cannot answer
        assert_eq!(of("Merge o/r#3?", 50), None);
        assert_eq!(of("#1 or #3?", 50), None);
        assert_eq!(of("Merge #9?", 50), None);
        assert_eq!(of("Merge x/y#1?", 50), None);
        assert_eq!(of("#1 is in; restart the hub?", 150), None);
        let mut down = Store {
            keys: Some(None),
            ..Store::default()
        };
        assert_eq!(down.settled("Merge o/r#1?", "", 50), None);
    }
}
