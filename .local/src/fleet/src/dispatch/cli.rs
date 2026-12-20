//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! An item op reads the item's JSON on stdin; empty stdin is null, as the bash's `${1:-null}` was.
//!
//! claude-effort                          ` --effort <level>` of an item, or nothing; exit 2 refuses an unknown level (launch.sh)
//! claude-context [--sandbox P]           the launch flags of an item's `context:`; exit 2 refuses an unknown one, or any under lane sandbox P (launch.sh)
//! claude-pin                             the model a claude item no start ran names, or nothing (launch.sh, ladder.sh)
//! claude-only                            exit 0 when every start candidate on stdin is claude, else 1 (launch.sh)
//! harness-key-file --harnesses F H       the key file harness H spends, from the harness map F; exit 1 for none (launch.sh, hosts.sh)
//! newest-owner ID                        the item back when Claude ID is its newest session, else nothing (restore.sh)
//! item-comments                          the comments left on an item since its run began, under their header (start.sh)
//! handoff-line | salvage-line | lost-line   the brief line of an item's handoff, salvaged branch or lost run, or nothing (start.sh)
//! start-routed HARNESS                   the `routed:` a start on HARNESS records (start.sh)
//! item-points                            an item's points, from its row or its task's #pts/N, or nothing (trainee.sh)
//! trainee-kind-ok --kinds F KIND         exit 0 when the kind registry F lets a trainee take KIND, else 1 (trainee.sh)
//! no-diff-kind FILE                      the kind of no-diff FILE's first line declares, the file then removed; nothing with no file (trainee.sh)
//! held-why --full --chit --mhit --head --waits   a held pass's PICK_WHY from the cause lines on stdin (queue.sh)
//! steps-cut --file F                     how many newest passes in a row started nothing; 0 with no log (pass.sh)
//! slowest --times T --open S             the pass's longest step (pass.sh)
//! row-tries --file F --tries N P O K [I] the fix tries a board row has left (settle.sh)
//! queue-twins --dir D                    a line for each slug two active queue files hold (status.sh)
//! starve-record --file F                 the starve record rewritten from the run's marks on stdin (status.sh)
//! starve-fresh --file F --min M          the starve record without its ts while fresh, else nothing (status.sh)
//! unowned-last --file F --stale M        the last pass's unowned-row count (status.sh)
//! parked-by --dir D WHY                  `<parked>\t<ledger>` of each parked ledger of that cause, oldest first (queue.sh)
//! shorts-keep --file F --keep PROJECTS   the floor shortfall stamps of every other project dropped (fill.sh)
//! pass-held --file PASS_HELD             the runnable items' JSON lines -> `[{kind, cause, n}]`, what the pass held each for (headroom.sh)
//! could-start --slots N --runnable N     pass-held's answer -> the count pick_item would start (headroom.sh)
//! hosts-text                             host_rows' JSON lines -> one line a worker (hosts.sh)
//! host-fails --days N [--me H --ten E]   `agent-queue list --json --state done` -> each worker's failure rate; `{}` for a list that does not read (hosts.sh)
//! draft-scope                            a board's `<id>\t<row text>` lines -> the ids a draft dispatches (fill.sh, row-facts.sh)
//! item-cause --fallback KEY              an item's JSON -> the cause an ask about it is keyed by (adopt.sh, settle.sh)
//! rollup-trainee --since S --stamps JSON --lane-runs FILE | rollup-ends --since S --stamps JSON (done items as JSON lines on stdin) | rollup-events --since S --stamps JSON --lane-events FILE
//!                                        the causes of runs that did not land as `kind cid cause title n pairs hs why` lines; an unreadable log is exit 1 for rollup-trainee, nothing for rollup-events (ladder.sh)
//! rollup-open CID... < board             `cid TAB text` for each cid an open fleet-dispatch row holds (ladder.sh)
//! judge-schema --schema FILE --n N --rules JSON --caps JSON   the schema held to the call's rows (verdicts.sh)
//! judge-missing --got FILE < rows        each row (JSON lines) no verdict line of FILE names (verdicts.sh)
//! capability-names [CLASS...] < keys     the JSON array a verdict's `capability` is one of (verdicts.sh)
//! judge-acts --doc FILE                  the prompt's block of the human-only acts capabilities doc FILE lists, or nothing (verdicts.sh)
//! judge-rows --rows FILE --call ID --rules JSON --caps JSON --policy SIG < reply
//!                                        the verdict lines the judge's reply yields for the rows of FILE (verdicts.sh)
//! verdict-errors --reason R --call ID --policy SIG < rows   an error verdict line for each row (verdicts.sh)
//! sig | sigs                             the 12-hex sha256 of all of stdin, or of each newline-ended line of it (row-facts.sh)
//! game-areas < candidates                `{project: [game...]}` for each candidate repo with an Assets/Games (row-facts.sh)
//! sprint-rows < board                    `row TAB p TAB id TAB 1|2` per sprint row, then `project TAB p` per sprint project (row-facts.sh)
//! gate-lines < gate --json lines         `key US state US why US queue` per gate tag, a row hold keyed tag@row (row-facts.sh)
//! idle-pool-cfg CLASSES                  the idle_pool pools (JSON) and busy_below, a line each; exit 1 for no knob (row-facts.sh)
//! pool-idle --idle JSON < workflows      `repo TAB pool` per repo whose CI runs on an idle pool (row-facts.sh)
//! focus-projects < prios                 the projects on #prio/focus, space-separated (row-facts.sh)
//! item-tag TAG                           exit 0 when the item's `tags` name TAG (pace.sh: needs:lease, needs:workflow-scope)
//! cluster-item --projects LIST           exit 0 when the item's project is one of the words of LIST (pace.sh)
//! short-item                             exit 0 when the item is marked `short` (pace.sh)
//! over-pace --max M LOAD CORES [PEND]    exit 0 when LOAD plus PEND, per core, is over M (pace.sh)
//! other-room --harnesses F < rows        exit 0 when a source a harness of F spends has room in the `claude-acct room --json` rows (pace.sh)
//! canary-idle --stamp F --min N          exit 0 while stamp F says the last canary top-up queued nothing, this ISO week, under N minutes ago, else 1 (ladder.sh)
//! run-result --patch F                   a headless run's replay line: patch F's files and lines, else the item's PR, note or state (ladder.sh)
//! direct-pr-body PAIR [KEY]              a direct run's PR body (ladder.sh)
//! provider-hold --ends F SRC             why SRC takes no start under the provider-ends ledger F, exit 0, or nothing and exit 1 (ladder.sh, canary-return.sh)
//! provider-holds --ends F < sources      the JSON object source -> why for each held source (ladder.sh)
//! run-log --run-dir D H ID...            the lines of D's opencode log the runs claiming session IDs wrote; exit 2 refuses a bad harness or id (ladder.sh)
//! rollup-done --dry D VERDICT WORDS      a rollup pass's outcome reported for $AGENTCTL_NAME unless D is a dry run; exit 1 for FAILED (ladder.sh)

