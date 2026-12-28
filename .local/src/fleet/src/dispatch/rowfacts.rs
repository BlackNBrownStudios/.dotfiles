//! row-facts.sh's depth-0 bodies (P184 of the port plan): the row and verdict sigs, the games a
//! repo holds, the sprint rows, the gate states, the idle-pool join and the focus projects. Each
//! that reads rows takes a whole pass's on stdin, so the bash caller makes one store call per pass,
//! never one per row. P215 adds the tier-3 skips, cleanup verdict and scope hold: `row-holds` answers
//! the first two to the shell (cleanup_row), and the walk (candidates.rs, P265) reads all three in
//! process, as it does the pure row facts (walk.rs).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! sig                                    the 12-hex sha256 of all of stdin (row-facts.sh)
//! game-areas < candidates                `{project: [game...]}` for each candidate repo with an Assets/Games (trainee.sh)
//! focus                                  `notes projects --prios` read, then the same (row-facts.sh load_focus)
//! focus-projects < prios                 the projects on #prio/focus, space-separated (row-facts.sh)
//! asker-map --ingest F                  {row id: "human" | "agent"}, whose words a #requested row is (row-facts.sh)
//! row-holds --skip S --skip-words W --cleanup-not N [--kinds F] < rows
//!                                        `kind US tags US full US cleanup` per `kind US text` row, RS-ended; a kind "?" is
//!                                        unread, parsed (walkload row_kinds) when --kinds or a kind/ skip reads it (row-facts.sh, P215, P257)

use super::op::{text_out, Ops};
use super::suggest::word;
use super::walkload::{row_kinds, Kinds};
use crate::call::{emit, need, Call};
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::row_tags::said;
use crate::sha256;
use std::collections::BTreeMap;
use std::path::Path;

/// `sig`: the first 12 hex digits of the SHA-256 of `data`, as `sha256sum | cut -c1-12` printed.
pub fn sig(data: &[u8]) -> String {
    sha256::hex(data)[..12].to_string()
}

/// A JSON stream's values up to the first whose `.key` jq cannot read (anything but an object or
/// null), where jq stopped.
fn keyed_values(text: &str) -> impl Iterator<Item = Value> + '_ {
    json::stream(text)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .take_while(|v| matches!(v, Value::Obj(_) | Value::Null))
}

