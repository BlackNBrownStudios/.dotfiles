//! `fleet-dispatch suggest` (P242 of the port plan): every open agent row, and each human row a
//! worker takes, in rank order with its verdict and what blocks it. It never judges: its walk
//! (candidates.rs) holds no row on a verdict, and each row takes the one in force from the cache.
//! picks.rs reads the same row tests and rank.
//!
//! Its `fleet-dispatch store` op (candidates.rs OPS):
//! suggest [-- --json | -- --write F]   stdin `gates GS GS idle`; a line a row, JSON lines under --json, or those lines written whole to F (the candidates snapshot)

use super::{board, candidates, rowfacts, sys, verbs};
use crate::triage_files;
use fleet_base::call::{emit, say, Call};
use fleet_base::ere::{has_word, Ere};
use fleet_base::json::{self, field, Value};
use fleet_store::board_keys::{kpi_board, BOARD_KEY_ERE, BOARD_TAGS_ERE, WATCH_KEY_ERE};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

pub(super) fn op(c: &Call) -> Result<i32, String> {
    let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
    let json = match words[..] {
        [] => false,
        ["--json"] => true,
        ["--write", file] => return write(c, Path::new(file)),
        _ => return Err("suggest: takes nothing, --json or --write FILE".into()),
    };
    let (rc, rows) = listing(c)?;
    if rc != 0 {
        return Ok(rc);
    }
    match (json, rows.is_empty()) {
        (true, true) => {}
        (true, false) => emit(json_lines(&rows)),
        (false, true) => emit("suggest: no open agent row"),
        (false, false) => emit(rows.iter().map(text_line).collect::<Vec<_>>().join("\n")),
    }
    Ok(0)
}

/// The snapshot `file` replaced by the --json listing; a listing that failed, or an empty one with
/// notes down, is said and leaves the last snapshot, exit 1.
fn write(c: &Call, file: &Path) -> Result<i32, String> {
    let why = match listing(c) {
        Err(e) => Some(format!("suggest failed ({e})")),
        Ok((0, rows))
            if rows.is_empty()
                && !sys::read(&["notes", "projects", "--stats", "--json"], None).ok() =>
        {
            Some("notes did not answer".to_string())
        }
        Ok((0, rows)) => {
            let mut text = json_lines(&rows);
            if !rows.is_empty() {
                text.push('\n');
            }
            file.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| agent_core::files::replace_private(file, text.as_bytes()))
                .err()
                .map(|e| e.to_string())
        }
        Ok(_) => Some("suggest failed".to_string()),
    };
    let Some(why) = why else { return Ok(0) };
    say(
        sys::TOOL,
        &format!("suggest --write: {why}, the candidates snapshot is left as it was"),
    );
    Ok(1)
}

fn json_lines(rows: &[Value]) -> String {
    let lines: Vec<String> = rows.iter().map(Value::to_json).collect();
    lines.join("\n")
}

/// The listing's exit (not 0 for a walk or a read that could not list) and its rows, ranked.
fn listing(c: &Call) -> Result<(i32, Vec<Value>), String> {
    let text = c.stdin_text()?;
    let (rc, rows) = candidates::listing(candidates::Input::parse(&text))?;
    if rc != 0 || rows.is_empty() {
        return Ok((rc, rows));
    }
    let (facts, verdicts) = match Facts::load(rows.iter()) {
        Ok(read) => read,
        Err(rc) => return Ok((rc, Vec::new())),
    };
    let by = by_row(&verdicts);
    let judged = rows.into_iter().map(|r| {
        let d = by.get(&row_id(&r)).copied();
        facts.judged(r, d)
    });
    Ok((0, rank(judged.collect())))
}

/// ROW_JQ's holds: verdict `d` still covers row `c`'s text and, when it recorded them, its details.
fn covers(d: &Value, c: &Value) -> bool {
    d.at("line") == c.at("line") && (d.at("dsig") == &Value::Null || d.at("dsig") == c.at("dsig"))
}

/// Each verdict by its row.
pub(super) fn by_row(verdicts: &[Value]) -> HashMap<[String; 3], &Value> {
    verdicts.iter().map(|v| (row_id(v), v)).collect()
}

pub(super) fn row_id(v: &Value) -> [String; 3] {
    ["project", "owner", "key"].map(|f| v.at(f).to_json())
}

