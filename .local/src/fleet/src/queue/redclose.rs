//! `red-close-check --slug <s>`: the two checks of a red item's done ok, run before the queue lock (moveverbs.rs
//! move_), the watch's then the cause's; each refusal exits 6 (AQ_EX_WATCH_OPEN), so reap and the shepherd park
//! the item in review and close it on the first pass after its red clears.
//!
//! The watch check: a red item for a Sentinel watch (item_watch) closes ok only while the watch reads OK on a
//! recheck (watch_probe), not known here, quarantined under an owner, or routed to `alert` or `owned:<row>`
//! (watch_route_owned: such an item's job is the ask or the owner, not the red). Its fix lands with agent-land,
//! which resolves the watch with the PR.
//!
//! The cause check: a red item with a cause: and no watch (a runner, unit, alert, log or hold red) closes ok while
//! triage still lists that cause (`fleet-triage triage --causes`) only once it holds its proof: merged:, which
//! triage reads as the cause's owner past the close (cause_tries), or proves_at:, its fixer's time the probe can
//! first read the fix. Else triage reads the close as a try that did not hold, reopens the row and escalates
//! (ar-9703, plan pasted-content-id-4d39-abstract-llama P7). A landed_by_other close names no merge of its own, so
//! triage reads it as a try too and it needs proves_at the same way. The list takes seconds, hence before the
//! lock; one that cannot be read is said on stderr and lets the close through, as a watch not known here does.
//!
//! The helpers are twins of lib/watch-item.sh's (red_causes, red_cause_needs, item_watch, json_watch, watch_quarantine,
//! watch_probe, watch_route_owned, watch_close_held), which agent-land and fleet-dispatch still read: change both
//! together. json_watch and watch_close_held serve fleet-sessions' watch_wait_text (sessions/stops.rs).
//!
//! Exit: 0 the close may go on (notes on stderr); 6 refused (why on stderr); 1 twin copies (said on stderr); 75 the watch loop
//! could not take its lock (re-run); 64 a bad call.

use super::cli::{find_item, EX_TEMPFAIL};
use super::hold::{body, has_word, head};
use super::story::{self, last_line, Extra};
use super::writers;
use crate::board_keys::{key_watch, WATCH_KEY_ERE};
use crate::call::Call;
use crate::ere::Ere;
use crate::json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const OPS: [(&str, &[&str]); 1] = [("red-close-check", &["--slug", "--held"])];

/// mechanism: AQ_EX_WATCH_OPEN, the exit move and reap read as a red close refused.
const EX_WATCH_OPEN: i32 = 6;

/// The programs the checks ask: on PATH, and a run's exit and output (stderr joined when `merged`, else dropped).
pub(crate) trait Progs {
    fn on_path(&self, prog: &str) -> bool;
    fn run(&self, prog: &str, args: &[&str], merged: bool) -> (i32, String);
}

pub(crate) struct Real;

impl Progs for Real {
    fn on_path(&self, prog: &str) -> bool {
        writers::on_path(prog)
    }

    fn run(&self, prog: &str, args: &[&str], merged: bool) -> (i32, String) {
        let mut cmd = Command::new(prog);
        cmd.args(args);
        story::exec(
            cmd,
            &Extra {
                merged,
                ..Extra::default()
            },
        )
    }
}

/// Where the cause list comes from: RED_CAUSES_FILE (fleet-dispatch reap reads the list once a pass) when set,
/// else `fleet-triage triage --causes` bounded by RED_CAUSES_TIMEOUT_S.
struct Causes {
    file: String,
    secs: String,
}

