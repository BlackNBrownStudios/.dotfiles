//! The model a start's item runs on (plan P233): model-lane's pick, and the lane record of the run.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! lane-pick [--harness H] [--ahead N] SLUG [< items]   model-lane's verdict for a queued Claude item with no pinned model, at its worker's floor, or nothing (startrun.rs lock_item, queue.sh); in a round of picks, the first N items' verdicts too, asked beside it and kept (`kept`)
//! log-lane --harness H --model M [--pair P] [--verdict V] SLUG < item   the started item's record in model-lane's log, its run id on the item (startfresh.rs)
//! item-size < item   the size its lane is picked for and its start records, or nothing (core.sh item_size)

use super::hostlive::on_host;
use super::op::{item, json_of, line, text_out, Ops};
use super::startrows::{lane_route, LaneRoute};
use super::sys::{self, logline, TOOL};
use super::trainee_gate::kind_or;
use super::walkload::RowHead;
use super::{key_text, launch, stage_worker};
use crate::ask::sys::Opt;
use crate::dispatch_constants::WORKER_PULL_SECS;
use crate::queue::store::headline;
use crate::row_tags;
use crate::said::say;
use fleet_base::call::need;
use fleet_base::json::{self, Value};

const NO_KEY: i32 = 3; // mechanism: model-lane classify's exit for a missing gateway key

pub(crate) const OPS: &Ops = &[
    ("item-size", &[], 0, |c| Ok(text_out(size_of(&item(c)?)))),
    ("lane-pick", &["--harness", "--ahead"], 1, |c| {
        let slug = c.word(0, "the item's slug")?;
        let harness = c.flag("--harness").unwrap_or("");
        let ahead = c.flag("--ahead").unwrap_or("0").parse().unwrap_or(0);
        let dir = round_dir();
        let others = match (&dir, ahead) {
            (Some(_), 1..) => slugs(&c.stdin_text()?, ahead),
            _ => Vec::new(),
        };
        let dir = dir.as_deref();
        // Each item is read here, one after another: agent-queue runs in this process and holds its
        // stdio while it does (kept.rs), so only the model-lane calls, child processes, run side by side.
        let asks: Vec<(&str, Option<Vec<String>>)> = std::iter::once(slug)
            .chain(others.iter().map(String::as_str))
            .filter(|s| kept(dir, s, harness).is_none())
            .map(|s| (s, words(s, harness)))
            .collect();
        let got: Vec<(&str, Option<Value>)> = std::thread::scope(|sc| {
            let runs: Vec<_> = (asks.iter())
                .map(|(s, w)| {
                    (
                        *s,
                        sc.spawn(move || w.as_deref().and_then(|w| classify(s, w))),
                    )
                })
                .collect();
            runs.into_iter()
                .map(|(s, h)| (s, h.join().ok().flatten()))
                .collect()
        });
        for (s, v) in &got {
            keep(dir, s, harness, v);
        }
        let v = match got.into_iter().find(|(s, _)| *s == slug) {
            Some((_, v)) => v,
            None => kept(dir, slug, harness).flatten(),
        };
        Ok(line(v.map(|v| v.to_json())))
    }),
    (
        "log-lane",
        &["--harness", "--model", "--pair", "--verdict"],
        1,
        |c| {
            let slug = c.word(0, "the item's slug")?;
            let verdict = match c.flag("--verdict").unwrap_or("") {
                "" => Value::Null,
                _ => json_of(c, "--verdict")?,
            };
            let run = Run {
                harness: need(c, "--harness")?,
                model: need(c, "--model")?,
                paired: !c.flag("--pair").unwrap_or("").is_empty(),
                host: "",
            };
            log(slug, &item(c)?, &run, &verdict);
            Ok(0)
        },
    ),
];

