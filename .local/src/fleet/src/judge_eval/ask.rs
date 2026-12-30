//! The answer judge's own views, over the report's `ask-judge` agent: `log` (its verdicts),
//! `cells` (each type and impact level) and `promote` (each shadow cell against its level's bar,
//! `--ask` posting one approval ask per candidate).

use super::cli::{ask_report, print};
use super::score::tern;
use super::text::{cut, lpad, p, pad};
use super::{Confs, TOOL};
use crate::queue::asktool::Post;
use crate::said::say;
use fleet_base::clock;
use fleet_base::json::{sort_by, Value};
use std::collections::HashMap;

/// The rows `log` prints when no `--limit` is given.
const LOG_LIMIT: usize = 50; // limit(size): a screenful of verdicts, as the bash printed; no work waits on it
/// Every verdict `log` reads, so its filters run over the whole list, not the dashboards' slice.
const ALL: usize = 1_000_000; // mechanism: no cap
/// How long an answered promotion ask keeps its cell from being asked again: four Monday briefings,
/// so a hold stands for a month and the cell comes back with a month more answers behind it.
const PROMOTE_QUIET_DAYS: i64 = 28; // mechanism: the briefing's cadence, four weeks
/// The task a promotion ask carries, before its `<type>@<level>`.
const TASK: &str = "promote ask-judge cell ";
/// The impact level no bar is set for: only the human promotes it.
const NO_BAR: &str = "fleet";

/// JUDGE_LEVELS, narrowest first.
fn levels() -> Vec<String> {
    agent_core::shlib::judge_words("LEVELS")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// `--days N`'s count: a whole number from 1, else None.
fn count(w: Option<&String>) -> Option<u64> {
    w.filter(|w| !w.starts_with('0') && w.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|w| w.parse().ok())
        .filter(|&n| n > 0)
}

/// Says `m`, exit 2.
fn refuse(m: &str) -> i32 {
    say(TOOL, m);
    2
}

/// `log [answered|would-answer|passed|wrong] [--level L] [--human-only] [--days N] [--limit N] [--json]`.
pub fn log(args: &[String]) -> i32 {
    let lv = levels();
    let (mut said, mut level, mut ho, mut days, mut limit, mut json) =
        (String::new(), String::new(), false, None, LOG_LIMIT, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "answered" | "would-answer" | "passed" | "wrong" => said = a.clone(),
            "--level" => match it.next().filter(|l| lv.contains(l)) {
                Some(l) => level = l.clone(),
                None => return refuse(&format!("--level takes one of: {}", lv.join(" "))),
            },
            "--human-only" => ho = true,
            "--days" => match count(it.next()) {
                Some(d) => days = Some(d),
                None => return refuse("--days takes a day count"),
            },
            "--limit" => match count(it.next()) {
                Some(n) => limit = usize::try_from(n).unwrap_or(usize::MAX),
                None => return refuse("--limit takes a count"),
            },
            "--json" => json = true,
            _ => return refuse("usage: judge-eval log [answered|would-answer|passed|wrong] [--level L] [--human-only] [--days N] [--limit N] [--json]"),
        }
    }
    let r = match ask_report(true, days, ALL) {
        Ok(r) => r,
        Err(rc) => return rc,
    };
    // `would-answer` is said as `would answer`.
    let said = said.replacen('-', " ", 1);
    let rows: Vec<Value> = r
        .at("agents")
        .items()
        .first()
        .map_or(&[][..], |a| a.at("verdicts").items())
        .iter()
        .filter(|v| match said.as_str() {
            "" => true,
            "wrong" => v.at("score").as_str() == Some("wrong"),
            s => v.at("said").as_str() == Some(s),
        })
        .filter(|v| level.is_empty() || v.at("level").as_str() == Some(level.as_str()))
        .filter(|v| !ho || v.at("human_only").truthy())
        .take(limit)
        .cloned()
        .collect();
    if json {
        return print(&Value::Arr(rows).to_json());
    }
    if rows.is_empty() {
        return print("no verdicts");
    }
    print(&rows.iter().map(log_row).collect::<Vec<_>>().join("\n"))
}

