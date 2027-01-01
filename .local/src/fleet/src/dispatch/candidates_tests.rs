//! What the board walk lists, over a lane's rows, the feed, the gates and the verdicts given as text.

use super::*;

const WORKERS: &str = r#"{"easy": {"max_tier": 1}, "board": {"max_tier": 2, "lane": "agent"}}"#;
const KINDS: &str =
    r#"{"fix": {"rank": 0, "enabled": true}, "release": {"rank": 2, "enabled": false}}"#;

/// One lane of the project `game`, and what the walk reads beside its rows.
struct Lane<'a> {
    mode: Mode,
    owner: &'a str,
    suggest: bool,
    draft: bool,
    off: Option<&'a str>,
    gates: &'a str,
    /// The feed's `rows`.
    feed: &'a str,
    /// The feed's `open_of`.
    parents: &'a str,
    held: Vec<String>,
}

fn lane(owner: &str) -> Lane<'_> {
    Lane {
        mode: Mode::Open,
        owner,
        suggest: false,
        draft: false,
        off: None,
        gates: "",
        feed: "[]",
        parents: "{}",
        held: Vec::new(),
    }
}

fn pass(suggest: bool, gates: &str, held: &[String]) -> Pass<'static> {
    Pass {
        suggest,
        off_say: false,
        gates_failed: false,
        gates: Gates::parse(gates),
        board: None,
        held: held.iter().cloned().collect(),
        idle: HashMap::new(),
        today: Today::new("2026-12-01").unwrap(),
        regs: Regs::new(),
        requested: Ere::new("(^| )#requested( |$)"),
        observer: Ere::icase("probe"),
        observer_any: false,
        locks: Locks::default(),
    }
}

impl Lane<'_> {
    /// The candidates among `rows`, a `key TAB row` line each.
    fn walk(&self, rows: &str) -> Vec<Value> {
        let pass = pass(self.suggest, self.gates, &self.held);
        let feed = format!(r#"{{"open_of": {}, "rows": {}}}"#, self.parents, self.feed);
        let loaded = Loaded {
            feed: Feed::parse(&feed, 1000, &pass.gates).unwrap(),
            workers: walk::Workers::parse(WORKERS, 2).unwrap(),
            ceiling: 2,
            kinds: Kinds::parse(KINDS).unwrap(),
            map: None,
            ladder: String::new(),
        };
        let project = Project {
            b: Board {
                profile: "bnb",
                project: "game",
                stage: "beta",
                repo: "/repo",
                pidle: "",
            },
            pushed: "",
            draft: self.draft,
            off: self.off.map(str::to_string),
            active: false,
        };
        let holds = Holds {
            skip: "#needs/human-merge",
            cleanup_not: "",
            scopes: "",
            repo: "",
        };
        pass.rows(
            &loaded,
            &project,
            (self.mode, self.owner),
            rows,
            (&holds, false),
        )
    }

    fn keys(&self, rows: &str) -> String {
        each(&self.walk(rows), &["key"])
    }
}

/// The named fields of each row, joined by `=`, the rows by a space.
fn each(rows: &[Value], fields: &[&str]) -> String {
    let row = |r: &Value| fields.iter().map(|f| r.at(f).text()).collect::<Vec<_>>();
    let all: Vec<String> = rows.iter().map(|r| row(r).join("=")).collect();
    all.join(" ")
}

#[test]
fn only_an_open_row_is_a_candidate() {
    let rows = "crash\t- [ ] fix crash #high\ntaken\t- [/] taken\nshut\t- [x] shut\n\
                note\ta line of prose\n\t- [ ] a row with no key\n";
    let got = lane("human").walk(rows);
    let fields = ["key", "project", "stage", "owner", "prio", "tier", "repo"];
    assert_eq!(each(&got, &fields), "crash=game=beta=human=1=1=/repo");
}

#[test]
fn a_draft_projects_candidates_are_its_rollups_and_the_rows_under_them() {
    let rows = "sk-1\t- [ ] chore(stage): meet the dev stage standard #of/sk-9\n\
                sk-2\t- [ ] fix(ui): the button is off\n\
                sk-5\t- [ ] docs(docs): write the brief #of/sk-1\n\
                sk-6\t- [ ] docs(docs): name the target load #of/sk-5\n\
                sk-7\t- [ ] fix(ui): the label clips #of/sk-2\n";
    // sk-1 and sk-5 are parents, so the leaf under them is what starts
    let parents = r#"{"sk-1": 1, "sk-5": 1, "sk-9": 1}"#;
    for mode in [Mode::Open, Mode::T3] {
        let at = |draft| Lane {
            mode,
            draft,
            parents,
            ..lane("agent")
        };
        assert_eq!(at(true).keys(rows), "sk-6");
        assert_eq!(at(false).keys(rows), "sk-2 sk-6 sk-7");
    }
}

