//! Which harness a run start takes: the item's candidates in order, each with why it cannot take the
//! item now, and what a start asks beside it (a cloud-routed item, a thread to resume). It checks no
//! machine: which machine runs the harness is route.rs's route_place, the one placement step (ar-11070).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), under the settings
//! trainee.sh exports (trainee_store):
//! cloud-routed SLUG                      exit 0 when the item is claude's, names no model but cloud, and is tagged cloud-ok (start.sh, queue.sh)

use super::op::{verdict, Ops};
use super::source_gate::{names, Sources};
use super::trainee_gate::{cksum, Gate};
use super::{key_text, ladder, launch, sys, trainee};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// A rank after every ranked source's, for a candidate whose source the rows do not hold.
const UNRANKED: f64 = 1e9; // mechanism: past any rank a source can have, so it sorts last

/// The kinds of work no unattended run takes, for one item.
#[derive(Clone, PartialEq, Debug)]
enum Excluded {
    No,
    Kind(String),
    /// The list cannot be read or holds a bad match, which refuses every headless run.
    Unread,
}

/// What the start's caller settled before it routes.
#[cfg_attr(test, derive(Default))]
pub(super) struct Pass {
    pub account_room: bool,
    pub account_dir: String,
    pub gateway_down: Option<String>,
    /// The trainee floor's harness, empty when it names none; None off the floor.
    pub floor: Option<String>,
}

impl Pass {
    pub(super) fn load() -> Pass {
        let is = |k: &str, v: &str| crate::env_set(k).is_some_and(|x| x == v);
        Pass {
            account_room: is("ACCT_RC", "0"),
            account_dir: crate::env_set("ACCT_DIR").unwrap_or_default(),
            gateway_down: crate::env_set("GATEWAY_DOWN"),
            floor: is("TRAINEE_PASS", "1")
                .then(|| crate::env_set("TRAINEE_HARNESS").unwrap_or_default()),
        }
    }
}

/// The harness and model of each candidate a start may take, and why each other one may not.
pub(super) struct Routed {
    pub ok: Vec<(String, String)>,
    pub why: String,
    /// Claude was the one harness to try.
    pub claude_only: bool,
    /// The item names its harness and that harness refuses it for what the item is (its project, tier,
    /// kind, model or capabilities), which no later pass changes: an item no agent may ever take.
    pub lasting: bool,
}

