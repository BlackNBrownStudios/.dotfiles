use super::prs::Merged;
use super::prs::{clones, index, mapped};
use super::*;
use crate::test_util::{write, Scratch};

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

fn repos(map: &str, aliases: &str) -> Repos {
    let map = v(map);
    let host = map.at("forges").at("forgejo").as_str().unwrap_or_default();
    Repos {
        store: host.to_string(),
        hosts: Hosts(aliases.to_string()),
        map,
    }
}

/// Inputs over `due` whose index holds `prs`, `[[repo, [store row, ...]], ...]`, now 2026-10-29.
fn inputs(due: &str, prs: &str) -> Inputs {
    let read = |r: &Value| {
        let [repo, rows] = r.items() else {
            panic!("a repo and its rows")
        };
        (repo.text(), index(rows.items(), 7).unwrap())
    };
    Inputs {
        repos: repos("{}", ""),
        when: When {
            now: 1_793_232_000.0,
            days: 7.0,
            verify_days: 30.0,
        },
        all: false,
        seen: vec![],
        landed: Value::Null,
        sigs: vec![],
        due: v(due).items().to_vec(),
        metrics: BTreeMap::new(),
        time_use: BTreeMap::new(),
        links: BTreeMap::new(),
        held: vec![],
        held_repos: vec![],
        unread: BTreeSet::new(),
        prs: prs::Prs {
            index: v(prs).items().iter().map(read).collect(),
            ..prs::Prs::default()
        },
        notes: Notes::default(),
    }
}

// #241 undid #240 with "Reverts #240" in its body and no revert in its title; the title-only rule missed it.
const REVERTS: &str = r#"[
 {"number":240,"state":"MERGED","title":"park the timer","merged_at":"2026-10-27T14:55:14Z","merge_sha":"1111111aaaa","revert":null},
 {"number":241,"state":"MERGED","title":"re-arm the timer","merged_at":"2026-10-27T14:59:28Z","merge_sha":"2222222bbbb","revert":{"title":null,"prs":[240],"shas":[]}},
 {"number":5,"state":"MERGED","title":"feat: five","merged_at":"2026-10-27T10:00:00Z","merge_sha":"abcdef1234567","revert":null},
 {"number":50,"state":"MERGED","title":"feat: fifty","merged_at":"2026-10-27T10:00:00Z","merge_sha":"5555555cccc","revert":null},
 {"number":60,"state":"MERGED","title":"fix: undo five","merged_at":"2026-10-27T12:00:00Z","merge_sha":"6666666dddd","revert":{"title":null,"prs":[],"shas":["abcdef1"]}},
 {"number":63,"state":"MERGED","title":"chore: tidy","merged_at":"2026-10-20T12:00:00Z","merge_sha":"9999999aaaa","revert":{"title":null,"prs":[50],"shas":[]}},
 {"number":70,"state":"MERGED","title":"feat: seventy","merged_at":"2026-10-01T10:00:00Z","merge_sha":"7","revert":null},
 {"number":71,"state":"MERGED","title":"Revert \"feat: seventy\"","merged_at":"2026-10-08T10:00:00Z","merge_sha":"8","revert":{"title":"feat: seventy","prs":[],"shas":[]}},
 {"number":72,"state":"MERGED","title":"feat: late","merged_at":"2026-10-01T09:59:59Z","merge_sha":null,"revert":null},
 {"number":73,"state":"MERGED","title":"undo late","merged_at":"2026-10-08T10:00:00Z","merge_sha":"9","revert":{"title":null,"prs":[72,73],"shas":[""]}},
 {"number":80,"state":"OPEN","title":"feat: open","merged_at":null,"merge_sha":null,"revert":{"title":null,"prs":[5],"shas":[]},"links":["session_a"]}]"#;