/// One verdict as `log` prints it: four lines.
fn log_row(v: &Value) -> String {
    let t = |k: &str| v.at(k).text();
    let or = |k: &str, none: &str| tern(t(k).is_empty(), none.to_string(), t(k));
    let at = v.at("at");
    let when = match at.as_f64() {
        Some(e) if at.truthy() => clock::local_md_hm(e.floor() as i64),
        _ => tern(at.truthy(), at.text(), "-".into()),
    };
    let kind = tern(t("type").is_empty(), t("rule"), t("type"));
    let rule = tern(
        t("rule").is_empty(),
        String::new(),
        format!("{}: ", t("rule")),
    );
    let quote = tern(
        t("evidence").is_empty(),
        String::new(),
        format!("  \"{}\"", t("evidence")),
    );
    let raised = tern(v.at("level_raised").truthy(), " (raised)", "");
    let human = tern(v.at("human_only").truthy(), "  human-only", "");
    [
        format!(
            "{when}  {}  {kind}  {}  you: {}  {}",
            t("project"),
            t("said"),
            cut(v.at("you"), 40),
            t("score")
        ),
        format!("    {}", cut(v.at("question"), 100)),
        format!("    {rule}{}{quote}", t("reason")),
        format!(
            "    level {}{raised}{human}  call {}",
            or("level", "-"),
            or("call", "-")
        ),
    ]
    .join("\n")
}

/// The answer judge's cells, as `cells --json` prints them; Err the exit of a refusal, said.
fn ask_cells(any: bool, days: Option<u64>) -> Result<Vec<Value>, i32> {
    let r = ask_report(any, days, 0)?;
    Ok(r.at("agents")
        .items()
        .iter()
        .filter(|a| a.at("score").as_str() == Some("ask-answers"))
        .flat_map(|a| a.at("cells").items().iter().cloned())
        .collect())
}

/// `cells [--any-prompt] [--days N] [--json]`.
pub fn cells(args: &[String]) -> i32 {
    let (mut any, mut days, mut json) = (false, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--any-prompt" => any = true,
            "--days" => match count(it.next()) {
                Some(d) => days = Some(d),
                None => return refuse("--days takes a day count"),
            },
            "--json" => json = true,
            _ => return refuse("usage: judge-eval cells [--any-prompt] [--days N] [--json]"),
        }
    }
    let cells = match ask_cells(any, days) {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    if json {
        return print(&Value::Arr(cells).to_json());
    }
    if cells.is_empty() {
        return print("no verdicts in scope");
    }
    print(&table(&cells))
}

/// `cells`' table, a header line and a row per cell.
fn table(cells: &[Value]) -> String {
    let head = [
        pad("type", 24),
        pad("level", 9),
        lpad("verd", 5),
        lpad("scored", 7),
        lpad("precision [95%]", 18),
        lpad("pend", 5),
        lpad("live", 5),
        lpad("audited", 8),
        lpad("raised", 7),
    ]
    .concat();
    let rows = cells.iter().map(|c| {
        let t = |k: &str| c.at(k).text();
        let prec = c.at("precision");
        let lo_hi = format!(" [{}-{}]", t("precision_lo"), t("precision_hi"));
        [
            pad(
                &tern(t("type").is_empty(), "(no type)".into(), t("type")),
                24,
            ),
            pad(&tern(t("level").is_empty(), "-".into(), t("level")), 9),
            lpad(&t("verdicts"), 5),
            lpad(&t("scored"), 7),
            lpad(
                &format!("{}{}", p(prec), tern(prec.is_null(), String::new(), lo_hi)),
                18,
            ),
            lpad(&t("pending"), 5),
            lpad(tern(c.at("live").truthy(), "yes", "no"), 5),
            lpad(&t("audited"), 8),
            lpad(&p(c.at("level_raised_pct")), 7),
        ]
        .concat()
    });
    std::iter::once(head)
        .chain(rows)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Each level's bar but fleet's: the PROMOTE_BAR_<LEVEL> line of ask-judge.conf, a whole percent.
/// Err names the line that is missing or not one.
fn bars(confs: &Confs, levels: &[String]) -> Result<HashMap<String, f64>, String> {
    let mut out = HashMap::new();
    for l in levels.iter().filter(|l| *l != NO_BAR) {
        let key = format!("PROMOTE_BAR_{}", l.to_uppercase());
        let v = agent_core::conf::runner_value_in(confs.dir(), "ask-judge", &key)?;
        let whole = v == "0" || (!v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()));
        match v.parse::<u8>() {
            Ok(n) if whole && n <= 100 => out.insert(l.clone(), f64::from(n)),
            _ => {
                return Err(format!(
                    "{key} in ask-judge.conf is '{v}', not a whole percent"
                ))
            }
        };
    }
    Ok(out)
}