/// `game_areas`: the candidates by project, each project with a repo that has an
/// `Assets/Games` directory mapped to its game names (a directory named `[A-Za-z0-9]+`),
/// lowercased and sorted. A project with no game has no entry; a later repo of one project wins.
/// ROW_JQ's row_area locks the game a row names, so a fix in one game does not hold every row of
/// the system word its prefix names: on 2026-11-23 one fix(gameplay) item in one game held all 97
/// playground gameplay rows.
pub fn game_areas<'a>(cands: impl IntoIterator<Item = &'a Value>) -> Value {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for c in cands {
        let repo = c.at("repo");
        if !repo.truthy() || repo.as_str() == Some("") {
            continue;
        }
        let pair = (c.at("project").text(), repo.text());
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    let mut out = Value::Obj(Vec::new());
    for (project, repo) in pairs {
        let games = games_in(&Path::new(&repo).join("Assets/Games"));
        if !games.is_empty() {
            out.put(
                &project,
                Value::Arr(games.into_iter().map(Value::Str).collect()),
            );
        }
    }
    out
}

/// The game directories under `dir`, lowercased, in name order; none for no directory.
fn games_in(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut games: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(|n| n.to_ascii_lowercase())
        .collect();
    // the shell's glob sorted by the locale, case folded first: the lowercased names in order
    games.sort();
    games
}

/// From the board (`notes board --json`), `row TAB project TAB id TAB 1|2` for each row an unqueued sprint
/// holds, then `project TAB project` for each project with an open or uncommitted sprint row. 1 is a row its
/// window holds (`tasks`), 2 one only its `uncommitted` list names (notes-cli window::open_window), so a row that
/// unblocks mid-sprint ranks as sprint at once, after the committed ones, with no relock. While only the snapshot
/// counted, 20 open v0.5.5 rows waited on a human relock (2026-11-21, ar-4331).
pub fn sprint_rows(board: &str) -> Vec<String> {
    let mut rows: Vec<(String, String, u8)> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    // rank 1 for a task, 2 for an uncommitted entry: a row keeps its lowest
    let mut hold = |p: String, i: String, rank: u8, lists_project: bool| {
        if p.is_empty() {
            return;
        }
        match rows.iter_mut().find(|(rp, ri, _)| *rp == p && *ri == i) {
            Some(r) => r.2 = r.2.min(rank),
            None => rows.push((p.clone(), i, rank)),
        }
        if lists_project && !projects.contains(&p) {
            projects.push(p);
        }
    };
    for b in keyed_values(board) {
        for s in b.at("sprints").items() {
            if matches!(s.at("queued"), Value::Bool(true)) {
                continue;
            }
            let p = s.at("project").text();
            for t in s.at("tasks").items() {
                let st = t.at("state").as_str().unwrap_or("");
                if (st == "open" || st == "doing") && !matches!(t.at("id"), Value::Null) {
                    hold(p.clone(), t.at("id").text(), 1, st != "doing");
                }
            }
            for u in s.at("uncommitted").items() {
                hold(p.clone(), u.text(), 2, true);
            }
        }
    }
    let mut out: Vec<String> = rows
        .into_iter()
        .map(|(p, i, v)| format!("row\t{p}\t{i}\t{v}"))
        .collect();
    out.extend(projects.into_iter().map(|p| format!("project\t{p}")));
    out
}

/// load_gates' lines (walkload gates): from `agent-queue gate --json` lines, `key US state US why US queue US clause` for
/// each tag that is a gate (state not none), keyed `<tag>@<row>` when the line names a row; the
/// clause is what gate_wait says of it (gate.rs `wait_clause`, empty for a clear one). A unit
/// separator, not a tab: a tab is IFS whitespace, and read folds an empty why into the next field.
pub fn gate_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for g in keyed_values(text) {
        let (tag, state) = (g.at("tag").text(), g.at("state").text());
        if tag.is_empty() || state == "none" {
            continue;
        }
        let why = g.at("why").text();
        let say = crate::queue::gate::wait_clause(&tag, &state, &why).unwrap_or_default();
        let row = g.at("row");
        let key = if row.truthy() && row.text() != "" {
            format!("{tag}@{}", row.text())
        } else {
            tag
        };
        out.push(format!(
            "{key}\x1f{state}\x1f{why}\x1f{}\x1f{say}",
            g.at("queue").text()
        ));
    }
    out
}

/// idle-repos' knob: the classes file's `idle_pool` pools (compact JSON) and its
/// `busy_below`, or none when the knob is unset or malformed.
pub fn idle_pool_cfg(classes: &str) -> Option<(String, String)> {
    let first = json::values(classes).into_iter().next()?;
    let cfg = first.at("idle_pool");
    let pools = cfg.at("pools");
    let below = cfg.at("busy_below");
    let pools_ok = matches!(pools, Value::Arr(a) if !a.is_empty());
    let below_ok = matches!(below, Value::Num(_) | Value::Lit(..));
    (pools_ok && below_ok).then(|| (pools.to_json(), below.to_json()))
}

/// idle-repos' join: `repo TAB pool` for each repo whose workflows (`wf`, Prometheus's
/// `count by (pool, repo)` answer) run on a pool the `idle` answer lists, the first pool a repo
/// has, by repo.
pub fn pool_idle(idle: &Value, wf: &Value) -> Vec<String> {
    let idle: Vec<&Value> = idle
        .at("data")
        .at("result")
        .items()
        .iter()
        .map(|r| r.at("metric").at("pool"))
        .collect();
    let hits: Vec<&Value> = wf
        .at("data")
        .at("result")
        .items()
        .iter()
        .map(|r| r.at("metric"))
        .filter(|m| {
            let pool = m.at("pool");
            m.at("repo").truthy()
                && pool.truthy()
                && idle.iter().any(|p| json::cmp(p, pool).is_eq())
        })
        .collect();
    json::group_by(hits, |m| m.at("repo").clone())
        .into_iter()
        .filter_map(|g| g.into_iter().next())
        .map(|m| format!("{}\t{}", m.at("repo").text(), m.at("pool").text()))
        .collect()
}

