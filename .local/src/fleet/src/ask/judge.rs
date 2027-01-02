//! The judge verb: score one pending ask by the policy, and record the verdict on it. Shadow
//! only; what answers on the verdict is `due`'s.

use super::delay;
use super::floor;
use super::learn;
use super::sys::{self, fm_drop, fm_set, Env};
use crate::child::{self, Opt};
use crate::store::text::oneline;
use crate::text::cut_bytes;
use agent_core::asks::Ask;
use fleet_base::json;
use std::path::{Path, PathBuf};

/// The exit of a judge that did not run: its budget, or switched off (`agentctl-run`'s own).
fn ex_budget(env: &Env) -> i32 {
    env.ctx.n("EX_BUDGET", 75) as i32
}

pub(crate) fn list(env: &Env, key: &str) -> Vec<String> {
    env.ctx
        .s(key)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

pub(crate) fn strs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// An ask is open when it holds the line `status: pending`, wherever it is in the file
/// (`ask_open`).
pub fn open(a: &Ask) -> bool {
    a.all("status").contains(&"pending")
}

/// The ask's words the judge reads, on one line, for the policy's floors.
pub fn ask_text(a: &Ask) -> String {
    [
        "task",
        "question",
        "context",
        "options",
        "option_notes",
        "recommend_why",
    ]
    .iter()
    .map(|k| format!("{} ", a.get(k)))
    .collect()
}

/// The ask can take another session's question: pending, not parked, a question or gate (an
/// approval and an audit are the human's own review), and no resume command of its own.
pub fn joinable(env: &Env, a: &Ask) -> bool {
    let resume = a.get("resume");
    a.get("status") == "pending"
        && a.get("kind") != "approval"
        && a.get("audit_of").is_empty()
        && (resume.is_empty() || resume == env.ctx.s("REOPEN_RESUME"))
        && !a.parked(env.now().max(0) as u64)
}

/// The pending asks posted before this one that another can join, `- <id> (<project>): <question>`,
/// newest first, at most 30.
pub fn older_asks(env: &Env, ask: &Ask) -> Vec<String> {
    const CAP: usize = 30; // limit(size): the prompt carries a few dozen asks to join, not a queue
    let mut rows: Vec<String> = learn::all(env)
        .iter()
        .filter(|g| {
            open(g)
                && g.get("id") != ask.get("id")
                && g.get("created") < ask.get("created")
                && joinable(env, g)
        })
        .map(|g| {
            format!(
                "{}\t- {} ({}): {}",
                g.get("created"),
                g.get("id"),
                g.get("project"),
                g.get("question")
            )
        })
        .collect();
    rows.sort();
    rows.reverse();
    rows.into_iter()
        .take(CAP)
        .map(|r| r.split_once('\t').map_or(r.clone(), |(_, t)| t.to_string()))
        .collect()
}

/// The verdict on the ask, with any more of the verdict's pairs ahead of it, in one write. A judge
/// the guard ends between writes would leave `judge` set with no `judge_rule`, which the guard reads
/// as a verdict and nothing answers.
pub fn record(
    env: &Env,
    file: &Path,
    judge: &str,
    rule: &str,
    reason: &str,
    call: &str,
    more: &[(&str, &str)],
) {
    let reason = oneline(reason);
    let at = env.now_iso();
    let mut kv: Vec<(&str, &str)> = more.to_vec();
    kv.push(("judge", judge));
    if !rule.is_empty() {
        kv.push(("judge_rule", rule));
    }
    kv.push(("judge_reason", &reason));
    if !call.is_empty() {
        kv.push(("judge_call", call));
    }
    kv.push(("judged_at", &at));
    fm_set(file, &kv);
    env.changed();
}

/// The ask's verdict keys that hold a value, one `key<TAB>value` a line.
pub fn verdict_text(env: &Env, a: &Ask) -> String {
    list(env, "VERDICT_KEYS")
        .iter()
        .filter(|k| !a.get(k).is_empty())
        .map(|k| format!("{k}\t{}\n", a.get(k)))
        .collect()
}

/// The verdict's keys, saved to `<file>.first` before a second judge pass replaces them.
pub fn verdict_save(env: &Env, file: &Path) {
    let first = first_of(file);
    agent_core::files::report_write(
        &first,
        std::fs::write(&first, verdict_text(env, &env.ask(file))),
    );
}

/// Replace the ask's verdict with `saved`, lines as `verdict_text` writes them.
pub fn verdict_put(env: &Env, file: &Path, saved: &str) {
    let kv: Vec<(&str, &str)> = saved.lines().filter_map(|l| l.split_once('\t')).collect();
    let keys = list(env, "VERDICT_KEYS");
    fm_drop(file, &strs(&keys));
    if !kv.is_empty() {
        fm_set(file, &kv);
    }
    env.changed();
}

/// Put the saved verdict back.
pub fn verdict_restore(env: &Env, file: &Path) {
    verdict_put(
        env,
        file,
        &std::fs::read_to_string(first_of(file)).unwrap_or_default(),
    );
}

pub fn first_of(file: &Path) -> PathBuf {
    let mut p = file.as_os_str().to_owned();
    p.push(".first");
    PathBuf::from(p)
}

/// The reason an ask's judge call timed out; `again` for the second try.
pub fn timed_out_reason(env: &Env, again: bool) -> String {
    format!(
        "{}{}s{}",
        env.ctx.s("TIMED_OUT"),
        env.ctx.s("AGENT_ASK_JUDGE_TIMEOUT"),
        if again { env.ctx.s("AGAIN") } else { "" }
    )
}

/// What mem0 and the ask's project lessons already hold on its question, one `- <source>: <text>`
/// line each, at most 8, 300 characters each; empty when neither has a hit or can be read.
pub fn human_said(env: &Env, ask: &Ask) -> String {
    let q = format!("{} {}", ask.get("question"), ask.get("context"));
    let mut lines: Vec<String> = Vec::new();
    let mem0 = env.ctx.s("AGENT_ASK_MEM0_CMD");
    let hits = if mem0.is_empty() {
        sys::mem0(
            &["search", "-n", "3", "--", &q],
            &Opt {
                env: &[("MEM0_TRIES", "1"), ("MEM0_TIMEOUT", "5")],
                ..Opt::quiet()
            },
        )
    } else {
        child::run(&sys::with(mem0, &[&q]), &Opt::quiet())
    };
    let floor = env.ctx.s("AGENT_ASK_MEM0_FLOOR");
    match floor.trim().parse::<f64>() {
        Ok(floor) => lines.extend(mem0_hits(&hits.out, floor)),
        Err(_) => eprintln!(
            "agent-ask: AGENT_ASK_MEM0_FLOOR '{floor}' is not a number; mem0 hits skipped"
        ),
    }
    let lf = format!(
        "{}/{}.md",
        env.ctx.s("AGENT_ASK_LESSONS_DIR"),
        ask.get("project")
    );
    if std::fs::File::open(&lf).is_ok() {
        let r = child::run(
            &sys::with(
                env.ctx.s("AGENT_ASK_LESSONS_CMD"),
                &["pick", "-n", "3", "--matched", &lf, &q],
            ),
            &Opt::quiet(),
        );
        lines.extend(r.out.lines().filter_map(|l| {
            let rest = l.strip_prefix("- ")?.trim_start_matches(' ');
            (!rest.is_empty()).then(|| format!("- lesson: {rest}"))
        }));
    }
    const LINES: usize = 8; // mechanism: the prompt carries a few hits, not a corpus
    const WIDTH: usize = 300; // mechanism: the prompt carries a hit's first words, not its whole text
    lines
        .iter()
        .take(LINES)
        .map(|l| l.chars().take(WIDTH).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `- mem0: <text>` lines of `mem0 search` output (`id<TAB>score<TAB>text`) whose score is at
/// or above `floor`; a line with no parseable score is dropped.
fn mem0_hits(out: &str, floor: f64) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let mut col = l.splitn(3, '\t');
            let (_, score, text) = (col.next()?, col.next()?, col.next()?);
            (score.trim().parse::<f64>().ok()? >= floor).then(|| format!("- mem0: {text}"))
        })
        .collect()
}

