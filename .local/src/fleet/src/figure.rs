//! hub-figure: one number from a hub-core card, for a script that must not count it again.
//!
//! `hub-figure [--fresh] [NAME]`. NAME is a figure of a card, as hub-core's `widget_doc::figures`
//! names it. needs_* is Home's Needs you card, read from `hub needs --json`: needs_headline (the
//! default, every row Home lists as waiting on the human), needs_only_you, needs_sessions,
//! needs_question, needs_blocked, needs_to_do, needs_your_turn, needs_decide and needs_parked. A
//! kind with no rows reads 0 (the card leaves a zero kind out). Any other name is read from
//! agent-web's `/widget.json?figures=true`, the cards over the reads it keeps (about 0.1s; a cold
//! `hub cards` took 28s to 58s at load 45, ar-7576), opened with the widget key on the fleet lease
//! holder, where agent-web runs ([`crate::agent_web`]; no key or no holder known, no figure). A card
//! figure absent from the answer is a card whose reader failed. chain_line is not a number: the work
//! chain as one line (hub-core chain.rs), read from `hub bar --json` `.chain.line` for the tmux
//! status line. fleet_pulse is not a number either: the fleet bars' settings and roster, four lines
//! from their own source and cache ([`pulse`]).
//!
//! Prints "?" and exits 1 when the figure cannot be read, and for a Needs you 0 counted while a read
//! failed (`errors` in `hub needs --json`): never a made-up 0 (dashboards.md rule 6).
//!
//! `hub needs --json` reads the whole fleet (about 4s, 11s under load), so a caller that ticks, the
//! tmux status bar every few seconds, would start a hub per tick. Each read's last answer is kept in
//! $HUB_FIGURE_CACHE (`.cards` and `.bar` beside it for the other two reads): an answer younger than
//! $HUB_FIGURE_TTL seconds is served as is, an older one is served while ONE background refresh
//! (flock) replaces it, and one older than $HUB_FIGURE_MAX_AGE is not served at all: the reader waits
//! for a fresh read, and prints "?" when that fails. --fresh always waits for a fresh read. With
//! nothing to serve, one caller reads and the rest wait for it; a failed read holds every other read
//! off for BACKOFF seconds, so a hub that is down is asked once, not once per tick.
//!
//! Env: HUB_FIGURE_HUB (the hub binary), AGENT_WEB_URL, HUB_FIGURE_CACHE, HUB_FIGURE_TTL (default
//! 60), HUB_FIGURE_MAX_AGE (default 900, the stale limit of waybar's needs chip).

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use agent_core::files::{flock_within, replace_private, touch, with_suffix, Mode};

use crate::{env_set, var_or};

mod pulse;
use fleet_base::json::{self, Value};

/// mechanism: seconds after a failed read before another is started
const BACKOFF: i64 = 30;
/// mechanism: the longest a caller waits on another caller's read
const LOCK_WAIT: u64 = 30;
/// The hidden first word of the one background refresh a stale serve starts.
const REFRESH: &str = "--refresh";

/// Where a figure comes from: its card's own export.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Needs,
    Bar,
    Cards,
}

fn kind_of(name: &str) -> Kind {
    if name.starts_with("needs_") {
        Kind::Needs
    } else if name == "chain_line" {
        Kind::Bar
    } else {
        Kind::Cards
    }
}

struct Figure {
    name: String,
    kind: Kind,
    cache: PathBuf,
    fail: PathBuf,
}

impl Figure {
    fn new(name: &str) -> Figure {
        let base = env_set("HUB_FIGURE_CACHE").map_or_else(default_cache, PathBuf::from);
        let kind = kind_of(name);
        let cache = match kind {
            Kind::Needs => base,
            Kind::Bar => with_suffix(&base, ".bar"),
            Kind::Cards => with_suffix(&base, ".cards"),
        };
        let fail = with_suffix(&cache, ".fail");
        Figure {
            name: name.into(),
            kind,
            cache,
            fail,
        }
    }

    fn lock(&self) -> std::io::Result<File> {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(with_suffix(&self.cache, ".lock"))
    }