use super::{
    board, held, hosts, ladder, launch, pace, restore, rollup, rowfacts, start, trainee, verdicts,
};
use crate::call::{emit, front, need, say, Call};
use crate::clock;
use crate::json::{self, Value};
use std::io::ErrorKind;
use std::path::Path;

mod bash_fns;

/// The item's JSON on stdin: empty stdin is null; a text that does not parse refuses the call.
fn item(c: &Call) -> Result<Value, String> {
    let text = c.stdin_text()?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    json::parse(text).ok_or_else(|| format!("{}: stdin is no JSON value", c.op))
}

/// Refuse a flag outside `known` and more words than `words`.
fn takes(c: &Call, known: &[&str], words: usize) -> Result<(), String> {
    c.refuse_unless(|k| known.contains(&k))?;
    match c.words.get(words) {
        Some(w) => Err(format!("{}: no word {w}", c.op)),
        None => Ok(()),
    }
}

/// Print a text unless it is empty, exit 0: an empty answer is nothing on stdout, as the bash's was.
fn text_out(s: &str) -> i32 {
    if !s.is_empty() {
        emit(s);
    }
    0
}

/// A launch flag's answer: the flags on stdout, or the refusal said and exit 2 (the start stops).
fn flags(r: Result<String, String>) -> i32 {
    match r {
        Ok(s) => text_out(&s),
        Err(why) => {
            say("fleet-dispatch", &why);
            2
        }
    }
}

fn line(l: Option<String>) -> i32 {
    text_out(&l.unwrap_or_default())
}

type Op = fn(&Call) -> Result<i32, String>;

