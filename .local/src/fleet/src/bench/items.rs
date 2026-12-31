//! What the skills and landed reports (and the models report after them) read of a done queue
//! item: its session ids, the PRs it names, and what the outcome rows of its sessions say of
//! those PRs. fleet-bench's JQ_LIB `sids`, `landed`, `rated` and `ep`, and core.sh's
//! outcomes_by_session, as one home.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The newest outcome row of each session, as the store folds them.
pub struct Outcomes(BTreeMap<String, String>);

impl Outcomes {
    /// The store in `dir`; a store that cannot be read fails.
    pub fn load(dir: &Path) -> Result<Outcomes, String> {
        let files = crate::outcomes::files(dir)?;
        Ok(Outcomes(crate::outcomes::newest(&files, None)?))
    }

    /// The session's row (`$o[sid] // empty`), `None` when it has none.
    pub fn get(&self, sid: &str) -> Option<Value> {
        self.0.get(sid).and_then(|t| json::parse(t))
    }

    /// Each session's id and newest row, in session id order.
    pub fn rows(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter()
    }
}

/// An item's session ids: `(.sessions // "") | split(" ") | map(select(. != ""))`.
pub fn sids(item: &Value) -> Vec<&str> {
    item.at("sessions")
        .as_str()
        .unwrap_or("")
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect()
}

/// `.outcome == "landed"`, the outcome agent-queue stamps on a done item.
pub fn landed(item: &Value) -> bool {
    item.at("outcome").as_str() == Some("landed")
}

/// What a landed rate is over: `.outcome | IN("landed", "no-pr", "failed")`.
pub fn rated(item: &Value) -> bool {
    matches!(
        item.at("outcome").as_str(),
        Some("landed" | "no-pr" | "failed")
    )
}

/// `ep` on a queue or gh time: its epoch, `None` for null, "" or text it cannot read. The first
/// `.digits` is cut before `fromdateiso8601` reads it.
pub fn ep(v: &Value) -> Option<i64> {
    let s = v.as_str().filter(|s| !s.is_empty())?;
    let b = s.as_bytes();
    let dot = (0..b.len().saturating_sub(1)).find(|&i| b[i] == b'.' && b[i + 1].is_ascii_digit());
    let cut = match dot {
        Some(i) => {
            let end = b[i + 1..]
                .iter()
                .position(|c| !c.is_ascii_digit())
                .map_or(s.len(), |n| i + 1 + n);
            format!("{}{}", &s[..i], &s[end..])
        }
        None => s.to_string(),
    };
    clock::from_utc_iso(&cut).ok()
}

fn class(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
}

/// The end of the run of `[a-z0-9_.-]` that starts at `i`.
fn run(b: &[u8], i: usize) -> usize {
    i + b[i..].iter().take_while(|&&c| class(c)).count()
}

/// `([a-z0-9_.-]+/[a-z0-9_.-]+)(?:#|/pulls?/)([0-9]+)` at `i`: where it ends, with its two groups.
fn pr_at(b: &[u8], i: usize) -> Option<(usize, &[u8], &[u8])> {
    let a = run(b, i);
    if a == i || b.get(a) != Some(&b'/') {
        return None;
    }
    let r = run(b, a + 1);
    if r == a + 1 {
        return None;
    }
    let after = &b[r..];
    let skip = if after.first() == Some(&b'#') {
        1
    } else if after.starts_with(b"/pull/") {
        6
    } else if after.starts_with(b"/pulls/") {
        7
    } else {
        return None;
    };
    let n = r + skip;
    let end = n + b[n..].iter().take_while(|c| c.is_ascii_digit()).count();
    (end > n).then_some((end, &b[i..r], &b[n..end]))
}

/// A PR key (`owner/repo#N`) under one canonical slug: its repo lowercased, then mapped by
/// `moved` (ci_moved: lowercase old slug -> the slug GitHub answers) and lowercased, so a PR
/// recorded under two slugs of a moved repo is one key (kpi.sh's `canon`, ar-9451).
pub fn canon(key: &str, moved: &Value) -> String {
    let (repo, rest) = key.split_at(key.find('#').unwrap_or(key.len()));
    let repo = repo.to_lowercase();
    let repo = moved.at(&repo).as_str().map_or(repo, str::to_lowercase);
    format!("{repo}{rest}")
}

