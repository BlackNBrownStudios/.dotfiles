//! judge-eval, all of it: the scoring itself (a bare call, lanes, `--all`, `--any-prompt`,
//! `--days N`, `--json`), `kpi [--json]`, `prompts [lane|--all]` (prompts.rs), `calls <lane>...`,
//! what a run off a lease holder or a peer reads of this machine's calls over ssh, and the answer
//! judge's `log`, `cells` and `promote` (ask.rs). `--help` prints `help.txt`. [`report_json`] and
//! [`prompts_page`] are what hub-core reads in process.

use super::collect::{collect, registry};
use super::score::{tern, Build, Params, Sources};
use super::{ask, calls_json, kpi, text, Confs, TOOL};
use fleet_base::call::answer;
use fleet_base::json::Value;
use fleet_base::said::say;

/// What `--help` prints.
const HELP: &str = include_str!("help.txt");
/// The wrong answers a lane lists.
const MISSES: usize = 10; // mechanism: a display length, the list the report prints
/// Verdicts one read carries to the dashboards: about a week of asks, so a filter still has rows.
const VERDICTS: usize = 200; // mechanism: a payload size, the rows the dashboards show
/// How long a runner's write stands before it counts as right: a filed row untouched, a skipped row
/// not started by hand.
const SETTLE_H: f64 = 48.0; // mechanism: the truth's definition, judges.md's 48h pass

/// judge-eval: the verb its first word names, else the scoring with every word.
pub fn main(args: &[String]) -> i32 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("-h" | "--help") => print(HELP),
        Some("prompts") => super::prompts::run(rest),
        Some("calls") => calls(rest),
        Some("kpi") => kpi(rest),
        Some("log") => ask::log(rest),
        Some("cells") => ask::cells(rest),
        Some("promote") => ask::promote(rest),
        _ => score(args),
    }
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
    let say_rule = &mut |e: String| fleet_base::said::say("agent-ask", &e);
    let live = crate::ask::delay::live_with(&env, &crate::ask::delay::demoted(&env), say_rule)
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

/// The settings and sources of a scoring of `want`, `src` the registry; Err the exit of a refusal
/// and what to say.
fn load(
    confs: &Confs,
    src: Vec<(String, String)>,
    want: &[String],
    nverdicts: usize,
) -> Result<(Params, Sources), (i32, String)> {
    let p = params(src, nverdicts).map_err(|e| (2, e))?;
    match collect(confs, want, &p.src) {
        Ok(s) => Ok((p, s)),
        Err(e) => Err((1, format!("{e}\ncould not read the sources"))),
    }
}

/// `load`, its refusal said: Err the exit.
fn read(
    confs: &Confs,
    src: Vec<(String, String)>,
    want: &[String],
    nverdicts: usize,
) -> Result<(Params, Sources), i32> {
    load(confs, src, want, nverdicts).map_err(|(rc, e)| {
        e.lines().for_each(|l| say(TOOL, l));
        rc
    })
}

/// `judge-eval --all --json` over the runner confs in `dir`, what hub-core and agent-web read in
/// process: Err what the scoring refused.
pub fn report_json(dir: &std::path::Path) -> Result<String, String> {
    let confs = Confs::at(dir);
    let src = registry(&confs);
    let agents: Vec<String> = src.iter().map(|(l, _)| l.clone()).collect();
    let (read, said) = fleet_base::said::kept(|| load(&confs, src, &agents, VERDICTS));
    let (p, sources) = read.map_err(|(_, e)| {
        // On a report that reads, what judge-eval said stays unshown, as the child's stderr was.
        std::iter::once(e.replace('\n', ": "))
            .chain(said)
            .collect::<Vec<_>>()
            .join(": ")
    })?;
    Ok(Build::new(sources, &p)
        .report(&agents, false, None)
        .to_json())
}

/// `judge-eval prompts <lane>` over the runner confs in `dir`: the page and each problem, what
/// hub-core's lane page shows in process.
pub fn prompts_page(dir: &std::path::Path, lane: &str) -> (String, Vec<String>) {
    let ((page, mut errors), said) =
        fleet_base::said::kept(|| super::prompts::page(&Confs::at(dir), lane));
    if !errors.is_empty() {
        errors.extend(said); // a page with a problem shows what else judge-eval said, as its stderr did
    }
    (page, errors)
}

/// Prints `out` (a closed pipe is no error): exit 0, else 1.
pub(super) fn print(out: &str) -> i32 {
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
fn score(args: &[String]) -> i32 {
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

/// The report of the answer judge alone under the runner confs, `nverdicts` of its verdicts: what
/// `log`, `cells` and `promote` read. Err the exit of a refusal, said.
pub(super) fn ask_report(any: bool, days: Option<u64>, nverdicts: usize) -> Result<Value, i32> {
    let confs = Confs::from_env();
    let want = vec!["ask-judge".to_string()];
    let (p, sources) = read(&confs, registry(&confs), &want, nverdicts)?;
    Ok(Build::new(sources, &p).report(&want, any, days))
}

/// `kpi [--json]`: every scored lane under any prompt over 7 and 28 days, as one line of JSON for
/// fleet-bench, or a line per KPI.
fn kpi(args: &[String]) -> i32 {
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

/// The `calls` verb: at least one lane.
fn calls(args: &[String]) -> i32 {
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