/// Each op: its name, the flags it takes, how many words, and its body.
const OPS: &[(&str, &[&str], usize, Op)] = &[
    ("claude-effort", &[], 0, |c| {
        Ok(flags(launch::effort(&item(c)?)))
    }),
    ("claude-context", &["--sandbox"], 0, |c| {
        Ok(flags(launch::context(
            &item(c)?,
            c.flag("--sandbox").unwrap_or(""),
        )))
    }),
    ("claude-pin", &[], 0, |c| {
        Ok(text_out(&launch::pin(&item(c)?)))
    }),
    ("claude-only", &[], 0, claude_only),
    ("harness-key-file", &["--harnesses"], 1, harness_key_file),
    ("newest-owner", &[], 1, newest_owner),
    ("item-comments", &[], 0, |c| {
        Ok(text_out(&start::comments(&item(c)?).join("\n")))
    }),
    ("handoff-line", &[], 0, |c| {
        Ok(line(start::handoff_line(&item(c)?)))
    }),
    ("salvage-line", &[], 0, |c| {
        Ok(line(start::salvage_line(&item(c)?)))
    }),
    ("lost-line", &[], 0, |c| {
        Ok(line(start::lost_line(&item(c)?)))
    }),
    ("start-routed", &[], 1, |c| {
        let h = c.word(0, "a harness")?;
        Ok(text_out(&start::routed(&item(c)?, h)))
    }),
    ("item-points", &[], 0, |c| {
        Ok(line(trainee::points(&item(c)?)))
    }),
    ("trainee-kind-ok", &["--kinds"], 1, trainee_kind_ok),
    ("no-diff-kind", &[], 1, no_diff_kind),
    (
        "held-why",
        &["--full", "--chit", "--mhit", "--head", "--waits"],
        0,
        bash_fns::held_why,
    ),
    ("steps-cut", &["--file"], 0, bash_fns::steps_cut),
    ("slowest", &["--times", "--open"], 0, bash_fns::slowest),
    ("row-tries", &["--file", "--tries"], 4, bash_fns::row_tries),
    ("queue-twins", &["--dir"], 0, bash_fns::queue_twins),
    ("starve-record", &["--file"], 0, bash_fns::starve_record),
    (
        "starve-fresh",
        &["--file", "--min"],
        0,
        bash_fns::starve_fresh,
    ),
    (
        "unowned-last",
        &["--file", "--stale"],
        0,
        bash_fns::unowned_last,
    ),
    ("parked-by", &["--dir"], 1, bash_fns::parked_by),
    (
        "shorts-keep",
        &["--file", "--keep"],
        0,
        bash_fns::shorts_keep,
    ),
    ("pass-held", &["--file"], 0, pass_held),
    ("could-start", &["--slots", "--runnable"], 0, could_start),
    ("hosts-text", &[], 0, |c| {
        print!("{}", hosts::hosts_text(&json::values(&c.stdin_text()?)));
        Ok(0)
    }),
    ("host-fails", &["--days", "--me", "--ten"], 0, host_fails),
    ("draft-scope", &[], 0, |c| {
        board::draft_scope(&c.stdin_text()?).iter().for_each(emit);
        Ok(0)
    }),
    ("item-cause", &["--fallback"], 0, |c| {
        let fallback = need(c, "--fallback")?;
        let item = json::parse(c.stdin_text()?.trim());
        emit(board::item_cause(item.as_ref(), fallback));
        Ok(0)
    }),
    (
        "rollup-trainee",
        &["--since", "--stamps", "--lane-runs"],
        0,
        rollup_trainee,
    ),
    ("rollup-ends", &["--since", "--stamps"], 0, rollup_ends),
    (
        "rollup-events",
        &["--since", "--stamps", "--lane-events"],
        0,
        rollup_events,
    ),
    ("rollup-open", &[], usize::MAX, |c| {
        lines(rollup::open(&c.stdin_text()?, &c.words))
    }),
    (
        "judge-schema",
        &["--schema", "--n", "--rules", "--caps"],
        0,
        judge_schema,
    ),
    ("judge-missing", &["--got"], 0, |c| {
        let got = c.read_file("verdicts", need(c, "--got")?)?;
        lines(verdicts::missing(&c.stdin_text()?, &got))
    }),
    ("capability-names", &[], usize::MAX, |c| {
        emit(verdicts::capability_names(&c.stdin_text()?, &c.words));
        Ok(0)
    }),
    ("judge-acts", &["--doc"], 0, |c| {
        let acts = agent_core::capabilities::acts(Path::new(need(c, "--doc")?));
        Ok(text_out(&verdicts::acts_block(&acts)))
    }),
    (
        "judge-rows",
        &["--rows", "--call", "--rules", "--caps", "--policy"],
        0,
        judge_rows,
    ),
    (
        "verdict-errors",
        &["--reason", "--call", "--policy"],
        0,
        |c| {
            lines(verdicts::errors(
                &c.stdin_text()?,
                need(c, "--reason")?,
                &stamp(c)?,
            ))
        },
    ),
    ("sig", &[], 0, |c| {
        emit(rowfacts::sig(&c.stdin_bytes()?));
        Ok(0)
    }),
    ("sigs", &[], 0, |c| lines(rowfacts::sigs(&c.stdin_bytes()?))),
    ("game-areas", &[], 0, |c| {
        emit(rowfacts::game_areas(&c.stdin_text()?).to_json());
        Ok(0)
    }),
    ("sprint-rows", &[], 0, |c| {
        lines(rowfacts::sprint_rows(&c.stdin_text()?))
    }),
    ("gate-lines", &[], 0, |c| {
        lines(rowfacts::gate_lines(&c.stdin_text()?))
    }),
    ("idle-pool-cfg", &[], 1, idle_pool_cfg),
    ("pool-idle", &["--idle"], 0, |c| {
        // lenient, as `jq 2>/dev/null` read it: a bad workflows answer joins as no runs, not an error
        let wf = json::values(&c.stdin_text()?).into_iter().next();
        lines(rowfacts::pool_idle(
            &json_of(c, "--idle")?,
            &wf.unwrap_or(Value::Null),
        ))
    }),
    ("focus-projects", &[], 0, |c| {
        Ok(text_out(&rowfacts::focus_projects(&c.stdin_text()?)))
    }),
    ("item-tag", &[], 1, |c| {
        let tag = c.word(0, "a tag")?;
        Ok(verdict(item_is(c, |it| pace::has_tag(it, tag))?))
    }),
    ("cluster-item", &["--projects"], 0, |c| {
        let list = need(c, "--projects")?;
        Ok(verdict(item_is(c, |it| pace::cluster_item(it, list))?))
    }),
    ("short-item", &[], 0, |c| {
        Ok(verdict(item_is(c, pace::short_item)?))
    }),
    ("over-pace", &["--max"], 3, over_pace),
    ("other-room", &["--harnesses"], 0, other_room),
    ("canary-idle", &["--stamp", "--min"], 0, canary_idle),
    ("run-result", &["--patch"], 0, run_result),
    ("direct-pr-body", &[], 2, |c| {
        let pair = c.word(0, "a pair")?;
        let key = c.words.get(1).map_or("", String::as_str);
        Ok(text_out(&ladder::direct_pr_body(&item(c)?, pair, key)))
    }),
    ("provider-hold", &["--ends"], 1, |c| {
        let src = c.words.first().map_or("", String::as_str);
        let why = ledger(c)?.and_then(|l| ladder::hold_why(&l, src, crate::clock::now()));
        Ok(why.map_or(1, |w| text_out(&w)))
    }),
    ("provider-holds", &["--ends"], 0, |c| {
        let l = ledger(c)?.unwrap_or_default();
        emit(ladder::holds(&l, &c.stdin_text()?, crate::clock::now()));
        Ok(0)
    }),
    ("run-log", &["--run-dir"], usize::MAX, run_log),
    ("rollup-done", &["--dry"], 2, rollup_done),
];