/// A verdict string as `jq -r` prints it.
fn field(v: &json::Value, key: &str) -> String {
    v.get(key).map(json::Value::text).unwrap_or_default()
}

/// The floor name an ask names that sends it to the human with no model call, if any: the judge's
/// own authority, or words that set one. One that could take the human's work off the queue is
/// judged: only an answer that would is held for them (`decide`).
fn floor(env: &Env, text: &str, file: &Path) -> Option<String> {
    floor::human_floor(env, text, None, None).or_else(|| floor::sets_words_of(file))
}

/// `agent-ask judge <id>`: what the answer judge would do with this ask, recorded on it. Runs
/// once per pending ask; an approval is the human's without a model call. `said` is what the
/// human already said, when a caller has it (the second pass of a human fact).
pub fn judge(env: &Env, id: &str, said: Option<String>) -> i32 {
    if id.is_empty() {
        eprintln!("usage: agent-ask judge <id>");
        return 2;
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return 1;
    };
    let ask = env.ask(&f);
    // A pending ask is scored every time: a verdict made under an older policy must not pin it. An
    // answered one keeps the verdict judge-eval scores it on.
    if ask.get("status") != "pending" {
        eprintln!(
            "agent-ask: {id} is {}; only a pending ask is judged",
            ask.get("status")
        );
        return 1;
    }
    if let Some(rc) = settled_without_call(env, &f, &ask, id) {
        return rc;
    }
    let mut said_in = said.unwrap_or_default();
    // An ask once judged with what the human already said is judged with it on every pass, in one call.
    if said_in.is_empty() && !ask.get("judge_human_said").is_empty() {
        said_in = human_said(env, &ask);
    }
    let precedents = match precedents_for(env, &f, &ask) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    // What can settle the ask with no human (policy, Settled already): the older asks still waiting,
    // one of which may be this same question.
    let older = older_asks(env, &ask).join("\n");
    let prompt = prompt_of(&ask, &precedents, &older, &said_in);
    let cid = crate::calls::new_id();
    let out = match call_model(env, &f, id, &prompt, &cid) {
        Ok(out) => out,
        Err(rc) => return rc,
    };
    let Some(verdict) = derive(&out) else {
        let why = format!("the reply had no verdict: {}", cut_bytes(&out, 200));
        record(env, &f, "error", "", &why, &cid, &[]);
        eprintln!("agent-ask: no judge verdict for {id}");
        return 1;
    };
    let d = decide(env, &f, &ask, &verdict, (&said_in, &precedents));
    let more: Vec<(&str, &str)> = d.kv.iter().map(|(k, v)| (*k, v.as_str())).collect();
    record(env, &f, &d.call, &d.rule, &d.reason, &cid, &more);
    if human_approval(&ask).is_none()
        && said_in.is_empty()
        && d.call == "human"
        && d.kind == "human_fact"
    {
        second_look(env, &f, id);
    }
    0
}

/// The precedents the prompt carries, up to the judge conf's PRECEDENTS; a cap that cannot be
/// read records an error verdict and ends the call with its exit.
fn precedents_for(env: &Env, f: &Path, ask: &Ask) -> Result<String, i32> {
    let cap = precedents_cap();
    let created = ask.get("created");
    let Some(cap) = cap.filter(|_| !created.is_empty()) else {
        let why = "the precedents could not be read (PRECEDENTS in ask-judge.conf)";
        record(env, f, "error", "", why, "", &[]);
        return Err(1);
    };
    Ok(learn::precedents(env, created, cap).join("\n"))
}

/// The PRECEDENTS line of the judge's runner conf (ask-judge.conf) as a count; a value that cannot
/// be read is said and is None.
pub(crate) fn precedents_cap() -> Option<usize> {
    agent_core::conf::runner_value("ask-judge", "PRECEDENTS")
        .and_then(|c| {
            c.trim()
                .parse::<usize>()
                .map_err(|_| format!("PRECEDENTS in ask-judge.conf is {c:?}, not a count"))
        })
        .map_err(|e| eprintln!("agent-ask: {e}"))
        .ok()
}