/// The demoted cells, `<type>@<level>`: in the demote list and still opened by a row, so deleting
/// the line is all approval takes. With the demote list's path.
fn demoted() -> Result<(Vec<String>, String), String> {
    let env = crate::ask::sys::Env::load(crate::ask::sys::CONF)?;
    let listed = crate::ask::delay::demoted(&env);
    let opened = crate::ask::delay::live_with(&env, &[], &mut |_| {}).delay;
    let cells = listed
        .into_iter()
        .filter(|d| {
            opened
                .iter()
                .any(|c| *d == format!("{}@{}", c.rule, c.level))
        })
        .collect();
    Ok((cells, env.ctx.s("AGENT_ASK_DEMOTED").to_string()))
}

/// What `promote` keeps of a cell, before its bar, status and why.
const CELL_FIELDS: [&str; 7] = [
    "type",
    "level",
    "tp",
    "fp",
    "precision",
    "precision_lo",
    "precision_hi",
];

/// A cell's scored answers, right plus wrong.
fn scored(c: &Value) -> f64 {
    c.at("tp").as_f64().unwrap_or(0.0) + c.at("fp").as_f64().unwrap_or(0.0)
}

/// Every rated shadow cell of the answer judge with its bar, its status (candidate, below, held)
/// and why, `cells` the judge's cells. A cell under its bar: no bar for its level, no scored answer
/// yet, or a low bound under it.
fn statuses(
    cells: &[Value],
    bars: &HashMap<String, f64>,
    levels: &[String],
    hard: &[String],
    demoted: &[String],
) -> Vec<Value> {
    let rated: Vec<&Value> = cells
        .iter()
        .filter(|c| !c.at("type").text().is_empty() && !c.at("level").text().is_empty())
        .collect();
    let bar = |c: &Value| bars.get(&c.at("level").text()).copied();
    let lo = |c: &Value| c.at("precision_lo").as_f64().unwrap_or(0.0);
    let under = |c: &Value| bar(c).is_none_or(|b| scored(c) == 0.0 || lo(c) < b);
    let by = |ty: &str, level: &str| {
        rated
            .iter()
            .rev() // jq's `add` of one-key objects: the last cell of a key wins
            .find(|c| c.at("type").as_str() == Some(ty) && c.at("level").as_str() == Some(level))
    };
    let mut out = Vec::new();
    for c in rated.iter().filter(|c| !c.at("live").truthy()) {
        let (ty, level) = (c.at("type").text(), c.at("level").text());
        let i = levels
            .iter()
            .position(|l| *l == level)
            .unwrap_or(levels.len());
        let narrow: Vec<&&Value> = levels[..i]
            .iter()
            .filter_map(|l| by(&ty, l))
            .filter(|n| !n.at("live").truthy() && scored(n) > 0.0 && under(n))
            .collect();
        let mut o = c.fields(&CELL_FIELDS);
        let b = bar(c);
        o.put("bar", b.map_or(Value::Null, Value::Num));
        o.put(
            "demoted",
            Value::Bool(demoted.contains(&format!("{ty}@{level}"))),
        );
        let (status, why) = if hard.contains(&ty) {
            (
                "held",
                "a hard stop: the human answers it by rule".to_string(),
            )
        } else {
            judged(c, b, under(c), &narrow, &bar)
        };
        o.put("status", Value::Str(status.into()));
        o.put("why", Value::Str(why));
        out.push(o);
    }
    out
}