/// The stamp of a judge call's lines: now, and the call's `--policy` and `--call`.
fn stamp(c: &Call) -> Result<verdicts::Stamp<'_>, String> {
    Ok(verdicts::Stamp {
        at: clock::local_is(clock::now()),
        policy: need(c, "--policy")?,
        call: need(c, "--call")?,
    })
}

fn judge_rows(c: &Call) -> Result<i32, String> {
    let rows = c.read_file("rows", need(c, "--rows")?)?;
    lines(verdicts::judged(
        &c.stdin_text()?,
        &rows,
        &json_of(c, "--rules")?,
        &json_of(c, "--caps")?,
        &stamp(c)?,
    ))
}

/// The knob's two lines, or exit 1 when the classes file is missing or sets no knob, as `jq -e` failed.
fn idle_pool_cfg(c: &Call) -> Result<i32, String> {
    let f = c.word(0, "a classes file")?;
    Ok(
        match c
            .read_file("classes", f)
            .ok()
            .as_deref()
            .and_then(rowfacts::idle_pool_cfg)
        {
            Some((pools, below)) => {
                emit(format!("{pools}\n{below}"));
                0
            }
            None => 1,
        },
    )
}

/// A flag's value as a whole number; its absence or any other text refuses the call.
fn int(c: &Call, flag: &str) -> Result<i64, String> {
    let v = need(c, flag)?;
    v.parse()
        .map_err(|_| format!("{}: {flag} {v} is not a whole number", c.op))
}

