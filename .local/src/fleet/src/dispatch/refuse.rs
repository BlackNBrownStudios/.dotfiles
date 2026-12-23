//! Why a harness may not take an item: every check route (route.rs) makes of a candidate past its
//! rank, and the ladder's own gate, which the trainee floor, a direct run and the canary return ask
//! too. Each answers the reason, or none when it lets the item through; a list that cannot be read
//! refuses.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), each reading what
//! place_env exports (hosts.sh). A why op prints the reason and exits 1, or exits 0 with none:
//! trainee-why [--harness H] < item             why no trainee takes the item, with H why none on it does or no ladder slot is open there (trainee.sh)
//! direct-why --harness H --model M [--verdict V] < item   why the pair cannot run the item directly (start.sh, queue.sh)
//! sandbox-item-why --harness H < item          why a sandboxed harness cannot run the item (launch.sh gateway_launch)
//! ladder-open-why H                            why H takes no more ladder rows (trainee.sh)
//! ladder-route-why H                           the first refusal of a route among H's trainee models (trainee.sh)
//! source-held-why H M SRC                      why SRC takes no start of H's model now, exit 0; exit 1 with none (canary-return.sh)
//! resume-thread H < item                       `<thread id> <rollout file>` a start of the item on H takes up, or nothing (start.sh, launch.sh)

use super::ladder::{self, harness_map, launcher_of, project_ok};
use super::op::{item, line, text_out, Ops};
use super::pace::has_tag;
use super::reads::item_tier;
use super::trainee_gate::Gate;
use super::{key_text, shell_text, sys};
use crate::ask::sys::{run, Opt, Ran};
use crate::call::{need, Call};
use crate::clock;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// The launchers whose runs go through the LiteLLM gateway.
const GATEWAY_LAUNCHERS: [&str; 2] = ["opencode", "claude-lazer"]; // mechanism: launcher names, as SPENDS_GATEWAY_JQ's in the entry

type Ask = Box<dyn Fn(&[&str]) -> Ran>;
type Active = Box<dyn Fn() -> Option<Vec<Value>>>;

/// What the checks read, once for every candidate and item of the call.
pub(crate) struct Refuse {
    pub gate: Gate,
    /// The harness map and its path; null when unreadable.
    pub map: Value,
    pub file: String,
    /// fleet-bench's matrix.json, its stacks and excluded kinds; null when unreadable.
    pub matrix: Value,
    pub matrix_file: String,
    /// The lane sandbox, empty for none.
    pub sandbox: String,
    /// The provider-ends ledger.
    pub ends: String,
    /// `claude-acct room --json` as the caller read it; null when it gave none.
    pub rooms: Value,
    /// The account acct_room picked, and whether it picked one.
    pub acct_dir: String,
    pub acct_ok: bool,
    pub cleanup: String,
    /// The Codex rollouts' directory.
    pub threads: PathBuf,
    /// The round's shared reads (PICK_SHARE); empty for none.
    pub share: String,
    /// Why the gateway serves no run, read once.
    pub gateway: OnceCell<Option<String>>,
    pub ask: Ask,
    pub active: Active,
}

/// An item's project, empty for none.
pub(crate) fn project(it: &Value) -> String {
    key_text(it, "project")
}

pub(crate) fn is_canary(it: &Value) -> bool {
    it.at("from").as_str() == Some("canary")
}

/// The harness an item names, claude for none.
pub(crate) fn agent(it: &Value) -> String {
    match it.at("agent") {
        a if a.truthy() => shell_text(a),
        _ => "claude".into(),
    }
}

/// Whether the human pinned the item to a harness: one other than claude (or claude-cloud, which
/// cloud_routed reads) that no route recorded, so a requeued routed item routes again.
pub(crate) fn pinned(it: &Value) -> bool {
    let a = agent(it);
    a != "claude" && a != "claude-cloud" && a != key_text(it, "routed")
}