#[test]
fn a_pr_is_reverted_by_title_number_or_commit_within_the_window_only() {
    let got = index(v(REVERTS).items(), 7).unwrap();
    let reverted = |n: &str| got.at(n).at("reverted") == &Value::Bool(true);
    // by number, by commit, and by title on the window's last second
    for n in ["240", "5", "70"] {
        assert!(reverted(n), "#{n}");
    }
    // the reverter, one reverted before it merged, one a second past the window, a self-reference, an open PR
    for n in ["241", "60", "50", "63", "72", "73", "80"] {
        assert!(!reverted(n), "#{n}");
    }
    assert_eq!(
        got.at("80").to_json(),
        r#"{"state":"OPEN","merged_at":null,"merge_oid":null,"links":["session_a"],"reverted":false}"#
    );
    assert_eq!(got.at("5").at("links").to_json(), "[]");
    let bad = v(r#"[{"number":1,"state":"MERGED","merged_at":"soon"}]"#);
    assert!(index(bad.items(), 7).is_err());
}

#[test]
fn a_claim_on_an_alias_host_is_named_as_the_store_names_it() {
    let map = r#"{"forges":{"forgejo":"git.example.test"}}"#;
    let named = |map: &str, row: &str| {
        let mut row = v(row);
        repos(map, "git.example.test GIT.public.test").canon(&mut row);
        row.to_json()
    };
    let row = r#"{"prs":[{"repo":"git.public.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"h.other/o/r","number":3}],"x":1}"#;
    assert_eq!(
        named(map, row),
        r#"{"prs":[{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"h.other/o/r","number":3}],"x":1}"#
    );
    // no store host in the map, null metrics and prs that are no list pass as they are
    assert_eq!(named("{}", row), row);
    for same in ["null", r#"{"prs":"none"}"#] {
        assert_eq!(named(map, same), same);
    }
}

#[test]
fn a_map_that_does_not_parse_is_refused_and_a_missing_one_names_nothing() {
    let d = Scratch::new("inputs-map");
    let file = d.0.join("map.json");
    assert_eq!(
        Repos::load(&file).unwrap_or_else(|e| panic!("{e}")).store,
        ""
    );
    write(&file, "{");
    let why = Repos::load(&file).err().unwrap();
    assert!(why.starts_with("could not read the Forgejo host and aliases from "));
}

#[test]
fn a_clone_is_keyed_by_its_store_name_and_one_on_another_host_is_left_out() {
    let d = Scratch::new("inputs-clones");
    let mut paths = vec![];
    for (name, url) in [
        ("gh", "git@github.com:o/r.git"),
        ("fj", "ssh://git@git.public.test:2222/o/audio.git"),
        ("other", "https://git.other.test/o/x.git"),
    ] {
        let dir = d.0.join(name).display().to_string();
        for args in [
            &["init", "-q", &dir][..],
            &["-C", &dir, "remote", "add", "origin", url],
        ] {
            let words = [&["git"], args].concat();
            assert!(crate::ask::sys::plain(&words).ok());
        }
        paths.push(format!(r#""{dir}":"{name}""#));
    }
    let map = format!(
        r#"{{"forges":{{"forgejo":"git.example.test"}},"paths":{{{}}}}}"#,
        paths.join(",")
    );
    let keyed = |aliases: &str| {
        let all = clones(&repos(&map, aliases));
        all.into_iter().map(|(repo, _)| repo).collect::<Vec<_>>()
    };
    assert_eq!(
        keyed("git.example.test git.public.test"),
        ["git.example.test/o/audio", "o/r"]
    );
    // with no alias list the Forgejo clone is left out, as any other host is
    assert_eq!(keyed(""), ["o/r"]);
}

#[test]
fn a_mirrored_repo_is_mapped_by_its_forgejo_slug_alone() {
    let trackers = r#""trackers":{"a":{"forgejo":"O/audio","github":"m/audio"},"b":{"github":"O/web"},"c":"none"}"#;
    let all = |forge: &str| -> Vec<String> {
        let map = format!("{{{forge}{trackers}}}");
        mapped(&repos(&map, "")).into_iter().collect()
    };
    let forge = r#""forges":{"forgejo":"git.example.test"},"#;
    assert_eq!(all(forge), ["git.example.test/o/audio", "o/web"]);
    assert_eq!(all(""), ["o/web"]);
}

const LINKED: &str = r#"[["o/r",[
 {"number":1,"state":"MERGED","merged_at":"2026-10-27T10:00:00Z","merge_sha":"a","links":["session_mine","session_far"]},
 {"number":2,"state":"OPEN","merged_at":null,"links":["session_far"]},
 {"number":3,"state":"OPEN","merged_at":null,"links":["session_open"]},
 {"number":4,"state":"MERGED","merged_at":"2026-08-01T10:00:00Z","merge_sha":"b","links":["session_old"]}]]]"#;

/// `read_links` over one due session whose transcript recorded session_mine, with a transcript root.
fn linked(change: impl Fn(&mut Inputs)) -> Inputs {
    let mut i = inputs(
        r#"[{"session_id":"s1","updated":1,"prs":[{"repo":"o/x","number":9}]}]"#,
        LINKED,
    );
    i.links.insert("s1".into(), vec!["session_mine".into()]);
    change(&mut i);
    let local = i.links.values().flatten().cloned().collect();
    let all = i.linked();
    i.join_links(&all);
    i.add_cloud(&all, &local);
    i
}