impl Causes {
    fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let secs = var("RED_CAUSES_TIMEOUT_S");
        // mechanism: a bound on one read, past which the close goes through, no operator choice; measured: six
        // reads took 7.5 to 10.1 s on the workstation at load 2.6 to 5 (2026-12-16)
        let secs = if secs.is_empty() { "60".into() } else { secs };
        Causes {
            file: var("RED_CAUSES_FILE"),
            secs,
        }
    }
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let slug = c.need("--slug")?;
    let dir = Path::new(c.need("--dir")?);
    let f = match find_item(c, dir, slug, false, None)? {
        // Twins exit 1, as store_rc ends a move that finds them; a busy lock keeps its 75.
        Err(rc) => return Ok(if rc == EX_TEMPFAIL { rc } else { 1 }),
        Ok(None) => return Ok(0),
        Ok(Some(f)) => f,
    };
    let fs = f.to_string_lossy();
    let mut title = head(&fs, "title");
    if title.is_empty() {
        title = body(&f).split('\n').next().unwrap_or("").to_string();
    }
    let item = Red {
        slug,
        tags: head(&fs, "tags"),
        title,
        merged: head(&fs, "merged"),
        proves_at: head(&fs, "proves_at"),
    };
    let (rc, said) = check(&item, &Real, &Causes::from_env());
    for l in said {
        eprintln!("{l}");
    }
    Ok(rc)
}

/// The fields of the item the checks read.
struct Red<'a> {
    slug: &'a str,
    tags: String,
    title: String,
    merged: String,
    proves_at: String,
}

/// Both checks: the exit and the stderr lines.
fn check(i: &Red, p: &dyn Progs, causes: &Causes) -> (i32, Vec<String>) {
    let mut said = Vec::new();
    let rc = watch_check(i, p, &mut said);
    if rc != 0 {
        return (rc, said);
    }
    (cause_check(i, p, causes, &mut said), said)
}

fn watch_check(i: &Red, p: &dyn Progs, said: &mut Vec<String>) -> i32 {
    let Some(w) = item_watch(&i.tags, &i.title) else {
        return 0;
    };
    if let Some(r) = route_owned(p, &w) {
        said.push(format!(
            "agent-queue: watch {w} routes to {r}, so its close is not probed"
        ));
        return 0;
    }
    let (rc, out) = probe(p, "recheck", &w);
    if rc == EX_TEMPFAIL {
        said.push(format!("agent-queue: {out}"));
        return EX_TEMPFAIL;
    }
    if rc == 0 {
        if !out.ends_with(" OK") {
            said.push(format!("agent-queue: {out}"));
        }
        return 0;
    }
    let slug = i.slug;
    said.push(format!("agent-queue: {slug} is a red item for watch {w}, and done ok would say that red is gone: {out}. Land its fix with agent-land <N>, which resolves the watch with the PR and closes the item once it reads OK; a PR that fixed one KPI of a many-KPI watch leaves the item in review (agent-queue move {slug} review) until the watch reads OK"));
    // gate: aq-watch-close
    EX_WATCH_OPEN
}

fn cause_check(i: &Red, p: &dyn Progs, causes: &Causes, said: &mut Vec<String>) -> i32 {
    let cs = cause_needs(i);
    if cs.is_empty() {
        return 0;
    }
    let slug = i.slug;
    let Some(out) = red_causes(p, causes) else {
        said.push(format!("agent-queue: {slug}'s cause {} not checked (fleet-triage triage --causes could not be read)", cs.join(" ")));
        return 0;
    };
    let Some(c) = listed(&out, &cs) else {
        return 0;
    };
    said.push(format!("agent-queue: {slug} is a red item whose cause {c} triage still lists, and done ok with no merge would say that red is gone. Set when its probe can first read the fix (agent-queue set {slug} proves_at=<UTC, e.g. 2026-11-22T12:00:00Z>) and close it again, or leave it in review (agent-queue move {slug} review) until the red clears"));
    // gate: aq-red-close
    EX_WATCH_OPEN
}

/// The first of `cs` the list names: each line's words before its first tab, in order.
fn listed(out: &str, cs: &[String]) -> Option<String> {
    out.lines().find_map(|l| {
        let tags = l.split('\t').next().unwrap_or("");
        tags.split_whitespace().find_map(|w| {
            let c = w.strip_prefix("cause:")?;
            cs.iter().any(|x| x == c).then(|| c.to_string())
        })
    })
}