fn pass_held(c: &Call) -> Result<i32, String> {
    // an unreadable record is none, as the bash's `cat 2>/dev/null` read it
    let rec = std::fs::read(need(c, "--file")?).unwrap_or_default();
    let items = json::values(&c.stdin_text()?);
    emit(held::pass_held(&String::from_utf8_lossy(&rec), &items).to_json());
    Ok(0)
}

fn could_start(c: &Call) -> Result<i32, String> {
    let (slots, runnable) = (int(c, "--slots")?, int(c, "--runnable")?);
    let held = json::parse(c.stdin_text()?.trim());
    emit(held::could_start(slots, runnable, held.as_ref()).to_string());
    Ok(0)
}

fn host_fails(c: &Call) -> Result<i32, String> {
    let since = clock::utc_z(clock::now_f64() as i64 - int(c, "--days")? * 86_400);
    let ten = c.flag("--ten").and_then(json::tonumber);
    let items: Result<Vec<Value>, usize> = json::stream(&c.stdin_text()?)
        .map(|v| v.map(|v| v.0))
        .collect();
    let out = match items {
        Ok(items) => hosts::host_fails(&items, &since, c.flag("--me").unwrap_or(""), ten.as_ref()),
        Err(_) => Value::Obj(Vec::new()),
    };
    emit(out.to_json());
    Ok(0)
}

fn json_of(c: &Call, flag: &str) -> Result<Value, String> {
    json::parse(need(c, flag)?).ok_or(format!("{} {flag} is not JSON", c.op))
}

fn lines(out: Vec<String>) -> Result<i32, String> {
    if !out.is_empty() {
        emit(out.join("\n"));
    }
    Ok(0)
}

fn rollup_trainee(c: &Call) -> Result<i32, String> {
    let log = c.read_file("lane runs", need(c, "--lane-runs")?)?;
    lines(rollup::trainee(
        &log,
        need(c, "--since")?,
        &json_of(c, "--stamps")?,
    )?)
}

fn rollup_ends(c: &Call) -> Result<i32, String> {
    let items = c.stdin_text()?;
    lines(rollup::ends(
        &items,
        need(c, "--since")?,
        &json_of(c, "--stamps")?,
    )?)
}

fn rollup_events(c: &Call) -> Result<i32, String> {
    let log = match std::fs::read(need(c, "--lane-events")?) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
            return Ok(0)
        }
        Err(e) => return Err(format!("{}: lane events: {e}", c.op)),
    };
    lines(rollup::events(
        &log,
        need(c, "--since")?,
        &json_of(c, "--stamps")?,
    )?)
}

fn judge_schema(c: &Call) -> Result<i32, String> {
    let schema = c.read_file("schema", need(c, "--schema")?)?;
    emit(verdicts::schema(
        &schema,
        json_of(c, "--n")?,
        &json_of(c, "--rules")?,
        json_of(c, "--caps")?,
    )?);
    Ok(0)
}

/// A predicate's answer as its exit code: 0 for yes, 1 for no.
fn verdict(yes: bool) -> i32 {
    i32::from(!yes)
}

/// Whether the item on stdin passes `is`; a text that is no JSON is no item, as jq -e read it false.
fn item_is(c: &Call, is: impl Fn(&Value) -> bool) -> Result<bool, String> {
    Ok(json::parse(c.stdin_text()?.trim()).is_some_and(|it| is(&it)))
}

fn over_pace(c: &Call) -> Result<i32, String> {
    let (load, cores) = (c.word(0, "a load")?, c.word(1, "cores")?);
    let pending = c.words.get(2).map_or("0", String::as_str);
    Ok(verdict(pace::over_pace(
        load,
        cores,
        pending,
        need(c, "--max")?,
    )))
}

fn other_room(c: &Call) -> Result<i32, String> {
    // a map that cannot be read, or an empty answer, is no room, as `[ -r ] && [ -n ]` and jq -e read it
    let Ok(map) = std::fs::read_to_string(need(c, "--harnesses")?) else {
        return Ok(1);
    };
    let (map, rows) = (json::parse(map.trim()), json::parse(c.stdin_text()?.trim()));
    Ok(verdict(
        matches!((&rows, &map), (Some(r), Some(m)) if pace::other_room(r, m)),
    ))
}

