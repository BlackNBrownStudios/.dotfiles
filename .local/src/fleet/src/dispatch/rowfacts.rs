//! row-facts.sh's depth-0 bodies (P184 of the port plan): the row and verdict sigs, the games a
//! repo holds, the sprint rows, the gate states, the idle-pool join and the focus projects. Each
//! that reads rows takes a whole pass's on stdin, so the bash caller makes one store call per pass,
//! never one per row. The setters a walk calls per row (row_tier_set, kind_off_set, prio_word_set and the
//! rest) stay bash until their walk is Rust (P130): a store call there would be a spawn per row.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! sig | sigs                             the 12-hex sha256 of all of stdin, or of each newline-ended line of it (row-facts.sh)
//! game-areas < candidates                `{project: [game...]}` for each candidate repo with an Assets/Games (row-facts.sh)
//! sprint-rows < board                    `row TAB p TAB id TAB 1|2` per sprint row, then `project TAB p` per sprint project (row-facts.sh)
//! gate-lines < gate --json lines         `key US state US why US queue` per gate tag, a row hold keyed tag@row (row-facts.sh)
//! idle-pool-cfg CLASSES                  the idle_pool pools (JSON) and busy_below, a line each; exit 1 for no knob (row-facts.sh)
//! pool-idle --idle JSON < workflows      `repo TAB pool` per repo whose CI runs on an idle pool (row-facts.sh)
//! focus-projects < prios                 the projects on #prio/focus, space-separated (row-facts.sh)

use super::op::{json_of, lines, text_out, Ops};
use crate::call::{emit, Call};
use crate::json::{self, Value};
use crate::sha256;
use std::path::Path;

/// `sig`: the first 12 hex digits of the SHA-256 of `data`, as `sha256sum | cut -c1-12` printed.
pub fn sig(data: &[u8]) -> String {
    sha256::hex(data)[..12].to_string()
}

/// `sigs_load`'s hasher: the sig of each newline-ended line; a last piece with no newline is left
/// out, as the python hasher it replaces split.
pub fn sigs(data: &[u8]) -> Vec<String> {
    let mut parts: Vec<&[u8]> = data.split(|b| *b == b'\n').collect();
    parts.pop();
    parts.into_iter().map(sig).collect()
}

/// A JSON stream's values up to the first whose `.key` jq cannot read (anything but an object or
/// null), where jq stopped.
fn keyed_values(text: &str) -> impl Iterator<Item = Value> + '_ {
    json::stream(text)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .take_while(|v| matches!(v, Value::Obj(_) | Value::Null))
}

/// `game_areas`: the candidates (JSON lines) by project, each project with a repo that has an
/// `Assets/Games` directory mapped to its game names (a directory named `[A-Za-z0-9]+`),
/// lowercased and sorted. A project with no game has no entry; a later repo of one project wins.
/// ROW_JQ's row_area locks the game a row names, so a fix in one game does not hold every row of
/// the system word its prefix names: on 2026-11-23 one fix(gameplay) item in one game held all 97
/// playground gameplay rows.
pub fn game_areas(cands: &str) -> Value {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for c in keyed_values(cands) {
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

/// `load_sprints`: from the board (`notes board --json`), `row TAB project TAB id TAB 1|2` for
/// each row an unqueued sprint holds (2 when only its window's uncommitted list names it), then
/// `project TAB project` for each project with an open or uncommitted sprint row.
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

/// `gates_record`: from `agent-queue gate --json` lines, `key US state US why US queue` for each
/// tag that is a gate (state not none), keyed `<tag>@<row>` when the line names a row. A unit
/// separator, not a tab: a tab is IFS whitespace, and read folds an empty why into the next field.
pub fn gate_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for g in keyed_values(text) {
        let (tag, state) = (g.at("tag").text(), g.at("state").text());
        if tag.is_empty() || state == "none" {
            continue;
        }
        let row = g.at("row");
        let key = if row.truthy() && row.text() != "" {
            format!("{tag}@{}", row.text())
        } else {
            tag
        };
        out.push(format!(
            "{key}\x1f{state}\x1f{}\x1f{}",
            g.at("why").text(),
            g.at("queue").text()
        ));
    }
    out
}

/// `load_pool_idle`'s knob: the classes file's `idle_pool` pools (compact JSON) and its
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

/// `load_pool_idle`'s join: `repo TAB pool` for each repo whose workflows (`wf`, Prometheus's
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

pub(crate) const OPS: &Ops = &[
    ("sig", &[], 0, |c| {
        emit(sig(&c.stdin_bytes()?));
        Ok(0)
    }),
    ("sigs", &[], 0, |c| lines(sigs(&c.stdin_bytes()?))),
    ("game-areas", &[], 0, |c| {
        emit(game_areas(&c.stdin_text()?).to_json());
        Ok(0)
    }),
    ("sprint-rows", &[], 0, |c| {
        lines(sprint_rows(&c.stdin_text()?))
    }),
    ("gate-lines", &[], 0, |c| {
        lines(gate_lines(&c.stdin_text()?))
    }),
    ("idle-pool-cfg", &[], 1, idle_pool_cfg_op),
    ("pool-idle", &["--idle"], 0, |c| {
        // lenient, as `jq 2>/dev/null` read it: a bad workflows answer joins as no runs, not an error
        let wf = json::values(&c.stdin_text()?).into_iter().next();
        lines(pool_idle(
            &json_of(c, "--idle")?,
            &wf.unwrap_or(Value::Null),
        ))
    }),
    ("focus-projects", &[], 0, |c| {
        Ok(text_out(&focus_projects(&c.stdin_text()?)))
    }),
];

/// The knob's two lines, or exit 1 when the classes file is missing or sets no knob, as `jq -e` failed.
fn idle_pool_cfg_op(c: &Call) -> Result<i32, String> {
    let f = c.word(0, "a classes file")?;
    Ok(
        match c
            .read_file("classes", f)
            .ok()
            .as_deref()
            .and_then(idle_pool_cfg)
        {
            Some((pools, below)) => {
                emit(format!("{pools}\n{below}"));
                0
            }
            None => 1,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn sig_is_the_sha256sum_prefix_and_sigs_hash_each_ended_line() {
        // printf '' | sha256sum; printf 'abc' | sha256sum
        assert_eq!(sig(b""), "e3b0c44298fc");
        assert_eq!(sig(b"abc"), "ba7816bf8f01");
        assert_eq!(
            sigs(b"abc\n\nabc\n"),
            ["ba7816bf8f01", "e3b0c44298fc", "ba7816bf8f01"]
        );
        // NEGATIVE CONTROL: a last piece with no newline is no line, and no input is no sig
        assert_eq!(sigs(b"abc\nabc"), ["ba7816bf8f01"]);
        assert!(sigs(b"").is_empty());
        assert_ne!(sig(b"abc\n"), sig(b"abc"));
    }

    #[test]
    fn game_areas_maps_each_repo_with_games_once() {
        let s = Scratch::new("dispatch-games");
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
        assert_eq!(
            game_areas(&cands).to_json(),
            r#"{"game":["alpha","space2","zeta"]}"#
        );
        // NEGATIVE CONTROL: no candidates, or none with a games directory, is an empty object
        assert_eq!(game_areas("").to_json(), "{}");
        assert_eq!(
            game_areas(&format!("{{\"project\":\"app\",\"repo\":\"{a}\"}}")).to_json(),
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
                "after/ar-1\x1fpending\x1far-1 open\x1fafter:ar-1",
                "hold/x@ar-9\x1fclear\x1f\x1f",
                "ask/Ab\x1fdead\x1fnull\x1fask:Ab",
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
}