/// The reply is the schema's one object (SCHEMA in the agent's conf); anything else is no verdict.
fn derive(out: &str) -> Option<json::Value> {
    crate::judge::derive(out)
}

/// The asks the judge needs no model call for: an approval it left to the human once levelled, a floor name, or a switched-off judge.
/// Its exit when it ended the judge; None after it dropped the old verdict, to go on to the call.
fn settled_without_call(env: &Env, f: &Path, ask: &Ask, id: &str) -> Option<i32> {
    let verdict_fields = list(env, "VERDICT_FIELDS");
    let approval = human_approval(ask).is_some();
    if approval_unscored(env, f, ask) {
        return Some(0);
    }
    // An ask naming the judge's own authority is the human's, judged again too, and so is one that
    // carries set:.
    if let Some(floor) = floor(env, &ask_text(ask), f) {
        fm_drop(f, &strs(&verdict_fields));
        record(
            env,
            f,
            "human",
            "gate",
            &format!("the ask {floor}; not sent to the judge"),
            "",
            &[],
        );
        return Some(0);
    }
    // A switched-off judge makes no call: the verdict the ask already has stands, and nothing is
    // dropped. The two rules above need no call and apply either way.
    if env.runner_off("ask-judge") {
        if approval {
            approval_judge_off(env, f, ask);
            return Some(0);
        }
        eprintln!("agent-ask: judge is off for {id} (runner.ask-judge.ENABLED is not yes); its verdict stands (agentctl enable ask-judge)");
        return Some(ex_budget(env));
    }
    fm_drop(f, &strs(&verdict_fields));
    None
}

/// An approval that needs no model call: one the judge left to the human stays theirs, its level too, on
/// every later pass, as its text does not change and what reads it may take only the human's answer
/// (an ask from before `human_yes` carries no flag to say so); and a runner's own promotion ask (judge-eval: the judge's authority) is
/// never levelled, whatever the policy's floor list says. True when it ended the judge.
fn approval_unscored(env: &Env, f: &Path, ask: &Ask) -> bool {
    if ask.get("kind") != "approval" {
        return false;
    }
    if ask.get("judge") == "human" && !ask.get("judge_level").is_empty() {
        return true;
    }
    if ask.get("agent") != "judge-eval" {
        return false;
    }
    fm_drop(f, &strs(&list(env, "VERDICT_FIELDS")));
    record(
        env,
        f,
        "human",
        "gate",
        "the judge's own authority is the human's, and is not levelled",
        "",
        &[],
    );
    true
}

/// With the judge off a human's approval keeps the verdict it has, its level too; one never judged is
/// recorded human with no level.
fn approval_judge_off(env: &Env, f: &Path, ask: &Ask) {
    if ask.get("judge").is_empty() {
        record(
            env,
            f,
            "human",
            "gate",
            "this approval is the human's; the judge is off, so it has no level",
            "",
            &[],
        );
    }
}

fn prompt_of(ask: &Ask, precedents: &str, older: &str, said_in: &str) -> String {
    let mut prompt = format!(
        "## The ask\n\nproject: {}\nagent: {}\ntask: {}\nquestion: {}\ncontext: {}\noptions: {}\noption_notes: {}\nrecommend: {}\nrecommend_why: {}\n",
        ask.get("project"),
        ask.get("agent"),
        ask.get("task"),
        ask.get("question"),
        ask.get("context"),
        ask.get("options"),
        ask.get("option_notes"),
        ask.get("recommend"),
        ask.get("recommend_why"),
    );
    for (title, body) in [
        ("Past disagreements", precedents),
        ("Older pending asks", older),
        ("What the human already said", said_in),
    ] {
        if !body.is_empty() {
            prompt.push_str(&format!("\n## {title}\n\n{body}\n"));
        }
    }
    prompt.push_str("\n## Answer\n\nReturn the verdict in the structured output.");
    prompt
}

/// The model call, in an empty directory (from inside a repo, that repo's Stop hook would answer
/// instead). Its reply, or the exit the judge ends with: a budget stop is no verdict (the ask reads
/// not judged, stays the human's, and the next sweep asks again; no error for judge_errors to
/// count), and a failed call is an error verdict.
fn call_model(env: &Env, f: &Path, id: &str, prompt: &str, cid: &str) -> Result<String, i32> {
    let wd = std::env::temp_dir().join(format!(
        "agent-ask-judge-{}-{}",
        std::process::id(),
        env.now()
    ));
    let _ = std::fs::create_dir_all(&wd);
    let r = child::run(
        &sys::with(env.ctx.s("AGENT_ASK_JUDGE_CMD"), &["-p", prompt]),
        &Opt {
            cwd: Some(&wd),
            capture_err: true,
            env: &[("AGENTCTL_CALL_ID", cid)],
            ..Opt::default()
        },
    );
    let _ = std::fs::remove_dir_all(&wd);
    if r.code == ex_budget(env) {
        fm_drop(f, &["judge", "judge_reason", "judged_at"]);
        env.changed();
        eprintln!("agent-ask: judge stopped at its budget for {id}");
        return Err(r.code);
    }
    if r.code != 0 {
        record(
            env,
            f,
            "error",
            "",
            &format!("call failed (exit {}): {}", r.code, cut_bytes(&r.err, 200)),
            cid,
            &[],
        );
        eprintln!("agent-ask: judge call failed for {id}");
        return Err(1);
    }
    Ok(r.out.trim_end_matches('\n').to_string())
}

/// What the verdict decides: the call, the rule, the ask's type, and the fields it adds.
struct Decided {
    call: String,
    rule: String,
    reason: String,
    kind: String,
    kv: Vec<(&'static str, String)>,
}

/// Why no judge answers approval `ask`, which is then scored for its level only; `None` on one
/// judged as a question is, and on any other kind. `human_yes` is the poster's word that what reads
/// the answer takes the human's alone: a judge's yes there would leave a PR unmerged or an item
/// asking again on every pass.
pub(crate) fn human_approval(ask: &Ask) -> Option<&'static str> {
    if ask.get("kind") != "approval" {
        None
    } else if ask.get("human_yes") == "yes" {
        Some("only the human's own yes is acted on")
    } else if !super::route::named_capabilities(ask.get("context")).is_empty() {
        Some("the act it names is the human's alone")
    } else if !ask.get("audit_of").is_empty() {
        Some("an audit is the human's own review")
    } else if ask.get("recommend").is_empty() {
        Some("an approval with no recommendation is the human's")
    } else {
        None
    }
}