/// The row-key regexes of lib/board-keys.sh.
pub(super) struct Keys {
    key: Ere,
    tags: Ere,
    watch: Ere,
}

impl Keys {
    pub(super) fn new() -> Keys {
        Keys {
            key: Ere::new(BOARD_KEY_ERE),
            tags: Ere::new(BOARD_TAGS_ERE),
            watch: Ere::new(WATCH_KEY_ERE),
        }
    }

    /// ROW_JQ's row_key: the row's text with its checkbox and its leading #tags cut.
    fn title<'a>(&self, text: &'a str) -> &'a str {
        let text = board::strip_box(text);
        let tags = self.tags.captures(text).and_then(|g| g.first().copied()?);
        tags.and_then(|(_, end)| text.get(end..)).unwrap_or(text)
    }

    /// ROW_JQ's bench_keyed: a row fleet-triage triage filed by key.
    pub(super) fn keyed(&self, text: &str) -> bool {
        self.key.is_match(self.title(text))
    }

    /// ROW_JQ's triage_red: a keyed row of a watch or an alert.
    pub(super) fn red(&self, title: &str) -> bool {
        self.key.is_match(title)
            && (title.starts_with("check(alert): ") || self.watch.is_match(title))
    }
}

/// What a listing or a pick reads once to judge its rows.
pub(super) struct Facts {
    keys: Keys,
    sig: String,
    rules: Vec<String>,
    games: Value,
    /// KPI_BOARD, whose reds and routed rows triage queues.
    board: String,
    /// The titles of its keyed rows, reds apart, that a route queues.
    routed: HashSet<String>,
    /// TRIAGE_SPENT_FILE, when a triage pass wrote it in the last `triage_files::SPENT_STALE_MIN`.
    spent: String,
}

impl Facts {
    /// The facts of a policy with these rules, triage filing on `board`, with no game or route.
    #[cfg(test)]
    pub(super) fn of(rules: &[&str], board: &str) -> Facts {
        Facts {
            keys: Keys::new(),
            sig: String::new(),
            rules: rules.iter().map(|r| r.to_string()).collect(),
            games: Value::Null,
            board: board.to_string(),
            routed: HashSet::new(),
            spent: String::new(),
        }
    }