fn claude_only(c: &Call) -> Result<i32, String> {
    // jq -e read a text that is no JSON, or none, as false
    let text = c.stdin_text()?;
    let only = json::parse(text.trim()).is_some_and(|v| launch::claude_only(&v));
    Ok(if only { 0 } else { 1 })
}

fn harness_key_file(c: &Call) -> Result<i32, String> {
    let h = c.word(0, "a harness")?;
    let f = need(c, "--harnesses")?;
    let map = match std::fs::read_to_string(f).map(|t| json::parse(t.trim())) {
        Ok(Some(m)) => m,
        Ok(None) => return Err(format!("harness-key-file: {f} is no JSON value")),
        Err(e) => return Err(format!("harness-key-file: {f}: {e}")),
    };
    let home = std::env::var("HOME").unwrap_or_default();
    Ok(match launch::key_file(&map, h, &home) {
        Some(p) => {
            emit(p);
            0
        }
        None => 1,
    })
}

fn newest_owner(c: &Call) -> Result<i32, String> {
    let id = c.word(0, "a claude id")?;
    // jq's errors went to /dev/null: a text that is no JSON owns nothing
    let text = c.stdin_text()?;
    if let Some(it) = json::parse(text.trim()).filter(|it| restore::newest_owner(it, id)) {
        emit(it.to_json());
    }
    Ok(0)
}

fn trainee_kind_ok(c: &Call) -> Result<i32, String> {
    let kind = c.words.first().map_or("", String::as_str);
    // a registry that cannot be opened passes, as `[ -r ]` let it; one that opens but does not read refuses
    let text = match std::fs::File::open(c.flag("--kinds").unwrap_or("")) {
        Ok(mut f) => {
            let mut t = String::new();
            Some(std::io::Read::read_to_string(&mut f, &mut t).map_or(String::new(), |_| t))
        }
        Err(_) => None,
    };
    Ok(if trainee::kind_ok(text.as_deref(), kind) {
        0
    } else {
        1
    })
}

fn no_diff_kind(c: &Call) -> Result<i32, String> {
    let f = std::path::Path::new(c.word(0, "a file")?);
    if !f.is_file() {
        return Ok(0);
    }
    let text = std::fs::read(f).unwrap_or_default();
    let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
    // removed before the diff is saved, so it never counts as the run's diff
    let _ = std::fs::remove_file(f);
    emit(trainee::no_diff_kind(first));
    Ok(0)
}