/// The call and the rule the verdict gives before the floor looks at it: a human's approval
/// (`human_approval`) is never answered, only scored, under the gate rule, or under takes-away,
/// which keeps its `judge_human_only` and keeps `batch --take` off it. Any other approval takes its
/// recommendation or stays the human's: the judge never gives one an answer of its own. An ask whose
/// past decision `yields` (`past_yields`) takes its recommendation under its type.
fn first_call(ask: &Ask, v: &dyn Fn(&str) -> String, yields: bool) -> (String, String) {
    let (rule, answer) = (v("rule"), v("answer"));
    let humans = || -> (String, String) {
        let kept = if rule == "takes-away" {
            rule.as_str()
        } else {
            "gate"
        };
        ("human".into(), kept.into())
    };
    if human_approval(ask).is_some() {
        return humans();
    }
    if v("answerable") != "true" {
        if yields {
            return ("take-recommend".into(), v("type"));
        }
        return ("human".into(), rule);
    }
    if ask.get("kind") == "approval" && !answer.is_empty() && answer != ask.get("recommend") {
        humans()
    } else if !answer.is_empty() {
        (format!("answer:{}", oneline(&answer)), rule)
    } else if !ask.get("recommend").is_empty() {
        ("take-recommend".into(), rule)
    } else {
        // nothing to take: no recommendation and no answer of its own
        ("human".into(), "grounded".into())
    }
}

/// Whether an ask held only by what the human decided before takes its recommendation: the judge
/// has no other answer of its own, no quote names a listed disagreement (the human turned this very
/// choice down, so they pick again), and the ask's type is `live`. With no live cell nobody could
/// answer it, as an agent may not (`answer::agent_refused`), so it stays the human's.
fn past_yields(
    ask: &Ask,
    v: &dyn Fn(&str) -> String,
    precedents: &str,
    live: &dyn Fn() -> bool,
) -> bool {
    let (said, rec, answer) = (v("past_said"), ask.get("recommend"), v("answer"));
    let turned_down = || {
        let mut ids = precedents.lines().filter_map(|l| l.split(' ').next());
        ids.any(|id| has_word(&said, id))
    };
    !said.is_empty()
        && !rec.is_empty()
        && (answer.is_empty() || answer == rec)
        && !turned_down()
        && live()
}

/// The level: the judge's widest rating, raised to fleet by a policy floor name. The third
/// field says a floor raised it, which judge-eval counts per cell.
fn level_of(env: &Env, ask: &Ask, v: &dyn Fn(&str) -> String) -> (String, String, bool) {
    let (level, lev_ev) = (v("level"), v("level_evidence"));
    if level == "self" || level == "repo" {
        let policy = env.ctx.conf("PROMPT", "");
        if let Some(floor) = crate::judge::floor_hit(&policy, &ask_text(ask), &["Fleet floor"]) {
            return ("fleet".into(), format!("the ask names {floor}"), true);
        }
    }
    (level, lev_ev, false)
}

/// The human-stop flag beside the level (external, takes-away, or not reversible), never a level.
fn human_only_kv(v: &dyn Fn(&str) -> String) -> Vec<(&'static str, String)> {
    if v("human_only") != "true" {
        return Vec::new();
    }
    vec![
        ("judge_human_only", "true".into()),
        (
            "judge_human_only_evidence",
            oneline(&v("human_only_evidence")),
        ),
    ]
}

/// The answer a call would give: the recommendation it takes, or its own answer.
fn given_of(ask: &Ask, call: &str) -> String {
    match call {
        "take-recommend" => ask.get("recommend").to_string(),
        c => c.strip_prefix("answer:").unwrap_or("").to_string(),
    }
}

/// `judge_human_said`: how many lines of what the human already said the judge read. A pass with
/// none (a mem0 search that failed or found nothing) writes nothing, so an earlier count stays and
/// `judge` reads it to search again on the next pass.
fn said_kv(said_in: &str) -> Option<(&'static str, String)> {
    if said_in.is_empty() {
        return None;
    }
    let n = said_in.lines().filter(|l| l.starts_with("- ")).count();
    Some(("judge_human_said", format!("{n} lines")))
}

/// An answer that is a person's act is no judge answer: the pick would record "answered" while
/// nobody acts (ar-7895: IQ1JIc and hsMjVe, "you merge it by hand", took the recommendation).
/// Decided in code, whatever type the model gave the ask: the met list with `knowledge`, the
/// option's meaning as the evidence, and the reason, when `given` needs a person.
fn person_hold(
    ask: &Ask,
    given: &str,
    met: &str,
    reason: &str,
) -> Option<(String, String, String)> {
    let note = person_option_note(ask, given)?;
    Some((
        format!("{met} knowledge").trim_start().to_string(),
        note,
        format!("the option picked needs a person to act, which the judge cannot do for them (the model said: {reason})"),
    ))
}