/// item_watch: the watch name of a `red` item for a Sentinel watch (key_watch of its title), else none.
fn item_watch(tags: &str, title: &str) -> Option<String> {
    if !has_word(tags, "red") {
        return None;
    }
    key_watch(&Ere::new(WATCH_KEY_ERE), title).filter(|w| !w.is_empty())
}

/// json_watch: item_watch of a queue item's JSON: its tags, and its title or else its task's first line.
pub(crate) fn json_watch(item: &Value) -> Option<String> {
    let tags = if item.at("tags").truthy() {
        item.at("tags").text()
    } else {
        String::new()
    };
    let title = if item.at("title").truthy() {
        item.at("title").text()
    } else {
        let task = item.at("task").as_str().unwrap_or("");
        task.split('\n').next().unwrap_or("").to_string()
    };
    item_watch(&tags, &title)
}

/// Where Sentinel keeps each watch's `<w>.state` and `<w>.lastrun`: SENTINEL_STATE, else the watch-companion
/// state dir.
pub(crate) fn sentinel_state() -> PathBuf {
    match std::env::var_os("SENTINEL_STATE").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            Path::new(&home).join(".local/state/watch-companion")
        }
    }
}

/// watch_close_held: true while watch `w` would refuse its red item's close: its state reads TRIP or ERROR (a probe
/// that errors refuses it too), from a run at or after `epoch` when one is given, and triage routes it to neither
/// `alert` nor `owned:` and no owner holds it in quarantine. A trip older than `epoch` is the one a fix already
/// answered.
pub(crate) fn watch_close_held(p: &dyn Progs, st: &Path, w: &str, epoch: &str) -> bool {
    let read =
        |ext: &str| std::fs::read_to_string(st.join(format!("{w}.{ext}"))).unwrap_or_default();
    if !matches!(read("state").trim_end_matches('\n'), "TRIP" | "ERROR") {
        return false;
    }
    if !epoch.is_empty() {
        let num = |s: &str| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u128>().ok())
                .flatten()
        };
        match (num(read("lastrun").trim_end_matches('\n')), num(epoch)) {
            (Some(at), Some(e)) if at >= e => {}
            _ => return false,
        }
    }
    route_owned(p, w).is_none() && quarantine(p, w).is_none()
}

/// red_cause_needs: each cause: tag of a red item with no watch, merge or proves_at; nothing for any other item.
fn cause_needs(i: &Red) -> Vec<String> {
    let bare =
        item_watch(&i.tags, &i.title).is_none() && i.merged.is_empty() && i.proves_at.is_empty();
    if !has_word(&i.tags, "red") || !bare {
        return Vec::new();
    }
    i.tags
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("cause:"))
        .filter(|c| !c.is_empty())
        .map(String::from)
        .collect()
}

/// red_causes: the causes triage would queue now, `<tags> TAB <key>` a line; none when no fleet-triage is here,
/// or the read fails or outlasts the bound.
fn red_causes(p: &dyn Progs, causes: &Causes) -> Option<String> {
    if !causes.file.is_empty() {
        let text = std::fs::read_to_string(&causes.file).ok()?;
        return Some(text.trim_end_matches('\n').to_string());
    }
    if !p.on_path("fleet-triage") {
        return None;
    }
    let args = [causes.secs.as_str(), "fleet-triage", "triage", "--causes"];
    let (rc, out) = p.run("timeout", &args, false);
    (rc == 0).then_some(out)
}