    /// The facts and the verdicts in force; Err is the exit of a read that failed, said there.
    pub(super) fn load<'a>(
        rows: impl Iterator<Item = &'a Value> + Clone,
    ) -> Result<(Facts, Vec<Value>), i32> {
        let verdicts = candidates::latest()?;
        let keys = Keys::new();
        let board = kpi_board();
        // None of these is a watch red, so of triage_queues (lib/triage-routes.sh) only its agent
        // route can hold. An unreadable table routes none.
        let titles = rows
            .clone()
            .filter(|r| field(r, "project") == board)
            .map(|r| keys.title(field(r, "text")))
            .filter(|t| keys.key.is_match(t) && !keys.red(t));
        let table = triage_files::table_at(None).map_err(|e| {
            say(sys::TOOL, &e);
            1
        })?;
        let routed = titles
            .filter(|t| triage_files::route_of(&table, t) == Some("agent"))
            .map(str::to_string)
            .collect();
        // lib/triage-routes.sh's default, which the bash entry sourced for its walks.
        let spent = agent_core::paths::state_dir("TRIAGE_SPENT_FILE", "agentctl/triage-spent");
        let spent = triage_files::fresh(&spent, triage_files::SPENT_STALE_MIN, SystemTime::now())
            .unwrap_or_default();
        let facts = Facts {
            sig: verbs::sig()?,
            rules: crate::judge::rules(&verbs::judge_files()?.0),
            games: rowfacts::game_areas(rows.clone()),
            board,
            routed,
            spent: String::from_utf8_lossy(&spent).into_owned(),
            keys,
        };
        Ok((facts, verdicts))
    }

    /// The verdict `d` as it stands for row `c`: unjudged when its rule or the row's text moved on.
    pub(super) fn verdict<'a>(&self, c: &Value, d: Option<&'a Value>) -> &'a str {
        let Some(d) = d else { return "unjudged" };
        let said = field(d, "verdict");
        if said == "failed" {
            return "failed";
        }
        let rule = field(d, "rule");
        let usable = candidates::usable(said, rule, &self.rules);
        if !usable || !covers(d, c) {
            return "unjudged";
        }
        // red_unclear: an unclear agent-only skip of a triage red at no higher tier
        let unclear = said == "skip"
            && rule == "unclear"
            && d.at("agent_only") == &Value::Bool(true)
            && self.is_red(c)
            && matches!((d.at("tier").as_f64(), c.at("tier").as_f64()), (Some(d), Some(c)) if d <= c);
        if unclear {
            "dispatch"
        } else {
            said
        }
    }

    /// A watch or alert row triage keyed.
    pub(super) fn is_red(&self, c: &Value) -> bool {
        self.keys.red(self.keys.title(field(c, "text")))
    }

    /// The title of a row of KPI_BOARD that triage_promote alone queues: a red, or a keyed row its
    /// route queues. A fill that took one queued it with no cause tag, so triage could not count
    /// its tries and the row came back at every close (ar-6096, ar-7445).
    fn triage_title<'a>(&self, row: &'a Value) -> Option<&'a str> {
        let title =
            (field(row, "project") == self.board).then(|| self.keys.title(field(row, "text")));
        title.filter(|t| self.keys.red(t) || self.routed.contains(*t))
    }

    pub(super) fn triage_queued(&self, row: &Value) -> bool {
        self.triage_title(row).is_some()
    }

    /// ROW_JQ's row_area: the first game of its project the row's text names before the trailing
    /// comment, else the area the verdict named, lowercased.
    pub(super) fn area(&self, c: &Value, d: &Value) -> String {
        let text = field(c, "text").split("<!--").next().unwrap_or("");
        let text = text.to_ascii_lowercase();
        let games = self.games.at(field(c, "project")).items();
        let named = games
            .iter()
            .filter_map(Value::as_str)
            .find(|g| has_word(&text, g));
        named.map_or_else(|| field(d, "area").to_ascii_lowercase(), str::to_string)
    }

    /// The row with auto, area, stale, verdict, size, reason and blocked.
    fn judged(&self, mut row: Value, d: Option<&Value>) -> Value {
        let null = Value::Null;
        let had = d.unwrap_or(&null);
        let verdict = self.verdict(&row, d);
        let stale = d.is_some()
            && field(had, "verdict") != "failed"
            && had.at("policy").as_str() != Some(&self.sig);
        let size = match field(&row, "row_size") {
            "" => field(had, "size"),
            s => s,
        }
        .to_string();
        let reason = field(had, "reason").to_string();
        row.put("auto", Value::Bool(!field(&row, "worker").is_empty()));
        row.put("area", Value::Str(self.area(&row, had)));
        row.put("stale", Value::Bool(stale));
        row.put("verdict", Value::Str(verdict.to_string()));
        row.put("size", Value::Str(size));
        row.put("reason", Value::Str(reason));
        let blocked = self.blocked(&row).into_iter().map(Value::Str).collect();
        row.put("blocked", Value::Arr(blocked));
        row
    }

    fn blocked(&self, row: &Value) -> Vec<String> {
        let mut out = Vec::new();
        let mut add = |why: &str| {
            if !why.is_empty() {
                out.push(why.to_string());
            }
        };
        add(field(row, "off"));
        add(field(row, "nobody"));
        if row.at("plan").truthy() {
            add("waits on a plan");
        }
        add(field(row, "gate_wait"));
        if let Some(title) = self.triage_title(row) {
            add(&match spent_on(&self.spent, title) {
                None => "fleet-bench triage queues it".to_string(),
                Some("") => "fleet-bench triage spent its cause: no ask holds it yet".to_string(),
                Some(ask) => format!("fleet-bench triage spent its cause: ask {ask} decides it"),
            });
        }
        let (gated, verdict) = (row.at("gated").truthy(), field(row, "verdict"));
        if !gated && matches!(field(row, "size"), "L" | "XL") {
            add("size/l: too big for a pick");
        }
        if (!gated && verdict == "skip") || verdict == "failed" {
            match field(row, "reason") {
                "" => add(&format!("judge: {verdict}")),
                reason => add(&format!("judge: {verdict}, {reason}")),
            }
        }
        out
    }
}

/// The ask of the spent cause (lib/triage-routes.sh TRIAGE_SPENT_FILE: cause, row key, ask id,
/// every key of the cause) one of whose keys opens `title`; empty when no ask holds it.
fn spent_on<'a>(spent: &'a str, title: &str) -> Option<&'a str> {
    spent.lines().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        let rest = f.get(3).into_iter().flat_map(|k| k.split('\x1f'));
        let mut keys = f.get(1).copied().into_iter().chain(rest);
        keys.any(|k| !k.is_empty() && title.starts_with(k))
            .then(|| f.get(2).copied().unwrap_or(""))
    })
}