/// `input` is what the prompt carried: what the human already said, and the past disagreements.
fn decide(env: &Env, f: &Path, ask: &Ask, verdict: &json::Value, input: (&str, &str)) -> Decided {
    let (said_in, precedents) = input;
    let v = |k: &str| field(verdict, k);
    let approval = human_approval(ask).is_some();
    let (level, lev_ev, raised) = level_of(env, ask, &v);
    let live = || delay::answers(&delay::live(env), ask, &v("type"), &level);
    let yields = past_yields(ask, &v, precedents, &live);
    let (mut call, mut rule) = first_call(ask, &v, yields);
    let mut reason = v("reason");
    // The answer the call would give, held for the human when it takes their work off the queue.
    // judge_held_answer names it, so an agent may still give an answer that drops nothing.
    let given = given_of(ask, &call);
    let mut kv: Vec<(&'static str, String)> = Vec::new();
    if call != "human" {
        if let Some(floor) = floor::human_cancel(env, f, Some(&given)) {
            call = "human".into();
            rule = "gate".into();
            kv.push(("judge_held_answer", oneline(&given)));
            reason = format!(
                "its answer {given} could take {floor} off the queue, work the human asked for"
            );
        }
    }
    let (mut met, mut evidence) = (v("met"), v("evidence"));
    if let Some((r, h)) = (call != "human")
        .then(|| guard_hold(ask, &given, &met, &reason))
        .flatten()
    {
        (call, rule) = ("human".into(), r.into());
        (met, evidence, reason) = h;
    }
    kv.extend([
        ("judge_type", oneline(&v("type"))),
        ("judge_met", oneline(&met)),
        ("judge_evidence", oneline(&evidence)),
    ]);
    kv.push(("judge_level", level));
    kv.push(("judge_level_evidence", oneline(&lev_ev)));
    kv.push(("judge_level_raised", raised.to_string()));
    kv.extend(human_only_kv(&v));
    let settled = if approval {
        String::new()
    } else {
        v("settled_by")
    };
    if !settled.is_empty() {
        kv.push(("judge_settled_by", oneline(&settled)));
    }
    kv.extend(said_kv(said_in));
    if let Some(why) = human_approval(ask) {
        reason = format!("{why}; scored for its level only: {reason}");
    }
    Decided {
        call,
        rule,
        reason,
        kind: v("type"),
        kv,
    }
}

/// The deterministic holds after the model's call: the rule each records and its (met, evidence, reason).
fn guard_hold(
    ask: &Ask,
    given: &str,
    met: &str,
    reason: &str,
) -> Option<(&'static str, (String, String, String))> {
    person_hold(ask, given, met, reason)
        .map(|h| ("knowledge", h))
        .or_else(|| stale_wait(ask, given, met, reason).map(|h| ("grounded", h)))
}

/// The line fleet-triage's spent ask puts before the watch's own output (asks.rs `watch_now`).
const WATCH_NOW: &str = "What the watch says now:";
/// What asks.rs `watch_now` prints for a red whose watch has no output to quote.
const NO_OUTPUT: &str = "(no watch output)";

/// A `wait` on a triage red rests on the watch's output now, never on the owner's note of a past
/// cause (ar-9015: Kl5TLG answered wait from a paused schedule of 11-29 while the watch's run was a
/// real failure, and triage was silent for 7 days). An ask that carries no output from the watch
/// (none printed, or an ask posted before the line existed) gives the judge nothing current to
/// ground a wait on, so it is the human's. The code covers that missing case only; whether the output shows a
/// failure is the model's read, under policy.md.
fn stale_wait(ask: &Ask, given: &str, met: &str, reason: &str) -> Option<(String, String, String)> {
    if !ask.get("blocker").starts_with("fleet-bench/triage:") {
        return None;
    }
    let waits = ask
        .options()
        .into_iter()
        .any(|o| o.eq_ignore_ascii_case("wait") && has_word(given, o));
    if !waits {
        return None;
    }
    let now = ask
        .get("context")
        .split_once(WATCH_NOW)
        .map(|(_, t)| t.trim())
        .unwrap_or("");
    if !now.is_empty() && !now.starts_with(NO_OUTPUT) {
        return None;
    }
    Some((
        met.split_whitespace()
            .filter(|m| *m != "grounded")
            .collect::<Vec<_>>()
            .join(" "),
        format!("{WATCH_NOW} {}", if now.is_empty() { "(absent)" } else { now }),
        format!("a wait on a triage red needs the watch's output now to rest on, and the ask has none (the model said: {reason})"),
    ))
}

/// Words that say a person must act, matched as whole words: an option that needs one is the
/// human's. It errs toward the human, as a false hit costs one answer and a miss records
/// "answered" with nobody acting. "i ran" is an option written in the human's voice ("I ran both
/// commands", ar-12408: YpKBkG, hW9gIb).
const PERSON_ACT: [&str; 6] = [
    "you",
    "yourself",
    "the human",
    "manually",
    "by hand",
    "i ran",
];

/// Words that open a clause saying when, not what: a person word right after one is a later act
/// the option waits for, not one it asks ("the 51 stay marked running until you resume the fleet",
/// ar-12408: rwtAzu was held for the human on that "you"). Only that word is passed over, so "once
/// CI is green, you merge it" still asks an act.
const WHEN_WORDS: [&str; 8] = [
    "until", "once", "when", "whenever", "after", "before", "unless", "while",
];

/// `word` stands in `hay` as a whole word, case folded (`grep -iw`).
fn has_word(hay: &str, word: &str) -> bool {
    let (hay, word) = (hay.to_lowercase(), word.to_lowercase());
    !word.is_empty() && word_at(&hay, &word).next().is_some()
}

/// The byte offsets of each whole-word `word` in `hay`, both already case folded.
fn word_at<'a>(hay: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    hay.match_indices(word)
        .filter(move |(i, m)| {
            edge(hay[..*i].chars().next_back()) && edge(hay[i + m.len()..].chars().next())
        })
        .map(|(i, _)| i)
}

/// A `PERSON_ACT` word stands in `text` with no `WHEN_WORDS` word right before it.
fn person_act(text: &str) -> bool {
    let lc = text.to_lowercase();
    PERSON_ACT.iter().any(|w| {
        word_at(&lc, w).any(|i| {
            let before = lc[..i].split_whitespace().next_back().unwrap_or("");
            !WHEN_WORDS.contains(&before)
        })
    })
}

/// The meaning `choice` picks opens with a person's act ("you run ...", "I ran ...", "the human
/// ...") or says it is done by hand: stricter than `person_option_note`, which also holds for a
/// person word inside a clause ("60s, so you can see fresh data"). Post refuses or routes an ask
/// on this one, so a decision that merely names the human is never cancelled (ar-12408).
pub(crate) fn person_led(ask: &Ask, choice: &str) -> bool {
    person_option_note(ask, choice).is_some_and(|note| {
        let lc = note.trim().to_lowercase();
        ["you ", "i ran", "the human "]
            .iter()
            .any(|p| lc.starts_with(p))
            || ["by hand", "manually", "yourself"]
                .iter()
                .any(|w| has_word(&lc, w))
    })
}

