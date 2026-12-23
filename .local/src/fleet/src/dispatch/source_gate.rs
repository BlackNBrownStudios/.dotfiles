//! Whether a source, a model's own route or a ladder harness takes a start now: the one answer the
//! route, the canary return, the trainee floor and a direct run read, so what would refuse a start
//! skips the pick instead of failing on every pass.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), under the settings
//! trainee.sh exports (trainee_store):
//! source-held H M SRC                    why SRC takes no start of harness H's model M now, exit 0, or nothing and exit 1 (canary-return.sh)
//! ladder-open H                          why H takes no more ladder rows, exit 1, or nothing and exit 0 (trainee.sh)
//! trainee-route-holds H...               a JSON object, source -> why, of each source one of whose trainee routes is refused (trainee.sh)
//! direct-why --verdict V H M             why the pair cannot run the item on stdin directly, exit 1, or nothing and exit 0 (trainee.sh)

use super::ladder::{self, project_ok};
use super::op::{answer, item, Ops};
use super::sys;
use super::trainee_gate::Gate;
use crate::ask::sys::Ran;
use crate::call::emit;
use crate::json::{self, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// The waiting diffs a ladder harness may hold when lanes.yaml names no `max_waiting`.
// limit(order): a waiting diff is unreviewed work, and more of it only waits behind the reviewer
const MAX_WAITING: f64 = 2.0;

/// shared_read (pace.sh) for a read this process makes: the answer kept under PICK_SHARE for the
/// round of picks, in the files that function keeps, so a bash reader and this one share one read.
fn shared(key: &str, read: impl FnOnce() -> Ran) -> Ran {
    let Some(dir) = sys::var("PICK_SHARE") else {
        return read();
    };
    let base = Path::new(&dir).join(key.replace('/', "%"));
    let file = |ext: &str| format!("{}.{ext}", base.display());
    let text = |ext: &str| std::fs::read_to_string(file(ext));
    if let Some(code) = text("rc").ok().and_then(|t| t.trim().parse().ok()) {
        return Ran {
            code,
            out: text("out").unwrap_or_default(),
            err: text("err").unwrap_or_default(),
        };
    }
    let r = read();
    // rc last: it is what says the other two are whole.
    for (ext, t) in [
        ("out", &r.out),
        ("err", &r.err),
        ("rc", &r.code.to_string()),
    ] {
        let _ = std::fs::write(file(ext), t);
    }
    r
}

/// The harness map, the rooms `claude-acct room --json` gave (ACCT_ROWS) and what this process has
/// asked of a ladder so far.
pub(super) struct Sources {
    pub map: Value,
    pub file: String,
    pub rows: Value,
    ladders: RefCell<HashMap<String, Option<String>>>,
}

impl Sources {
    pub(super) fn load() -> Sources {
        let file = sys::harnesses();
        Sources {
            map: ladder::harness_map(&file),
            file,
            rows: sys::var("ACCT_ROWS")
                .and_then(|t| json::parse(&t))
                .unwrap_or(Value::Null),
            ladders: RefCell::default(),
        }
    }

    pub(super) fn entry(&self, h: &str) -> &Value {
        self.map.at("harnesses").at(h)
    }

    /// A key of the harness's entry as text, empty when it names none.
    pub(super) fn text(&self, h: &str, key: &str) -> String {
        super::key_text(self.entry(h), key)
    }

    pub(super) fn is(&self, h: &str, key: &str) -> bool {
        matches!(self.entry(h).at(key), Value::Bool(true))
    }

    /// Why the source takes no start: a run on it ended on a provider refusal and its window has not
    /// reset. The 11-19 canary lane sent 8 runs into one spent 5h budget, each dying at its first
    /// message. A hand `start --harness` ignores it, like every room check.
    fn provider_hold(src: &str) -> Option<String> {
        let ledger = std::fs::read_to_string(sys::provider_ends()).ok()?;
        ladder::hold_why(&ledger, src, crate::clock::now())
    }

    /// Why the model's own route takes no start now (its deployment budget, its pace, or the
    /// upstream's refusal until its window resets). A claude-cloud launcher has no route to ask.
    /// Asked once a round of picks for each source and route: the route's limits do not move with the
    /// round's pending picks, and each caller reads the source's room fresh first.
    fn route_held(&self, h: &str, m: &str, src: &str) -> Option<String> {
        let r = super::launch::route(&self.map, h, m);
        if r.is_empty() || ladder::launcher_of(&self.map, h) == "claude-cloud" {
            return None;
        }
        let ran = shared(&format!("route {src} {r}"), || {
            sys::acct(&["room", "--source", src, "--model", &r])
        });
        (!ran.ok()).then(|| format!("{}{}", ran.out, ran.err).trim_end().to_string())
    }

    /// Why `src` takes no start of the harness's model now: a provider hold, no room in the rows, or
    /// the model's own route spent.
    pub(super) fn held(&self, h: &str, m: &str, src: &str) -> Option<String> {
        if let Some(why) = Sources::provider_hold(src) {
            return Some(why);
        }
        let mut of = self
            .rows
            .at("sources")
            .items()
            .iter()
            .filter(|s| s.at("name").as_str() == Some(src))
            .peekable();
        let room = of.peek().map(|s| s.at("room").at("why").text());
        if of.any(|s| matches!(s.at("room").at("ok"), Value::Bool(true))) {
            return self.route_held(h, m, src);
        }
        Some(match room {
            Some(why) => format!("{src}: {why}"),
            None => format!("no source {src} in claude-acct room --json"),
        })
    }

    /// The first refusal of a route among the harness's trainee models (lanes.yaml candidates). One
    /// refused route shuts the harness: route picks its model by the slug, so a row the floor promoted
    /// could draw the refused one and wait in the queue. Go's monthly limit refused every go route
    /// while trainee-pool read go open (ar-7867).
    fn ladder_route(&self, conf: &Value, h: &str) -> Option<String> {
        let src = self.text(h, "source");
        conf.at("candidates")
            .items()
            .iter()
            .filter(|c| c.at("harness").as_str() == Some(h) && c.at("model").truthy())
            .find_map(|c| self.route_held(h, &c.at("model").text(), &src))
    }

    /// Why the harness takes no more ladder rows. It is open when:
    /// - lanes.yaml has a trainee block with candidates, so the off switch, `candidates: []`, stops a
    ///   direct run too, which lands with no review,
    /// - no provider hold stands on its source,
    /// - its source has room (`claude-acct room --source`): the cap computed in the sources file from
    ///   the provider's published limit, less every item live on it, canaries and other harnesses
    ///   included, so a trainee's slots are what the canaries leave; a source with no such cap takes
    ///   trainees while its pace and budget have room (no hand-set count, ar-8419),
    /// - no route of its trainee models is refused,
    /// - it holds fewer waiting diffs than the block's `max_waiting`, so a review that waits on claude
    ///   stops a harness only once that many of its diffs wait, never at its first.
    pub(super) fn ladder_shut(&self, conf: &Value, h: &str) -> Option<String> {
        if let Some(known) = self.ladders.borrow().get(h) {
            return known.clone();
        }
        let why = self.ladder_read(conf, h);
        self.ladders.borrow_mut().insert(h.into(), why.clone());
        why
    }

    fn ladder_read(&self, conf: &Value, h: &str) -> Option<String> {
        if conf.at("candidates").items().is_empty() {
            return Some("lanes.yaml has no trainee: lane (model-lane trainee)".into());
        }
        let src = self.text(h, "source");
        if src.is_empty() {
            return Some(format!("{h} has no source in {}", self.file));
        }
        if let Some(why) = Sources::provider_hold(&src) {
            return Some(format!("{h}: {why}"));
        }
        let r = sys::acct(&["room", "--source", &src, "--json"]);
        let row = json::parse(&r.out).unwrap_or(Value::Null);
        let room = row.at("room");
        let why = if room.at("ok").truthy() {
            String::new()
        } else {
            super::key_text(room, "why")
        };
        if !r.ok() || !why.is_empty() {
            let why = Some(why).filter(|w| !w.is_empty());
            let why = why.unwrap_or("claude-acct room --source gave no answer".into());
            return Some(format!("{h}: {src}: {why}"));
        }
        if let Some(why) = self.ladder_route(conf, h) {
            return Some(format!("{h}: {why}"));
        }
        let Some(waiting) = waiting(h) else {
            return Some(format!(
                "the queue is unreadable, so {h}'s ladder rows are unknown"
            ));
        };
        let max = conf.at("max_waiting");
        let max = if max.truthy() {
            max.as_f64().unwrap_or(0.0)
        } else {
            MAX_WAITING
        };
        (waiting as f64 >= max)
            .then(|| format!("{h} holds {waiting} waiting diffs, its max_waiting in lanes.yaml"))
    }

    /// Why the pair cannot run the item directly. A trainee pair that model-lane score promoted for a
    /// class (the ladder's third rung) is in the verdict's `direct` for that class, apart from a
    /// lane's `promoted`, which is no licence to land unreviewed. It runs a row the ladder's row gate
    /// lets through, of any #pts, still in its sandbox, at tier 1 and inside the harness's ladder
    /// slots, and its diff lands on CI with no review (dispatch/direct.rs).
    pub(super) fn direct_why(
        &self,
        gate: &Gate,
        it: &Value,
        h: &str,
        m: &str,
        verdict: &Value,
    ) -> Option<String> {
        if self.text(h, "sandbox").is_empty() {
            return Some(format!("{h} runs in no lane sandbox"));
        }
        let pair = format!("{h}:{m}");
        if !names(verdict, "direct", &pair) {
            return Some(format!(
                "model-lane promoted {pair} for no class of this item"
            ));
        }
        gate.row_why(it, "a direct run", &["1".into()], 0)
            .or_else(|| self.ladder_shut(&gate.conf, h))
    }

    /// Why no trainee run on `h` takes the item: the row's own tests, then a ladder slot on `h`.
    pub(super) fn trainee_why(&self, gate: &Gate, it: &Value, h: &str) -> Option<String> {
        gate.why(it, Some(h))
            .or_else(|| self.ladder_shut(&gate.conf, h))
    }

    /// Why the harness may not run the project's work (its `projects` allowlist), or that the list
    /// cannot be read, which refuses too. A harness with no list takes every project.
    pub(super) fn project_why(&self, h: &str, project: &str) -> Option<String> {
        let (e, f) = (self.entry(h), &self.file);
        if !matches!(e, Value::Obj(_)) {
            return Some(format!("its project allowlist cannot be read from {f}"));
        }
        e.get("projects")?;
        match project_ok(e, project, f) {
            Ok(true) => None,
            Err(why) => Some(why),
            Ok(false) => {
                let ps: Vec<_> = e.at("projects").items().iter().map(Value::text).collect();
                if ps.is_empty() {
                    return Some(format!("its projects in {f} allows no project"));
                }
                let this = if project.is_empty() {
                    "an item with no project"
                } else {
                    project
                };
                Some(format!(
                    "it takes only {} work (projects in {f}), and this is {this}",
                    ps.join(",")
                ))
            }
        }
    }
}

/// Whether the verdict's list `key` names the pair.
pub(super) fn names(verdict: &Value, key: &str, pair: &str) -> bool {
    let list = verdict.at(key).items();
    list.iter().any(|x| x.as_str() == Some(pair))
}

/// The rows a ladder run took on the harness that wait to be landed or sent back; None when the queue
/// is unreadable. One read of the active items serves a round of picks.
fn waiting(h: &str) -> Option<usize> {
    let r = shared("active-queue", || {
        let (code, out) = super::snap::active(&sys::var("SCRATCH").unwrap_or_default());
        Ran {
            code,
            out,
            err: String::new(),
        }
    });
    if !r.ok() {
        return None;
    }
    ladder::ladder_counts(&super::runnow::slurp(&r.out).ok()?, h).ok()
}

pub(crate) const OPS: &Ops = &[
    ("source-held", &[], 3, |c| {
        let s = Sources::load();
        let (h, src) = (c.word(0, "a harness")?, c.word(2, "a source")?);
        let why = s.held(h, c.words.get(1).map_or("", String::as_str), src);
        Ok(1 - answer(why))
    }),
    ("ladder-open", &[], 1, |c| {
        let conf = Gate::load()?.conf;
        let h = c.word(0, "a harness")?;
        Ok(answer(Sources::load().ladder_shut(&conf, h)))
    }),
    ("trainee-route-holds", &[], usize::MAX, |c| {
        let (s, conf) = (Sources::load(), Gate::load()?.conf);
        let mut held = Value::Obj(vec![]);
        for h in &c.words {
            let src = s.text(h, "source");
            if let Some(why) = s.ladder_route(&conf, h).filter(|_| !src.is_empty()) {
                let own = why.strip_prefix(&format!("{src}: ")).unwrap_or(&why);
                held.put(&src, json::text(own));
            }
        }
        emit(held.to_json());
        Ok(0)
    }),
    ("direct-why", &["--verdict"], 2, |c| {
        let it = item(c)?;
        let verdict = c.flag("--verdict").and_then(json::parse);
        let (h, m) = (c.word(0, "a harness")?, c.words.get(1));
        Ok(answer(Sources::load().direct_why(
            &Gate::load()?,
            &it,
            h,
            m.map_or("", String::as_str),
            &verdict.unwrap_or(Value::Null),
        )))
    }),
];

#[cfg(test)]
impl Sources {
    pub(super) fn of(map: &str, rows: &str) -> Sources {
        Sources {
            map: json::parse(map).unwrap(),
            file: "M".into(),
            rows: json::parse(rows).unwrap(),
            ladders: RefCell::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_with_no_room_or_no_row_is_held_with_its_why() {
        let rows = r#"{"sources":[{"name":"go","room":{"ok":false,"why":"over pace"}},{"name":"nim","room":{"ok":true}}]}"#;
        let s = Sources::of(r#"{"harnesses":{"go":{}}}"#, rows);
        assert_eq!(s.held("go", "m", "go").as_deref(), Some("go: over pace"));
        assert_eq!(s.held("go", "m", "nim"), None);
        assert_eq!(
            s.held("go", "m", "zed").as_deref(),
            Some("no source zed in claude-acct room --json")
        );
    }

    #[test]
    fn a_project_allowlist_refuses_what_it_leaves_out_and_what_it_cannot_say() {
        let s = Sources::of(
            r#"{"harnesses":{"any":{},"two":{"projects":["a","b"]},"none":{"projects":[]},"bad":{"projects":"a"}}}"#,
            "{}",
        );
        assert_eq!(s.project_why("any", "x"), None);
        assert_eq!(s.project_why("two", "b"), None);
        let why = |h: &str, p: &str| s.project_why(h, p).unwrap();
        assert_eq!(
            why("two", ""),
            "it takes only a,b work (projects in M), and this is an item with no project"
        );
        assert_eq!(why("none", "a"), "its projects in M allows no project");
        assert_eq!(
            why("bad", "a"),
            "its projects in M is not a list of project names"
        );
        assert_eq!(
            why("gone", "a"),
            "its project allowlist cannot be read from M"
        );
    }
}