impl Refuse {
    pub fn load() -> Result<Refuse, String> {
        let var = |k: &str| sys::var(k).unwrap_or_default();
        let file = sys::harnesses();
        let matrix_file = var("MATRIX");
        let read = |p: &str| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
        let gateway = OnceCell::new();
        if var("GATEWAY_READ") == "1" {
            let _ = gateway.set(sys::var("GATEWAY_DOWN"));
        }
        let scratch = var("SCRATCH");
        Ok(Refuse {
            gate: Gate::load()?,
            map: harness_map(&file),
            file,
            matrix: harness_map(&matrix_file),
            matrix_file,
            sandbox: var("DISPATCH_SANDBOX_PROFILE"),
            ends: read(&sys::provider_ends()).unwrap_or_default(),
            rooms: json::parse(&var("ACCT_ROWS")).unwrap_or(Value::Null),
            acct_dir: var("ACCT_DIR"),
            acct_ok: var("ACCT_RC") == "0",
            cleanup: var("DISPATCH_CLEANUP_PROJECTS"),
            threads: PathBuf::from(var("CODEX_SESSIONS")),
            share: var("PICK_SHARE"),
            gateway,
            ask: Box::new(|words| {
                let o = Opt {
                    capture_err: true,
                    ..Opt::default()
                };
                run(words, &o)
            }),
            active: Box::new(move || {
                let (rc, text) = super::snap::active(&scratch);
                (rc == 0).then(|| json::values(&text))
            }),
        })
    }

    pub fn harness(&self, h: &str) -> &Value {
        self.map.at("harnesses").at(h)
    }

    fn flag(&self, h: &str, key: &str) -> bool {
        *self.harness(h).at(key) == Value::Bool(true)
    }

    pub fn headless(&self, h: &str) -> bool {
        self.flag(h, "headless")
    }

    pub fn metered(&self, h: &str) -> bool {
        self.flag(h, "metered")
    }

    /// It can run a plan item: a pane that waits on the human at its plan, or a headless run that
    /// resumes, which posts the plan as an ask and is resumed on the answer.
    pub fn takes_plan(&self, h: &str) -> bool {
        !self.headless(h) || self.flag(h, "resume")
    }

    pub fn source(&self, h: &str) -> String {
        key_text(self.harness(h), "source")
    }

    pub fn sandboxed(&self, h: &str) -> bool {
        !key_text(self.harness(h), "sandbox").is_empty()
    }

    pub fn tier(&self, it: &Value) -> u8 {
        item_tier(it, &self.cleanup)
    }

    /// Why the gateway cannot serve a run while the cluster is red or unreadable, read once a pass
    /// (the caller keeps `gateway` for the next op).
    pub fn gateway_down(&self) -> Option<&str> {
        let read = || {
            let infra = (self.ask)(&["fleet-shepherd", "infra"]).out;
            let infra = infra.trim_end();
            if infra.is_empty() {
                return None;
            }
            let get = |url: &str| {
                let r = (self.ask)(&["curl", "-sS", "-f", "-m", "10", url]);
                r.ok().then_some(r.out)
            };
            super::marks::gateway_why(&self.file, get).map(|w| format!("{infra}, and {w}"))
        };
        self.gateway.get_or_init(read).as_deref()
    }

    pub fn spends_gateway(&self, h: &str) -> bool {
        GATEWAY_LAUNCHERS.contains(&launcher_of(&self.map, h).as_str())
    }

    /// Why the harness may not run that project's work: its provider may train on or review its
    /// input, so its `projects` names the public ones; a harness with none takes every project
    /// (harness-projects.sh harness_project_why, which fleet-bench's canary queue reads too).
    pub fn project_why(&self, h: &str, project: &str) -> Option<String> {
        let (e, file) = (self.harness(h), &self.file);
        if !matches!(e, Value::Obj(_)) {
            return Some(format!("its project allowlist cannot be read from {file}"));
        }
        e.get("projects")?;
        let names = e.at("projects").items();
        match project_ok(e, project, file) {
            Ok(true) => None,
            Err(why) => Some(why),
            Ok(false) if names.is_empty() => {
                Some(format!("its projects in {file} allows no project"))
            }
            Ok(false) => {
                let names: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
                let this = if project.is_empty() {
                    "an item with no project"
                } else {
                    project
                };
                Some(format!(
                    "it takes only {} work (projects in {file}), and this is {this}",
                    names.join(",")
                ))
            }
        }
    }

    /// Why the item's tier is over the harness's `max_tier`, held until its runs score beside
    /// claude's. A canary replays a merged PR and opens none, and a trainee row's diff is landed or
    /// rejected by a review, so neither is held; only in a lane sandbox, where every run but a
    /// canary or a direct one is stamped a trainee's. Why: the human held unscored harnesses off
    /// anything critical (2026-11-12).
    pub fn tier_why(&self, h: &str, it: &Value) -> Option<String> {
        let file = &self.file;
        if !matches!(self.map, Value::Obj(_)) {
            return Some(format!("{file} is unreadable, so its max_tier is unknown"));
        }
        let max: u8 = match self.harness(h).get("max_tier")?.to_json().as_str() {
            "1" => 1,
            "2" => 2,
            "3" => 3,
            _ => return Some(format!("its max_tier in {file} is not 1, 2 or 3")),
        };
        let tier = self.tier(it);
        if is_canary(it) || tier <= max || (self.sandboxed(h) && self.trainee_why(it, h).is_none())
        {
            return None;
        }
        Some(format!("it takes tier {max} work at most (max_tier in {file}, until its runs score beside claude), and this is tier {tier}"))
    }