/// The meaning of what `choice` picks, when it says a person must act. `choice` is an option
/// label, a sentence that names one, or an option's meaning; each option it names is read by its
/// `option_notes` meaning (its label with none), and any choice that is not exactly a label or a
/// meaning is read as it stands too, so a sentence that names a short label ("a") is still read.
pub(crate) fn person_option_note(ask: &Ask, choice: &str) -> Option<String> {
    if choice.is_empty() {
        return None;
    }
    let notes = ask.notes();
    let lc = choice.to_lowercase();
    let mut exact = false;
    for (i, opt) in ask.options().into_iter().enumerate() {
        let note = notes
            .get(i)
            .copied()
            .filter(|n| !n.is_empty())
            .unwrap_or(opt);
        let is = opt.to_lowercase() == lc || note.to_lowercase() == lc;
        exact |= is;
        if (is || has_word(choice, opt)) && person_act(note) {
            return Some(note.to_string());
        }
    }
    (!exact && person_act(choice)).then(|| choice.to_string())
}

/// A human fact the human may already have told: judged once more with what mem0 and the
/// project's lessons hold on it. The second verdict replaces the first; a second call that fails,
/// or that the guard ends, leaves the first as it was (`<file>.first`).
fn second_look(env: &Env, f: &Path, id: &str) {
    let said = human_said(env, &env.ask(f));
    if said.is_empty() {
        return;
    }
    verdict_save(env, f);
    if judge(env, id, Some(said)) != 0 && env.ask(f).get("status") == "pending" {
        verdict_restore(env, f);
    }
    let _ = std::fs::remove_file(first_of(f));
}