#[test]
fn a_candidate_carries_its_kind_and_the_hashes_its_verdict_is_keyed_by() {
    // multibyte text, hashed byte for byte
    let (one, odd) = ("fix(game): one", "feat(game): \u{fc}n\u{ef}code $HOME [x]");
    let rows = format!("gm-1\t- [ ] {one} #high <!-- id:gm-1 -->\ngm-3\t- [ ] {odd}\n");
    let feed = r#"[{"project": "game", "owner": "agent", "id": "gm-3", "details": ["\u00fc: a \"quoted\" word"]}]"#;
    let got = Lane {
        feed,
        ..lane("agent")
    }
    .walk(&rows);
    assert_eq!(each(&got, &["key", "kind"]), "gm-1=fix gm-3=feat");
    let sig = |t: &str| rowfacts::sig(t.as_bytes());
    assert_eq!(json::field(&got[0], "line"), sig(&format!("- [ ] {one}")));
    assert_eq!(json::field(&got[0], "dsig"), "none");
    assert_eq!(json::field(&got[1], "line"), sig(&format!("- [ ] {odd}")));
    assert_eq!(json::field(&got[1], "details"), "\u{fc}: a \"quoted\" word");
    assert_eq!(
        json::field(&got[1], "dsig"),
        sig(&got[1].at("details").to_json())
    );
}

#[test]
fn a_worker_takes_rows_up_to_its_tier_and_no_ci_or_infra_row_is_a_candidate() {
    // a tag in the id comment is no tag
    let rows = "plain\t- [ ] plain\nhigh\t- [ ] too high #tier/2\nstamped\t- [ ] stamped <!-- #tier/2 -->\n";
    let got = lane("human").walk(rows);
    assert_eq!(
        each(&got, &["key", "tier", "worker"]),
        "plain=1=easy stamped=1=easy"
    );
    let rows = "a\t- [ ] ci: retry a batch\nb\t- [ ] INFRA: bump the runner\n\
                c\t- [ ] fix(ci): the gate times out #tier/1\nd\t- [ ] gate row #tier/3\n\
                two\t- [ ] tier two #tier/2\n";
    let got = lane("agent").walk(rows);
    assert_eq!(each(&got, &["key", "tier", "worker"]), "two=2=board");
}

#[test]
fn a_verdict_holds_its_row_until_the_rows_text_or_details_change() {
    let rows = "ga-1\t- [ ] fix the jump\n";
    let feed = |said: &str| {
        format!(r#"[{{"project": "game", "owner": "agent", "id": "ga-1", "details": ["{said}"]}}]"#)
    };
    let (first, second) = (feed("level 2"), feed("level 3"));
    let at = |feed, held| Lane {
        feed,
        held,
        ..lane("agent")
    };
    let row = at(&first, Vec::new()).walk(rows).remove(0);
    let held = format!(
        "game\tagent\tga-1\t{}\t{}",
        json::field(&row, "line"),
        json::field(&row, "dsig")
    );
    assert_eq!(at(&first, vec![held.clone()]).keys(rows), "");
    assert_eq!(at(&second, vec![held.clone()]).keys(rows), "ga-1");
    assert_eq!(
        at(&first, vec![held]).keys("ga-1\t- [ ] fix the fall\n"),
        "ga-1"
    );
}

#[test]
fn a_plan_row_is_listed_by_suggest_alone_and_a_goal_line_reads_as_planned() {
    let feed = r#"[{"project": "game", "owner": "agent", "id": "ga-1", "tags": ["plan"]},
        {"project": "game", "owner": "agent", "id": "ga-2", "details": ["why", "GOAL: it opens"]},
        {"project": "game", "owner": "human", "id": "ga-3", "tags": ["plan"]}]"#;
    let rows = "ga-1\t- [ ] the big one\nga-2\t- [ ] the door\nga-3\t- [ ] of the other lane\n";
    let at = |suggest| Lane {
        suggest,
        feed,
        ..lane("agent")
    };
    assert_eq!(
        each(&at(false).walk(rows), &["key", "planned"]),
        "ga-2=true ga-3=false"
    );
    assert_eq!(
        each(&at(true).walk(rows), &["key", "plan"]),
        "ga-1=true ga-2=null ga-3=null"
    );
}

#[test]
fn a_gated_row_waits_by_its_tags_own_case_and_says_its_gates_once_clear() {
    // notes lower-cases `tags`; read from there, a gate named nothing (2026-11-18)
    let feed = r#"[{"project": "game", "owner": "agent", "id": "ga-1", "tags": ["rbw/infra/key", "dev"], "tags_cased": ["rbw/infra/Key", "dev"]}]"#;
    let rows = "ga-1\t- [ ] wire the keys\n";
    let waits = "\x1erbw/infra/Key\x1fpending\x1f\x1f\x1fwaits on rbw infra/Key";
    let clear = "\x1erbw/infra/Key\x1fclear\x1f\x1f\x1f\nrbw/infra/key\x1fpending\x1f\x1f\x1fno";
    let at = |suggest, gates| Lane {
        suggest,
        gates,
        feed,
        ..lane("agent")
    };
    assert_eq!(at(false, waits).keys(rows), "");
    let got = at(true, waits).walk(rows);
    assert_eq!(
        each(&got, &["gate_wait", "gated"]),
        "waits on rbw infra/Key=null"
    );
    let got = at(false, clear).walk(rows);
    assert_eq!(
        each(&got, &["gated", "gates", "signed"]),
        "true=rbw/infra/Key=false"
    );
}