/// `load_focus`: the projects `notes projects --prios` (`project TAB prio` lines) puts on focus,
/// space-separated.
pub fn focus_projects(prios: &str) -> String {
    prios
        .split('\n')
        .filter_map(|l| {
            let mut f = l.split('\t');
            let p = f.next()?;
            (f.next() == Some("focus")).then_some(p)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The tier-3 policy and scope holds `row-holds` reads each row against (load_tier3_policy,
/// load_gates): the skip list, the skip words (empty is off), cleanup_not, the `agent-hold scopes`
/// lines and the repo of the rows' project (candidates.rs pushed_as).
pub struct Holds<'a> {
    pub skip: &'a str,
    pub words: &'a str,
    pub cleanup_not: &'a str,
    pub scopes: &'a str,
    pub repo: &'a str,
}

/// `s` as an ERE that matches it literally, as bash quotes a `"$w"` inside `=~`.
fn ere_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if "\\^$.[]|()*+?{}".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// What holds the row off tier 3 by its kind (`kind/<kind>`, when the skip list
/// names a kind) or the first tag the skip list matches, then, failing those, the whole match of
/// the skip words in its text. Both matched case-blind; a tag is a word opening on `#` with a `/`.
pub fn t3_skips(text: &str, kind: &str, h: &Holds) -> (String, String) {
    let body = said(text);
    let skip = Ere::icase(h.skip);
    let mut tag = String::new();
    if h.skip.contains("kind/") && !kind.is_empty() && skip.is_match(&format!("kind/{kind}")) {
        tag = format!("kind/{kind}");
    } else {
        let re = Ere::new(r"^[([]?(#[A-Za-z0-9_-]+/[A-Za-z0-9_./-]*[A-Za-z0-9_-])");
        for w in body.split([' ', '\t', '\n']).filter(|w| !w.is_empty()) {
            let t = re.group(w, 1);
            if !t.is_empty() && skip.is_match(&t) {
                tag = t;
                break;
            }
        }
    }
    let full = if !tag.is_empty() || h.words.is_empty() {
        tag.clone()
    } else {
        Ere::icase(h.words).group(body, 0)
    };
    (tag, full)
}

/// The verdict on a row of a cleanup project: 0 when its kind's `cleanup` (`true`,
/// or a pattern its text matches case-blind) takes it and cleanup_not does not name it, else 1.
pub fn cleanup_of(text: &str, cleanup: &str, h: &Holds) -> u8 {
    let body = said(text);
    let body = body
        .strip_prefix("- [")
        .and_then(|r| {
            let mut cs = r.chars();
            cs.next()?;
            cs.as_str().strip_prefix("] ")
        })
        .unwrap_or(body);
    let takes = cleanup == "true" || (!cleanup.is_empty() && Ere::icase(cleanup).is_match(body));
    u8::from(!(takes && !Ere::icase(h.cleanup_not).is_match(body)))
}

/// The hold whose scope the row's work lands in, or nothing. A hold that grants the
/// row by its key or an `#of/` epic in its text passes it. A full path the text names holds a row of
/// any project; a whole repo, or a path's last segment alone, holds only a row of that repo's
/// project or one whose text names the repo. Text and words compare in lower case, as whole words
/// (no letter, digit, `_` or `-` beside them). It reads only the row's text, all a row says before the
/// work, so agent-land's hold gate, on the PR's changed files, refuses the rest. Why: home-config #1333,
/// a unity-core-playground row's work, changed apps/ci-runner-governor 40 minutes after the human locked
/// home-config by #hold/ tags on its own rows (2026-11-20, ar-4187).
pub fn scope_off(key: &str, text: &str, h: &Holds) -> String {
    let t = said(text).to_lowercase();
    let named = |w: &str| {
        Ere::new(&format!(
            "(^|[^[:alnum:]_-]){}([^[:alnum:]_-]|$)",
            ere_literal(w)
        ))
        .is_match(&t)
    };
    for l in h.scopes.split('\n') {
        let mut f = l.splitn(4, '\t');
        let (res, repo, path, granted) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        if res.is_empty() {
            continue;
        }
        let padded = format!(" {t} ");
        if granted
            .split(',')
            .filter(|g| !g.is_empty())
            .any(|g| g == key || padded.contains(&format!(" #of/{} ", g.to_lowercase())))
        {
            continue;
        }
        let path = if path == "-" { "" } else { path };
        let w = path.to_lowercase();
        if w.is_empty() || !named(&w) {
            if h.repo.to_lowercase() != repo.to_lowercase() && !named(&repo.to_lowercase()) {
                continue;
            }
            if !w.is_empty() && !named(w.rsplit('/').next().unwrap_or("")) {
                continue;
            }
        }
        let at = if path.is_empty() {
            String::new()
        } else {
            format!(":{path}")
        };
        return format!(
            "held by the {res} hold, whose scope {repo}{at} its work lands in (agent-hold show {res})"
        );
    }
    String::new()
}

/// One row `row-holds` reads: its kind (None when the caller has none read, which the op parses only
/// when a skip or the cleanup verdict needs it) and its text.
pub struct HoldRow<'a> {
    pub kind: Option<String>,
    pub text: &'a str,
}

/// `row-holds`: one `kind US tags US full US cleanup` record ended by RS a row: its kind ("?" when
/// none was read), its t3_skips and its cleanup_of by the kind's `cleanup` value (`kinds`, given only
/// for a DISPATCH_CLEANUP_PROJECTS board).
pub fn row_holds(rows: &[HoldRow], kinds: Option<&Kinds>, h: &Holds) -> String {
    let mut out = String::new();
    for r in rows {
        let kind = r.kind.as_deref().unwrap_or("");
        let (tag, full) = t3_skips(r.text, kind, h);
        let cleanup = kinds.map(|k| k.cleanup(kind)).unwrap_or_default();
        let c = cleanup_of(r.text, &cleanup, h);
        let k = r.kind.as_deref().unwrap_or("?");
        out.push_str(&format!("{k}\x1f{tag}\x1f{full}\x1f{c}\x1e"));
    }
    out
}

/// The `kind US text` records on stdin, each ended by RS (a row's text may hold a newline or
/// a tab, never US or RS), with every kind of "?" parsed in one `notes row parse` when `need` says a
/// kind is read; a parse that fails leaves them unread.
fn hold_rows(input: &str, need: bool) -> Vec<HoldRow<'_>> {
    let mut rows: Vec<HoldRow> = input
        .split('\x1e')
        .filter(|r| !r.is_empty())
        .map(|rec| {
            let (kind, text) = rec.split_once('\x1f').unwrap_or((rec, ""));
            let kind = (kind != "?").then(|| if kind == "-" { "" } else { kind }.to_string());
            HoldRow { kind, text }
        })
        .collect();
    let unread: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].kind.is_none())
        .collect();
    if need && !unread.is_empty() {
        let texts: Vec<&str> = unread.iter().map(|&i| rows[i].text).collect();
        for (i, k) in unread.iter().zip(row_kinds(&texts).unwrap_or_default()) {
            rows[*i].kind = Some(k);
        }
    }
    rows
}