/// model-lane's verdict for a queued Claude item started with no --model, at the floor its stage's worker sets (stage_worker.rs); None when it is
/// not queued, its worker cannot be read (the start that follows refuses it and says why), runs another harness, names a pinned model (the human's pick, as --model
/// is), or model-lane fails. It classifies the item's headline, its size (`size_of`) and its kind,
/// which make the task class a candidate is promoted for (model-lane score), never the whole task: the
/// body carries the same dispatch boilerplate on every item, and its words would pick the lane. Not the
/// item's weight either: agent-queue derives that from load (a Unity checkout or a plan is heavy), not
/// size. The headline's area goes along as the role, as `log` records it: a pair score holds off that
/// role takes none of it. Every start of an item comes through the start (startrun.rs) (a pass, a hand start, a plan
/// phase, an after: chain), so this is the one place an item's model is picked.
fn words(slug: &str, harness: &str) -> Option<Vec<String>> {
    let it = stage_worker::lay(&sys::show_sized(slug)?, harness).ok()?;
    let agent = key_text(&it, "agent");
    let on = [harness, &agent, "claude"]
        .into_iter()
        .find(|h| !h.is_empty());
    if key_text(&it, "state") != "queued" || on != Some("claude") || !launch::pin(&it).is_empty() {
        return None;
    }
    let head = headline(&it);
    let size = size_of(&it).to_string();
    let kind = kind_or(&it, |text| RowHead::of(text).kind);
    let area = RowHead::of(&head).area;
    let mut words = vec!["model-lane".into(), "classify".into(), head];
    let floor = stage_worker::floor(&it);
    for (flag, v) in [
        ("--floor", floor),
        ("--size", size),
        ("--kind", kind),
        ("--role", area),
    ] {
        if !v.is_empty() {
            words.extend([flag.into(), v]);
        }
    }
    Some(words)
}

/// The start's pick for one item (startrun.rs lock_item): a verdict its round already kept, else
/// model-lane's, kept for the round's later picks.
pub(super) fn pick(slug: &str, harness: &str) -> Option<Value> {
    let dir = round_dir();
    if let Some(v) = kept(dir.as_deref(), slug, harness) {
        return v;
    }
    let v = words(slug, harness).and_then(|w| classify(slug, &w));
    keep(dir.as_deref(), slug, harness, &v);
    v
}

/// The verdict `words`' model-lane call answers, None when it fails or names no lane.
fn classify(slug: &str, words: &[String]) -> Option<Value> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let r = sys::read(&words, None);
    // This host's missing gateway key writes no fallback row: said, or the item starts unpicked unseen.
    if r.code == NO_KEY {
        logline(&format!("queue item {slug} starts with no lane pick: model-lane classify has no gateway key on this host (fleet-node ready names it)"));
    }
    json::parse(&r.out).filter(|v| v.at("lane").truthy() && v.at("dispatch_model").truthy())
}

/// The round of picks' dir (PICK_SHARE, start_round_pick), None with no round open.
fn round_dir() -> Option<String> {
    crate::env_set("PICK_SHARE")
}

/// The slugs of the first `n` items, one JSON object a line.
fn slugs(items: &str, n: usize) -> Vec<String> {
    let all = items
        .lines()
        .filter_map(json::parse)
        .map(|it| key_text(&it, "slug"));
    all.filter(|s| !s.is_empty()).take(n).collect()
}

/// A round pick's kept lane verdict: Some once an earlier pick of the round asked it (Some(None) for
/// none), None with no round open or not asked yet. A pick's lane-pick asks model-lane for its item
/// and the items ahead of it at once and keeps each answer (`keep`, an empty file for none) in the
/// round's dir, and a later pick's lane-pick replays its own. Why: each classify is a gateway call, 2.6 and 3.0 s a lane-pick on razer (2026-12-29),
/// which a round paid once a pick in turn, so its pick phase grew 4 to 5 s a start (ar-10365).
fn kept(dir: Option<&str>, slug: &str, harness: &str) -> Option<Option<Value>> {
    let text = std::fs::read_to_string(kept_file(dir?, slug, harness)).ok()?;
    Some(json::parse(&text))
}

/// Keep `v` for the round's later picks (`kept`); nothing with no round open.
fn keep(dir: Option<&str>, slug: &str, harness: &str, v: &Option<Value>) {
    if let Some(dir) = dir {
        let text = v.as_ref().map(Value::to_json).unwrap_or_default();
        // lossy: a round's kept answer; a later pick without it classifies again
        let _ = std::fs::write(kept_file(dir, slug, harness), text);
    }
}

fn kept_file(dir: &str, slug: &str, harness: &str) -> std::path::PathBuf {
    std::path::Path::new(dir).join(format!("lane {harness} {slug}"))
}