    /// Whether the item's kind opens a PR: its `exit` in kinds.json is pr or empty, or it has no
    /// kind. A kind kinds.json does not register opens none, so a verify row, which only reports,
    /// needs no CI gate.
    fn opens_pr(&self, it: &Value) -> bool {
        let kind = self.gate.item_kind(it);
        kind.is_empty() || matches!(self.gate.kinds.exit_of(&kind), Some("" | "pr"))
    }

    /// Why the harness lacks a capability the item needs, from its `capabilities` in the map (the
    /// vocabulary and each one's why are the map's top-level `capabilities`): adding a harness is a
    /// map entry, never new code here. A row needs lane_sandbox under a sandbox profile,
    /// code_review when routed (not pinned) as a tier-3 red (agent-land wants a Review line there,
    /// and a red starts with no --pr-only), and each stack-bound one when its project is in that
    /// stack of the matrix and its kind opens a PR.
    pub fn needs_why(&self, h: &str, it: &Value, tier: u8, pinned: bool) -> Option<String> {
        let has = self.harness(h).at("capabilities").items();
        let lacks = |cap: &str| !has.iter().any(|c| c.as_str() == Some(cap));
        let mut needs: Vec<&str> = vec![];
        if !self.sandbox.is_empty() {
            needs.push("lane_sandbox");
        }
        if !pinned && tier == 3 && has_tag(it, "red") {
            needs.push("code_review");
        }
        let all = self.map.at("capabilities").entries();
        if !is_canary(it) && self.opens_pr(it) {
            if !matches!(self.map, Value::Obj(_)) {
                return Some(format!(
                    "{} is unreadable, so its capabilities are unknown",
                    self.file
                ));
            }
            let project = project(it);
            for (cap, about) in all
                .iter()
                .filter(|(c, a)| a.at("stack").truthy() && lacks(c))
            {
                if !matches!(self.matrix, Value::Obj(_)) {
                    return Some(format!(
                        "the stack list {} is unreadable, so what {project} needs is unknown",
                        self.matrix_file
                    ));
                }
                if self.in_stack(about.at("stack"), &project) {
                    needs.push(cap);
                }
            }
        }
        let cap = needs.into_iter().find(|c| lacks(c))?;
        let why = key_text(self.map.at("capabilities").at(cap), "why");
        let tail = if why.is_empty() {
            why
        } else {
            format!(": {why}")
        };
        Some(format!(
            "it lacks the {cap} capability (capabilities in {}){tail}",
            self.file
        ))
    }

    fn in_stack(&self, stack: &Value, project: &str) -> bool {
        let projects = self.matrix.at("stacks").at(&stack.text()).at("projects");
        projects.items().iter().any(|p| p.as_str() == Some(project))
    }

    /// The first `excluded` kind of the matrix whose `match` (a case-insensitive ERE) hits the
    /// item's headline or one of its tags written `#tag`, counting only an entry whose `stack`,
    /// when it names one, holds the item's project; Err when the matrix or a match does not read.
    /// A `harness` there scopes nothing.
    pub fn excluded(&self, it: &Value) -> Result<Option<String>, ()> {
        if !matches!(self.matrix, Value::Obj(_)) {
            return Err(());
        }
        let tags = match it.at("tags") {
            Value::Arr(a) => a.iter().map(Value::text).collect::<Vec<_>>().join(" "),
            _ => key_text(it, "tags"),
        };
        let tags: Vec<String> = tags.split_whitespace().map(|t| format!("#{t}")).collect();
        let text = format!("{} {}", crate::queue::store::headline(it), tags.join(" "));
        let project = project(it);
        for e in self.matrix.at("excluded").items() {
            let (kind, hit, stack) = (e.at("kind"), e.at("match"), e.at("stack"));
            if !kind.truthy()
                || !hit.truthy()
                || (stack.truthy() && !self.in_stack(stack, &project))
            {
                continue;
            }
            let re = Ere::icase(&hit.text());
            if !re.ok() {
                return Err(());
            }
            if text.lines().any(|l| re.is_match(l)) {
                return Ok(Some(kind.text()));
            }
        }
        Ok(None)
    }