#[test]
fn a_clear_gate_commits_an_agents_row_and_never_a_humans() {
    let feed = r#"[{"project": "game", "owner": "agent", "id": "ga-1", "tags": ["at/x"]},
        {"project": "game", "owner": "human", "id": "ga-1", "tags": ["at/x"]}]"#;
    let at = |owner| Lane {
        gates: "\x1eat/x\x1fclear\x1f\x1f\x1f",
        feed,
        ..lane(owner)
    };
    let rows = "ga-1\t- [ ] fix(game): the door\n";
    assert_eq!(
        each(&at("agent").walk(rows), &["owner", "gated"]),
        "agent=true"
    );
    assert_eq!(
        each(&at("human").walk(rows), &["owner", "gated"]),
        "human=null"
    );
    // the row's own words make it the human's, whatever lane lists it
    let got = at("agent").walk("ga-1\t- [ ] fix(game): the door #owner/human\n");
    assert_eq!(each(&got, &["owner", "gated"]), "human=null");
}

#[test]
fn suggest_says_why_a_row_is_off_and_no_pick_lists_it() {
    let rows =
        "ga-1\t- [ ] release(game): cut it\nga-2\t- [ ] fix(game): a parent\nga-3\t- [ ] fix(game): a leaf\n";
    let at = |suggest, parents| Lane {
        suggest,
        parents,
        ..lane("agent")
    };
    let of = r#"{"ga-2": 1}"#;
    assert_eq!(at(false, of).keys(rows), "ga-3");
    let off = |parents| {
        let rows = at(true, parents).walk(rows);
        rows.iter().map(|r| r.at("off").text()).collect::<Vec<_>>()
    };
    let parent = "a parent: open rows name it in #of/";
    assert_eq!(off(of), ["kind release is off", parent, "null"]);
    // a feed that names no parents could hide one, so no row starts
    let unknown = "no parent is known: the board feed has no open_of";
    assert_eq!(at(false, "null").keys(rows), "");
    assert_eq!(off("null"), ["kind release is off", unknown, unknown]);
}

#[test]
fn a_project_no_worker_covers_lists_its_agent_rows_to_suggest_alone() {
    let both = [Mode::Open, Mode::T3];
    let modes = |suggest, off| {
        let found = pass(suggest, "", &[]).modes_for(&both, off);
        (found.contains(&Mode::Open), found.contains(&Mode::T3))
    };
    assert_eq!(modes(false, None), (true, true));
    assert_eq!(modes(false, Some("off")), (false, false));
    assert_eq!(modes(true, Some("off")), (true, false));
    let at = |owner| Lane {
        suggest: true,
        off: Some("no worker covers game"),
        ..lane(owner)
    };
    let rows = "a\t- [ ] fix(x): y\nb\t- [ ] ci(x): y\n";
    assert_eq!(
        each(&at("agent").walk(rows), &["key", "worker", "nobody"]),
        "a==no worker covers game b==no worker covers game"
    );
    assert_eq!(at("human").keys(rows), "");
}

#[test]
fn the_tier_3_walk_lists_the_agent_rows_tier_alone_keeps_from_a_worker() {
    let feed = r#"[{"project": "game", "owner": "agent", "id": "plan", "tags": ["plan"]},
        {"project": "game", "owner": "agent", "id": "wait", "tags": ["hold/a"]},
        {"project": "game", "owner": "agent", "id": "bare", "tags": ["at/x"]},
        {"project": "game", "owner": "agent", "id": "clear", "tags": ["at/x"]}]"#;
    let rows = "three\t- [ ] fix(a): b #tier/3\nnone\t- [ ] fix(a): b\ntwo\t- [ ] fix(a): b #tier/2\n\
                human\t- [ ] fix(a): b #tier/3 #owner/human\nplan\t- [ ] fix(a): b #tier/3\n\
                wait\t- [ ] fix(a): b #tier/3\nbare\t- [ ] fix(a): b\nclear\t- [ ] fix(a): b #tier/3\n\
                release\t- [ ] release(a): b #tier/3\nlast\t- [ ] ci(a): b\n\
                merge\t- [ ] fix(a): b #tier/3 #needs/human-merge\n";
    let t3 = Lane {
        mode: Mode::T3,
        gates: "\x1ehold/a\x1fpending\x1f\x1f\x1fwaits\nat/x\x1fclear\x1f\x1f\x1f",
        feed,
        ..lane("agent")
    };
    // `order` is the row's place on the whole board
    assert_eq!(
        each(&t3.walk(rows), &["key", "tier", "row_tier", "order"]),
        "three=3=3=1 none=3=null=2 clear=3=3=8 last=3=3=10"
    );
}