impl Routed {
    /// route_place's rc for an answer with no harness: 2 for claude alone, 3 for an item no pass starts, else 1.
    pub fn rc(&self) -> i32 {
        match (self.claude_only, self.lasting) {
            (true, _) => 2,
            (_, true) => 3,
            _ => 1,
        }
    }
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

/// The harness an item ran on, claude when it names none.
pub(super) fn agent(it: &Value) -> String {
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

/// The last run's thread and rollout, when a start of the item on `h` takes it up instead of
/// starting cold: the harness resumes, the last run was on it, its rollout is under `threads`, and
/// the item has no PR (the fix-ci brief owns a PR's red) and is no canary, which is scored fresh.
pub(super) fn last_thread(
    map: &Value,
    it: &Value,
    h: &str,
    threads: &Path,
) -> Option<(String, PathBuf)> {
    if !ladder::harness_flag(map, h, "resume")
        || agent(it) != h
        || !key_text(it, "pr").is_empty()
        || is_canary(it)
    {
        return None;
    }
    ladder::item_rollout(it, ladder::launcher_of(map, h), threads)
}

impl Router {
    pub(super) fn load() -> Result<Router, String> {
        let matrix_file = crate::env_set("BENCH_MATRIX").unwrap_or_else(|| {
            format!(
                "{}/.config/fleet-bench/matrix.json",
                fleet_base::var("HOME")
            )
        });
        Ok(Router {
            gate: Gate::load()?,
            sources: Sources::load(),
            matrix: std::fs::read_to_string(&matrix_file)
                .ok()
                .and_then(|t| json::parse(t.trim())),
            matrix_file,
            lane_sandboxed: crate::env_set("DISPATCH_SANDBOX_PROFILE").is_some(),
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
        kind.is_empty()
            || matches!(
                self.gate.kinds.get(&kind).map(|k| k.exit.as_str()),
                Some("" | "pr")
            )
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
                return Some(format!(
                    "{f} is unreadable, so its capabilities are unknown"
                ));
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
        let why = if why.is_empty() {
            why
        } else {
            format!(": {why}")
        };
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

    /// `last_thread` over the codex sessions dir trainee.sh exports.
    pub(super) fn resume_thread(
        sources: &Sources,
        it: &Value,
        h: &str,
    ) -> Option<(String, PathBuf)> {
        let dir = sys::EndPaths::from_env().codex_sessions;
        last_thread(&sources.map, it, h, dir.as_ref())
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
        let n = cksum(&super::shell_text(it.at("slug"))) as i64;
        trainee::offer(
            &self.gate.conf,
            self.sources.map.at("harnesses"),
            v,
            &runs,
            n,
            &cands,
        )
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

    /// Why no headless run takes the item: a plan for a harness that cannot resume, or work of an
    /// excluded kind. `excluded` is read once for all the item's candidates.
    fn headless_why(&self, h: &str, it: &Value, excluded: &mut Option<Excluded>) -> Option<String> {
        if !self.takes_plan(h) && it.at("mode").as_str() == Some("plan") {
            return Some("runs headless and cannot resume, and this is a plan item".into());
        }
        if !self.sources.is(h, "headless") {
            return None;
        }
        let f = &self.matrix_file;
        match excluded.get_or_insert_with(|| self.excluded(it)) {
            Excluded::No => None,
            Excluded::Kind(k) => Some(format!(
                "runs headless, and this is {k} work (excluded in {f})"
            )),
            Excluded::Unread => Some(format!(
                "runs headless, and the exclusion list {f} is unreadable or has a bad match"
            )),
        }
    }

    /// Why a routed item does not go on a `metered` harness (pay-per-use), which is overflow: it takes
    /// only a class it was promoted for or its trial pick, only while no account has room, and only
    /// tier-1 work, so an unscored lane never spends on spare work.
    fn metered_why(&self, it: &Value, v: &Value, pair: &str, pass: &Pass) -> Option<String> {
        let scored = v.at("trial").as_str() == Some(pair)
            || names(v, "promoted", pair)
            || names(v, "direct", pair);
        if !scored {
            return Some(
                "pay-per-use, so it takes only a class it was promoted for or its trial pick"
                    .into(),
            );
        }
        if pass.account_room {
            return Some("pay-per-use, and an account has room".into());
        }
        let tier = self.tier(it);
        (tier > 1).then(|| format!("pay-per-use takes tier-1 work only, and this is tier {tier}"))
    }

    /// Why the harness, not claude, cannot take the item for what the item is, whatever the pass: the
    /// first refusal wins. No later pass lifts one, unlike a downed gateway, a metered source's account
    /// room or a source that is spent (`pass_why`).
    fn lasting_why(
        &self,
        it: &Value,
        v: &Value,
        (h, m): (&str, &str),
        pinned: bool,
        excluded: &mut Option<Excluded>,
    ) -> Option<String> {
        let s = &self.sources;
        if s.text(h, "source").is_empty() {
            return Some(format!("no source in {}", s.file));
        }
        let sandboxed = !s.text(h, "sandbox").is_empty();
        let own = s
            .project_why(h, &key_text(it, "project"))
            .or_else(|| self.tier_why(h, it))
            .or_else(|| sandboxed.then(|| self.sandbox_why(it, h, m, v)).flatten());
        if own.is_some() {
            return own;
        }
        if m.is_empty() {
            return Some("the item names no model: for it".into());
        }
        self.headless_why(h, it, excluded)
            .or_else(|| self.needs_why(h, it, pinned))
    }

    /// Why a pass cannot give the harness the item now, though the item suits it: its gateway is down,
    /// its metered overflow has no place, or its source is spent. The first wins.
    fn pass_why(
        &self,
        it: &Value,
        v: &Value,
        (h, m): (&str, &str),
        pinned: bool,
        pass: &Pass,
    ) -> Option<String> {
        let s = &self.sources;
        if super::gateway::spends_gateway(&s.map, h) && pass.gateway_down.is_some() {
            return pass.gateway_down.clone();
        }
        let metered = !pinned && s.is(h, "metered");
        metered
            .then(|| self.metered_why(it, v, &format!("{h}:{m}"), pass))
            .flatten()
            .or_else(|| s.held(h, m, &s.text(h, "source")))
    }

    /// The harnesses that may take the item now, in cost order. Each refused one is named in `why`, so
    /// a skipped item says what would have to change.
    pub(super) fn route(&self, it: &Value, v: &Value, pass: &Pass) -> Routed {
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
                    lasting: false,
                };
            }
            cands = Value::Arr(kept);
        }
        let (mut ok, mut why, mut excluded) = (Vec::new(), Vec::new(), None);
        let mut lasting = pinned && pass.floor.is_none();
        for (h, m) in self.ordered(&cands, &pass.account_dir) {
            let (no, model) = if h == "claude" {
                lasting = false; // mechanism: claude's refusal is an account's room, which a later pass changes
                let no = if !pass.account_room {
                    Some("no account has room".into())
                } else {
                    None
                };
                (no, "")
            } else {
                let own = self.lasting_why(it, v, (&h, &m), pinned, &mut excluded);
                // A sandbox refusal the gate does not make is the ladder's room (`trainee_why`), which a later pass changes.
                let ladder = own
                    .as_deref()
                    .is_some_and(|w| w.starts_with("runs in a sandbox"))
                    && self.gate.why(it, Some(&h)).is_none();
                lasting &= own.is_some() && !ladder;
                let no = own.or_else(|| self.pass_why(it, v, (&h, &m), pinned, pass));
                (no, m.as_str())
            };
            match no {
                Some(no) => why.push(format!("{h}: {no}")),
                None => ok.push((h, model.to_string())),
            }
        }
        Routed {
            // An unreadable map, stack list or exclusion list is a bad read, which the next pass may not repeat.
            lasting: lasting
                && ok.is_empty()
                && !why.is_empty()
                && self.sources.map != Value::Null
                && self.matrix.is_some()
                && excluded != Some(Excluded::Unread),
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

pub(crate) const OPS: &Ops = &[("cloud-routed", &[], 1, |c| {
    let it = sys::show(c.word(0, "a queue item")?);
    Ok(verdict(it.is_some_and(|it| cloud_routed(&it))))
})];

#[cfg(test)]
impl Router {
    /// A router over a harness map and rooms, with one stack (unity: arena) and one excluded kind.
    pub(super) fn of(map: &str, rows: &str) -> Router {
        let matrix = r#"{"stacks":{"unity":{"projects":["arena"]}},
            "excluded":[{"kind":"deploy","match":"\\bdeploy"},{"kind":"scene","match":"scene","stack":"unity"}]}"#;
        Router {
            gate: Gate::of_kinds(r#"{"fix":{},"verify":{"exit":"report"}}"#),
            sources: Sources::of(map, rows),
            matrix_file: "X".into(),
            matrix: json::parse(matrix),
            lane_sandboxed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const MAP: &str = r#"{"capabilities":{"lane_sandbox":{"why":"no profile"},"code_review":{},"unity_gate":{"stack":"unity","why":"the CI gate line"}},
        "harnesses":{
        "codex":{"source":"codex","resume":true,"headless":true},
        "gated":{"source":"codex","capabilities":["unity_gate"]},
        "low":{"source":"go","max_tier":1},
        "bad":{"source":"go","max_tier":"1"},
        "paid":{"source":"go","metered":true},
        "boxed":{"source":"go","sandbox":"lane","headless":true},
        "gw":{"source":"go","launcher":"opencode"},
        "lazer":{"launcher":"claude-lazer"}}}"#;
    const ROWS: &str = r#"{"accounts":[{"dir":"","rank":2}],"sources":[
        {"name":"codex","rank":1,"room":{"ok":true}},{"name":"go","rank":3,"room":{"ok":true}}]}"#;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn router() -> Router {
        Router::of(MAP, ROWS)
    }

    fn pass() -> Pass {
        Pass {
            account_room: true,
            account_dir: String::new(),
            gateway_down: None,
            floor: None,
        }
    }

    const ITEM: &str = r#"{"slug":"x","project":"game","type":"fix","title":"fix the menu"}"#;

    /// The candidates allowed and the reasons, for a verdict that lists each harness at its fit.
    fn routed(r: &Router, it: &str, cands: &[(&str, u8)], p: &Pass) -> (Vec<String>, String) {
        let list = cands
            .iter()
            .map(|(h, f)| format!(r#"{{"harness":"{h}","model":"m","fit":{f}}}"#));
        let list = list.collect::<Vec<_>>().join(",");
        let out = r.route(&v(it), &v(&format!(r#"{{"candidates":[{list}]}}"#)), p);
        let pair = |(h, m): (String, String)| format!("{h} {m}");
        (out.ok.into_iter().map(pair).collect(), out.why)
    }

    #[test]
    fn candidates_go_by_fit_then_by_the_rank_of_their_source() {
        let r = router();
        let all = [("gw", 0), ("claude", 0), ("codex", 0), ("gated", 1)];
        let (ok, why) = routed(&r, ITEM, &all, &pass());
        assert_eq!(ok, ["codex m", "claude ", "gw m", "gated m"]);
        assert_eq!(why, "");
        // With no rooms read, claude is the one harness a start could launch.
        let blind = Router::of(MAP, "null");
        assert_eq!(routed(&blind, ITEM, &all, &pass()).0, ["claude "]);
    }

    #[test]
    fn claude_waits_for_an_account_and_a_gateway_harness_for_the_gateway() {
        let r = router();
        let none = Pass {
            account_room: false,
            gateway_down: Some("the gateway is down".into()),
            ..pass()
        };
        let (ok, why) = routed(&r, ITEM, &[("claude", 0), ("gw", 0), ("codex", 1)], &none);
        assert_eq!(ok, ["codex m"]);
        assert_eq!(why, "claude: no account has room; gw: the gateway is down");
        // Claude the one candidate is its own answer (exit 2), and one more candidate is not.
        assert!(r.route(&v(ITEM), &Value::Null, &none).claude_only);
        assert!(
            !r.route(
                &v(ITEM),
                &v(r#"{"candidates":[{"harness":"codex","model":"m"}]}"#),
                &none
            )
            .claude_only
        );
    }

    #[test]
    fn the_floor_starts_its_harness_as_a_trainee_only() {
        let floor = |h: &str| Pass {
            floor: Some(h.into()),
            ..pass()
        };
        let (ok, why) = routed(&router(), ITEM, &[("boxed", 0)], &floor("boxed"));
        assert!(ok.is_empty());
        assert_eq!(
            why,
            "the trainee floor starts boxed as a trainee only, and it is none for this item"
        );
        assert!(routed(&router(), ITEM, &[], &floor(""))
            .1
            .contains("starts a trainee as"));
    }

    #[test]
    fn a_pinned_item_takes_its_own_harness_and_needs_a_model() {
        let r = router();
        let pin = |m: &str| {
            format!(
                r#"{{"slug":"x","project":"game","type":"fix","title":"t","agent":"codex","model":"{m}"}}"#
            )
        };
        assert_eq!(
            routed(&r, &pin("sol"), &[("claude", 0)], &pass()).0,
            ["codex sol"]
        );
        assert_eq!(
            routed(&r, &pin(""), &[], &pass()).1,
            "codex: the item names no model: for it"
        );
        // NEGATIVE CONTROL: the harness route itself recorded is no pin
        let own = r#"{"slug":"x","project":"game","type":"fix","title":"t","agent":"codex","routed":"codex","model":"sol"}"#;
        assert_eq!(routed(&r, own, &[("claude", 0)], &pass()).0, ["claude "]);
    }

    #[test]
    fn an_item_whose_own_harness_refuses_it_for_what_it_is_is_lasting() {
        let r = router();
        let lasting = |it: &str, p: &Pass| r.route(&v(it), &Value::Null, p).lasting;
        let pin = |h: &str, m: &str| {
            format!(
                r#"{{"slug":"x","project":"game","type":"fix","title":"t","agent":"{h}","model":"{m}"}}"#
            )
        };
        // no model, and a max_tier the map does not make sense of: nothing a later pass changes
        assert!(lasting(&pin("codex", ""), &pass()));
        assert_eq!(
            r.route(&v(&pin("codex", "")), &Value::Null, &pass()).rc(),
            3
        );
        assert!(lasting(&pin("bad", "m"), &pass()));
        // NEGATIVE CONTROLS: a taker, a downed gateway, claude's account room and an unpinned item wait
        assert!(!lasting(&pin("codex", "sol"), &pass()));
        let down = Pass {
            gateway_down: Some("the gateway is down".into()),
            ..pass()
        };
        assert!(!lasting(&pin("gw", "m"), &down));
        let full = Pass {
            account_room: false,
            ..pass()
        };
        assert!(!lasting(&pin("claude", ""), &full));
        assert!(!lasting(ITEM, &full));
        // NEGATIVE CONTROL: an unreadable map is a bad read, not a refusal of the item
        let blind = Router::of("null", ROWS);
        assert!(
            !blind
                .route(&v(&pin("codex", "")), &Value::Null, &pass())
                .lasting
        );
        assert_eq!(r.route(&v(ITEM), &Value::Null, &full).rc(), 2);
        let unpinned = r.route(
            &v(ITEM),
            &v(r#"{"candidates":[{"harness":"bad","model":"m","fit":0}]}"#),
            &pass(),
        );
        assert!(unpinned.ok.is_empty() && !unpinned.lasting);
    }

    #[test]
    fn a_headless_harness_takes_no_excluded_kind_and_none_when_the_list_is_unread() {
        let mut r = router();
        let it = |p: &str, t: &str| {
            format!(r#"{{"slug":"x","project":"{p}","type":"verify","title":"{t}"}}"#)
        };
        let why = |r: &Router, p: &str, t: &str| routed(r, &it(p, t), &[("codex", 0)], &pass()).1;
        assert_eq!(
            why(&r, "game", "deploy it"),
            "codex: runs headless, and this is deploy work (excluded in X)"
        );
        assert!(why(&r, "arena", "move the scene").contains("this is scene work"));
        // NEGATIVE CONTROL: another project's scene, and a harness that is not headless
        assert_eq!(why(&r, "game", "move the scene"), "");
        assert_eq!(
            routed(&r, &it("game", "deploy it"), &[("gated", 0)], &pass()).1,
            ""
        );
        for m in [
            None,
            json::parse(r#"{"excluded":[{"kind":"a","match":"(x"}]}"#),
        ] {
            r.matrix = m;
            let no =
                "codex: runs headless, and the exclusion list X is unreadable or has a bad match";
            assert_eq!(why(&r, "game", "fix it"), no);
        }
    }

    #[test]
    fn a_max_tier_holds_every_row_past_it_but_a_canary() {
        let r = router();
        let t2 = v(r##"{"slug":"x","type":"fix","title":"t","tags":"tier2"}"##);
        assert!(r
            .tier_why("low", &t2)
            .unwrap()
            .starts_with("it takes tier 1 work at most (max_tier in M"));
        assert_eq!(r.tier_why("low", &v(ITEM)), None);
        assert_eq!(r.tier_why("codex", &t2), None);
        assert_eq!(
            r.tier_why("low", &v(r#"{"from":"canary","tags":"tier2"}"#)),
            None
        );
        assert_eq!(
            r.tier_why("bad", &v(ITEM)).unwrap(),
            "its max_tier in M is not 1, 2 or 3"
        );
        let none = Router::of("null", ROWS);
        assert!(none
            .tier_why("low", &v(ITEM))
            .unwrap()
            .contains("max_tier is unknown"));
    }

    #[test]
    fn a_stack_s_capability_gates_the_kinds_that_open_a_pr() {
        let mut r = router();
        let arena = v(r#"{"project":"arena","type":"fix","title":"t"}"#);
        assert_eq!(
            r.needs_why("codex", &arena, false).unwrap(),
            "it lacks the unity_gate capability (capabilities in M): the CI gate line"
        );
        assert_eq!(r.needs_why("gated", &arena, false), None);
        // NEGATIVE CONTROL: another project, a verify row that only reports, and a canary open no such PR
        for it in [
            ITEM,
            r#"{"project":"arena","type":"verify","title":"t"}"#,
            r#"{"project":"arena","type":"fix","title":"t","from":"canary"}"#,
        ] {
            assert_eq!(r.needs_why("codex", &v(it), false), None, "{it}");
        }
        r.matrix = None;
        assert_eq!(
            r.needs_why("codex", &arena, false).unwrap(),
            "the stack list X is unreadable, so what arena needs is unknown"
        );
    }

    #[test]
    fn a_tier_3_red_needs_code_review_when_routed_and_a_lane_sandbox_a_harness_that_holds_one() {
        let mut r = router();
        let red = v(r#"{"project":"game","type":"fix","title":"t","tags":"tier3 red"}"#);
        assert!(r
            .needs_why("codex", &red, false)
            .unwrap()
            .contains("lacks the code_review capability"));
        assert_eq!(r.needs_why("codex", &red, true), None);
        r.lane_sandboxed = true;
        assert!(r
            .needs_why("codex", &v(ITEM), false)
            .unwrap()
            .ends_with("(capabilities in M): no profile"));
    }

    #[test]
    fn a_metered_harness_takes_scored_tier_1_work_while_no_account_has_room() {
        let r = router();
        let dry = Pass {
            account_room: false,
            ..pass()
        };
        let go = |it: &str, extra: &str, p: &Pass| {
            let ver =
                format!(r#"{{"candidates":[{{"harness":"paid","model":"m","fit":0}}]{extra}}}"#);
            r.route(&v(it), &v(&ver), p).why
        };
        let trial = r#","trial":"paid:m""#;
        assert!(go(ITEM, "", &dry).contains("only a class it was promoted for or its trial pick"));
        assert_eq!(
            go(ITEM, trial, &pass()),
            "paid: pay-per-use, and an account has room"
        );
        assert_eq!(go(ITEM, trial, &dry), "");
        assert_eq!(go(ITEM, r#","promoted":["paid:m"]"#, &dry), "");
        let t2 = r#"{"slug":"x","project":"game","type":"fix","title":"t","tags":"tier2"}"#;
        assert!(go(t2, trial, &dry).ends_with("takes tier-1 work only, and this is tier 2"));
    }

    #[test]
    fn a_plan_item_goes_to_a_pane_or_a_run_that_resumes() {
        let r = router();
        assert!(r.takes_plan("gw") && r.takes_plan("codex"));
        assert!(!r.takes_plan("boxed"));
    }

    #[test]
    fn a_sandboxed_harness_takes_a_canary_that_names_its_task() {
        let r = router();
        let why = |it: &str| r.sandbox_why(&v(it), "boxed", "m", &Value::Null);
        assert_eq!(why(r#"{"from":"canary","canary":"c1"}"#), None);
        assert!(why(r#"{"from":"canary"}"#)
            .unwrap()
            .starts_with("runs in a sandbox that sees its worktree alone"));
        assert!(why(ITEM).is_some());
    }

    #[test]
    fn a_cloud_ok_claude_item_that_names_no_model_goes_to_the_cloud() {
        assert!(cloud_routed(&v(r#"{"tags":"cloud-ok"}"#)));
        assert!(cloud_routed(&v(
            r#"{"agent":"claude-cloud","model":"cloud","tags":["a","cloud-ok"]}"#
        )));
        // NEGATIVE CONTROL: no tag, a named model, another harness
        for it in [
            r#"{"tags":"cloud"}"#,
            r#"{"model":"opus","tags":"cloud-ok"}"#,
            r#"{"agent":"codex","tags":"cloud-ok"}"#,
        ] {
            assert!(!cloud_routed(&v(it)), "{it}");
        }
    }

    #[test]
    fn a_thread_is_taken_up_only_by_its_own_harness_with_its_rollout_here_and_no_pr() {
        let d = Scratch::new("last-thread");
        write(&d.0.join("2026/rollout-1-th-1.jsonl"), "");
        let map = v(MAP);
        let of = |it: &str, h: &str| last_thread(&map, &v(it), h, &d.0).map(|(id, _)| id);
        let ran = r#"{"agent":"codex","sessions":"th-0 th-1"}"#;
        assert_eq!(of(ran, "codex"), Some("th-1".into()));
        assert_eq!(of(ran, "claude"), None);
        assert_eq!(of(r#"{"agent":"codex","sessions":"th-0"}"#, "codex"), None);
        let with_pr = r#"{"agent":"codex","sessions":"th-1","pr":"o/a#1"}"#;
        assert_eq!(of(with_pr, "codex"), None);
        assert_eq!(of(r#"{"sessions":"th-1"}"#, "codex"), None);
    }
}