/// {row id: "human" | "agent"} of notes' ingest record. human: an event in the human's words, a
/// `want` of focus, voice, request or meeting (their own surfaces, whoever relays them), `--want
/// human` added outside any agent session by no named tool, or #requested written by the human's
/// own hand. agent: the row was added or filed and none of those (a session's or item's `--want
/// human` follow-up, the outbox, the machine channels). A row the record does not reach is in
/// neither, so its #requested keeps its word.
pub(super) fn askers(record: &str) -> BTreeMap<String, &'static str> {
    let mut out = BTreeMap::new();
    // The record is tens of MB, and only these lines can say either word: parsing the rest is waste.
    let said_who = |l: &&str| {
        [
            r#""action":"added""#,
            r#""action":"filed""#,
            r#""want":""#,
            r#""by":"human""#,
        ]
        .iter()
        .any(|w| l.contains(w))
    };
    for e in record.lines().filter(said_who).filter_map(json::parse) {
        let id = word(&e, "id");
        if id.is_empty() {
            continue;
        }
        let (want, by, action) = (word(&e, "want"), word(&e, "by"), word(&e, "action"));
        let hand = word(&e, "session_id").is_empty() && matches!(by, "" | "human");
        let said = ["text", "row", "why"]
            .iter()
            .map(|k| word(&e, k))
            .find(|s| !s.is_empty())
            .unwrap_or("");
        let human = matches!(want, "focus" | "voice" | "request" | "meeting")
            || (hand && want == "human" && matches!(action, "added" | "dup"))
            || (hand && by == "human" && said.contains("#requested"));
        if human {
            out.insert(id.to_string(), "human");
        } else if matches!(action, "added" | "filed") {
            out.entry(id.to_string()).or_insert("agent");
        }
    }
    out
}

