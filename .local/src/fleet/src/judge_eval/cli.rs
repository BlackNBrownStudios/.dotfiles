//! judge-eval's native verbs and its `store` op, what the bash entry's `log`, `cells` and `promote`
//! call (its `je_store`) until they move:
//! - `eval <any-prompt 0|1> <days, 0 for all> <verdicts N> LANE...`: the report of the lanes as one
//!   compact JSON object, what `--json` prints.
//!
//! The verbs: the scoring itself (a bare call, lanes, `--all`, `--any-prompt`, `--days N`, `--json`),
//! `kpi [--json]`, `prompts [lane|--all]` (prompts.rs) and `calls <lane>...`, what a run off a lease
//! holder or a peer reads of this machine's calls over ssh. `log`, `cells`, `promote` and `--help`
//! are still the bash entry's.

use super::collect::{collect, registry};
use super::score::{Build, Params};
use super::{calls_json, kpi, text, Confs, TOOL};
use crate::call::{answer, front, say, Call};
use crate::front::ENTRY;

/// The bash entry's verbs, exec'd as they were.
const BASH_VERBS: [&str; 5] = ["log", "cells", "promote", "-h", "--help"];
/// The wrong answers a lane lists.
const MISSES: usize = 10; // mechanism: a display length, the list the report prints
/// Verdicts one read carries to the dashboards: about a week of asks, so a filter still has rows.
const VERDICTS: usize = 200; // mechanism: a payload size, the rows the dashboards show
/// How long a runner's write stands before it counts as right: a filed row untouched, a skipped row
/// not started by hand.
const SETTLE_H: f64 = 48.0; // mechanism: the truth's definition, judges.md's 48h pass

/// `judge-eval store <op> ...`.
pub fn run(args: &[String]) -> i32 {
    front(TOOL, args, &[], dispatch)
}