/// s, m or l: the item's size, which its lane is picked for and its start records. The board row it
/// works holds it (`show --sizes` joins the row's size, else the item keeps the size it was started
/// with); an item with neither falls back to the `#size/` tag in its task, which promote copies from
/// the row. A plan phase or an `After deploy:` item carries no tag, so without the row it went unsized
/// and its lane pick defaulted to the top model (ar-11978). "" for an unsized or XL item: model-lane
/// knows S, M and L.
pub(super) fn size_of(it: &Value) -> &'static str {
    let size = match row_tags::size_word(&key_text(it, "size")) {
        "" => row_tags::size(&key_text(it, "task")),
        s => s,
    };
    match size {
        "S" => "s",
        "M" => "m",
        "L" => "l",
        _ => "",
    }
}

/// What ran the item.
pub(super) struct Run<'a> {
    pub harness: &'a str,
    pub model: &'a str,
    /// A trainee or direct run: its harness:model pair is what the log scores.
    pub paired: bool,
    /// The fleet worker it runs on, empty for this machine.
    pub host: &'a str,
}

/// The lane record of a run, None when it logs none. A trainee or direct run logs under lane trainee
/// (one record per pair, which model-lane score and its send-back read), with the class of the verdict
/// that routed it when one did. A routed start is not an experiment: it logs under the lane model-lane
/// picked, with its harness. A cloud session no verdict routed is no pairing the human picked, and no
/// model of ours ran it. Any other gateway run logs under lane eval: the human picked the pairing, and
/// an experiment must not count against the lane that shares its model. A claude start with no verdict
/// (model-lane failed) logs nothing: it ran on opus, and a broken router never blocks a start.
fn route(run: &Run, verdict: &Value) -> Option<LaneRoute> {
    if run.harness == "claude" {
        return lane_route(verdict, None);
    }
    if run.paired {
        return lane_route(verdict, Some(("trainee", "rule", run.model)));
    }
    if *verdict != Value::Null {
        return lane_route(verdict, None);
    }
    match run.harness {
        "claude-cloud" => None,
        _ => lane_route(verdict, Some(("eval", "human", run.model))),
    }
}

/// Log the started item's pick with model-lane, with the verdict's task class and the headline's area
/// as its role (fleet-bench models --by role reads it for an item no outcome row names a system for),
/// and put the run id on the item as `lane_run`, so the item's close reports the outcome (agent-queue
/// move) and the lane, or a candidate promoted for the class, can demote on evidence. The worker that
/// runs the item gets the run in its own log last: a slow worker never holds up the stamp.
pub(super) fn log(slug: &str, it: &Value, run: &Run, verdict: &Value) {
    let Some(r) = route(run, verdict).filter(|r| !r.lane.is_empty()) else {
        return;
    };
    let task = headline(it);
    let role = RowHead::of(&task).area;
    let harness = match run.harness {
        "claude" => "",
        h => h,
    };
    let mut words = vec!["model-lane", "log", "--item", slug, "--task", &task];
    words.extend(["--lane", &r.lane, "--by", &r.by, "--picked", &r.picked]);
    words.extend(["--ran", run.model]);
    for (flag, v) in [
        ("--harness", harness),
        ("--class", &r.class),
        ("--role", &role),
    ] {
        if !v.is_empty() {
            words.extend([flag, v]);
        }
    }
    let id = sys::read(&words, None);
    if !id.ok() || id.out.is_empty() {
        return loud(&format!(
            "model-lane log failed for queue item {slug}; it runs unrated"
        ));
    }
    let stamps = stamps(&r.lane, &id.out);
    let mut set = vec!["set", slug];
    set.extend(stamps.iter().map(String::as_str));
    if sys::queue_quiet(sys::queue(&set)) != 0 {
        let stamps = stamps.join(" ");
        logline(&format!("could not stamp {stamps} on queue item {slug}"));
    }
    if !run.host.is_empty() {
        log_on_worker(slug, run.host, &words, &id.out);
    }
}

