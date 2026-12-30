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
use super::score::{tern, Build, Params, Sources};
use super::{calls_json, kpi, text, Confs, TOOL};
use crate::front::ENTRY;
use fleet_base::call::{answer, front, say, Call};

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
            let num = |i, what| {
                let w = c.word(i, &format!("a {what} count"))?;
                w.parse::<u64>()
                    .map_err(|_| format!("the {what} count is a number"))
            };
            let (days, verdicts) = (num(1, "day")?, num(2, "verdict")? as usize);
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

/// The settings and sources of a scoring of `want`, `src` the registry; Err the exit of a refusal,
/// said.
fn read(
    confs: &Confs,
    src: Vec<(String, String)>,
    want: &[String],
    nverdicts: usize,
) -> Result<(Params, Sources), i32> {
    let p = params(src, nverdicts).map_err(|e| {
        say(TOOL, &e);
        2
    })?;
    match collect(confs, want, &p.src) {
        Ok(s) => Ok((p, s)),
        Err(e) => {
            say(TOOL, &e);
            say(TOOL, "could not read the sources");
            Err(1)
        }
    }
}

/// Prints `out`: exit 0, else 1.
fn print(out: &str) -> i32 {
    match answer(out.trim_end_matches('\n')) {
        Ok(()) => 0,
        Err(e) => {
            say(TOOL, &e);
            1
        }
    }
}

/// The scoring's flags, `agents` the scored lanes: the lanes, any-prompt, days and json. None when
/// one is wrong, said.
fn flags(args: &[String], agents: &[String]) -> Option<(Vec<String>, bool, Option<u64>, bool)> {
    let no = |m: String| {
        say(TOOL, &m);
        None
    };
    let (mut want, mut any, mut days, mut json) = (Vec::new(), false, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--all" => want = agents.to_vec(),
            "--any-prompt" => any = true,
            "--json" => json = true,
            "--days" => {
                let d = it.next().filter(|d| !d.starts_with('0'));
                match d.and_then(|d| d.parse::<u64>().ok()) {
                    Some(d) if d > 0 => days = Some(d),
                    _ => return no("--days takes a day count".into()),
                }
            }
            o if o.starts_with('-') => return no(format!("unknown option {o}")),
            lane if agents.iter().any(|x| x == lane) => want.push(lane.to_string()),
            lane => {
                let all = agents.join(" ");
                return no(format!("no scored lane '{lane}' (lanes: {all})"));
            }
        }
    }
    let want = tern(want.is_empty(), agents.to_vec(), want);
    Some((want, any, days, json))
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
    let Some((want, any, days, json)) = flags(args, &agents) else {
        return 2;
    };
    let (p, sources) = match read(&confs, src, &want, VERDICTS) {
        Ok(x) => x,
        Err(rc) => return rc,
    };
    let r = Build::new(sources, &p).report(&want, any, days);
    print(&match json {
        true => format!("{}\n", r.to_pretty()),
        false => text::report(&r),
    })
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
    let (p, sources) = match read(&confs, src, &agents, 0) {
        Ok(x) => x,
        Err(rc) => return rc,
    };
    let (unread_src, peers) = (sources.unread.clone(), sources.peers.clone());
    let b = Build::new(sources, &p);
    let k = kpi::kpis(&b, &agents, &unread_src, &peers, p.bar);
    print(&tern(json, k.to_json(), kpi::text(&k)))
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