/// A file the bash tested with `[ -r ]`: its text, or None when it cannot be read.
fn readable(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

fn ledger(c: &Call) -> Result<Option<String>, String> {
    Ok(readable(need(c, "--ends")?).map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn canary_idle(c: &Call) -> Result<i32, String> {
    let min = int(c, "--min")?;
    // no stamp is no idle top-up, and says nothing (the runner log read the open error each pass, ar-10208)
    let stamp = readable(need(c, "--stamp")?).unwrap_or_default();
    let idle = ladder::canary_idle(&String::from_utf8_lossy(&stamp), crate::clock::now(), min);
    Ok(verdict(idle))
}

fn run_result(c: &Call) -> Result<i32, String> {
    // `[ -s ]`: a patch with any bytes is the run's answer, and its item is not read
    if let Some(p) = readable(need(c, "--patch")?).filter(|p| !p.is_empty()) {
        return Ok(text_out(&ladder::patch_line(&p)));
    }
    Ok(text_out(&ladder::item_line(&item(c)?)))
}

fn run_log(c: &Call) -> Result<i32, String> {
    let h = c.words.first().map_or("", String::as_str);
    let ids = c.words.get(1..).unwrap_or(&[]);
    // the bash's `^[a-z0-9-]+$` and `^[A-Za-z0-9_-]+$`: a word no awk or path can read as more
    let word = |s: &str, ok: fn(u8) -> bool| !s.is_empty() && s.bytes().all(ok);
    if !word(h, |b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
    }) {
        say("fleet-dispatch", "run-log: no harness");
        return Ok(2);
    }
    if let Some(id) = ids
        .iter()
        .find(|id| !word(id, |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    {
        say(
            "fleet-dispatch",
            &format!("run-log: {id} is not a session id"),
        );
        return Ok(2);
    }
    let dir = c.flag("--run-dir").unwrap_or("");
    if dir.is_empty() {
        return Ok(0);
    }
    let Some(log) = readable(&format!("{dir}/data/opencode/log/opencode.log")) else {
        return Ok(0);
    };
    let out = ladder::run_log(&log, ids);
    if !out.is_empty() {
        use std::io::Write;
        std::io::stdout()
            .write_all(&out)
            .map_err(|e| format!("{}: {e}", c.op))?;
    }
    Ok(0)
}

fn rollup_done(c: &Call) -> Result<i32, String> {
    let verdict = c.word(0, "a verdict")?;
    let words = c.words.get(1).map_or("", String::as_str);
    if need(c, "--dry")? == "0" {
        let env = crate::proof::Env::from_env();
        // outside agentctl there is no runner to report for
        if !env.name.is_empty() {
            crate::proof::outcome(&env, &env.name.clone(), verdict, words, &[]);
        }
    }
    Ok(self::verdict(verdict != "FAILED"))
}

fn dispatch(c: &Call) -> Result<i32, String> {
    let (_, known, words, op) = OPS
        .iter()
        .find(|(name, ..)| *name == c.op)
        .ok_or_else(|| format!("no op {}", c.op))?;
    takes(c, known, *words)?;
    op(c)
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-dispatch", args, &[], dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_op_the_table_lacks_is_refused_with_usage_not_answered_as_no() {
        assert_eq!(run(&args(&["bogus"])), 64);
        assert_eq!(run(&args(&["bogus", "--flag", "v", "--", "w"])), 64);
        // NEGATIVE CONTROL: a call with no op at all is refused the same way, never run as one
        assert_eq!(run(&args(&[])), 64);
        assert_eq!(
            dispatch(&Call::parse(&args(&["pick"]), &[]).unwrap()),
            Err("no op pick".to_string())
        );
    }

    #[test]
    fn an_op_refuses_a_flag_or_word_it_does_not_take() {
        assert_eq!(run(&args(&["claude-pin", "--x", "1"])), 64);
        assert_eq!(run(&args(&["item-points", "extra"])), 64);
        assert_eq!(
            run(&args(&["harness-key-file", "--harnesses", "/nonexistent"])),
            64
        );
        assert_eq!(run(&args(&["start-routed"])), 64);
    }

    #[test]
    fn over_pace_answers_by_exit_code_and_needs_its_max_and_load() {
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "9", "10"])), 0);
        assert_eq!(
            run(&args(&["over-pace", "--max", "0.8", "6", "10", "3"])),
            0
        );
        // NEGATIVE CONTROL: under the pace is 1; no --max, no cores and a fourth word are refused
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "7", "10"])), 1);
        assert_eq!(run(&args(&["over-pace", "9", "10"])), 64);
        assert_eq!(run(&args(&["over-pace", "--max", "0.8", "9"])), 64);
        assert_eq!(
            run(&args(&["over-pace", "--max", "0.8", "9", "10", "0", "1"])),
            64
        );
    }

    #[test]
    fn an_op_refuses_a_value_it_needs_before_it_reads_stdin() {
        let call = |a: &[&str]| dispatch(&Call::parse(&args(a), &[]).unwrap());
        assert_eq!(
            call(&["hosts-text", "--json", "1"]),
            Err("hosts-text: no flag --json".into())
        );
        assert_eq!(
            call(&["item-cause"]),
            Err("item-cause needs --fallback".into())
        );
        assert_eq!(
            call(&["could-start", "--slots", "two", "--runnable", "3"]),
            Err("could-start: --slots two is not a whole number".into())
        );
        assert_eq!(
            call(&["host-fails", "--days", "7d"]),
            Err("host-fails: --days 7d is not a whole number".into())
        );
    }

    #[test]
    fn the_item_ops_refuse_a_call_missing_what_they_name_before_reading_stdin() {
        assert_eq!(run(&args(&["item-tag"])), 64);
        assert_eq!(run(&args(&["item-tag", "a", "b"])), 64);
        assert_eq!(run(&args(&["cluster-item"])), 64);
        assert_eq!(run(&args(&["short-item", "extra"])), 64);
    }

    #[test]
    fn other_room_with_no_readable_map_is_no_room_not_a_refusal() {
        let none = "/nonexistent/harnesses.json";
        assert_eq!(run(&args(&["other-room", "--harnesses", none])), 1);
        assert_eq!(run(&args(&["other-room"])), 64);
    }

    #[test]
    fn harness_key_file_reads_the_map_and_answers_1_for_none() {
        let s = Scratch::new("dispatch-keyfile");
        let map = s.0.join("h.json");
        write(&map, r#"{"harnesses":{"a":{"key_file":"/k/a"}}}"#);
        let m = map.to_str().unwrap();
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "a"])), 0);
        // NEGATIVE CONTROL: a harness with no key and no gateway, a missing map
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "b"])), 1);
        assert_eq!(
            run(&args(&[
                "harness-key-file",
                "--harnesses",
                &s.0.join("no.json").to_string_lossy(),
                "a"
            ])),
            64
        );
    }

    #[test]
    fn trainee_kind_ok_passes_with_no_registry_and_refuses_a_broken_one() {
        let s = Scratch::new("dispatch-kinds");
        let k = s.0.join("kinds.json");
        write(&k, r#"{"ops":{"human_only":true},"fix":{}}"#);
        let kp = k.to_str().unwrap();
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 0);
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, ""])), 0);
        assert_eq!(
            run(&args(&[
                "trainee-kind-ok",
                "--kinds",
                "/nonexistent",
                "ops"
            ])),
            0
        );
        // NEGATIVE CONTROL: human_only, and a registry that does not parse, refuse
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "ops"])), 1);
        write(&k, "{broken");
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 1);
    }

    #[test]
    fn no_diff_kind_removes_the_file_and_says_nothing_with_none() {
        let s = Scratch::new("dispatch-nodiff");
        let f = s.0.join(".no-diff");
        write(&f, "blocked: the gate\nmore\n");
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
        assert!(!f.exists());
        // NEGATIVE CONTROL: no file is no answer, and no error
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
    }

    #[test]
    fn canary_idle_and_provider_hold_answer_by_exit() {
        let s = Scratch::new("dispatch-ladder");
        let none = s.0.join("none").to_string_lossy().into_owned();
        let stamp = s.0.join("idle");
        write(
            &stamp,
            &format!(
                "{} {}\n",
                crate::clock::local_iso_week(crate::clock::now()),
                crate::clock::now()
            ),
        );
        let st = stamp.to_str().unwrap();
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", st, "--min", "60"])),
            0
        );
        // NEGATIVE CONTROL: no stamp, a window of 0, and a --min that is no number
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", &none, "--min", "60"])),
            1
        );
        assert_eq!(run(&args(&["canary-idle", "--stamp", st, "--min", "0"])), 1);
        assert_eq!(
            run(&args(&["canary-idle", "--stamp", st, "--min", "x"])),
            64
        );
        let ends = s.0.join("ends.tsv");
        write(&ends, &format!("r\tgo\t{}\n", crate::clock::now() + 600));
        let e = ends.to_str().unwrap();
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "go"])), 0);
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "nim"])), 1);
        assert_eq!(run(&args(&["provider-hold", "--ends", &none, "go"])), 1);
        assert_eq!(run(&args(&["provider-hold", "--ends", e, "--", ""])), 1);
    }

    #[test]
    fn run_log_and_rollup_done_refuse_a_bad_word_and_fail_only_on_failed() {
        let s = Scratch::new("dispatch-runlog");
        let none = s.0.join("none").to_string_lossy().into_owned();
        // run-log refuses a harness or id no awk should read before it looks for a log
        assert_eq!(
            run(&args(&["run-log", "--run-dir", "", "--", "h", "ses_a"])),
            0
        );
        assert_eq!(
            run(&args(&["run-log", "--run-dir", &none, "--", "h", "ses_a"])),
            0
        );
        assert_eq!(
            run(&args(&["run-log", "--run-dir", "", "--", "h", "ses;rm"])),
            2
        );
        assert_eq!(
            run(&args(&["run-log", "--run-dir", "", "--", "H", "ses_a"])),
            2
        );
        assert_eq!(run(&args(&["run-log", "--run-dir", ""])), 2);
        // a dry pass reports nothing, and only FAILED is a failed pass
        assert_eq!(
            run(&args(&["rollup-done", "--dry", "1", "--", "NOOP", "x"])),
            0
        );
        assert_eq!(
            run(&args(&["rollup-done", "--dry", "1", "--", "FAILED", "x"])),
            1
        );
        assert_eq!(run(&args(&["rollup-done", "--dry", "1"])), 64);
    }
}