    /// One read into the cache, renamed into place; false when it failed or gave no figures, and the
    /// old answer stays. A failure stamps the back-off, a success clears it.
    fn fetch(&self) -> bool {
        let kept = read(self.kind).and_then(|v| keep(self.kind, &v));
        let ok = kept.is_some_and(|k| replace_private(&self.cache, k.as_bytes()).is_ok());
        if ok {
            let _ = fs::remove_file(&self.fail);
        } else {
            touch(&self.fail);
        }
        ok
    }

    fn serve(&self) -> String {
        let cached = fs::read_to_string(&self.cache).ok();
        cached
            .and_then(|t| json::parse(&t))
            .map_or_else(String::new, |v| serve(self.kind, &self.name, &v))
    }
}

/// `${XDG_RUNTIME_DIR:-/tmp}/hub-figure.<uid>.json`.
fn default_cache() -> PathBuf {
    let dir = var_or("XDG_RUNTIME_DIR", "/tmp");
    let uid = agent_core::procmap::euid();
    Path::new(&dir).join(format!("hub-figure.{uid}.json"))
}

/// Seconds since `p` was written, None when it is not there.
fn age_of(p: &Path) -> Option<i64> {
    let m = fs::metadata(p).ok()?.modified().ok()?;
    Some(match SystemTime::now().duration_since(m) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    })
}

fn failed_lately(fail: &Path) -> bool {
    age_of(fail).is_some_and(|a| a < BACKOFF)
}