    /// Why no trainee on the harness takes the item: the row's own gate, then a ladder slot open.
    pub fn trainee_why(&self, it: &Value, h: &str) -> Option<String> {
        let row = self.gate.why(it, Some(h));
        row.or_else(|| self.ladder_open_why(h))
    }

    /// Why the pair cannot run the item directly. A trainee pair model-lane promoted for a class is
    /// in the verdict's `direct` for it, apart from a lane's `promoted`, which is no licence to land
    /// unreviewed; it runs a tier-1 row of any #pts, still in its sandbox and inside the harness's
    /// ladder slots, and its diff lands on CI with no review (direct.rs).
    pub fn direct_why(&self, it: &Value, h: &str, m: &str, verdict: &Value) -> Option<String> {
        if !self.sandboxed(h) {
            return Some(format!("{h} runs in no lane sandbox"));
        }
        let pair = format!("{h}:{m}");
        let direct = verdict.at("direct").items();
        if !direct.iter().any(|p| p.as_str() == Some(&pair)) {
            return Some(format!(
                "model-lane promoted {pair} for no class of this item"
            ));
        }
        let row = self.gate.row_why(it, "a direct run", &["1".into()], 0);
        row.or_else(|| self.ladder_open_why(h))
    }

    /// Why a sandboxed harness cannot run the item: its run sees its worktree alone (no skills,
    /// queue, gh or push), so it takes a canary that names its task, a row of a class the pair was
    /// promoted for, or a trainee row, and fleet-dispatch runs the steps around it.
    pub fn sandbox_why(&self, it: &Value, h: &str, m: &str, verdict: &Value) -> Option<String> {
        if is_canary(it) && !key_text(it, "canary").is_empty()
            || !m.is_empty() && self.direct_why(it, h, m, verdict).is_none()
        {
            return None;
        }
        let why = self.trainee_why(it, h)?;
        Some(format!("runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:), a class promoted for it or a trainee row, and {why}"))
    }

    /// Why the harness takes no more ladder rows. Open when lanes.yaml has a trainee block (its off
    /// switch, `candidates: []`, stops a direct run too), no provider hold stands on its source, the
    /// source has room (its cap less every item live on it, canaries included, so a trainee's slots
    /// are what they leave), no route of its trainee models is refused, and it holds fewer waiting
    /// diffs than the block's `max_waiting`, so a review that waits on claude stops a harness only
    /// once that many wait.
    pub fn ladder_open_why(&self, h: &str) -> Option<String> {
        if self.gate.conf.at("candidates").items().is_empty() {
            return Some("lanes.yaml has no trainee: lane (model-lane trainee)".into());
        }
        let src = self.source(h);
        if src.is_empty() {
            return Some(format!("{h} has no source in {}", self.file));
        }
        if let Some(hold) = self.hold(&src) {
            return Some(format!("{h}: {hold}"));
        }
        let r = (self.ask)(&["claude-acct", "room", "--source", &src, "--json"]);
        let row = json::parse(&r.out).unwrap_or(Value::Null);
        let shut = if row.at("room").at("ok").truthy() {
            String::new()
        } else {
            key_text(row.at("room"), "why")
        };
        if !r.ok() || !shut.is_empty() {
            let why = if shut.is_empty() {
                "claude-acct room --source gave no answer"
            } else {
                &shut
            };
            return Some(format!("{h}: {src}: {why}"));
        }
        if let Some(why) = self.ladder_route_why(h) {
            return Some(format!("{h}: {why}"));
        }
        let count = |a: Vec<Value>| ladder::ladder_counts(&a, h).ok();
        let Some(waiting) = self.active_items().and_then(count) else {
            return Some(format!(
                "the queue is unreadable, so {h}'s ladder rows are unknown"
            ));
        };
        let max = self
            .gate
            .conf
            .or("max_waiting", &Value::Num(2.0))
            .text()
            .parse()
            .unwrap_or(0);
        (waiting >= max)
            .then(|| format!("{h} holds {waiting} waiting diffs, its max_waiting in lanes.yaml"))
    }

    /// The first refusal of a route among the harness's trainee models. One refused route shuts the
    /// harness: a row's model is picked by its slug, so a row the floor promoted could draw the
    /// refused one and wait in the queue (ar-7867).
    pub fn ladder_route_why(&self, h: &str) -> Option<String> {
        let src = self.source(h);
        let mine = |c: &&Value| c.at("harness").as_str() == Some(h) && c.at("model").truthy();
        let models = self.gate.conf.at("candidates").items();
        models
            .iter()
            .filter(mine)
            .find_map(|c| self.route_held_why(h, &c.at("model").text(), &src))
    }