/// watch_route_owned: the route when triage sends the watch's red to `alert` or `owned:<row>`; none for any
/// other route, and when fleet-triage cannot say, so the probe decides.
fn route_owned(p: &dyn Progs, w: &str) -> Option<String> {
    let (rc, out) = p.run(
        "fleet-triage",
        &["triage", "--route", &format!("watch {w}")],
        false,
    );
    if rc != 0 {
        return None;
    }
    let r = out
        .split('\n')
        .map(|l| l.split('\t').nth(1).unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    let owned = r == "alert" || r.strip_prefix("owned:").is_some_and(|x| !x.is_empty());
    owned.then_some(r)
}

/// watch_quarantine: `(owner, until)` while a quarantine with an owner holds the watch; none otherwise and when
/// the loop cannot say.
fn quarantine(p: &dyn Progs, w: &str) -> Option<(String, String)> {
    let (rc, out) = p.run("watch-companion-loop", &["quarantined"], false);
    if rc != 0 {
        return None;
    }
    out.lines().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        let owner = f.get(2).copied().unwrap_or("");
        (f[0] == w && !owner.is_empty() && owner != "-").then(|| {
            (
                owner.to_string(),
                f.get(1).copied().unwrap_or("").to_string(),
            )
        })
    })
}

/// watch_probe: `watch-companion-loop <verb> <w>` read as one line: 0 OK, not known here, no loop on PATH or
/// quarantined under an owner; 75 the loop's lock was busy; 1 it still trips or the call failed.
fn probe(p: &dyn Progs, verb: &str, w: &str) -> (i32, String) {
    if !p.on_path("watch-companion-loop") {
        return (
            0,
            format!("watch: {w} not checked (no watch-companion-loop on PATH)"),
        );
    }
    let (rc, out) = p.run("watch-companion-loop", &[verb, w], true);
    let last = last_line(&out);
    match rc {
        0 => (0, format!("watch: {w} OK")),
        2 if out.contains(&format!("no watch named {w}")) => (
            0,
            format!("watch: {w} not known here (exit 2), skipping probe check"),
        ),
        2 => (1, format!("watch-companion-loop {verb} {w}: {last}")),
        EX_TEMPFAIL => (
            EX_TEMPFAIL,
            format!("watch-companion-loop {verb} {w} could not take the lock (exit 75); re-run"),
        ),
        _ => {
            let trips = rc == 1 && (out.contains("TRIP") || out.contains("ERROR"));
            if let Some((owner, until)) = trips.then(|| quarantine(p, w)).flatten() {
                return (0, format!("watch: {w} still trips on {verb}, quarantined under {owner} until {until}, so its close is not probed"));
            }
            let tail = if out.is_empty() {
                String::new()
            } else {
                format!(": {last}")
            };
            (
                1,
                format!("watch {w} did not read OK on {verb} (exit {rc}){tail}"),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Programs by rule: the first `(substring of "prog args", rc, out)` that matches answers; none on PATH
    /// unless named in `path`.
    struct Fake {
        path: Vec<&'static str>,
        rules: Vec<(&'static str, i32, &'static str)>,
        calls: RefCell<Vec<String>>,
    }

    impl Progs for Fake {
        fn on_path(&self, prog: &str) -> bool {
            self.path.contains(&prog)
        }
        fn run(&self, prog: &str, args: &[&str], _merged: bool) -> (i32, String) {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            self.rules
                .iter()
                .find(|(s, _, _)| line.contains(s))
                .map_or((127, String::new()), |(_, rc, out)| (*rc, out.to_string()))
        }
    }

    fn fake(path: &[&'static str], rules: &[(&'static str, i32, &'static str)]) -> Fake {
        Fake {
            path: path.to_vec(),
            rules: rules.to_vec(),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn red(tags: &str, title: &str) -> Red<'static> {
        Red {
            slug: "fix-w",
            tags: tags.into(),
            title: title.into(),
            merged: String::new(),
            proves_at: String::new(),
        }
    }

    fn no_file() -> Causes {
        Causes {
            file: String::new(),
            secs: "60".into(),
        }
    }

    const WATCH: &str = "check(watch): gw-errors tripped";

    #[test]
    fn a_watch_that_still_trips_refuses_the_close() {
        let p = fake(
            &["watch-companion-loop"],
            &[("recheck gw-errors", 1, "gw-errors TRIP\n5xx 12")],
        );
        let (rc, said) = check(&red("red", WATCH), &p, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(
            said[0].contains("watch gw-errors did not read OK on recheck (exit 1): 5xx 12"),
            "{said:?}"
        );
        assert!(said[0].starts_with("agent-queue: fix-w is a red item for watch gw-errors"));
    }

    #[test]
    fn ok_unknown_quarantined_routed_or_no_loop_let_it_through() {
        let ok = fake(&["watch-companion-loop"], &[("recheck", 0, "")]);
        assert_eq!(check(&red("red", WATCH), &ok, &no_file()), (0, vec![]));
        let unknown = fake(
            &["watch-companion-loop"],
            &[("recheck", 2, "no watch named gw-errors")],
        );
        let (rc, said) = check(&red("red", WATCH), &unknown, &no_file());
        assert_eq!((rc, said[0].contains("not known here (exit 2)")), (0, true));
        let q = fake(
            &["watch-companion-loop"],
            &[
                ("recheck", 1, "TRIP"),
                (
                    "quarantined",
                    0,
                    "other\tx\tme\ngw-errors\t2026-12-20\tagent-9\twhy",
                ),
            ],
        );
        let (rc, said) = check(&red("red", WATCH), &q, &no_file());
        assert_eq!(rc, 0);
        assert!(said[0]
            .ends_with("quarantined under agent-9 until 2026-12-20, so its close is not probed"));
        let routed = fake(
            &["watch-companion-loop"],
            &[("--route", 0, "watch gw-errors\towned:ar-1")],
        );
        let (rc, said) = check(&red("red", WATCH), &routed, &no_file());
        assert_eq!(
            (rc, said[0].as_str()),
            (
                0,
                "agent-queue: watch gw-errors routes to owned:ar-1, so its close is not probed"
            )
        );
        let none = fake(&[], &[]);
        let (rc, said) = check(&red("red", WATCH), &none, &no_file());
        assert_eq!(
            (rc, said[0].contains("no watch-companion-loop on PATH")),
            (0, true)
        );
    }

    #[test]
    fn a_busy_loop_lock_is_tempfail() {
        let p = fake(&["watch-companion-loop"], &[("recheck", 75, "")]);
        let (rc, said) = check(&red("red", WATCH), &p, &no_file());
        assert_eq!(rc, EX_TEMPFAIL);
        assert!(said[0].ends_with("could not take the lock (exit 75); re-run"));
    }

    #[test]
    fn a_cause_triage_still_lists_refuses_unless_merged_or_proves_at() {
        let p = fake(
            &["fleet-triage"],
            &[(
                "--causes",
                0,
                "red cause:unit-x other\tkey\nred cause:runner-y\tk2",
            )],
        );
        let item = red("red cause:runner-y", "runner y down");
        let (rc, said) = check(&item, &p, &no_file());
        assert_eq!(rc, EX_WATCH_OPEN);
        assert!(said[0].starts_with(
            "agent-queue: fix-w is a red item whose cause runner-y triage still lists"
        ));
        assert_eq!(
            p.calls.borrow()[0],
            "timeout 60 fleet-triage triage --causes"
        );
        let proven = Red {
            proves_at: "2026-12-19T00:00:00Z".into(),
            ..red("red cause:runner-y", "t")
        };
        assert_eq!(check(&proven, &p, &no_file()), (0, vec![]));
        let gone = red("red cause:gone-z", "t");
        assert_eq!(check(&gone, &p, &no_file()), (0, vec![]));
        assert_eq!(
            check(&red("cause:runner-y", "t"), &p, &no_file()),
            (0, vec![])
        );
    }

    #[test]
    fn an_unread_cause_list_says_so_and_lets_it_through() {
        let p = fake(&[], &[]);
        let (rc, said) = check(&red("red cause:a cause:b", "t"), &p, &no_file());
        assert_eq!(rc, 0);
        assert_eq!(said, ["agent-queue: fix-w's cause a b not checked (fleet-triage triage --causes could not be read)"]);
        let s = crate::test_util::Scratch::new("redclose-causes");
        let file = s.0.join("causes");
        crate::test_util::write(&file, "red cause:a\tk\n");
        let from_file = Causes {
            file: file.to_string_lossy().into_owned(),
            secs: "60".into(),
        };
        assert_eq!(
            check(&red("red cause:a", "t"), &p, &from_file).0,
            EX_WATCH_OPEN
        );
        assert!(
            p.calls.borrow().is_empty(),
            "the file is read instead of triage"
        );
    }

    #[test]
    fn json_watch_reads_tags_and_the_title_or_the_tasks_first_line() {
        let item = |j: &str| crate::json::parse(j).unwrap();
        let titled = item(r#"{"tags":"red watch","title":"check(watch): queue-age tripped"}"#);
        assert_eq!(json_watch(&titled).as_deref(), Some("queue-age"));
        let tasked = item(r#"{"tags":"red","task":"check(watch): gw-errors tripped\nmore"}"#);
        assert_eq!(json_watch(&tasked).as_deref(), Some("gw-errors"));
        let plain = item(r#"{"tags":"fix","title":"check(watch): queue-age tripped"}"#);
        assert_eq!(json_watch(&plain), None);
        assert_eq!(json_watch(&item("{}")), None);
    }

    /// A Sentinel state dir holding `w`'s state and, when given, its lastrun.
    fn state_dir(tag: &str, state: &str, lastrun: Option<&str>) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("redclose-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("qa.state"), format!("{state}\n")).unwrap();
        if let Some(at) = lastrun {
            std::fs::write(d.join("qa.lastrun"), format!("{at}\n")).unwrap();
        }
        d
    }

    #[test]
    fn a_tripped_or_erroring_watch_holds_the_close_unless_routed_or_quarantined() {
        let none = fake(&[], &[]);
        let trip = state_dir("trip", "TRIP", None);
        assert!(watch_close_held(&none, &trip, "qa", ""));
        let error = state_dir("error", "ERROR", None);
        assert!(watch_close_held(&none, &error, "qa", ""));
        let ok = state_dir("ok", "OK", None);
        let quiet = fake(&[], &[]);
        assert!(!watch_close_held(&quiet, &ok, "qa", ""));
        assert!(quiet.calls.borrow().is_empty(), "an OK state costs no call");
        assert!(!watch_close_held(&none, &trip, "other", ""));
        let routed = fake(&[], &[("--route", 0, "watch qa\talert")]);
        assert!(!watch_close_held(&routed, &trip, "qa", ""));
        let unrouted = fake(&[], &[("--route", 0, "watch qa\tqueue")]);
        assert!(watch_close_held(&unrouted, &trip, "qa", ""));
        let held = fake(&[], &[("quarantined", 0, "qa\t2026-12-30\tagent-3\twhy")]);
        assert!(!watch_close_held(&held, &trip, "qa", ""));
        let ownerless = fake(&[], &[("quarantined", 0, "qa\t2026-12-30\t-\twhy")]);
        assert!(watch_close_held(&ownerless, &trip, "qa", ""));
        for d in [trip, error, ok] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn with_an_epoch_only_a_reading_at_or_after_it_holds() {
        let none = fake(&[], &[]);
        let d = state_dir("epoch", "TRIP", Some("200"));
        assert!(watch_close_held(&none, &d, "qa", "200"));
        assert!(watch_close_held(&none, &d, "qa", "150"));
        assert!(!watch_close_held(&none, &d, "qa", "201"));
        assert!(!watch_close_held(&none, &d, "qa", "x1"));
        let unread = state_dir("unread", "TRIP", None);
        assert!(!watch_close_held(&none, &unread, "qa", "1"));
        for d in [d, unread] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}