/// A cell's status and why when it is no hard stop: `b` its bar, `under` whether it sits under it,
/// `narrow` the narrower shadow cells of its type that are under theirs.
fn judged(
    c: &Value,
    b: Option<f64>,
    under: bool,
    narrow: &[&&Value],
    bar: &dyn Fn(&Value) -> Option<f64>,
) -> (&'static str, String) {
    let plo = c.at("precision_lo").text();
    let level = c.at("level").text();
    if let Some(b) = b.filter(|_| !under) {
        if narrow.is_empty() {
            let n = fleet_base::json::num(scored(c));
            (
                "candidate",
                format!(
                    "low bound {plo}% past the {}% bar over {n} scored",
                    fleet_base::json::num(b)
                ),
            )
        } else {
            let open: Vec<String> = narrow
                .iter()
                .map(|n| match bar(n) {
                    None => format!("{} (no bar)", n.at("level").text()),
                    Some(_) => format!(
                        "{} (low bound {}%)",
                        n.at("level").text(),
                        n.at("precision_lo").text()
                    ),
                })
                .collect();
            (
                "held",
                format!("the row would also open {}, under its bar", open.join(", ")),
            )
        }
    } else if b.is_none() {
        (
            "held",
            format!("no bar for {level}: only the human promotes it"),
        )
    } else if scored(c) == 0.0 {
        ("below", "no scored answers yet".to_string())
    } else {
        let b = fleet_base::json::num(b.unwrap_or(0.0));
        ("below", format!("low bound {plo}% under the {b}% bar"))
    }
}

/// The cells already asked, `<type>@<level>`: a promotion ask pending, or answered or closed inside
/// the quiet window.
fn asked() -> Vec<String> {
    let since = clock::now() - PROMOTE_QUIET_DAYS * 86400;
    let at = |a: &Value, k: &str| a.at(k).as_str().and_then(clock::epoch);
    crate::judge::ask_docs(&agent_core::asks::root())
        .iter()
        .filter_map(|a| {
            let cell = a.at("task").as_str()?.strip_prefix(TASK)?;
            let last = at(a, "answered_at").max(at(a, "closed_at")).unwrap_or(0);
            (a.at("status").as_str() == Some("pending") || last >= since).then(|| cell.to_string())
        })
        .collect()
}

/// One approval ask for candidate `c`, posted as a runner's ask through agent-ask's program (no
/// session owns it, so the one-open-question rule never folds it into another): its id, or why not.
fn promote_ask(c: &Value, demote_list: &str) -> Result<String, String> {
    let t = |k: &str| c.at(k).text();
    let (ty, level, tp, lo, bar) = (t("type"), t("level"), t("tp"), t("precision_lo"), t("bar"));
    let n = fleet_base::json::num(scored(c));
    let demoted = c.at("demoted").truthy();
    let approve = if demoted {
        format!("a session deletes the {ty}@{level} line in the demote list, so the judge answers that cell on its own again")
    } else {
        format!("a session sets the {ty} row in DELAY_RULES to {ty}@{level} by PR, or adds a row at {level} above the type's existing one (a new row waits 0 minutes, an existing one keeps its wait)")
    };
    let listed = tern(
        demoted,
        format!(" The cell was demoted after overrides: its line is in {demote_list}."),
        String::new(),
    );
    let context = format!(
        "DELAY_RULES is the table in ask-judge.conf (the private dotfiles) of the ask types the answer judge answers on its own, each up to an impact level (self: the asking session's own work; repo: one repo others rely on; a row at repo also answers self); {ty} is one of the policy's ask types. In shadow the judge only records what it would answer, and that cell's would-be answers matched yours on {tp} of {n} scored asks, a Wilson 95% lower bound of {lo}%, past the {bar}% bar for {level} (the PROMOTE_BAR_{} line of ask-judge.conf, moved by a PR).{listed} Once live, your overrides of its answers are its score, and enough of them demote it again. Every answer it would have given: judge-eval log.",
        level.to_uppercase()
    );
    let options = format!("approve={approve}|hold=the cell stays shadow, asked again in {PROMOTE_QUIET_DAYS} days if it still meets the bar");
    let why = format!("its would-be answers have a {lo}% Wilson low bound over {n} scored, past the {bar}% bar for {level}");
    let task = format!("{TASK}{ty}@{level}");
    let question = format!("Let the answer judge answer {ty} asks at {level} level on its own?");
    (crate::ask::forqueue::TOOL.post)(&Post {
        root: &agent_core::asks::root(),
        map: &crate::dispatch::sys::map_path(),
        project: "agent-runtime",
        profile: "",
        kind: "approval",
        options: &options,
        recommend: "approve",
        why: &why,
        context: &context,
        resume: "",
        task: &task,
        blocker: "",
        agent: TOOL,
        question: &question,
    })
}

