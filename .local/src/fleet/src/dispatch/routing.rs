//! Which harness a run start takes: the item's candidates in order, each with why it cannot take the
//! item now, and what a start asks beside it (a cloud-routed item, a thread to resume). It checks no
//! machine: which machine runs the harness is hosts.sh's route_place, the one placement step (ar-11070).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), under the settings
//! trainee.sh exports (trainee_store):
//! route [--verdict V]                    the item on stdin: every refusal on line 1, then "<harness> <model>" a line for each one allowed; exit 0 for some, 1 for none, 2 when claude was the one candidate (hosts.sh)
//! cloud-routed SLUG                      exit 0 when the item is claude's, names no model but cloud, and is tagged cloud-ok (start.sh, queue.sh)
//! resume-thread H                        "<thread id> <rollout file>" when a start of the item on stdin on H resumes its last run, or nothing (start.sh, hosts.sh)

use super::op::{item, text_out, verdict, Ops};
use super::source_gate::{names, Sources};
use super::trainee_gate::{cksum, Gate};
use super::{key_text, ladder, launch, sys, trainee};
use crate::call::emit;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::path::PathBuf;

/// A rank after every ranked source's, for a candidate whose source the rows do not hold.
const UNRANKED: f64 = 1e9;

/// The kinds of work no unattended run takes, for one item.
#[derive(Clone, PartialEq, Debug)]
enum Excluded {
    No,
    Kind(String),
    /// The list cannot be read or holds a bad match, which refuses every headless run.
    Unread,
}

/// What the start's caller settled before it routes.
struct Pass {
    claude_full: bool,
    account_room: bool,
    account_dir: String,
    gateway_down: Option<String>,
    /// The trainee floor's harness, empty when it names none; None off the floor.
    floor: Option<String>,
}

impl Pass {
    fn load() -> Pass {
        let is = |k: &str, v: &str| sys::var(k).is_some_and(|x| x == v);
        Pass {
            claude_full: sys::var("CLAUDE_FULL").is_some_and(|x| x != "0"),
            account_room: is("ACCT_RC", "0"),
            account_dir: sys::var("ACCT_DIR").unwrap_or_default(),
            gateway_down: sys::var("GATEWAY_DOWN"),
            floor: is("TRAINEE_PASS", "1")
                .then(|| sys::var("TRAINEE_HARNESS").unwrap_or_default()),
        }
    }
}

/// The candidates a start may take, "<harness> <model>" each, or why there is none.
struct Routed {
    ok: Vec<String>,
    why: String,
    claude_only: bool,
}

pub(super) struct Router {
    pub gate: Gate,
    pub sources: Sources,
    matrix_file: String,
    matrix: Option<Value>,
    /// DISPATCH_SANDBOX_PROFILE: the lane holds every start to a sandbox.
    lane_sandboxed: bool,
}

fn tags(it: &Value) -> String {
    match it.at("tags") {
        Value::Arr(a) => a.iter().map(Value::text).collect::<Vec<_>>().join(" "),
        _ => key_text(it, "tags"),
    }
}

pub(super) fn tagged(it: &Value, tag: &str) -> bool {
    tags(it).split_whitespace().any(|t| t == tag)
}

/// A canary replays a merged PR and opens none: an eval, not work.
pub(super) fn is_canary(it: &Value) -> bool {
    it.at("from").as_str() == Some("canary")
}

fn agent(it: &Value) -> String {
    let a = key_text(it, "agent");
    if a.is_empty() {
        "claude".into()
    } else {
        a
    }
}

/// An item whose harness a person or a lane named: any but claude and the one route recorded.
fn pinned(it: &Value) -> bool {
    let a = agent(it);
    a != "claude" && a != "claude-cloud" && a != key_text(it, "routed")
}

