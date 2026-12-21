//! The one audit writer for a row: [`super::run`] records each `do` row it ran, whichever surface
//! asked (the kblab CLI, the hub TUI, agent-web), so a surface says only who is asking and never
//! builds an entry. Which line a row writes (`<noun>.<verb past>`, its target, what was asked) is
//! defined here and nowhere else.

use serde_json::{Map, Value};

use super::{Args, Ctx, Def};
use crate::audit::{self, Entry};
use crate::session_actions::{Fail, Failure};

/// Who is asking, for the line a row writes. A [`Ctx`] with none writes no line (a read, a test).
#[derive(Clone, Copy)]
pub struct Audit<'a> {
    pub actor: &'a str,
    /// `cli`, `hub` or `web`.
    pub via: &'static str,
    /// Where the line goes: the operator log, unless a test swaps it.
    pub sink: fn(&Entry),
}

impl<'a> Audit<'a> {
    pub fn new(actor: &'a str, via: &'static str) -> Self {
        Audit {
            actor,
            via,
            sink: audit::record,
        }
    }
}

impl<'a> Ctx<'a> {
    /// This context, recording each `do` row it runs under `actor` as `via`.
    pub fn audited(self, actor: &'a str, via: &'static str) -> Self {
        Ctx {
            audit: Some(Audit::new(actor, via)),
            ..self
        }
    }
}

/// The audit action of a run (`session.parked`).
pub(super) fn action(def: &Def) -> String {
    match def.name {
        "ask-unpark" => "ask.unparked".into(),
        "proposal-accept" => "proposal.accepted".into(),
        "proposal-reject" => "proposal.rejected".into(),
        _ => format!("{}.{}", def.noun, audit::past(def.verb)),
    }
}

/// The params a row is aimed at, recorded as its target in this order.
const TARGET: [&str; 4] = ["profile", "target", "line", "session_id"];

/// The params `def`'s line names as its target: the `TARGET` ones, or for a row that declares
/// none of them its first required param (`item-add`'s project, `machine-mode`'s mode).
fn target_keys(def: &Def) -> Vec<&'static str> {
    if def.params.iter().any(|p| TARGET.contains(&p.name)) {
        return TARGET.to_vec();
    }
    def.params
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name)
        .take(1)
        .collect()
}

/// The target (the `keys` params that are set, joined) and `to` (every other param `kept` names)
/// of a line. Free text typed into a session (`fleet-shepherd say`'s `text`) is kept as its
/// length: a pane at a password prompt gets the password.
fn fields(args: &Args, keys: &[&str], kept: impl Fn(&str) -> bool) -> (String, Value) {
    let target = keys
        .iter()
        .filter_map(|k| args.get(*k))
        .filter(|v| !v.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let mut to = Map::new();
    for (k, v) in args {
        if v.is_empty() || keys.contains(&k.as_str()) || !kept(k) {
            continue;
        }
        match k.as_str() {
            "text" => to.insert("chars".into(), v.chars().count().into()),
            _ => to.insert(k.clone(), v.clone().into()),
        };
    }
    (target, Value::Object(to))
}

/// The entry for `def` run on `args`: only the params the row declares are recorded.
pub(super) fn entry(def: &Def, args: &Args, a: &Audit) -> Entry {
    if def.name == "project-focus" {
        let (target, to) = fields(args, &["target"], |k| {
            def.params.iter().any(|p| p.name == k)
        });
        return Entry::new(a.actor, "project.prio-set", &target, a.via).to(to);
    }
    if def.name == "board-write" {
        if let Ok(w) = super::board_write(args) {
            return w.audit_entry(a.actor, a.via);
        }
    }
    let (target, to) = fields(args, &target_keys(def), |k| {
        def.params.iter().any(|p| p.name == k)
    });
    Entry::new(a.actor, &action(def), &target, a.via).to(to)
}

/// Write the line for a `do` row that was asked, unless nobody is recorded or the row was refused
/// for want of a confirm (a question still open, not an action).
pub(super) fn record(
    def: &Def,
    args: &Args,
    confirmed: bool,
    ctx: &Ctx,
    r: &Result<String, Failure>,
) {
    let Some(a) = &ctx.audit else { return };
    if def.is_view() || (def.confirm != super::Confirm::No && !confirmed) {
        return;
    }
    let r = r.as_ref().map(|_| ()).map_err(|f| f.to_string());
    (a.sink)(&entry(def, args, a).outcome_of(&r));
}

/// A name no row has: the refusal, written as `action.refused` with the params sent (a `text`
/// as its length) so a probe of the route shows on the log.
pub fn refuse_unknown(name: &str, args: &Args, ctx: &Ctx) -> Failure {
    let f = Failure::new(Fail::Refused, format!("no action {name}"));
    if let Some(a) = &ctx.audit {
        let (target, to) = fields(args, &TARGET, |k| !["name", "confirm"].contains(&k));
        let mut e = Entry::new(a.actor, "action.refused", &target, a.via).to(to);
        e.result = audit::failed(&f.to_string());
        (a.sink)(&e);
    }
    f
}