/// The same run, under its id, in the worker's own log. Why: the log reaches a
/// peer only on the store's 15-minute bulk pass (agent.attributes), and a close on the worker before that
/// pass had no run to rate (ar-13252). The union merge brings the two rows together and every reader
/// folds them by id (crate::lane_runs). Carrying the whole log in each start's push instead is the blob
/// growth ar-12658 removed.
fn log_on_worker(slug: &str, host: &str, words: &[&str], id: &str) {
    let secs = WORKER_PULL_SECS.to_string();
    let mut argv = vec!["timeout", &secs];
    argv.extend(words);
    argv.extend(["--id", id]);
    let o = Opt {
        capture_err: true,
        ..Opt::default()
    };
    let r = on_host(host, &argv, &o);
    if !r.ok() {
        let why = r.err.trim().lines().last().unwrap_or("no reason given");
        loud(&format!(
            "model-lane log of run {id} failed on {host} ({why}); a close of queue item {slug} there before the next bulk store sync goes unrated"
        ));
    }
}

/// A lost lane record, said in the journal and to whoever started the item.
fn loud(msg: &str) {
    logline(msg);
    say(TOOL, msg);
}

/// The run id's headers on the item: `lane_run`, which the next start replaces, and for a run logged
/// under lane trainee `trainee_run` too, which stays: an approved diff is landed by a later Claude
/// start, and the close rates the trainee's run by it (agent-queue move, trainee_outcome; ar-11913).
fn stamps(lane: &str, id: &str) -> Vec<String> {
    let mut s = vec![format!("lane_run={id}")];
    if lane == "trainee" {
        s.push(format!("trainee_run={id}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn lane(
        harness: &str,
        paired: bool,
        verdict: &str,
    ) -> Option<(String, String, String, String)> {
        let run = Run {
            harness,
            model: "ran",
            paired,
            host: "",
        };
        let v = json::parse(verdict).unwrap_or(Value::Null);
        route(&run, &v).map(|r| (r.lane, r.by, r.picked, r.class))
    }

    fn rec(l: &str, b: &str, p: &str, c: &str) -> Option<(String, String, String, String)> {
        Some((l.into(), b.into(), p.into(), c.into()))
    }

    const V: &str = r#"{"lane":"sonnet","by":"llm","dispatch_model":"s5","class":"fix/s"}"#;

    fn sized(it: &str) -> &'static str {
        size_of(&json::parse(it).unwrap_or(Value::Null))
    }

    #[test]
    fn the_rows_size_wins_and_the_task_tag_is_the_fallback() {
        // a phase or after-deploy item: no tag in its task, its row sized
        assert_eq!(sized(r#"{"size":"s","task":"check(deploy): run it"}"#), "s");
        assert_eq!(sized(r#"{"size":"M","task":"fix(x): y #size/s"}"#), "m");
        assert_eq!(sized(r#"{"task":"fix(x): y #size/L"}"#), "l");
        assert_eq!(sized(r#"{"size":"","task":"fix(x): y #size/m"}"#), "m");
    }

    #[test]
    fn an_unsized_or_xl_item_has_no_size_for_model_lane() {
        assert_eq!(sized(r#"{"task":"fix(x): y"}"#), "");
        assert_eq!(sized(r#"{"size":"xl","task":"fix(x): y #size/s"}"#), "");
        assert_eq!(sized(r#"{"size":"huge","task":"fix(x): y"}"#), "");
        assert_eq!(sized("null"), "");
    }

    #[test]
    fn a_routed_start_logs_the_lane_model_lane_picked() {
        assert_eq!(
            lane("claude", false, V),
            rec("sonnet", "llm", "s5", "fix/s")
        );
        assert_eq!(lane("codex", false, V), rec("sonnet", "llm", "s5", "fix/s"));
        let own = lane("claude-cloud", false, V);
        assert_eq!(own, rec("sonnet", "llm", "s5", "fix/s"));
    }

    #[test]
    fn a_trainee_pair_logs_under_trainee_with_the_verdicts_class() {
        assert_eq!(lane("nim", true, V), rec("trainee", "rule", "ran", "fix/s"));
        assert_eq!(lane("nim", true, ""), rec("trainee", "rule", "ran", ""));
    }

    /// `log` for a sonnet start of item it-1 on HOST.
    fn logged(host: &str) {
        let run = Run {
            harness: "claude",
            model: "s5",
            paired: false,
            host,
        };
        let it = json::parse(r#"{"task":"fix(menu): sides"}"#).unwrap();
        log("it-1", &it, &run, &json::parse(V).unwrap());
    }

    // ar-13252: ar-13203 closed on its worker 39 s after its start, and its run came there 7 minutes later,
    // with the store's bulk pass. So the start writes it to the worker's own log, after the item's stamp.
    #[test]
    fn a_worker_start_logs_the_run_on_the_worker_too() {
        let s = Script::new();
        s.ok("fleet-host-run", "r1")
            .ok("model-lane log", "r1\n")
            .ok("agent-queue set", "");
        logged("razer");
        let log = s.log();
        assert_eq!(log.len(), 3, "{log:?}");
        assert!(log[0].starts_with("model-lane log --item it-1 "));
        assert_eq!(log[1], "agent-queue set it-1 lane_run=r1");
        let there = log[2].strip_prefix("fleet-host-run razer timeout 60 ");
        assert_eq!(there, Some(format!("{} --id r1", log[0]).as_str()));
    }

    #[test]
    fn a_start_on_this_machine_logs_its_run_once() {
        let s = Script::new();
        s.ok("model-lane log", "r1\n").ok("agent-queue set", "");
        logged("");
        assert_eq!(s.log().len(), 2, "{:?}", s.log());
    }

    #[test]
    fn a_worker_that_cannot_log_the_run_is_said_and_the_item_still_names_it() {
        let s = Script::new();
        s.on("fleet-host-run", 1, "", "model-lane: disk full\n")
            .ok("logger", "")
            .ok("model-lane log", "r1\n")
            .ok("agent-queue set", "");
        logged("razer");
        assert_eq!(s.count("failed on razer (model-lane: disk full)"), 1);
        assert_eq!(s.count("agent-queue set it-1 lane_run=r1"), 1);
    }

    #[test]
    fn a_trainee_run_keeps_its_id_past_the_next_start() {
        assert_eq!(stamps("sonnet", "r1"), ["lane_run=r1"]);
        assert_eq!(stamps("trainee", "t1"), ["lane_run=t1", "trainee_run=t1"]);
    }

    #[test]
    fn a_round_keeps_each_verdict_none_too_by_harness() {
        let dir = std::env::temp_dir().join(format!("lanepick-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str();
        let v = json::parse(V);
        assert_eq!(kept(d, "a", "claude"), None); // not asked yet
        keep(d, "a", "claude", &v);
        keep(d, "b", "claude", &None);
        assert_eq!(kept(d, "a", "claude"), Some(v.clone()));
        assert_eq!(kept(d, "b", "claude"), Some(None)); // asked, no verdict: not asked again
        assert_eq!(kept(d, "a", "codex"), None); // another harness is its own ask
        keep(None, "c", "claude", &v); // no round: nothing kept
        assert_eq!(kept(None, "a", "claude"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn model_lane_is_asked_at_the_floor_the_items_worker_sets() {
        use super::super::stage_worker::tests::{tree, BUILD};
        let asked = |edits: &[(&str, &str, &str)]| {
            let (_dir, script) = tree(edits, BUILD);
            script.ok(
                "agent-queue show",
                r#"{"slug":"x","state":"queued","task":"fix(menu): sides overlap"}"#,
            );
            words("x", "")
        };
        let floor = |edits: &[(&str, &str, &str)]| {
            let w = asked(edits).unwrap();
            let at = w.iter().position(|a| a == "--floor");
            at.map(|i| w[i + 1].clone())
        };
        assert_eq!(floor(&[]).as_deref(), Some("sonnet"));
        let opus = [("builder", "floor", "opus")];
        assert_eq!(floor(&opus).as_deref(), Some("opus"));
        assert_eq!(floor(&[("builder", "floor", "-")]), None);
        // a worker that names its model, or cannot be read, leaves model-lane nothing to pick
        let named = [("builder", "floor", "-"), ("builder", "model", "haiku")];
        assert_eq!(asked(&named), None);
        assert_eq!(asked(&[("builder", "harness", "nope")]), None);
    }

    #[test]
    fn a_start_with_no_verdict_is_an_eval_or_logs_nothing() {
        assert_eq!(lane("opencode", false, ""), rec("eval", "human", "ran", ""));
        assert_eq!(lane("claude", false, ""), None);
        assert_eq!(lane("claude-cloud", false, ""), None);
    }
}