impl Router {
    pub(super) fn load() -> Result<Router, String> {
        let matrix_file = sys::var("BENCH_MATRIX").unwrap_or_else(|| {
            format!("{}/.config/fleet-bench/matrix.json", crate::var("HOME"))
        });
        Ok(Router {
            gate: Gate::load()?,
            sources: Sources::load(),
            matrix: std::fs::read_to_string(&matrix_file)
                .ok()
                .and_then(|t| json::parse(t.trim())),
            matrix_file,
            lane_sandboxed: sys::var("DISPATCH_SANDBOX_PROFILE").is_some(),
        })
    }

    pub(super) fn tier(&self, it: &Value) -> u8 {
        super::reads::item_tier(it, &self.gate.cleanup_projects)
    }

    /// Whether the project is one of the matrix's stack `s`.
    fn in_stack(matrix: &Value, s: &Value, project: &str) -> bool {
        let of = matrix.at("stacks").at(&s.text()).at("projects");
        of.items().iter().any(|p| p.as_str() == Some(project))
    }

    /// The first `excluded` row of the matrix whose match the item's headline and #tags hold: deploy,
    /// prod, secrets and the rest, which no headless run takes, pinned or not.
    fn excluded(&self, it: &Value) -> Excluded {
        let Some(m) = &self.matrix else {
            return Excluded::Unread;
        };
        let mut text = crate::queue::store::headline(it);
        for t in tags(it).split_whitespace() {
            text += &format!(" #{t}");
        }
        let project = key_text(it, "project");
        for row in m.at("excluded").items() {
            let (kind, pat, stack) = (row.at("kind"), row.at("match"), row.at("stack"));
            if !kind.truthy() || !pat.truthy() {
                continue;
            }
            if *stack != Value::Null && !Router::in_stack(m, stack, &project) {
                continue;
            }
            let re = Ere::icase(&pat.text());
            if !re.ok() {
                return Excluded::Unread;
            }
            if text.lines().any(|l| re.is_match(l)) {
                return Excluded::Kind(kind.text());
            }
        }
        Excluded::No
    }

    /// Why the item's tier is over the harness's `max_tier` in the map, its trust ceiling until its
    /// runs score beside claude's (raising it is the human's promotion step). None when it names no
    /// max_tier, the item is a canary, or a sandboxed harness takes it as a trainee row, whose diff a
    /// review lands or rejects. Why: the human held unscored harnesses off anything critical
    /// (2026-11-12).
    fn tier_why(&self, h: &str, it: &Value) -> Option<String> {
        let f = &self.sources.file;
        if self.sources.map == Value::Null {
            return Some(format!("{f} is unreadable, so its max_tier is unknown"));
        }
        let max = match self.sources.entry(h).get("max_tier")? {
            Value::Num(n) if [1.0, 2.0, 3.0].contains(n) => *n as u8,
            _ => return Some(format!("its max_tier in {f} is not 1, 2 or 3")),
        };
        let tier = self.tier(it);
        let sandboxed = || !self.sources.text(h, "sandbox").is_empty();
        if is_canary(it)
            || tier <= max
            || (sandboxed() && self.sources.trainee_why(&self.gate, it, h).is_none())
        {
            return None;
        }
        Some(format!(
            "it takes tier {max} work at most (max_tier in {f}, until its runs score beside claude), and this is tier {tier}"
        ))
    }

    /// Whether the item's kind opens a PR: its `exit` in kinds.json is pr or empty, or it has no
    /// kind. A kind the registry does not hold opens none, so a verify row needs no CI gate.
    fn opens_pr(&self, it: &Value) -> bool {
        let kind = self.gate.item_kind(it);
        kind.is_empty() || matches!(self.gate.kinds.exit_of(&kind), Some("" | "pr"))
    }