#[test]
fn a_pr_that_names_a_sessions_link_is_its_pr_and_an_unknown_link_is_a_cloud_session() {
    let i = linked(|_| ());
    assert_eq!(
        i.due[0].at("prs").to_json(),
        r#"[{"repo":"o/x","number":9},{"repo":"o/r","number":1}]"#
    );
    // session_open has no merged PR and session_old merged before the band
    let ids: Vec<String> = i.due.iter().map(|r| r.at("session_id").text()).collect();
    assert_eq!(ids, ["s1", "session_far"]);
    let cloud = &i.due[1];
    assert_eq!(cloud.at("harness").text(), "claude-cloud");
    assert_eq!(cloud.at("updated").f(), 1_793_095_200.0);
    assert_eq!(
        cloud.at("prs").to_json(),
        r#"[{"repo":"o/r","number":1},{"repo":"o/r","number":2}]"#
    );
    assert_eq!(i.metrics["session_far"], Value::Null);
    // every one with --all, but one never merged
    assert_eq!(linked(|i| i.all = true).due.len(), 3);
    // a link another due transcript recorded is no cloud session's
    let known = linked(|i| {
        i.links.insert("s2".into(), vec!["session_far".into()]);
    });
    assert_eq!(known.due.len(), 1);
}

#[test]
fn the_named_prs_are_kept_once_and_the_merged_ones_listed() {
    let claims = r#"[{"session_id":"s1","prs":[{"repo":"o/r","number":1},{"repo":"o/r","number":2},{"repo":"o/r","number":1},{"repo":"o/r","number":99},{"repo":"o/none","number":1}]}]"#;
    let (named, merged) = inputs(claims, LINKED).named().unwrap();
    let one = Merged {
        repo: "o/r".into(),
        number: "1".into(),
        commit: "a".into(),
        at: 1_793_095_200,
    };
    assert_eq!(merged, [one]);
    let Value::Obj(of) = named.at("o/r") else {
        panic!("no o/r")
    };
    let numbers: Vec<&str> = of.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(numbers, ["1", "2"]);
    assert_eq!(*named.at("o/none"), Value::Null);
}

#[test]
fn a_claimed_repo_the_map_lists_is_held_and_a_stray_one_dropped() {
    let mut i = inputs("[]", "[]");
    i.repos = repos(
        r#"{"trackers":{"a":{"github":"O/Listed"},"b":{"github":"o/clone"}}}"#,
        "",
    );
    i.prs.due = ["o/listed", "o/stray"].map(String::from).into();
    i.prs.gone = ["o/clone", "o/listed", "o/stray"].map(String::from).into();
    i.hold_unstored();
    assert_eq!(i.prs.unstored, ["o/listed"]);
    assert_eq!(i.held_repos, ["o/listed"]);
    assert_eq!(i.prs.gone, ["o/clone", "o/stray"]);
    assert_eq!(
        i.notes.list,
        ["claims dropped, not in the PR store: o/clone,o/stray"]
    );
}

#[test]
fn a_sig_is_read_once_dated_by_its_first_writing() {
    let dir = Scratch::new("sigs");
    let a = r"- **2026-10-03** **Name the pid.** It took the server down. <!-- sig:2026-10-09 (^|[;&|]\s*)killall\s -->
2026-10-02 a lesson with no sig <!-- seen:3 2026-10-02 -->
- quotes `<!-- sig:2026-10-01 other -->`, then its own <!-- sig:2026-10-04 bare -->
- <!-- sig:2026-1-04 undated -->";
    let b = r"- again, in another project <!-- sig:2026-10-02 (^|[;&|]\s*)killall\s -->";
    write(&dir.0.join("a.md"), a);
    write(&dir.0.join("b.md"), b);
    write(&dir.0.join("c.txt"), "<!-- sig:2026-10-01 bare -->");
    let (sigs, note) = metrics::lesson_sigs(&dir.0);
    let want = v(
        r#"[{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-02"},{"sig":"bare","since":"2026-10-04"}]"#,
    );
    assert_eq!((&sigs[..], note), (want.items(), None));
    assert_eq!(metrics::lesson_sigs(&dir.0.join("none")), (vec![], None));
    // a file that does not read is named, and costs the others nothing
    std::os::unix::fs::symlink(dir.0.join("gone"), dir.0.join("0.md")).unwrap();
    let (kept, note) = metrics::lesson_sigs(&dir.0);
    assert_eq!(kept, sigs);
    assert!(note.unwrap().starts_with("a lesson file did not read"));
}