    fn hold(&self, src: &str) -> Option<String> {
        ladder::hold_why(&self.ends, src, clock::now())
    }

    /// Why the source takes no start of the harness's model now: a provider hold, no room in the
    /// caller's rows, or the model's own route spent, which every start but a claude-cloud one asks,
    /// so what would refuse the start is skipped, never a failed start on every pass.
    pub fn source_held_why(&self, h: &str, m: &str, src: &str) -> Option<String> {
        if let Some(hold) = self.hold(src) {
            return Some(hold);
        }
        let sources = self.rooms.at("sources").items();
        let mut mine = sources
            .iter()
            .filter(|s| s.at("name").as_str() == Some(src));
        if mine
            .clone()
            .any(|s| *s.at("room").at("ok") == Value::Bool(true))
        {
            return self.route_held_why(h, m, src);
        }
        Some(mine.next().map_or_else(
            || format!("no source {src} in claude-acct room --json"),
            |s| format!("{src}: {}", s.at("room").at("why").text()),
        ))
    }

    /// Why the model's own route takes no start now: its deployment budget, its pace, or the
    /// upstream's refusal until its window resets. Asked once a round of picks for each source and
    /// route (`shared`), since the route's limits do not move with the round's pending picks, and
    /// each caller reads the source's room fresh first.
    fn route_held_why(&self, h: &str, m: &str, src: &str) -> Option<String> {
        if launcher_of(&self.map, h) == "claude-cloud" {
            return None;
        }
        let r = super::launch::route(&self.map, h, m);
        if r.is_empty() {
            return None;
        }
        let words = [
            "claude-acct",
            "room",
            "--source",
            src,
            "--model",
            r.as_str(),
        ];
        let got = self.shared(&format!("route {src} {r}"), || (self.ask)(&words));
        (!got.ok()).then(|| format!("{}{}", got.out, got.err).trim_end().to_string())
    }

    fn active_items(&self) -> Option<Vec<Value>> {
        let got = self.shared("active-queue", || match (self.active)() {
            Some(items) => Ran {
                out: items.iter().map(|i| i.to_json() + "\n").collect(),
                ..Ran::none(0)
            },
            None => Ran::none(1),
        });
        got.ok().then(|| json::values(&got.out))
    }

    /// `read`'s answer, taken once for every op of the round that shares PICK_SHARE and replayed
    /// from its `.out`, `.err` and `.rc` files, as pace.sh shared_read keeps them.
    fn shared(&self, key: &str, read: impl FnOnce() -> Ran) -> Ran {
        if self.share.is_empty() {
            return read();
        }
        let at =
            |ext: &str| Path::new(&self.share).join(format!("{}.{ext}", key.replace('/', "%")));
        let kept = |ext: &str| std::fs::read_to_string(at(ext));
        if let Ok(rc) = kept("rc") {
            return Ran {
                code: rc.trim().parse().unwrap_or(1),
                out: kept("out").unwrap_or_default(),
                err: kept("err").unwrap_or_default(),
            };
        }
        let r = read();
        // The code last: a file set is whole once it is there. One that cannot be kept is read again.
        let _ = std::fs::write(at("out"), &r.out)
            .and_then(|()| std::fs::write(at("err"), &r.err))
            .and_then(|()| std::fs::write(at("rc"), format!("{}\n", r.code)));
        r
    }

    /// `<thread id> <rollout file>` when a start of the item on that harness takes up its last run's
    /// thread instead of starting cold: the harness resumes, the last run was on it, its rollout is
    /// on disk, and the item has no PR (fix_ci_brief owns a PR's red) and is no canary, which is
    /// scored fresh. So a requeue at the usage limit, an answered ask and a plan's approval go on.
    pub fn resume_thread(&self, it: &Value, h: &str) -> Option<String> {
        if !self.flag(h, "resume")
            || agent(it) != h
            || !key_text(it, "pr").is_empty()
            || is_canary(it)
        {
            return None;
        }
        let (id, f) = ladder::item_rollout(it, launcher_of(&self.map, h), &self.threads)?;
        Some(format!("{id} {}", f.display()))
    }
}

/// A why op's answer: the reason and exit 1, or exit 0 with none.
fn refused(why: Option<String>) -> i32 {
    let rc = i32::from(why.is_some());
    line(why);
    rc
}