    /// Why the harness lacks a capability the item needs: the one place a harness is refused for what
    /// it cannot do, from its `capabilities` in the map, so adding a harness is a map entry, never new
    /// code. A row needs lane_sandbox under a lane sandbox, code_review when routed (not pinned) as a
    /// tier-3 red (agent-land wants a Review line on tier 3, and a red starts with no --pr-only), and
    /// each stack-bound capability (unity_gate) when its project is in that stack and its kind opens
    /// a PR.
    fn needs_why(&self, h: &str, it: &Value, pinned: bool) -> Option<String> {
        let (map, f) = (&self.sources.map, &self.sources.file);
        let has = |c: &str| {
            let own = self.sources.entry(h).at("capabilities").items();
            own.iter().any(|x| x.as_str() == Some(c))
        };
        let mut needs: Vec<&str> = Vec::new();
        if self.lane_sandboxed {
            needs.push("lane_sandbox");
        }
        if !pinned && self.tier(it) == 3 && tagged(it, "red") {
            needs.push("code_review");
        }
        if !is_canary(it) && self.opens_pr(it) {
            if *map == Value::Null {
                return Some(format!("{f} is unreadable, so its capabilities are unknown"));
            }
            let project = key_text(it, "project");
            for (cap, v) in map.at("capabilities").entries() {
                if *v.at("stack") == Value::Null || has(cap) {
                    continue;
                }
                let Some(m) = &self.matrix else {
                    return Some(format!(
                        "the stack list {} is unreadable, so what {project} needs is unknown",
                        self.matrix_file
                    ));
                };
                if Router::in_stack(m, v.at("stack"), &project) {
                    needs.push(cap);
                }
            }
        }
        let cap = needs.into_iter().find(|c| !has(c))?;
        let why = key_text(map.at("capabilities").at(cap), "why");
        let why = if why.is_empty() { why } else { format!(": {why}") };
        Some(format!(
            "it lacks the {cap} capability (capabilities in {f}){why}"
        ))
    }

    /// Why a sandboxed harness cannot run the item. Its run sees its worktree alone (no skills,
    /// queue, gh or push), so it takes a canary item that names its task, a row of a class model-lane
    /// promoted the pair for (with a model `m`), or a trainee row: fleet-dispatch runs the canary
    /// steps, the direct landing or the review hand-off around the run.
    pub(super) fn sandbox_why(&self, it: &Value, h: &str, m: &str, v: &Value) -> Option<String> {
        if is_canary(it) && !key_text(it, "canary").is_empty() {
            return None;
        }
        if !m.is_empty() && self.sources.direct_why(&self.gate, it, h, m, v).is_none() {
            return None;
        }
        let why = self.sources.trainee_why(&self.gate, it, h)?;
        Some(format!("runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:), a class promoted for it or a trainee row, and {why}"))
    }

    /// Whether the harness can run a plan item: a pane that waits on the human at its plan, or a
    /// headless run that resumes, which posts the plan as an ask and is resumed on the answer.
    pub(super) fn takes_plan(&self, h: &str) -> bool {
        !self.sources.is(h, "headless") || self.sources.is(h, "resume")
    }

    /// The last run's thread and rollout, when a start of the item on `h` takes it up instead of
    /// starting cold: the harness resumes, the last run was on it, its rollout is on disk, and the
    /// item has no PR (fix_ci_brief owns a PR's red) and is no canary, which is scored fresh.
    pub(super) fn resume_thread(sources: &Sources, it: &Value, h: &str) -> Option<(String, PathBuf)> {
        if !sources.is(h, "resume")
            || agent(it) != h
            || !key_text(it, "pr").is_empty()
            || is_canary(it)
        {
            return None;
        }
        let dir = sys::EndPaths::from_env().codex_sessions;
        ladder::item_rollout(it, ladder::launcher_of(&sources.map, h), dir.as_ref())
    }