fn dispatch(c: &Call) -> Result<i32, String> {
    c.refuse_unless(|_| false)?;
    match c.op.as_str() {
        "eval" => {
            let any = c.word(0, "any-prompt 0|1")? == "1";
            let days: u64 = c
                .word(1, "a day count")?
                .parse()
                .map_err(|_| "the day count is a number".to_string())?;
            let verdicts: usize = c
                .word(2, "a verdict count")?
                .parse()
                .map_err(|_| "the verdict count is a number".to_string())?;
            let want = c.words.get(3..).unwrap_or_default().to_vec();
            let confs = Confs::from_env();
            let src = registry(&confs);
            let p = params(src, verdicts)?;
            let sources = collect(&confs, &want, &p.src)?;
            let b = Build::new(sources, &p);
            answer(b.report(&want, any, (days > 0).then_some(days)).to_json())?;
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The settings a scoring reads besides its sources, `src` the registry. Err when one does not read.
fn params(src: Vec<(String, String)>, nverdicts: usize) -> Result<Params, String> {
    // AGENT_ASK_LIVE_BAR, the scored rows a lane's score needs: its default's one home is agent-ask's settings.
    let ctx = crate::ask::sys::Ctx::load(&[])
        .map_err(|e| format!("could not read agent-ask's settings: {e}"))?;
    let bar: f64 = ctx
        .s("AGENT_ASK_LIVE_BAR")
        .trim()
        .parse()
        .map_err(|_| "could not read agent-ask's settings".to_string())?;
    let env = crate::ask::sys::Env::load(crate::ask::sys::CONF)?;
    let live = crate::ask::delay::live(&env)
        .delay
        .iter()
        .map(|c| format!("{}@{}", c.rule, c.level))
        .collect();
    let words = |k: &str| {
        agent_core::shlib::judge_words(k)
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    // A Sentinel probe's fix watermark (watch-companion-loop resolve), an epoch, 0 for none: a window
    // starts at the later of its own start and this, so a fixed red stops counting the verdicts before its fix.
    let wm = std::env::var("SENTINEL_SINCE")
        .ok()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as f64;
    Ok(Params {
        src,
        settle: SETTLE_H * 3600.0,
        live,
        now,
        wm,
        hard: words("HARD_STOPS"),
        unrated: crate::dispatch::sys::end_lists()?.unrated().to_vec(),
        levels: words("LEVELS"),
        bar,
        nmiss: MISSES,
        nverdicts,
    })
}

/// Prints `e` and the run's refusal: exit 1.
fn unread(e: &str) -> i32 {
    say(TOOL, e);
    say(TOOL, "could not read the sources");
    1
}

/// The scoring: `[lane...] [--all] [--any-prompt] [--days N] [--json]`, every scored lane by default.
/// Any other first word the bash entry still holds returns ENTRY.
pub fn score(args: &[String]) -> i32 {
    if args.iter().any(|a| BASH_VERBS.contains(&a.as_str())) {
        return ENTRY;
    }
    let confs = Confs::from_env();
    let src = registry(&confs);
    let agents: Vec<String> = src.iter().map(|(l, _)| l.clone()).collect();
    let (mut want, mut any, mut days, mut json): (Vec<String>, bool, Option<u64>, bool) =
        (Vec::new(), false, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--all" => want = agents.clone(),
            "--any-prompt" => any = true,
            "--json" => json = true,
            "--days" => match it
                .next()
                .filter(|d| !d.starts_with('0'))
                .and_then(|d| d.parse::<u64>().ok())
            {
                Some(d) if d > 0 => days = Some(d),
                _ => {
                    say(TOOL, "--days takes a day count");
                    return 2;
                }
            },
            o if o.starts_with('-') => {
                say(TOOL, &format!("unknown option {o}"));
                return 2;
            }
            lane if agents.iter().any(|x| x == lane) => want.push(lane.to_string()),
            lane => {
                say(
                    TOOL,
                    &format!("no scored lane '{lane}' (lanes: {})", agents.join(" ")),
                );
                return 2;
            }
        }
    }
    if want.is_empty() {
        want = agents;
    }
    let p = match params(src, VERDICTS) {
        Ok(p) => p,
        Err(e) => {
            say(TOOL, &e);
            return 2;
        }
    };
    let sources = match collect(&confs, &want, &p.src) {
        Ok(s) => s,
        Err(e) => return unread(&e),
    };
    let r = Build::new(sources, &p).report(&want, any, days);
    let out = if json {
        format!("{}\n", r.to_pretty())
    } else {
        text::report(&r)
    };
    match answer(out.trim_end_matches('\n')) {
        Ok(()) => 0,
        Err(e) => {
            say(TOOL, &e);
            1
        }
    }
}

/// `kpi [--json]`: every scored lane under any prompt over 7 and 28 days, as one line of JSON for
/// fleet-bench, or a line per KPI.
pub fn kpi(args: &[String]) -> i32 {
    let json = match args {
        [] => false,
        [j] if j == "--json" => true,
        _ => {
            say(TOOL, "usage: judge-eval kpi [--json]");
            return 2;
        }
    };
    let confs = Confs::from_env();
    let src = registry(&confs);
    let agents: Vec<String> = src.iter().map(|(l, _)| l.clone()).collect();
    let p = match params(src, 0) {
        Ok(p) => p,
        Err(e) => {
            say(TOOL, &e);
            return 2;
        }
    };
    let sources = match collect(&confs, &agents, &p.src) {
        Ok(s) => s,
        Err(e) => return unread(&e),
    };
    let (unread_src, peers) = (sources.unread.clone(), sources.peers.clone());
    let b = Build::new(sources, &p);
    let k = kpi::kpis(&b, &agents, &unread_src, &peers, p.bar);
    let out = if json { k.to_json() } else { kpi::text(&k) };
    match answer(out.trim_end_matches('\n')) {
        Ok(()) => 0,
        Err(e) => {
            say(TOOL, &e);
            1
        }
    }
}

/// The `prompts` verb.
pub fn prompts(args: &[String]) -> i32 {
    super::prompts::run(args)
}

/// The `calls` verb: at least one lane.
pub fn calls(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("{TOOL}: usage: judge-eval calls <lane>...");
        return 2; // the bash verb's usage exit, which peers' callers already read
    }
    match calls_json(args).and_then(answer) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            1
        }
    }
}