pub(super) fn asker_record(ingest: &str) -> BTreeMap<String, &'static str> {
    askers(&String::from_utf8_lossy(
        &std::fs::read(ingest).unwrap_or_default(),
    ))
}

fn asker_map(c: &Call) -> Result<i32, String> {
    let map = asker_record(need(c, "--ingest")?)
        .into_iter()
        .map(|(id, who)| (id, Value::Str(who.into())))
        .collect();
    emit(Value::Obj(map).to_json());
    Ok(0)
}

pub(crate) const OPS: &Ops = &[
    ("asker-map", &["--ingest"], 0, asker_map),
    ("game-areas", &[], 0, |c| {
        let cands: Vec<Value> = keyed_values(&c.stdin_text()?).collect();
        emit(game_areas(&cands).to_json());
        Ok(0)
    }),
    ("focus-projects", &[], 0, |c| {
        Ok(text_out(&focus_projects(&c.stdin_text()?)))
    }),
    // A failed `notes projects` reads as no focus, as load_focus's pipeline did.
    ("focus", &[], 0, |_| {
        Ok(text_out(&focus_projects(
            &super::sys::read(&["notes", "projects", "--prios"], None).out,
        )))
    }),
    (
        "row-holds",
        &["--skip", "--skip-words", "--cleanup-not", "--kinds"],
        0,
        |c| {
            let f = |k| c.flag(k).unwrap_or("");
            let h = Holds {
                skip: f("--skip"),
                words: f("--skip-words"),
                cleanup_not: f("--cleanup-not"),
                scopes: "",
                repo: "",
            };
            let kinds = match c.flag("--kinds") {
                Some(file) => Some(Kinds::load(Path::new(file))?),
                None => None,
            };
            let need = kinds.is_some() || h.skip.contains("kind/");
            let input = c.stdin_text()?;
            Ok(text_out(&row_holds(
                &hold_rows(&input, need),
                kinds.as_ref(),
                &h,
            )))
        },
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_the_humans_by_their_words_and_an_agents_by_its_filing() {
        let record = [
            r#"{"id":"a","action":"added","want":"human","by":"agent","session_id":"s"}"#,
            r#"{"id":"b","action":"added","want":"human"}"#,
            r##"{"id":"c","action":"edited","by":"human","text":"fix #requested"}"##,
            r#"{"id":"d","action":"added","want":"voice","session_id":"s"}"#,
            r#"{"id":"e","action":"moved"}"#,
            r#"{"id":"b","action":"filed","by":"outbox"}"#,
            "torn",
        ]
        .join("\n");
        let who = askers(&record);
        let got: Vec<(&str, &str)> = who.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            got,
            [
                ("a", "agent"),
                ("b", "human"),
                ("c", "human"),
                ("d", "human")
            ]
        );
    }
    use crate::test_util::Scratch;

    #[test]
    fn sig_is_the_sha256sum_prefix() {
        // printf '' | sha256sum; printf 'abc' | sha256sum
        assert_eq!(sig(b""), "e3b0c44298fc");
        assert_eq!(sig(b"abc"), "ba7816bf8f01");
        // NEGATIVE CONTROL: a trailing newline is hashed, so it changes the sig
        assert_ne!(sig(b"abc\n"), sig(b"abc"));
    }

    #[test]
    fn game_areas_maps_each_repo_with_games_once() {
        let s = Scratch::new("dispatch-games");
        let areas = |lines: &str| game_areas(&keyed_values(lines).collect::<Vec<_>>()).to_json();
        let games = s.0.join("game/Assets/Games");
        for d in ["Zeta", "alpha", "Bad-Name", ".hidden", "Space2"] {
            std::fs::create_dir_all(games.join(d)).unwrap();
        }
        std::fs::write(games.join("File1"), "").unwrap();
        std::fs::create_dir_all(s.0.join("app")).unwrap();
        let g = s.0.join("game").to_string_lossy().into_owned();
        let a = s.0.join("app").to_string_lossy().into_owned();
        let cands = format!(
            "{{\"project\":\"game\",\"repo\":\"{g}\"}}\n{{\"project\":\"game\",\"repo\":\"{g}\"}}\n\
             {{\"project\":\"app\",\"repo\":\"{a}\"}}\n{{\"project\":\"none\",\"repo\":\"\"}}\n{{\"project\":\"x\"}}"
        );
        assert_eq!(areas(&cands), r#"{"game":["alpha","space2","zeta"]}"#);
        // NEGATIVE CONTROL: no candidates, or none with a games directory, is an empty object
        assert_eq!(areas(""), "{}");
        assert_eq!(
            areas(&format!("{{\"project\":\"app\",\"repo\":\"{a}\"}}")),
            "{}"
        );
    }

    #[test]
    fn sprint_rows_rank_a_committed_row_over_an_uncommitted_one() {
        let board = r#"{"sprints":[
            {"project":"game","tasks":[{"id":"g-1","state":"open"},{"id":"g-2","state":"done"},
                {"id":null,"state":"open"}],"uncommitted":["g-3","g-1"]},
            {"project":"app","tasks":[{"id":"a-1","state":"doing"}],"uncommitted":[]},
            {"project":"late","queued":true,"tasks":[{"id":"l-1","state":"open"}]},
            {"project":"app","uncommitted":["a-1","a-2"]}]}"#;
        assert_eq!(
            sprint_rows(board),
            [
                "row\tgame\tg-1\t1",
                "row\tgame\tg-3\t2",
                "row\tapp\ta-1\t1",
                "row\tapp\ta-2\t2",
                "project\tgame",
                "project\tapp",
            ]
        );
        // NEGATIVE CONTROL: a doing row alone puts no project on, and a board with none holds nothing
        assert_eq!(
            sprint_rows(
                r#"{"sprints":[{"project":"app","tasks":[{"id":"a-1","state":"doing"}]}]}"#
            ),
            ["row\tapp\ta-1\t1"]
        );
        assert!(sprint_rows(r#"{"rows":[]}"#).is_empty());
        assert!(sprint_rows("not json").is_empty());
    }

    #[test]
    fn gate_lines_key_a_row_hold_and_drop_a_tag_that_is_no_gate() {
        let text = r#"{"tag":"after/ar-1","state":"pending","why":"ar-1 open","queue":"after:ar-1"}
{"tag":"hold/x","state":"clear","why":"","queue":"","row":"ar-9"}
{"tag":"prio/high","state":"none","why":"","queue":""}
{"tag":"","state":"clear","why":"","queue":""}
{"tag":"ask/Ab","state":"dead","why":null,"queue":"ask:Ab","row":null}"#;
        assert_eq!(
            gate_lines(text),
            [
                "after/ar-1\x1fpending\x1far-1 open\x1fafter:ar-1\x1fwaits on ar-1 open",
                "hold/x@ar-9\x1fclear\x1f\x1f\x1f",
                "ask/Ab\x1fdead\x1fnull\x1fask:Ab\x1fgate #ask/Ab never clears: null",
            ]
        );
        // NEGATIVE CONTROL: no lines, or a stream that breaks, records nothing past the break
        assert!(gate_lines("").is_empty());
        assert_eq!(
            gate_lines("\"x\"\n{\"tag\":\"a\",\"state\":\"clear\"}").len(),
            0
        );
    }

    #[test]
    fn idle_pool_cfg_needs_pools_and_a_number() {
        assert_eq!(
            idle_pool_cfg(r#"{"idle_pool":{"pools":["unity","x"],"busy_below":0.5}}"#),
            Some((r#"["unity","x"]"#.into(), "0.5".into()))
        );
        // NEGATIVE CONTROL: no knob, no pools, a string threshold, an empty file
        for c in [
            r#"{"tier3":{}}"#,
            r#"{"idle_pool":{"pools":[],"busy_below":0.5}}"#,
            r#"{"idle_pool":{"pools":["u"],"busy_below":"0.5"}}"#,
            "",
        ] {
            assert_eq!(idle_pool_cfg(c), None, "{c}");
        }
    }

    #[test]
    fn pool_idle_keeps_the_repos_on_an_idle_pool_once_by_repo() {
        let idle = json::parse(r#"{"data":{"result":[{"metric":{"pool":"unity"}}]}}"#).unwrap();
        let wf = json::parse(
            r#"{"data":{"result":[
            {"metric":{"repo":"o/game","pool":"unity"}},{"metric":{"repo":"o/app","pool":"linux"}},
            {"metric":{"repo":"o/b","pool":"unity"}},{"metric":{"repo":"o/game","pool":"unity"}},
            {"metric":{"pool":"unity"}}]}}"#,
        )
        .unwrap();
        assert_eq!(pool_idle(&idle, &wf), ["o/b\tunity", "o/game\tunity"]);
        // NEGATIVE CONTROL: no idle pool, or no workflow answer, gives nothing
        assert!(pool_idle(&json::parse(r#"{"data":{"result":[]}}"#).unwrap(), &wf).is_empty());
        assert!(pool_idle(&idle, &Value::Null).is_empty());
    }

    #[test]
    fn focus_projects_reads_the_focus_prio() {
        assert_eq!(
            focus_projects("game\tfocus\napp\thigh\nweb\tfocus\nlone\n"),
            "game web"
        );
        // NEGATIVE CONTROL: no focus line, or no input, is nothing
        assert_eq!(focus_projects("app\thigh\n"), "");
        assert_eq!(focus_projects(""), "");
    }

    fn holds<'a>(scopes: &'a str, repo: &'a str) -> Holds<'a> {
        Holds {
            skip: "needs/human-merge|kind/release",
            words: "secret|oauth",
            cleanup_not: "ci|gate",
            scopes,
            repo,
        }
    }

    #[test]
    fn t3_skips_reads_the_kind_then_each_tag_then_the_words() {
        let h = holds("", "");
        let k = |t: &str, kind: &str| t3_skips(t, kind, &h);
        assert_eq!(
            k("- [ ] cut v1", "release"),
            ("kind/release".into(), "kind/release".into())
        );
        assert_eq!(
            k("- [ ] fix it [#Needs/Human-Merge] now", "fix"),
            ("#Needs/Human-Merge".into(), "#Needs/Human-Merge".into())
        );
        assert_eq!(
            k("rotate the OAuth key", "fix"),
            (String::new(), "OAuth".into())
        );
        // a tag after a newline is still a word of the row
        assert_eq!(
            k("x\n#needs/human-merge", ""),
            ("#needs/human-merge".into(), "#needs/human-merge".into())
        );
        // NEGATIVE CONTROL: a tag or word in the row's comment, a tag the list does not name, a kind
        // when the list names none, and an empty skip_words say nothing
        assert_eq!(
            k("fix <!-- #needs/human-merge secret -->", "fix"),
            (String::new(), String::new())
        );
        assert_eq!(
            k("fix #needs/review", "fix"),
            (String::new(), String::new())
        );
        let no_kind = Holds {
            skip: "needs/human-merge",
            ..holds("", "")
        };
        assert_eq!(
            t3_skips("cut", "release", &no_kind),
            (String::new(), String::new())
        );
        let no_words = Holds {
            words: "",
            ..holds("", "")
        };
        assert_eq!(
            t3_skips("a secret", "fix", &no_words),
            (String::new(), String::new())
        );
    }

    #[test]
    fn cleanup_of_takes_the_kinds_cleanup_unless_cleanup_not_names_it() {
        let h = holds("", "");
        assert_eq!(cleanup_of("- [ ] tidy docs", "true", &h), 0);
        assert_eq!(cleanup_of("- [x] Drop dead code", "^drop", &h), 0);
        // NEGATIVE CONTROL: no cleanup value, a pattern the text misses, and cleanup_not's word hold it off
        assert_eq!(cleanup_of("- [ ] tidy docs", "", &h), 1);
        assert_eq!(cleanup_of("- [ ] tidy docs", "^drop", &h), 1);
        assert_eq!(cleanup_of("- [ ] tidy the CI docs", "true", &h), 1);
    }

    #[test]
    fn scope_off_holds_a_row_whose_work_lands_in_a_scope() {
        let scopes = "res1\to/app\tsrc/api/auth.rs\t\nres2\to/web\t-\tar-9,big-epic\n";
        let h = holds(scopes, "o/game");
        let off1 = "held by the res1 hold, whose scope o/app:src/api/auth.rs its work lands in (agent-hold show res1)";
        let off2 =
            "held by the res2 hold, whose scope o/web its work lands in (agent-hold show res2)";
        // a full path holds a row of any project
        assert_eq!(scope_off("ar-1", "fix SRC/api/auth.rs leak", &h), off1);
        // a whole repo holds a row whose text names it, or a row of its project
        assert_eq!(scope_off("ar-1", "bump o/web deps", &h), off2);
        assert_eq!(
            scope_off("ar-1", "bump deps", &holds(scopes, "O/Web")),
            off2
        );
        // a path's last segment holds only a row of its repo
        assert_eq!(
            scope_off("ar-1", "fix auth.rs", &holds(scopes, "o/app")),
            off1
        );
        // NEGATIVE CONTROL: the last segment in another repo's row, a word inside a longer one, a
        // granted key or #of/ epic, a name only in the comment, and no scopes hold nothing
        assert_eq!(scope_off("ar-1", "fix auth.rs", &h), "");
        assert_eq!(scope_off("ar-1", "fix src/api/auth.rs-old", &h), "");
        assert_eq!(scope_off("ar-9", "bump o/web deps", &h), "");
        assert_eq!(scope_off("ar-1", "bump o/web deps #of/Big-Epic", &h), "");
        assert_eq!(scope_off("ar-1", "x <!-- o/web -->", &h), "");
        assert_eq!(scope_off("ar-1", "bump o/web", &holds("", "o/web")), "");
    }

    #[test]
    fn ere_literal_matches_its_text_only() {
        let re = Ere::new(&ere_literal("a.b(c)+[d]"));
        assert!(re.is_match("x a.b(c)+[d] y"));
        // NEGATIVE CONTROL: what the unquoted pattern would match does not
        assert!(!re.is_match("axb(c)+[d]"));
        assert!(!re.is_match("a.bcc[d]"));
    }

    #[test]
    fn row_holds_answers_each_record_ended_by_rs() {
        let h = holds("", "");
        let input = "fix\x1f- [ ] tidy\tit\nmore #needs/human-merge\x1e-\x1fbump o/web\x1e";
        let kinds = Kinds::parse(r#"{"fix":{"cleanup":true}}"#).unwrap();
        assert_eq!(
            row_holds(&hold_rows(input, true), Some(&kinds), &h),
            "fix\x1f#needs/human-merge\x1f#needs/human-merge\x1f0\x1e\x1f\x1f\x1f1\x1e"
        );
        // NEGATIVE CONTROLS: no kinds given is no cleanup verdict, an unread kind not needed stays "?"
        // and is no kind to the skips, and no records is no output
        assert_eq!(
            row_holds(&hold_rows("?\x1f- [ ] tidy\x1e", false), None, &h),
            "?\x1f\x1f\x1f1\x1e"
        );
        assert_eq!(row_holds(&hold_rows("", true), Some(&kinds), &h), "");
    }
}