/// Every PR an item names (`pr` and `prs`, owner/repo#N or a pull URL), as lowercase
/// `owner/repo#N`. A bare number names no repo, so it credits nothing: PR numbers repeat.
pub fn prkeys(item: &Value) -> Vec<String> {
    let text = [item.at("pr"), item.at("prs")]
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match pr_at(b, i) {
            Some((end, repo, num)) => {
                out.push(format!(
                    "{}#{}",
                    String::from_utf8_lossy(repo),
                    String::from_utf8_lossy(num)
                ));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// The lowercase `owner/repo#N` a row with `repo` and `number` names (an outcome row's PR entry, a CI row): the last two parts of its
/// repo (a Forgejo repo also carries its host) and its number.
pub fn itemkey(pr: &Value) -> String {
    let repo = match pr.at("repo") {
        Value::Str(s) if pr.at("repo").truthy() => s.as_str(),
        _ => "",
    };
    let parts: Vec<&str> = repo.split('/').collect();
    let tail = &parts[parts.len().saturating_sub(2)..];
    format!(
        "{}#{}",
        tail.join("/").to_ascii_lowercase(),
        pr.at("number").text()
    )
}

/// Whether any PR entry says it was reverted and is one the item names.
pub fn reverted<'a>(prs: impl IntoIterator<Item = &'a Value>, pk: &[String]) -> bool {
    prs.into_iter()
        .any(|p| p.at("reverted") == &Value::Bool(true) && pk.contains(&itemkey(p)))
}

/// The queue's items as objects: jq reads `null` as an item with no fields, and fails on any
/// other value, as it fails on `.outcome` of a string.
pub fn objects(items: &[Value]) -> Result<Vec<&Value>, String> {
    items
        .iter()
        .map(|v| match v {
            Value::Obj(_) | Value::Null => Ok(v),
            _ => Err("the queue holds an item that is not an object".to_string()),
        })
        .collect()
}

/// The reds each item was queued for, by item slug: `{slug: outcome}` of the rows
/// `fleet-bench reds` printed, cleanup holds left out. A later row for a slug wins.
pub fn reds_by_slug(rows: &[Value]) -> HashMap<String, Value> {
    rows.iter()
        .filter(|r| {
            matches!(r, Value::Obj(_)) && r.at("slug").truthy() && !r.at("cleanup").truthy()
        })
        .map(|r| (r.at("slug").text(), r.at("outcome").clone()))
        .collect()
}

/// `.outcome` of a red's row is one of the two that say it is red still.
pub fn red_again(outcome: &Value) -> bool {
    matches!(outcome.as_str(), Some("still red" | "came back"))
}

/// The verb and flags of every queue listing bench reads.
pub const LISTING: [&str; 3] = ["list", "--json", "--cached"];

/// The command line of the read `words`, `queue_view <args...>` (core.sh queue_view): the name a
/// chain count keeps its one listing under in the read cache.
pub fn listing_line(words: &[String]) -> Vec<String> {
    std::iter::once(queue::TOOL.name)
        .chain(LISTING)
        .map(String::from)
        .chain(words.iter().skip(1).cloned())
        .collect()
}

/// The queue_view cut inside a chain count: for `queue_view --state S [--since D]
/// [--brief]` with S a state it knows and D a day at or after `share`, the one `--state all --since
/// share` listing the count reads and the states and day to cut from it; none for a view that lists
/// on its own (other args, an older or malformed day).
pub fn shared_cut(words: &[String], share: &str) -> Option<(Vec<String>, &'static str, String)> {
    let (first, mut rest) = words.split_first()?;
    if first != "queue_view" || share.is_empty() {
        return None;
    }
    let (mut state, mut since) = ("active", None);
    while let Some((flag, tail)) = rest.split_first() {
        match flag.as_str() {
            "--state" | "--since" => {
                let (v, tail) = tail.split_first()?;
                if flag == "--state" {
                    state = v;
                } else {
                    since = Some(v.as_str());
                }
                rest = tail;
            }
            "--brief" => rest = tail,
            _ => return None,
        }
    }
    let states = match state {
        "active" => "review running queued",
        "all" => "review running queued done",
        "queued" => "queued",
        "running" => "running",
        "review" => "review",
        "done" => "done",
        _ => return None,
    };
    let since = match since {
        Some(d) if !clock::day_shape(d) || d < share => return None,
        Some(d) => d.to_string(),
        None => clock::local_day(clock::now()),
    };
    let listing = ["queue_view", "--state", "all", "--since", share];
    Some((listing.map(String::from).to_vec(), states, since))
}

/// The cut's filter over `agent-queue list --state all`: an item whose state is one of
/// `states` (space-separated), a done one only when its file sits in a day dir at or after `since`
/// (`YYYY-MM-DD`). A done item with no file says the listing changed shape, so the read fails; as
/// in jq, an item that fails is reported (the first such error) and the rest are still read.
pub fn queue_view(items: &[Value], states: &str, since: &str) -> (Vec<Value>, Option<String>) {
    let st = format!(" {states} ");
    let keep = |it: &Value| -> Result<bool, String> {
        let s = super::reds::key(it, "state")?;
        if *s != Value::Str("done".into()) {
            return Ok(st.contains(&format!(" {} ", s.text())));
        }
        if !st.contains(" done ") {
            return Ok(false);
        }
        match it.at("file") {
            Value::Str(f) => Ok(f.split('/').rev().nth(1).is_some_and(|d| d >= since)),
            f if !f.truthy() => Err("queue_view: a done item with no file".into()),
            f => Err(format!("{} cannot be split", f.to_json())),
        }
    };
    let (mut out, mut err) = (Vec::new(), None);
    for it in items {
        match keep(it) {
            Ok(true) => out.push(it.clone()),
            Ok(false) => {}
            Err(e) => {
                err.get_or_insert(e);
            }
        }
    }
    (out, err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn prkeys_are_the_lowercase_prs_an_item_names_and_a_bare_number_names_none() {
        for (item, want) in [
            (r#"{"pr":"O/R#12"}"#, vec!["o/r#12"]),
            (
                r#"{"pr":"o/r#1","prs":"https://github.com/A-b/c.d/pull/7 x/y/pulls/8"}"#,
                vec!["o/r#1", "a-b/c.d#7", "x/y#8"],
            ),
            (r#"{"pr":"12"}"#, vec![]),
            (r#"{"pr":12,"prs":"o/r#"}"#, vec![]),
            (r#"{}"#, vec![]),
            (r#"{"pr":"codeberg.org/o/r#3"}"#, vec!["o/r#3"]),
            (r#"{"pr":"o/r/pulls/9, #5, 12"}"#, vec!["o/r#9"]),
            (r#"{"pr":"no/slash#"}"#, vec![]),
            (r#"{"pr":7,"prs":null}"#, vec![]),
            (r#"{"pr":"o/r#1#2"}"#, vec!["o/r#1"]),
            (
                r#"{"pr":"o/r#1","prs":"https://x/O/R/pull/2 junk"}"#,
                vec!["o/r#1", "o/r#2"],
            ),
        ] {
            assert_eq!(prkeys(&v(item)), want, "{item}");
        }
    }

    #[test]
    fn itemkey_keeps_the_last_two_parts_of_the_repo() {
        assert_eq!(itemkey(&v(r#"{"repo":"O/R","number":3}"#)), "o/r#3");
        assert_eq!(
            itemkey(&v(r#"{"repo":"host.org/O/R","number":3}"#)),
            "o/r#3"
        );
        assert_eq!(itemkey(&v(r#"{"repo":"R"}"#)), "r#null");
        assert_eq!(itemkey(&v(r#"{"number":3}"#)), "#3");
        assert_eq!(itemkey(&v(r#"{"repo":"re","number":"5"}"#)), "re#5");
    }

    #[test]
    fn canon_maps_a_moved_repo_to_its_new_slug() {
        let mv = v(r#"{"old/r":"New/R"}"#);
        assert_eq!(canon("old/r#5", &mv), "new/r#5");
        assert_eq!(canon("o/r#5", &mv), "o/r#5");
        assert_eq!(canon("Old/R#5", &mv), "new/r#5");
        assert_eq!(canon("old/r#5", &Value::Null), "old/r#5");
    }

    #[test]
    fn sessions_split_on_a_space_and_an_empty_name_is_none() {
        assert_eq!(sids(&v(r#"{"sessions":"a  b "}"#)), ["a", "b"]);
        assert!(sids(&v(r#"{}"#)).is_empty());
    }

    #[test]
    fn reverted_needs_the_flag_true_and_a_pr_the_item_names() {
        let prs = [
            v(r#"{"repo":"o/r","number":3,"reverted":true}"#),
            v(r#"{"repo":"o/r","number":4,"reverted":"yes"}"#),
        ];
        assert!(reverted(&prs, &["o/r#3".to_string()]));
        assert!(!reverted(&prs, &["o/r#4".to_string()]));
        assert!(!reverted(&prs, &[]));
    }

    #[test]
    fn ep_reads_a_queue_time_and_nothing_else() {
        assert_eq!(ep(&v(r#""2026-12-08T12:52:07.123Z""#)), Some(1_796_734_327));
        assert_eq!(ep(&v(r#""""#)), None);
        assert_eq!(ep(&Value::Null), None);
        assert_eq!(ep(&v(r#""soon""#)), None);
        assert_eq!(ep(&v(r#""2026-12-08T12:52:07.5Z""#)), Some(1_796_734_327));
        assert_eq!(ep(&v(r#""2026.12.08T12:52:07.5Z""#)), None);
    }

    #[test]
    fn a_chain_count_cuts_a_view_from_its_one_listing_and_an_older_or_odd_one_lists_alone() {
        let listing = w("queue_view --state all --since 2026-10-20");
        assert_eq!(
            shared_cut(
                &w("queue_view --state all --since 2026-10-21"),
                "2026-10-20"
            ),
            Some((
                listing.clone(),
                "review running queued done",
                "2026-10-21".into()
            ))
        );
        assert_eq!(
            shared_cut(
                &w("queue_view --state done --brief --since 2026-10-20"),
                "2026-10-20"
            ),
            Some((listing, "done", "2026-10-20".into()))
        );
        // NEGATIVE CONTROL: an older day, a --keys read, an odd state or day, no share, no queue_view
        for (cmd, share) in [
            ("queue_view --state all --since 2026-10-19", "2026-10-20"),
            (
                "queue_view --state all --keys --since 2026-10-21",
                "2026-10-20",
            ),
            ("queue_view --state gone --since 2026-10-21", "2026-10-20"),
            ("queue_view --state all --since 2026-1-21", "2026-10-20"),
            ("queue_view --state all --since", "2026-10-20"),
            ("queue_view --state all --since 2026-10-21", ""),
            (
                "agent-queue list --state all --since 2026-10-21",
                "2026-10-20",
            ),
        ] {
            assert_eq!(shared_cut(&w(cmd), share), None, "{cmd}");
        }
    }

    #[test]
    fn a_count_s_listing_is_kept_under_the_queue_s_command_line() {
        assert_eq!(
            listing_line(&w("queue_view --state all --since 2026-10-20")),
            w("agent-queue list --json --cached --state all --since 2026-10-20")
        );
    }

    #[test]
    fn queue_view_keeps_the_states_and_done_days_asked_for() {
        let items = json::values(
            r#"{"slug":"a","state":"running"} {"slug":"b","state":"done","file":"/q/done/2026-12-18/b.md"}
{"slug":"c","state":"done","file":"/q/done/2026-12-19/c.md"} {"slug":"d","state":"queued"} {"slug":"e","state":"done","file":"e.md"}"#,
        );
        let slugs = |(v, e): (Vec<Value>, Option<String>)| {
            assert!(e.is_none());
            v.iter()
                .map(|i| i.at("slug").text())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            slugs(queue_view(&items, "review running queued", "2026-12-19")),
            "a d"
        );
        assert_eq!(
            slugs(queue_view(
                &items,
                "review running queued done",
                "2026-12-19"
            )),
            "a c d"
        );
        assert_eq!(slugs(queue_view(&items, "done", "2026-12-01")), "b c");
        let bad = json::values(
            r#"{"slug":"a","state":"running"} {"state":"done"} {"slug":"z","state":"running"}"#,
        );
        let (kept, err) = queue_view(&bad, "running done", "2026-12-01");
        assert_eq!(
            (kept.len(), err.as_deref()),
            (2, Some("queue_view: a done item with no file"))
        );
        // with done not asked for, a done item's file is never read
        assert!(queue_view(&bad, "running", "2026-12-01").1.is_none());
    }
}