/// `--verdict`'s JSON, null for none or an empty one.
pub(crate) fn verdict(c: &Call) -> Value {
    let text = c.flag("--verdict").unwrap_or("");
    json::parse(text).unwrap_or(Value::Null)
}

pub(crate) const OPS: &Ops = &[
    ("trainee-why", &["--harness"], 0, |c| {
        let (r, it) = (Refuse::load()?, item(c)?);
        Ok(refused(match c.flag("--harness") {
            Some(h) => r.trainee_why(&it, h),
            None => r.gate.why(&it, None),
        }))
    }),
    (
        "direct-why",
        &["--harness", "--model", "--verdict"],
        0,
        |c| {
            let (h, m) = (need(c, "--harness")?, need(c, "--model")?);
            Ok(refused(Refuse::load()?.direct_why(
                &item(c)?,
                h,
                m,
                &verdict(c),
            )))
        },
    ),
    ("sandbox-item-why", &["--harness"], 0, |c| {
        let h = need(c, "--harness")?;
        Ok(refused(Refuse::load()?.sandbox_why(
            &item(c)?,
            h,
            "",
            &Value::Null,
        )))
    }),
    ("ladder-open-why", &[], 1, |c| {
        Ok(refused(
            Refuse::load()?.ladder_open_why(c.word(0, "a harness")?),
        ))
    }),
    ("ladder-route-why", &[], 1, |c| {
        Ok(refused(
            Refuse::load()?.ladder_route_why(c.word(0, "a harness")?),
        ))
    }),
    ("source-held-why", &[], 3, |c| {
        let (h, m) = (c.word(0, "a harness")?, c.word(1, "a model")?);
        let why = Refuse::load()?.source_held_why(h, m, c.word(2, "a source")?);
        Ok(why.map_or(1, |w| text_out(&w)))
    }),
    ("resume-thread", &[], 1, |c| {
        Ok(line(
            Refuse::load()?.resume_thread(&item(c)?, c.word(0, "a harness")?),
        ))
    }),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    pub(crate) fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    /// A Refuse over a small map: `codex` (headless, resumes), `box` (sandboxed trainee), `paid`
    /// (metered), `glm` (a gateway launcher); codex and box have room, no account does.
    pub(crate) fn refuse() -> Refuse {
        let map = v(
            r#"{"capabilities":{"unity_gate":{"stack":"unity","why":"a unity PR needs the CI gate line"},"code_review":{},"lane_sandbox":{}},
"harnesses":{"claude":{"launcher":"claude"},
"codex":{"launcher":"codex","source":"codex","headless":true,"resume":true,"models":{"sol":"gpt"}},
"box":{"launcher":"opencode","source":"box","sandbox":"box","headless":true,"projects":["game"],"max_tier":1,"models":{"glm":"p/glm-5"}},
"paid":{"launcher":"paid","source":"paid","metered":true},
"glm":{"launcher":"claude-lazer","source":"lazer"}}}"#,
        );
        let conf = v(
            r#"{"points":3,"tiers":["1"],"max_waiting":1,"candidates":[{"harness":"box","model":"glm"}]}"#,
        );
        Refuse {
            gate: Gate::over(conf, map.at("harnesses").clone()),
            map,
            file: "map.json".into(),
            matrix: v(r##"{"stacks":{"unity":{"projects":["arena"]}},
"excluded":[{"kind":null,"match":"x"},{"kind":"deploy","match":"\\bdeploy\\b|ingress"},{"kind":"editor","match":"#requested","stack":"unity"}]}"##),
            matrix_file: "matrix.json".into(),
            sandbox: String::new(),
            ends: String::new(),
            rooms: v(r#"{"accounts":[{"dir":"/a","rank":1}],"sources":[
{"name":"codex","rank":0.5,"room":{"ok":true}},{"name":"box","rank":2,"room":{"ok":true}},
{"name":"paid","rank":0.1,"room":{"ok":true}},{"name":"lazer","rank":3,"room":{"ok":false,"why":"over its pace"}}]}"#),
            acct_dir: "/a".into(),
            acct_ok: false,
            cleanup: String::new(),
            threads: PathBuf::from("/nowhere"),
            share: String::new(),
            gateway: OnceCell::from(None),
            ask: Box::new(|_| Ran::none(0)),
            active: Box::new(|| Some(vec![])),
        }
    }

    #[test]
    fn a_harness_takes_the_projects_its_entry_lists_and_none_an_unread_entry_names() {
        let mut r = refuse();
        assert_eq!(r.project_why("codex", "any"), None);
        assert_eq!(r.project_why("box", "game"), None);
        assert_eq!(
            r.project_why("box", "app").unwrap(),
            "it takes only game work (projects in map.json), and this is app"
        );
        assert!(r
            .project_why("box", "")
            .unwrap()
            .ends_with("this is an item with no project"));
        assert_eq!(
            r.project_why("gone", "app").unwrap(),
            "its project allowlist cannot be read from map.json"
        );
        r.map = v(r#"{"harnesses":{"box":{"projects":[]}}}"#);
        assert_eq!(
            r.project_why("box", "app").unwrap(),
            "its projects in map.json allows no project"
        );
    }

    #[test]
    fn a_harness_not_scored_yet_takes_no_tier_over_its_max() {
        let mut r = refuse();
        let it = v(r#"{"project":"game","tags":"tier2"}"#);
        assert_eq!(r.tier_why("codex", &it), None);
        assert_eq!(r.tier_why("box", &it).unwrap(), "it takes tier 1 work at most (max_tier in map.json, until its runs score beside claude), and this is tier 2");
        assert_eq!(r.tier_why("box", &v(r#"{"project":"game"}"#)), None);
        // A canary opens no PR, so its tier holds nothing.
        assert_eq!(
            r.tier_why("box", &v(r#"{"tags":"tier2","from":"canary"}"#)),
            None
        );
        r.map = Value::Null;
        assert_eq!(
            r.tier_why("box", &it).unwrap(),
            "map.json is unreadable, so its max_tier is unknown"
        );
    }

    #[test]
    fn a_stack_s_capability_is_needed_only_by_a_row_of_it_that_opens_a_pr() {
        let mut r = refuse();
        let it = v(r#"{"project":"arena","title":"fix the menu"}"#);
        assert_eq!(r.needs_why("codex", &it, 1, false).unwrap(), "it lacks the unity_gate capability (capabilities in map.json): a unity PR needs the CI gate line");
        // NEGATIVE CONTROLS: another project, a kind that opens no PR, a canary.
        for ok in [
            r#"{"project":"game"}"#,
            r#"{"project":"arena","type":"verify"}"#,
            r#"{"project":"arena","from":"canary"}"#,
        ] {
            assert_eq!(r.needs_why("codex", &v(ok), 1, false), None, "{ok}");
        }
        r.matrix = Value::Null;
        assert_eq!(
            r.needs_why("codex", &it, 1, false).unwrap(),
            "the stack list matrix.json is unreadable, so what arena needs is unknown"
        );
        let red = v(r#"{"project":"game","tags":"red"}"#);
        r.matrix = v("{}");
        assert!(r
            .needs_why("codex", &red, 3, false)
            .unwrap()
            .starts_with("it lacks the code_review"));
        assert_eq!(r.needs_why("codex", &red, 3, true), None);
        r.sandbox = "lane".into();
        assert!(r
            .needs_why("codex", &red, 1, true)
            .unwrap()
            .starts_with("it lacks the lane_sandbox"));
    }

    #[test]
    fn excluded_work_is_matched_on_the_headline_and_the_tags() {
        let mut r = refuse();
        let kind = |r: &Refuse, it: &str| r.excluded(&v(it));
        assert_eq!(
            kind(&r, r#"{"title":"Deploy it"}"#),
            Ok(Some("deploy".into()))
        );
        assert_eq!(
            kind(&r, r#"{"task":"\n  apply the ingress\nmore"}"#),
            Ok(Some("deploy".into()))
        );
        let asked = r#"{"title":"x","project":"arena","tags":"requested"}"#;
        assert_eq!(kind(&r, asked), Ok(Some("editor".into())));
        assert_eq!(kind(&r, &asked.replace("arena", "game")), Ok(None));
        assert_eq!(kind(&r, r#"{"title":"redeployment notes"}"#), Ok(None));
        r.matrix = v(r#"{"excluded":[{"kind":"k","match":"("}]}"#);
        assert_eq!(kind(&r, r#"{"title":"x"}"#), Err(()));
        r.matrix = Value::Null;
        assert_eq!(kind(&r, r#"{"title":"x"}"#), Err(()));
    }

    #[test]
    fn a_ladder_is_open_until_a_hold_its_room_a_route_or_its_waiting_diffs_shut_it() {
        assert_eq!(refuse().ladder_open_why("box"), None);
        let mut r = refuse();
        r.gate.conf = v("{}");
        assert_eq!(
            r.ladder_open_why("box").unwrap(),
            "lanes.yaml has no trainee: lane (model-lane trainee)"
        );
        let mut r = refuse();
        r.ends = format!("run\tbox\t{}\n", clock::now() + 600);
        assert!(r.ladder_open_why("box").unwrap().starts_with("box: "));
        let mut r = refuse();
        r.ask = Box::new(|w| Ran {
            out: if w.contains(&"--json") {
                r#"{"room":{"ok":false,"why":"3 of 3 slots"}}"#.into()
            } else {
                String::new()
            },
            ..Ran::none(0)
        });
        assert_eq!(r.ladder_open_why("box").unwrap(), "box: box: 3 of 3 slots");
        r.ask = Box::new(|_| Ran::none(1));
        assert_eq!(
            r.ladder_open_why("box").unwrap(),
            "box: box: claude-acct room --source gave no answer"
        );
        // The route alone refuses: the model's own budget, by the gateway's name for it.
        r.ask = Box::new(|w| match w.contains(&"--model") {
            true => Ran {
                code: 1,
                out: format!("{} is spent\n", w[5]),
                ..Ran::none(1)
            },
            false => Ran::none(0),
        });
        assert_eq!(r.ladder_open_why("box").unwrap(), "box: glm-5 is spent");
        let mut r = refuse();
        r.active = Box::new(|| None);
        assert_eq!(
            r.ladder_open_why("box").unwrap(),
            "the queue is unreadable, so box's ladder rows are unknown"
        );
    }

    #[test]
    fn a_source_is_held_by_its_room_and_named_when_the_rooms_lack_it() {
        let mut r = refuse();
        assert_eq!(r.source_held_why("codex", "sol", "codex"), None);
        assert_eq!(
            r.source_held_why("glm", "m", "lazer").unwrap(),
            "lazer: over its pace"
        );
        assert_eq!(
            r.source_held_why("glm", "m", "gone").unwrap(),
            "no source gone in claude-acct room --json"
        );
        r.ask = Box::new(|_| Ran {
            err: "spent until 5\n".into(),
            ..Ran::none(1)
        });
        assert_eq!(
            r.source_held_why("codex", "sol", "codex").unwrap(),
            "spent until 5"
        );
        // NEGATIVE CONTROL: a model with no route of its own asks for none.
        assert_eq!(r.source_held_why("codex", "other", "codex"), None);
    }

    #[test]
    fn a_shared_read_runs_once_a_round_and_replays_the_files_the_entry_writes() {
        let d = Scratch::new("refuse-share");
        let mut r = refuse();
        r.share = d.0.display().to_string();
        r.ask = Box::new(|_| Ran {
            code: 1,
            out: "spent\n".into(),
            ..Ran::none(1)
        });
        assert_eq!(r.source_held_why("codex", "sol", "codex").unwrap(), "spent");
        r.ask = Box::new(|_| panic!("asked twice"));
        assert_eq!(r.source_held_why("codex", "sol", "codex").unwrap(), "spent");
        write(&d.0.join("route codex gpt.rc"), "0\n");
        assert_eq!(r.source_held_why("codex", "sol", "codex"), None);
    }

    #[test]
    fn a_direct_run_needs_the_sandbox_and_a_pair_promoted_for_the_class() {
        let r = refuse();
        let it = v(r#"{"project":"game"}"#);
        assert_eq!(
            r.direct_why(&it, "codex", "sol", &Value::Null).unwrap(),
            "codex runs in no lane sandbox"
        );
        assert_eq!(
            r.direct_why(&it, "box", "glm", &v(r#"{"promoted":["box:glm"]}"#))
                .unwrap(),
            "model-lane promoted box:glm for no class of this item"
        );
        let canary = v(r#"{"from":"canary","canary":"c1"}"#);
        assert_eq!(r.sandbox_why(&canary, "box", "", &Value::Null), None);
        assert!(r
            .sandbox_why(&it, "box", "glm", &Value::Null)
            .unwrap()
            .starts_with("runs in a sandbox that sees its worktree alone"));
    }

    #[test]
    fn a_pin_is_the_human_s_and_a_routed_harness_is_not() {
        assert!(pinned(&v(r#"{"agent":"codex"}"#)));
        assert!(!pinned(&v(r#"{"agent":"codex","routed":"codex"}"#)));
        assert!(!pinned(&v(r#"{"agent":"claude-cloud"}"#)));
        assert!(!pinned(&v("{}")));
    }
}