/// The source's answer, parsed: `hub needs --json`, `hub bar --json`, or agent-web's widget document.
fn read(kind: Kind) -> Option<Value> {
    let hub = var_or("HUB_FIGURE_HUB", "hub");
    let out = match kind {
        Kind::Needs => fleet_base::output(
            Command::new(hub)
                .args(["needs", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        ),
        Kind::Bar => fleet_base::output(
            Command::new(hub)
                .args(["bar", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        ),
        Kind::Cards => crate::agent_web::widget_figures(),
    }
    .ok()
    .filter(|o| o.status.success())?;
    json::parse(&String::from_utf8_lossy(&out.stdout))
}

/// What the cache keeps of an answer, None for one that carries no figures (never kept over a good one).
fn keep(kind: Kind, v: &Value) -> Option<String> {
    if kind == Kind::Bar {
        let line = v
            .dig(&["chain", "line"])
            .as_str()
            .filter(|l| !l.is_empty())?;
        return Some(Value::obj(vec![("line", json::text(line))]).to_json());
    }
    let figures = v.get("figures").filter(|f| matches!(f, Value::Obj(_)))?;
    Some(
        Value::obj(vec![
            ("figures", figures.clone()),
            ("errors", v.at("errors").clone()),
        ])
        .to_json(),
    )
}

/// The figure `name` out of a kept answer, empty when there is none to print.
fn serve(kind: Kind, name: &str, kept: &Value) -> String {
    let figures = kept.at("figures");
    match kind {
        Kind::Bar => kept.at("line").as_str().unwrap_or_default().to_string(),
        Kind::Cards => figures
            .at(name)
            .as_f64()
            .map_or_else(|| "?".into(), json::num),
        Kind::Needs => {
            if figures.at("needs_headline").as_f64().is_none() {
                return "?".into();
            }
            let errors = !kept.at("errors").items().is_empty();
            match figures.at(name) {
                v if !v.truthy() || v.as_f64() == Some(0.0) => {
                    if errors { "?" } else { "0" }.into()
                }
                v => v.as_f64().map_or_else(|| v.text(), json::num),
            }
        }
    }
}

/// Starts the one background refresh of `name`'s cache, detached from the caller's output, so a
/// status bar that ticks never waits for it.
fn refresh_behind(name: &str) {
    let Ok(me) = fleet_base::checkout::own_exe() else {
        return;
    };
    let mut c = Command::new(me);
    c.args([REFRESH, name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::spawn(&mut c);
}

const USAGE: &str = "usage: hub-figure [--fresh] [NAME]\n\nOne number from a hub-core card (default needs_headline), cached; ? and exit 1 when it cannot be read.\nfleet_pulse: the fleet bars' gatus base, stale window, roster and display, four lines.\nThe figure names and the cache: the fleet crate's src/figure.rs.";

/// hub-figure's entry.
pub fn run(args: &[String]) -> i32 {
    let mut words: Vec<&str> = args.iter().map(String::as_str).collect();
    if words.first() == Some(&REFRESH) {
        // One refresher at a time: a tick that loses the lock leaves the cache to the one that won.
        let f = Figure::new(words.get(1).copied().unwrap_or("needs_headline"));
        if let Ok(l) = f.lock() {
            if l.try_lock().is_ok() {
                f.fetch();
            }
        }
        return 0;
    }
    let fresh = words.first() == Some(&"--fresh");
    if fresh {
        words.remove(0);
    }
    if matches!(words.first(), Some(&"-h" | &"--help")) {
        println!("{USAGE}");
        return 0;
    }
    if words.first() == Some(&"fleet_pulse") {
        return pulse::run();
    }
    let f = Figure::new(words.first().copied().unwrap_or("needs_headline"));
    let ttl: i64 = var_or("HUB_FIGURE_TTL", "60").parse().unwrap_or(60);
    let max_age: i64 = var_or("HUB_FIGURE_MAX_AGE", "900").parse().unwrap_or(900);
    let unread = || {
        println!("?");
        1
    };
    let age = age_of(&f.cache);
    if fresh {
        if !f.fetch() {
            return unread();
        }
    } else if age.is_none_or(|a| a > max_age) {
        // Nothing to serve. One read at a time: a caller that loses the lock waits for the winner and
        // serves what it fetched, and after a failure none starts another for BACKOFF seconds.
        if failed_lately(&f.fail) {
            return unread();
        }
        let Ok(Some(_held)) = f
            .lock()
            .and_then(|l| flock_within(l, Mode::Exclusive, LOCK_WAIT))
        else {
            return unread();
        };
        if !age_of(&f.cache).is_some_and(|a| a <= ttl) && !f.fetch() {
            return unread();
        }
    } else if age.is_some_and(|a| a > ttl) && !failed_lately(&f.fail) {
        refresh_behind(&f.name);
    }
    let out = f.serve();
    if out.is_empty() || out == "?" {
        return unread();
    }
    println!("{out}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn a_needs_kind_the_card_leaves_out_reads_0_unless_a_read_failed() {
        let ok = kept(r#"{"figures":{"needs_headline":54,"needs_question":4},"errors":[]}"#);
        assert_eq!(serve(Kind::Needs, "needs_headline", &ok), "54");
        assert_eq!(serve(Kind::Needs, "needs_blocked", &ok), "0");
        let bad = kept(r#"{"figures":{"needs_headline":3,"needs_question":0},"errors":["x"]}"#);
        assert_eq!(serve(Kind::Needs, "needs_question", &bad), "?");
        assert_eq!(serve(Kind::Needs, "needs_headline", &bad), "3");
        // Negative control: no headline, no card.
        assert_eq!(
            serve(
                Kind::Needs,
                "needs_question",
                &kept(r#"{"figures":{"needs_question":4}}"#)
            ),
            "?"
        );
    }

    #[test]
    fn a_card_figure_the_answer_lacks_is_unread_never_0() {
        let k = kept(r#"{"figures":{"sessions_working":16},"errors":null}"#);
        assert_eq!(serve(Kind::Cards, "sessions_working", &k), "16");
        assert_eq!(serve(Kind::Cards, "sessions_stalled", &k), "?");
    }

    #[test]
    fn an_answer_with_no_figures_or_no_line_is_not_kept() {
        assert_eq!(
            keep(Kind::Needs, &kept(r#"{"needs":[],"errors":[]}"#)),
            None
        );
        assert_eq!(keep(Kind::Bar, &kept(r#"{"chain":{"line":""}}"#)), None);
        let line = keep(Kind::Bar, &kept(r#"{"chain":{"line":"In 1.4k Board 13"}}"#)).unwrap();
        assert_eq!(
            serve(Kind::Bar, "chain_line", &kept(&line)),
            "In 1.4k Board 13"
        );
        let needs = keep(
            Kind::Needs,
            &kept(r#"{"needs":[],"figures":{"needs_headline":2}}"#),
        )
        .unwrap();
        assert_eq!(needs, r#"{"figures":{"needs_headline":2},"errors":null}"#);
    }

    #[test]
    fn each_read_has_its_own_cache() {
        assert_eq!(kind_of("needs_only_you"), Kind::Needs);
        assert_eq!(kind_of("chain_line"), Kind::Bar);
        assert_eq!(kind_of("sessions_working"), Kind::Cards);
    }
}