/// Judge the ask behind AGENT_ASK_JUDGE_TIMEOUT, as `timeout` runs it, and put the first verdict
/// back when the guard ends the second pass; a guard that ends the only pass records the timeout
/// as an error verdict. The exit of the call.
pub fn guarded(env: &Env, file: &Path, reason: &str) -> i32 {
    let first = first_of(file);
    let _ = std::fs::remove_file(&first);
    // A switched-off judge keeps its verdict (judge returns before it drops anything); otherwise the
    // old verdict goes first, since judge keeps `judge` until it writes the next one.
    if !env.runner_off("ask-judge") {
        fm_drop(file, &["judge", "judge_reason", "judged_at"]);
    }
    let id = env.ask(file).get("id").to_string();
    let exe = fleet_base::checkout::own_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "agent-ask".into());
    let guard = env.ctx.s("AGENT_ASK_JUDGE_TIMEOUT");
    let kill = format!("--kill-after={}", env.ctx.n("JUDGE_KILL_WAIT", 5));
    let r = child::run(
        &["timeout", &kill, guard, &exe, "store", "judge", "--", &id],
        &Opt {
            quiet: true,
            mute: true,
            ..Opt::default()
        },
    );
    if matches!(r.code, 124 | 137) {
        let ask = env.ask(file);
        if first.exists() && ask.get("status") == "pending" {
            verdict_restore(env, file);
        } else if ask.get("judge").is_empty() {
            record(env, file, "error", "", reason, "", &[]);
        }
    }
    let _ = std::fs::remove_file(&first);
    r.code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_text_is_its_judged_fields_each_followed_by_a_space() {
        let a = Ask::parse("task: t\nquestion: q\nrecommend_why: w\nother: x\n");
        assert_eq!(ask_text(&a), "t q    w ");
    }

    #[test]
    fn an_approval_is_the_humans_under_gate_unless_it_takes_something_away() {
        let ask = Ask::parse("kind: approval\nrecommend: yes\nhuman_yes: yes\n");
        for (rule, kept) in [
            ("takes-away", "takes-away"),
            ("fleet-scope", "gate"),
            ("ship_deploy", "gate"),
        ] {
            let v = |k: &str| {
                if k == "rule" {
                    rule.into()
                } else {
                    "true".into()
                }
            };
            assert_eq!(first_call(&ask, &v, true), ("human".into(), kept.into()));
            // One judged as a question is keeps the same rule when the judge's pick ("true") is not its recommendation.
            let judged = Ask::parse("kind: approval\nrecommend: yes\n");
            assert_eq!(
                first_call(&judged, &v, false),
                ("human".into(), kept.into())
            );
        }
    }

    #[test]
    fn a_question_takes_the_judges_answer_then_the_recommendation_and_else_stays_the_humans() {
        let call = |ask: &str, answerable: &str, answer: &str| {
            let v = |k: &str| match k {
                "rule" => "t".to_string(),
                "answerable" => answerable.to_string(),
                "answer" => answer.to_string(),
                _ => String::new(),
            };
            first_call(&Ask::parse(ask), &v, false)
        };
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        let rec = "recommend: yes\n";
        assert_eq!(call(rec, "true", "no"), t("answer:no", "t"));
        assert_eq!(call(rec, "true", ""), t("take-recommend", "t"));
        assert_eq!(call("", "true", ""), t("human", "grounded"));
        assert_eq!(call(rec, "false", "no"), t("human", "t"));
    }

    #[test]
    fn an_ask_held_only_by_a_past_decision_takes_its_recommendation_under_its_type() {
        let call = |yields: bool| {
            let v = |k: &str| match k {
                "rule" => "against-precedent".to_string(),
                "answerable" => "false".to_string(),
                "type" => "ship_deploy".to_string(),
                _ => String::new(),
            };
            first_call(&Ask::parse("recommend: yes\n"), &v, yields)
        };
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(call(true), t("take-recommend", "ship_deploy"));
        assert_eq!(call(false), t("human", "against-precedent"));
    }

    #[test]
    fn a_past_decision_yields_once_and_never_over_a_listed_refusal_or_a_type_not_live() {
        let yields = |ask: &str, said: &str, answer: &str, live: bool| {
            let v = |k: &str| match k {
                "past_said" => said.to_string(),
                "answer" => answer.to_string(),
                _ => String::new(),
            };
            let listed =
                "P4 (demo): move it? | recommended: yes | the human chose: no\nQ7 (demo): x";
            past_yields(&Ask::parse(ask), &v, listed, &|| live)
        };
        let (rec, said) = ("recommend: yes\n", "the human kept it on 12-01");
        assert!(yields(rec, said, "", true));
        assert!(yields(rec, said, "yes", true));
        assert!(!yields(rec, said, "no", true));
        assert!(!yields("", said, "", true));
        assert!(!yields(rec, "", "", true));
        assert!(!yields(rec, said, "", false));
        assert!(!yields(rec, "kept; P4: the human chose no", "", true));
        assert!(!yields(rec, "(Q7)", "", true));
    }

    #[test]
    fn open_reads_a_pending_line_anywhere() {
        assert!(open(&Ask::parse("id: a\nstatus: pending\n")));
        assert!(!open(&Ask::parse("id: a\nstatus: answered\n")));
    }

    #[test]
    fn a_person_word_counts_only_as_a_whole_word() {
        assert!(person_act("then you merge it"));
        assert!(person_act("merge audio PR 21 By Hand"));
        assert!(person_act("the human merges PR 21"));
        assert!(!person_act("agent-land merges it through the handler"));
        assert!(!person_act("your branch, youth"));
        assert!(person_act("I ran both commands"));
        assert!(!person_act("Irani ran it"));
    }

    #[test]
    fn a_person_word_in_a_when_clause_is_no_act_the_option_asks() {
        // rwtAzu (ar-12408): leaving needs nobody; the resume is a later act it waits for
        assert!(!person_act(
            "the 51 stay marked running and the board keeps showing 52 until you resume the fleet"
        ));
        assert!(!person_act("merge it once you approve"));
        assert!(person_act("you merge it once checks pass"));
        assert!(person_act("wait a day, then you decide"));
        // a leading or waiting when-clause still leaves the act the option asks
        assert!(person_act("Once CI is green, you merge PR 21"));
        assert!(person_act("After the checks pass you merge it"));
        assert!(person_act("wait until CI is green, then you merge"));
        assert!(person_act("Untilled field, you ok"));
    }

    #[test]
    fn a_person_led_meaning_opens_with_the_act() {
        let a = Ask::parse("options: a|b|c|d\noption_notes: you run the merge command now|I ran both commands|60s, so you can see fresh data|merge it by hand\n");
        assert!(person_led(&a, "a"));
        assert!(person_led(&a, "b"));
        assert!(!person_led(&a, "c"));
        assert!(person_led(&a, "d"));
        assert!(person_option_note(&a, "c").is_some());
    }

    #[test]
    fn a_picked_option_is_read_by_its_meaning() {
        let a = Ask::parse(
            "options: a|b\noption_notes: you merge PR 14 on Forgejo|add a CI workflow\n",
        );
        assert_eq!(
            person_option_note(&a, "a").as_deref(),
            Some("you merge PR 14 on Forgejo")
        );
        assert_eq!(person_option_note(&a, "b"), None);
        assert_eq!(person_option_note(&a, ""), None);
    }

    #[test]
    fn a_sentence_naming_an_option_or_none_is_read_too() {
        let a = Ask::parse(
            "options: merge|close\noption_notes: the human merges PR 21|agent-land closes PR 21\n",
        );
        assert!(person_option_note(&a, "merge it, close is worse").is_some());
        assert_eq!(person_option_note(&a, "close it"), None);
        assert_eq!(
            person_option_note(&a, "wait, then you decide").as_deref(),
            Some("wait, then you decide")
        );
        assert_eq!(person_option_note(&a, "wait a day"), None);
        // A sentence that names a label whose meaning needs no person is still read itself.
        let b = Ask::parse("options: a|b\noption_notes: agent-land merges|agent-land closes\n");
        assert!(person_option_note(&b, "wait a day, then you decide").is_some());
        assert_eq!(person_option_note(&b, "a"), None);
    }

    #[test]
    fn a_person_hold_adds_knowledge_and_keeps_the_models_reason() {
        let a = Ask::parse(
            "options: merge|close\noption_notes: you merge audio PR 21 by hand|close it\n",
        );
        let (met, evidence, reason) = person_hold(&a, "merge", "", "safe").unwrap();
        assert_eq!(met, "knowledge");
        assert_eq!(evidence, "you merge audio PR 21 by hand");
        assert!(reason.ends_with("(the model said: safe)"));
        assert_eq!(
            person_hold(&a, "merge", "grounded", "x").unwrap().0,
            "grounded knowledge"
        );
        assert!(person_hold(&a, "close", "", "x").is_none());
        // The agent's own act, "handler" in it, is no person's act.
        let b =
            Ask::parse("options: merge\noption_notes: agent-land merges it through the handler\n");
        assert!(person_hold(&b, "merge", "", "x").is_none());
    }

    #[test]
    fn a_wait_on_a_triage_red_needs_the_watchs_output_now() {
        let ask = |ctx: &str| {
            Ask::parse(&format!(
                "blocker: fleet-bench/triage:nightly\noptions: fix|wait|drop\ncontext: {ctx}\n"
            ))
        };
        let held = |a: &Ask, given: &str| stale_wait(a, given, "reversible grounded", "stale");
        // The owner's note alone, or an output line that says none, grounds nothing.
        assert!(held(&ask("What ar-1 found: a paused schedule"), "wait").is_some());
        assert!(held(&ask("What the watch says now: (no watch output)"), "wait").is_some());
        let (met, evidence, _) = held(&ask("What ar-1 found: x"), "wait").unwrap();
        assert_eq!(met, "reversible");
        assert!(evidence.ends_with("(absent)"));
        // NEGATIVE CONTROLS: the watch's output, another answer, another blocker.
        let now =
            ask("What ar-1 found: x What the watch says now: Tests (all) run 48724962381 failed");
        assert!(held(&now, "wait").is_none());
        assert!(held(&ask("What ar-1 found: x"), "fix").is_none());
        let other = Ask::parse("blocker: other\noptions: fix|wait\ncontext: x\n");
        assert!(held(&other, "wait").is_none());
    }

    #[test]
    fn the_saved_verdict_file_sits_beside_the_ask() {
        assert_eq!(
            first_of(Path::new("/a/b/x.md")),
            PathBuf::from("/a/b/x.md.first")
        );
    }

    /// ar-13016: mem0 prints `id<TAB>score<TAB>text`; a hit under the floor, or with no score, is
    /// not something the human already said.
    #[test]
    fn human_said_keeps_only_mem0_hits_at_or_above_the_floor() {
        use fleet_base::test_util::{logging_stub, Scratch};
        let s = Scratch::new("said-floor");
        let mem0 = logging_stub(
            &s.0,
            0,
            "id1\t0.42\tlow hit\nid2\t0.6\thigh hit\nid3\tno score\n",
        );
        let lessons = s.0.join("lessons").to_string_lossy().into_owned();
        let env = Env::for_test(
            s.0.join("asks"),
            &[
                ("AGENT_ASK_MEM0_CMD", &mem0),
                ("AGENT_ASK_MEM0_FLOOR", "0.5"),
                ("AGENT_ASK_LESSONS_DIR", &lessons),
            ],
        );
        let ask = Ask::parse("project: p\nquestion: q\n");
        assert_eq!(human_said(&env, &ask), "- mem0: high hit");
        // NEGATIVE CONTROL: a floor under both scores passes both scored hits
        let env = Env::for_test(
            s.0.join("asks"),
            &[
                ("AGENT_ASK_MEM0_CMD", &mem0),
                ("AGENT_ASK_MEM0_FLOOR", "0.4"),
                ("AGENT_ASK_LESSONS_DIR", &lessons),
            ],
        );
        assert_eq!(human_said(&env, &ask), "- mem0: low hit\n- mem0: high hit");
    }

    /// ar-13016: a later pass whose mem0 search failed or found nothing writes no
    /// `judge_human_said`, so the earlier count stays and the next pass searches again.
    #[test]
    fn a_pass_with_nothing_said_keeps_the_earlier_judge_human_said() {
        assert_eq!(said_kv(""), None);
        assert_eq!(
            said_kv("- mem0: a\n- lesson: b"),
            Some(("judge_human_said", "2 lines".to_string()))
        );
    }

    /// An approval takes its recommendation or stays the human's, and each of the four that are
    /// the human's own is never answered (the human, 2027-01-02: "go off your recs").
    #[test]
    fn an_approval_is_answered_only_with_its_recommendation() {
        let call = |more: &str, answerable: &str, answer: &str| {
            let ask = Ask::parse(&format!("kind: approval\n{more}"));
            let v = |k: &str| {
                match k {
                    "rule" => "ship_deploy",
                    "answerable" => answerable,
                    "answer" => answer,
                    _ => "",
                }
                .to_string()
            };
            first_call(&ask, &v, false).0
        };
        let rec = "recommend: approve\n";
        assert_eq!(call(rec, "true", ""), "take-recommend");
        assert_eq!(call(rec, "true", "approve"), "answer:approve");
        assert_eq!(call(rec, "true", "hold"), "human");
        assert_eq!(call(rec, "false", ""), "human");
        for own in [
            "",
            "recommend: approve\nhuman_yes: yes\n",
            "recommend: approve\ncontext: the bill. capability: money\n",
            "recommend: approve\naudit_of: q1\n",
        ] {
            assert_eq!(call(own, "true", "approve"), "human", "{own}");
        }
    }

    #[test]
    fn a_list_key_with_no_value_holds_nothing() {
        let env = Env::for_test("asks".into(), &[("EMPTY", ""), ("TWO", " a  b ")]);
        assert!(list(&env, "EMPTY").is_empty());
        assert_eq!(list(&env, "TWO"), ["a", "b"]);
    }

    #[test]
    fn a_plain_ask_has_no_hold_and_a_triage_wait_with_no_output_has() {
        let plain = Ask::parse("options: wait|fix\n");
        assert_eq!(guard_hold(&plain, "wait", "grounded", "why"), None);
        let red = Ask::parse("options: wait|fix\nblocker: fleet-bench/triage:ci\n");
        assert_eq!(guard_hold(&red, "fix", "grounded", "why"), None);
        let (rule, _) = guard_hold(&red, "wait", "grounded", "why").unwrap();
        assert_eq!(rule, "grounded");
    }

    #[test]
    fn a_failed_judge_call_is_an_error_verdict_and_a_budget_stop_is_none() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("call-model");
        let f = s.0.join("asks/demo/M1.md");
        write(&f, "id: M1\nproject: demo\nstatus: pending\njudge: human\n");
        let env = Env::for_test(
            s.0.join("asks"),
            &[("AGENT_ASK_JUDGE_CMD", "model"), ("EX_BUDGET", "75")],
        );
        let sh = Script::new();
        sh.ok("model -p first", "{}\n")
            .on("model -p second", 3, "", "no route")
            .on("model -p third", 75, "", "");
        let call = |prompt: &str| call_model(&env, &f, "M1", prompt, "c9");
        let field = |k: &str| env.ask(&f).get(k).to_string();
        assert_eq!(call("first"), Ok("{}".into()));
        assert_eq!(field("judge"), "human");
        assert_eq!(call("second"), Err(1));
        assert_eq!(field("judge"), "error");
        assert_eq!(field("judge_reason"), "call failed (exit 3): no route");
        assert_eq!(field("judge_call"), "c9");
        // An error names no rule and a budget stop leaves no verdict, so the next pass asks again.
        assert_eq!(field("judge_rule"), "");
        assert_eq!(call("third"), Err(75));
        assert_eq!(field("judge"), "");
    }

    #[test]
    fn a_verdict_keeps_its_rule() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("record-rule");
        let f = s.0.join("asks/demo/M2.md");
        write(&f, "id: M2\nproject: demo\nstatus: pending\n");
        let env = Env::for_test(s.0.join("asks"), &[]);
        record(&env, &f, "human", "gate", "money", "", &[]);
        assert_eq!(env.ask(&f).get("judge_rule"), "gate");
        assert!(env.ask(&f).all("judge_call").is_empty());
    }
}