/// `promote [--any-prompt] [--ask] [--json]`.
pub fn promote(args: &[String]) -> i32 {
    let (mut any, mut ask, mut json) = (false, false, false);
    for a in args {
        match a.as_str() {
            "--any-prompt" => any = true,
            "--ask" => ask = true,
            "--json" => json = true,
            _ => return refuse("usage: judge-eval promote [--any-prompt] [--ask] [--json]"),
        }
    }
    // An ask quotes the bar's own precision, and --any-prompt mixes in answers the bar never saw.
    if ask && any {
        return refuse("--ask reads only the current prompt's answers, not --any-prompt");
    }
    let lv = levels();
    let read = || -> Result<(Vec<Value>, String), String> {
        let bars = bars(&Confs::from_env(), &lv)?;
        let (demoted, list) = demoted()?;
        let cells = ask_cells(any, None).map_err(|_| String::new())?;
        let hard: Vec<String> = agent_core::shlib::judge_words("HARD_STOPS")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        Ok((statuses(&cells, &bars, &lv, &hard, &demoted), list))
    };
    let (out, list) = match read() {
        Ok(x) => x,
        Err(e) => {
            if !e.is_empty() {
                say(TOOL, &e);
            }
            say(TOOL, "could not read the sources or a bar");
            return 1;
        }
    };
    if ask {
        return post_asks(&out, &list);
    }
    if json {
        return print(&Value::Arr(out).to_json());
    }
    if out.is_empty() {
        return print("no shadow cells in scope");
    }
    print(&promote_text(out))
}

/// `promote --ask`: one ask per candidate not already asked; exit 1 when one did not post.
fn post_asks(out: &[Value], demote_list: &str) -> i32 {
    let asked = asked();
    let (mut posted, mut failed) = (0, 0);
    for c in out
        .iter()
        .filter(|c| c.at("status").as_str() == Some("candidate"))
    {
        let task = format!("{}@{}", c.at("type").text(), c.at("level").text());
        if asked.contains(&task) {
            say(TOOL, &format!("{task}: already asked"));
            continue;
        }
        match promote_ask(c, demote_list) {
            Ok(id) if !id.is_empty() => {
                say(TOOL, &format!("{task}: asked {id}"));
                posted += 1;
            }
            r => {
                if let Err(e) = r {
                    say(TOOL, &e);
                }
                say(TOOL, &format!("{task}: the ask did not post"));
                failed += 1;
            }
        }
    }
    let fails = tern(failed == 0, String::new(), format!(", {failed} failed"));
    say(TOOL, &format!("posted {posted} promotion ask(s){fails}"));
    i32::from(failed > 0)
}