    /// The item's candidates before any is refused: a pinned item's own harness; else the verdict's,
    /// or claude with none. A trainee row offers the trainees ahead of every other fit, one model per
    /// harness (trainee::offer), so a trainee takes it whenever its source has room, the Claude hold
    /// or not, and one past its cap falls to the verdict's own candidates.
    fn candidates(&self, it: &Value, v: &Value, pinned: bool) -> Value {
        let one = |h: Value, m: String| {
            let mut c = Value::Obj(Vec::new());
            c.put("harness", h);
            c.put("model", Value::Str(m));
            c.put("fit", Value::Num(0.0));
            Value::Arr(vec![c])
        };
        if pinned {
            return one(it.at("agent").clone(), key_text(it, "model"));
        }
        let cands = match v.at("candidates") {
            c if !c.items().is_empty() => c.clone(),
            _ => one(Value::Str("claude".into()), String::new()),
        };
        if self.gate.why(it, None).is_some() {
            return cands;
        }
        let runs = std::fs::read_to_string(sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl"))
            .unwrap_or_default();
        let n = cksum(&super::shell_text(it.at("slug"))).unwrap_or(0) as i64;
        trainee::offer(&self.gate.conf, self.sources.map.at("harnesses"), v, &runs, n, &cands)
    }

    /// In fit order and, within a fit, by the rank of each one's source, lowest first (use it or lose
    /// it): claude's is the rank of the account the pass picked. With no readable map or rows claude
    /// is the one harness a start could launch.
    fn ordered(&self, cands: &Value, account: &str) -> Vec<(String, String)> {
        let rows = &self.sources.rows;
        let blind = self.sources.map == Value::Null || *rows == Value::Null;
        let rank = |c: &Value| {
            let h = c.at("harness").text();
            let (list, key, name) = if h == "claude" {
                ("accounts", "dir", account.to_string())
            } else {
                ("sources", "name", self.sources.text(&h, "source"))
            };
            let of = rows.at(list).items();
            let row = of.iter().find(|r| r.at(key).as_str() == Some(&name));
            match row.map(|r| r.at("rank")).filter(|r| r.truthy()) {
                Some(r) => r.clone(),
                None => Value::Num(UNRANKED),
            }
        };
        let kept = cands.items().iter();
        let kept = kept.filter(|c| !blind || c.at("harness").as_str() == Some("claude"));
        json::sort_by(kept.collect(), |c| {
            Value::Arr(vec![c.at("fit").clone(), rank(c)])
        })
        .into_iter()
        .map(|c| (c.at("harness").text(), key_text(c, "model")))
        .collect()
    }

    /// Why the harness, not claude, cannot take the item now; the first refusal wins. A `metered`
    /// harness (pay-per-use) is overflow: routed, it takes only a class it was promoted for or its
    /// trial pick, only while no account has room, and only tier-1 work, so an unscored lane never
    /// spends on spare work.
    fn refusal(
        &self,
        it: &Value,
        v: &Value,
        (h, m): (&str, &str),
        pinned: bool,
        excluded: &mut Option<Excluded>,
        pass: &Pass,
    ) -> Option<String> {
        let s = &self.sources;
        let src = s.text(h, "source");
        if src.is_empty() {
            return Some(format!("no source in {}", s.file));
        }
        if super::gateway::spends_gateway(&s.map, h) && pass.gateway_down.is_some() {
            return pass.gateway_down.clone();
        }
        if let Some(why) = s
            .project_why(h, &key_text(it, "project"))
            .or_else(|| self.tier_why(h, it))
        {
            return Some(why);
        }
        if !s.text(h, "sandbox").is_empty() {
            if let Some(why) = self.sandbox_why(it, h, m, v) {
                return Some(why);
            }
        }
        if m.is_empty() {
            return Some("the item names no model: for it".into());
        }
        if !self.takes_plan(h) && it.at("mode").as_str() == Some("plan") {
            return Some("runs headless and cannot resume, and this is a plan item".into());
        }
        if s.is(h, "headless") {
            // Read once, and only for a headless one.
            match excluded.get_or_insert_with(|| self.excluded(it)) {
                Excluded::No => {}
                Excluded::Kind(k) => {
                    return Some(format!(
                        "runs headless, and this is {k} work (excluded in {})",
                        self.matrix_file
                    ))
                }
                Excluded::Unread => {
                    return Some(format!(
                        "runs headless, and the exclusion list {} is unreadable or has a bad match",
                        self.matrix_file
                    ))
                }
            }
        }
        if let Some(why) = self.needs_why(h, it, pinned) {
            return Some(why);
        }
        if !pinned && s.is(h, "metered") {
            let (pair, tier) = (format!("{h}:{m}"), self.tier(it));
            let scored = v.at("trial").as_str() == Some(&pair)
                || names(v, "promoted", &pair)
                || names(v, "direct", &pair);
            if !scored {
                return Some("pay-per-use, so it takes only a class it was promoted for or its trial pick".into());
            }
            if pass.account_room {
                return Some("pay-per-use, and an account has room".into());
            }
            if tier > 1 {
                return Some(format!(
                    "pay-per-use takes tier-1 work only, and this is tier {tier}"
                ));
            }
        }
        s.held(h, m, &src)
    }

    fn route(&self, it: &Value, v: &Value, pass: &Pass) -> Routed {
        let pinned = pinned(it);
        let mut cands = self.candidates(it, v, pinned);
        // A trainee-floor start takes the floor's harness as a trainee, nothing else.
        if let Some(floor) = &pass.floor {
            let own = |c: &&Value| {
                c.at("fit").as_f64() == Some(-1.0) && c.at("harness").as_str() == Some(floor)
            };
            let kept: Vec<Value> = cands.items().iter().filter(own).cloned().collect();
            if kept.is_empty() {
                let who = if floor.is_empty() { "a trainee" } else { floor };
                return Routed {
                    ok: Vec::new(),
                    why: format!("the trainee floor starts {who} as a trainee only, and it is none for this item"),
                    claude_only: false,
                };
            }
            cands = Value::Arr(kept);
        }
        let (mut ok, mut why, mut excluded) = (Vec::new(), Vec::new(), None);
        for (h, m) in self.ordered(&cands, &pass.account_dir) {
            let (no, model) = if h == "claude" {
                let no = match () {
                    () if pass.claude_full => Some("the Claude pace target is full".into()),
                    () if !pass.account_room => Some("no account has room".into()),
                    () => None,
                };
                (no, "")
            } else {
                let no = self.refusal(it, v, (&h, &m), pinned, &mut excluded, pass);
                (no, m.as_str())
            };
            match no {
                Some(no) => why.push(format!("{h}: {no}")),
                None => ok.push(format!("{h} {model}")),
            }
        }
        Routed {
            ok,
            why: why.join("; "),
            claude_only: pass.floor.is_none() && launch::claude_only(&cands),
        }
    }
}

/// agent=claude-cloud is what a start recorded, so a re-queued item routes again.
fn cloud_routed(it: &Value) -> bool {
    let own = matches!(agent(it).as_str(), "claude" | "claude-cloud");
    own && matches!(key_text(it, "model").as_str(), "" | "cloud") && tagged(it, "cloud-ok")
}

pub(crate) const OPS: &Ops = &[
    ("route", &["--verdict"], 0, |c| {
        let it = item(c)?;
        let v = c.flag("--verdict").and_then(json::parse);
        let r = Router::load()?.route(&it, &v.unwrap_or(Value::Null), &Pass::load());
        // One line for the reasons, whatever a source's answer held, so the rest are candidates.
        emit(r.why.replace('\n', " "));
        r.ok.iter().for_each(emit);
        Ok(match (r.ok.is_empty(), r.claude_only) {
            (false, _) => 0,
            (true, true) => 2,
            (true, false) => 1,
        })
    }),
    ("cloud-routed", &[], 1, |c| {
        let it = sys::show(c.word(0, "a queue item")?);
        Ok(verdict(it.is_some_and(|it| cloud_routed(&it))))
    }),
    ("resume-thread", &[], 1, |c| {
        let (it, h) = (item(c)?, c.word(0, "a harness")?);
        let t = Router::resume_thread(&Sources::load(), &it, h);
        Ok(text_out(
            &t.map_or(String::new(), |(id, f)| format!("{id} {}", f.display())),
        ))
    }),
];