/// The pass's rank: what the human asked for, sprint, cleanup, then an idle pool within a million
/// of the feed's rank, the feed's rank, worker, kind and stage, then a tier-3 row's own order.
pub(super) fn rank(rows: Vec<Value>) -> Vec<Value> {
    let pools = rows.iter().any(|r| !field(r, "pool_idle").is_empty());
    json::sort_by(rows, |r| {
        let or = |key: &str, unset: f64| match r.at(key) {
            v if v.truthy() => v.clone(),
            _ => Value::Num(unset),
        };
        let mut by = vec![
            or("req", 1.0),
            or("sprint", 1.0),
            or("uncommitted", 0.0),
            or("cleanup", 1.0),
        ];
        if pools {
            let frank = or("frank", 1e15).as_f64().unwrap_or(1e15);
            let idle = !field(r, "pool_idle").is_empty();
            by.push(Value::Num((frank / 1e6).floor()));
            by.push(Value::Num(if idle { 0.0 } else { 1.0 }));
        }
        let stage = match field(r, "stage") {
            "prod" => 0.0,
            "beta" => 1.0,
            _ => 2.0,
        };
        by.extend([or("frank", 1e15), or("wrank", 0.0), or("krank", 1.0)]);
        by.push(Value::Num(stage));
        by.push(match r.at("t3rank") {
            Value::Null => Value::Arr(Vec::new()),
            order => order.clone(),
        });
        Value::Arr(by)
    })
}