/// The promote table: candidates first, then below, then held.
fn promote_text(out: Vec<Value>) -> String {
    let head = [
        pad("type", 24),
        pad("level", 9),
        lpad("right", 7),
        lpad("precision [95%]", 18),
        lpad("bar", 5),
        "  status".to_string(),
    ]
    .concat();
    let rank = |c: &Value| match c.at("status").as_str() {
        Some("candidate") => 0.0,
        Some("below") => 1.0,
        _ => 2.0,
    };
    let rows = sort_by(out, |c| Value::Num(rank(c))).into_iter().map(|c| {
        let t = |k: &str| c.at(k).text();
        let prec = tern(
            c.at("precision").is_null(),
            "-".to_string(),
            format!(
                "{}% [{}-{}]",
                t("precision"),
                t("precision_lo"),
                t("precision_hi")
            ),
        );
        let bar = tern(
            c.at("bar").is_null(),
            "-".to_string(),
            format!("{}%", t("bar")),
        );
        let demoted = tern(c.at("demoted").truthy(), " (demoted)", "");
        [
            pad(&t("type"), 24),
            pad(&t("level"), 9),
            lpad(
                &format!("{}/{}", t("tp"), fleet_base::json::num(scored(&c))),
                7,
            ),
            lpad(&prec, 18),
            lpad(&bar, 5),
            format!("  {}{demoted}: {}", t("status"), t("why")),
        ]
        .concat()
    });
    std::iter::once(head)
        .chain(rows)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn cell(ty: &str, level: &str, tp: u32, fp: u32, lo: f64, live: bool) -> Value {
        parse(&format!(
            r#"{{"type":"{ty}","level":"{level}","tp":{tp},"fp":{fp},"precision":90,"precision_lo":{lo},"precision_hi":99,"live":{live}}}"#
        ))
        .unwrap()
    }

    fn status(out: &[Value], ty: &str, level: &str) -> (String, String) {
        let c = out
            .iter()
            .find(|c| c.at("type").as_str() == Some(ty) && c.at("level").as_str() == Some(level))
            .unwrap();
        (c.at("status").text(), c.at("why").text())
    }

    #[test]
    fn days_is_a_whole_number_from_one_written_in_digits_only() {
        let c = |w: &str| count(Some(&w.to_string()));
        assert_eq!(c("5"), Some(5));
        for bad in ["+5", "05", "0", "-1", "5d", ""] {
            assert_eq!(c(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_cell_past_its_bar_is_held_while_a_narrower_shadow_cell_is_under_its_own() {
        let bars = HashMap::from([("self".to_string(), 70.0), ("repo".to_string(), 85.0)]);
        let lv: Vec<String> = ["self", "repo", "fleet"].map(String::from).to_vec();
        let cells = [
            cell("nar", "self", 3, 2, 23.7, false),
            cell("nar", "repo", 25, 0, 86.7, false),
            cell("wide", "repo", 25, 0, 86.7, false),
            cell("wide", "fleet", 25, 0, 86.7, false),
            cell("gate", "self", 25, 0, 86.7, false),
            cell("new", "self", 0, 0, 0.0, false),
            cell("on", "self", 25, 0, 86.7, true),
        ];
        let hard = vec!["gate".to_string()];
        let out = statuses(&cells, &bars, &lv, &hard, &["wide@repo".to_string()]);
        assert_eq!(out.len(), 6, "a live cell is no shadow cell");
        assert_eq!(
            status(&out, "nar", "repo"),
            (
                "held".into(),
                "the row would also open self (low bound 23.7%), under its bar".into()
            )
        );
        assert_eq!(
            status(&out, "nar", "self"),
            ("below".into(), "low bound 23.7% under the 70% bar".into())
        );
        assert_eq!(
            status(&out, "wide", "repo"),
            (
                "candidate".into(),
                "low bound 86.7% past the 85% bar over 25 scored".into()
            )
        );
        assert_eq!(
            status(&out, "wide", "fleet"),
            (
                "held".into(),
                "no bar for fleet: only the human promotes it".into()
            )
        );
        assert_eq!(
            status(&out, "gate", "self").1,
            "a hard stop: the human answers it by rule"
        );
        assert_eq!(
            status(&out, "new", "self"),
            ("below".into(), "no scored answers yet".into())
        );
        let wide = out
            .iter()
            .find(|c| c.at("type").as_str() == Some("wide"))
            .unwrap();
        assert!(wide.at("demoted").truthy());
        let text = promote_text(out);
        assert!(
            text.lines().nth(1).unwrap().starts_with("wide"),
            "a candidate leads: {text}"
        );
    }
}