fn text_line(r: &Value) -> String {
    let auto = if r.at("auto").truthy() {
        "auto"
    } else {
        "man "
    };
    let blocked: Vec<&str> = r
        .at("blocked")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let blocked = match blocked.is_empty() {
        true => String::new(),
        false => format!("  blocked: {}", blocked.join("; ")),
    };
    format!(
        "{auto}  {:<8.8}  {} {}  [{}]{blocked}",
        field(r, "verdict"),
        field(r, "project"),
        field(r, "key"),
        field(r, "why"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Value> {
        json::values(text)
    }

    #[test]
    fn a_title_loses_its_checkbox_and_tags_and_only_a_keyed_watch_or_alert_row_is_a_red() {
        let k = Keys::new();
        let t = k.title("- [ ] #from/fleet-bench #high check(alert): game Disk firing");
        assert_eq!(t, "check(alert): game Disk firing");
        assert!(k.red(t));
        assert!(k.red("check(watch): w tripped since 2026-01-01"));
        // a hand-filed check(watch) row and a keyed row that is no watch or alert are none
        assert!(!k.red("check(watch): no watch names this"));
        assert!(!k.red("fix(hold): deploy went red"));
        assert_eq!(k.title("- [ ] plain #high"), "plain #high");
    }

    #[test]
    fn a_spent_cause_holds_every_key_of_it() {
        let spent = "c1\tfix(a): one\tAsk1\tfix(a): one\x1ffix(a): two\nc2\tfix(b): three\t\n";
        assert_eq!(spent_on(spent, "fix(a): two, expected: -"), Some("Ask1"));
        assert_eq!(spent_on(spent, "fix(b): three"), Some(""));
        assert_eq!(spent_on(spent, "fix(c): four"), None);
    }

    #[test]
    fn rows_rank_by_request_then_feed_rank_with_an_idle_pool_first_within_a_million() {
        let ranked = rank(rows(
            r#"{"key":"late","req":1,"frank":2000001,"pool_idle":"p"}
               {"key":"busy","req":1,"frank":1000001}
               {"key":"idle","req":1,"frank":1000002,"pool_idle":"p"}
               {"key":"asked","req":0}"#,
        ));
        let keys: Vec<&str> = ranked.iter().map(|r| field(r, "key")).collect();
        assert_eq!(keys, ["asked", "idle", "busy", "late"]);
    }

    #[test]
    fn a_requested_row_goes_first_then_cleanup_then_the_feed_rank() {
        let ranked = rank(rows(
            r#"{"key":"urgent","cleanup":1,"frank":3000001}
               {"key":"lookalike","cleanup":1,"frank":3010001}
               {"key":"due","cleanup":1,"frank":1010001}
               {"key":"cleanup","cleanup":0,"frank":3020001}
               {"key":"asked","req":0,"cleanup":1,"frank":3020000}"#,
        ));
        let keys: Vec<&str> = ranked.iter().map(|r| field(r, "key")).collect();
        assert_eq!(keys, ["asked", "cleanup", "due", "urgent", "lookalike"]);
    }

    #[test]
    fn at_one_feed_rank_the_worker_orders_then_the_stage() {
        let ranked = rank(rows(
            r#"{"key":"alpha-urgent","wrank":1,"frank":21000000,"stage":"alpha"}
               {"key":"beta-high","wrank":1,"frank":21000000,"stage":"beta"}
               {"key":"prod-high","wrank":1,"frank":21000000,"stage":"prod"}
               {"key":"asked","wrank":0,"frank":21000000,"stage":"alpha"}"#,
        ));
        let keys: Vec<&str> = ranked.iter().map(|r| field(r, "key")).collect();
        assert_eq!(keys, ["asked", "prod-high", "beta-high", "alpha-urgent"]);
    }

    #[test]
    fn a_row_the_feed_does_not_rank_goes_last_whatever_its_tags() {
        let ranked = rank(rows(
            r##"{"key":"unranked","text":"- [ ] a #urgent #due1101"}
               {"key":"urgent","frank":7,"text":"- [ ] b #urgent"}
               {"key":"low","frank":5,"text":"- [ ] c #low"}"##,
        ));
        let keys: Vec<&str> = ranked.iter().map(|r| field(r, "key")).collect();
        assert_eq!(keys, ["low", "urgent", "unranked"]);
    }

    /// The one value of `text`.
    fn one(text: &str) -> Value {
        rows(text).remove(0)
    }

    /// `v` with each of `fields` put over it.
    fn with(mut v: Value, fields: &str) -> Value {
        if let Value::Obj(o) = one(fields) {
            for (k, x) in o {
                v.put(&k, x);
            }
        }
        v
    }

    #[test]
    fn a_verdict_stands_while_its_rule_the_rows_line_and_its_details_do() {
        let f = Facts {
            sig: "S".into(),
            ..Facts::of(&["fits", "human"], "kpi")
        };
        let row = one(r#"{"project":"game","line":"L","dsig":"D","text":"- [ ] a row"}"#);
        let skip = one(
            r#"{"verdict":"skip","rule":"human","line":"L","dsig":"D","policy":"S","reason":"a secret"}"#,
        );
        // the verdict shown and whether an older policy made it
        let read = |r: &Value, d: Option<&Value>| {
            let j = f.judged(r.clone(), d);
            (
                field(&j, "verdict").to_string(),
                j.at("stale") == &Value::Bool(true),
            )
        };
        let is = |v: &str, stale: bool| (v.to_string(), stale);
        assert_eq!(read(&row, None), is("unjudged", false));
        assert_eq!(read(&row, Some(&skip)), is("skip", false));
        let older = with(skip.clone(), r#"{"policy":"R"}"#);
        assert_eq!(read(&row, Some(&older)), is("skip", true));
        let dropped = with(older, r#"{"rule":"gone"}"#);
        assert_eq!(read(&row, Some(&dropped)), is("unjudged", true));
        for moved in [r#"{"line":"M"}"#, r#"{"dsig":"E"}"#] {
            let r = with(row.clone(), moved);
            assert_eq!(read(&r, Some(&skip)), is("unjudged", false), "{moved}");
        }
        // a verdict from before details were recorded holds whatever they are
        let bare = with(skip, r#"{"dsig":null}"#);
        assert_eq!(read(&row, Some(&bare)), is("skip", false));
        // a row its failures hold stays held, and no policy makes that stale
        let failed = one(r#"{"verdict":"failed","line":"M","policy":"R"}"#);
        assert_eq!(read(&row, Some(&failed)), is("failed", false));
    }

    #[test]
    fn an_unclear_agent_only_skip_of_a_red_dispatches_at_no_higher_a_tier() {
        let f = Facts::of(&["unclear"], "kpi");
        let red =
            one(r#"{"line":"L","tier":2,"text":"- [ ] check(watch): w tripped since 2026-01-01"}"#);
        let skip =
            one(r#"{"verdict":"skip","rule":"unclear","line":"L","tier":2,"agent_only":true}"#);
        assert_eq!(f.verdict(&red, Some(&skip)), "dispatch");
        for no in [r#"{"agent_only":false}"#, r#"{"tier":3}"#] {
            let d = with(skip.clone(), no);
            assert_eq!(f.verdict(&red, Some(&d)), "skip", "{no}");
        }
        let plain = with(red, r#"{"text":"- [ ] fix(hold): a plain row"}"#);
        assert_eq!(f.verdict(&plain, Some(&skip)), "skip");
    }

    #[test]
    fn a_listed_row_says_each_thing_that_blocks_it() {
        let mut f = Facts::of(&[], "kpi");
        let blocked = |f: &Facts, row: &str| f.blocked(&one(row)).join("; ");
        for (row, why) in [
            (r#"{"verdict":"dispatch","size":"M"}"#, ""),
            (
                r#"{"off":"kind epic is off","nobody":"no worker","plan":true,"gate_wait":"on:x"}"#,
                "kind epic is off; no worker; waits on a plan; on:x",
            ),
            (r#"{"size":"L"}"#, "size/l: too big for a pick"),
            (
                r#"{"verdict":"skip","reason":"a secret"}"#,
                "judge: skip, a secret",
            ),
            (r#"{"verdict":"failed"}"#, "judge: failed"),
            // a gate that cleared is the answer on the row: no size and no skip holds it
            (
                r#"{"gated":true,"size":"XL","verdict":"skip","reason":"a"}"#,
                "",
            ),
            (
                r#"{"gated":true,"verdict":"failed","reason":"twice"}"#,
                "judge: failed, twice",
            ),
        ] {
            assert_eq!(blocked(&f, row), why, "{row}");
        }
        // a red of triage's board is triage's to queue, or its ask's once its cause is spent
        let red = r#"{"project":"kpi","text":"- [ ] check(alert): game Disk firing"}"#;
        assert_eq!(blocked(&f, red), "fleet-bench triage queues it");
        f.spent = "c\tcheck(alert): game Disk\tAsk1\t\n".into();
        assert_eq!(
            blocked(&f, red),
            "fleet-bench triage spent its cause: ask Ask1 decides it"
        );
        f.spent = "c\tcheck(alert): game Disk\t\t\n".into();
        assert_eq!(
            blocked(&f, red),
            "fleet-bench triage spent its cause: no ask holds it yet"
        );
        // so is a row its route queues; on another board neither is
        f.routed.insert("fix(hold): deploy went red".into());
        let routed = r#"{"project":"kpi","text":"- [ ] fix(hold): deploy went red"}"#;
        assert_eq!(blocked(&f, routed), "fleet-bench triage queues it");
        for row in [red, routed] {
            assert_eq!(blocked(&f, &row.replace("kpi", "game")), "", "{row}");
        }
    }

    #[test]
    fn a_rows_area_is_the_game_its_text_names_else_the_verdicts() {
        let f = Facts {
            games: one(r#"{"game":["dodginballs","shapecity"]}"#),
            ..Facts::of(&[], "kpi")
        };
        let d = one(r#"{"area":"Gameplay"}"#);
        let area = |project: &str, text: &str| {
            let c = Value::obj(vec![
                ("project", Value::Str(project.into())),
                ("text", Value::Str(text.into())),
            ]);
            f.area(&c, &d)
        };
        let bots = "- [ ] fix(gameplay): DodginBalls bots miss";
        assert_eq!(area("game", bots), "dodginballs");
        // a part of a word, the trailing comment and another project's game name none
        assert_eq!(area("game", "- [ ] fix: shapecityish"), "gameplay");
        assert_eq!(area("game", "- [ ] fix: x <!-- shapecity -->"), "gameplay");
        assert_eq!(area("app", bots), "gameplay");
    }

    #[test]
    fn a_text_line_says_auto_the_verdict_the_why_and_what_blocks() {
        let row = one(
            r##"{"auto":true,"verdict":"dispatch","project":"game","key":"gm-1","why":"board, #high","blocked":[]}"##,
        );
        assert_eq!(text_line(&row), "auto  dispatch  game gm-1  [board, #high]");
        let held = with(
            row,
            r#"{"auto":false,"verdict":"skip","blocked":["a","b"]}"#,
        );
        assert_eq!(
            text_line(&held),
            "man   skip      game gm-1  [board, #high]  blocked: a; b"
        );
    }
}
