//! The needs pager: one grouped page for the rows of `home::needs` that crossed the bar since
//! the last one, at most `max_buzz_day` buzzes a day. `hub needs --page` runs it after every
//! fleet-state pass (`hub-needs-page.service`), so an ask pages on the event that filed it. The bar, the cap and the top count are `[pager.needs]` in comms-lint's
//! `channels.toml`, beside the buzz priorities (`[report] buzz`) the cap counts against.
//! `decide` is pure; `run` reads and writes the files around it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::home::{Kind, Need};
use crate::session_actions::Runner;
use crate::text::cap;
use agent_core::fmt::age;

/// The page's fixed title, so the ledger counts this sender (comms-standard: a countable title).
pub const TITLE: &str = "Needs you";
/// The fact the page is one card for: every page replaces the last, and the card is cleared
/// when nothing needs the human any more (`agent-notify clear -i`).
const FACT: &str = "needs-you";
/// The sender `actions::parse_notify` reads from `TITLE`.
const SENDER: &str = "needs";
/// What a phone page may hold (`[channel.page] max_chars`).
const PAGE_MAX: usize = 300;
const FIRST_MAX: usize = 110;
const THEN_MAX: usize = 60;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Config {
    /// The `Score::value` a row the human must act on reaches before it pages.
    pub min_score: i64,
    /// High pages a day from this sender; past it the page goes out silent, never dropped.
    pub max_buzz_day: usize,
    /// How many rows one page names.
    pub top: usize,
    /// An ask paged before pages once more once it has waited this many minutes.
    pub repage_after_min: i64,
    /// The re-page's end: an ask waiting this many minutes or more does not page again.
    pub repage_before_min: i64,
    /// The priorities that buzz (`[report] buzz`).
    #[serde(skip)]
    pub buzz: Vec<String>,
}

/// `[pager.needs]` and `[report] buzz` from `channels.toml`. Every key is required: the file is
/// the one home of these numbers.
pub fn config(text: &str) -> Result<Config, String> {
    #[derive(Deserialize)]
    struct File {
        pager: Option<Pager>,
        report: Option<Report>,
    }
    #[derive(Deserialize)]
    struct Pager {
        needs: Option<Config>,
    }
    #[derive(Deserialize)]
    struct Report {
        buzz: Option<Vec<String>>,
    }
    let f: File = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut c = f
        .pager
        .and_then(|p| p.needs)
        .ok_or("no [pager.needs] table")?;
    c.buzz = f
        .report
        .and_then(|r| r.buzz)
        .ok_or("no [report] buzz list")?;
    Ok(c)
}

/// One page to send.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub priority: &'static str,
    /// The notification body; `full()` is the whole of it, up to `PAGE_MAX`.
    pub text: crate::display::Shown,
    /// `ask:<id>` or `tmux:<target>` for the top row, what `agent-notify open` resolves.
    pub reference: Option<String>,
}

/// What to send, and the lines the paged file keeps after it: ids and `repage:<id>` marks.
#[derive(Debug, PartialEq)]
pub struct Decision {
    pub page: Option<Page>,
    pub paged: Vec<String>,
}

/// The paged file's mark for an ask that has had its one re-page.
const REPAGE_PREFIX: &str = "repage:";

fn repage_key(id: &str) -> String {
    format!("{REPAGE_PREFIX}{id}")
}

fn in_repage_window(n: &Need, cfg: &Config) -> bool {
    n.kind == Kind::Ask
        && n.score
            .as_ref()
            .is_some_and(|s| (cfg.repage_after_min..cfg.repage_before_min).contains(&s.age_min))
}

/// The page for `needs` (in their rank order), leaving out the daily decisions and any ask that
/// holds nothing (`Need::pages`), given the ids already paged and how many of
/// this sender's pages buzzed in the last day. The paged ids keep only rows still listed, so
/// an answered ask leaves the file and a new ask with its id would page again. An ask paged
/// before pages once more inside `repage_after_min..repage_before_min`, so a blocking ask is
/// not silent between its first page and the day nobody reads it.
pub fn decide(needs: &[Need], paged: &HashSet<String>, buzzed: usize, cfg: &Config) -> Decision {
    let human: Vec<&Need> = needs
        .iter()
        .filter(|n| n.pages() && n.score.as_ref().is_some_and(|s| s.human))
        .collect();
    let due: Vec<&Need> = human
        .iter()
        .copied()
        .filter(|n| n.score.as_ref().is_some_and(|s| s.value >= cfg.min_score))
        .filter(|n| {
            !paged.contains(&n.id)
                || (in_repage_window(n, cfg) && !paged.contains(&repage_key(&n.id)))
        })
        .collect();
    let listed: HashSet<&str> = needs.iter().map(|n| n.id.as_str()).collect();
    let mut keep: Vec<String> = paged
        .iter()
        .filter(|id| listed.contains(id.strip_prefix(REPAGE_PREFIX).unwrap_or(id.as_str())))
        .cloned()
        .chain(due.iter().flat_map(|n| {
            let mut keys = vec![n.id.clone()];
            if in_repage_window(n, cfg) {
                keys.push(repage_key(&n.id));
            }
            keys
        }))
        .collect();
    keep.sort();
    keep.dedup();
    let page = due.first().map(|top| Page {
        priority: if buzzed < cfg.max_buzz_day {
            "high"
        } else {
            "normal"
        },
        text: crate::display::Shown::note(&text(
            &due,
            due.iter().filter(|n| paged.contains(&n.id)).count(),
            human.len(),
            cfg.top.max(1),
        )),
        reference: match top.kind {
            Kind::Ask => Some(format!("ask:{}", top.id)),
            _ => top.target.as_ref().map(|t| format!("tmux:{t}")),
        },
    });
    Decision { page, paged: keep }
}

/// "2 new need you, 5 waiting. First: <ask> (dotfiles, 2h, holds session). Then: <ask>. List:
/// hub Home." The lead says the count, and `again` of them as paged before ("1 needs you
/// again"); rows past `top`, or past the page's length, fold into "+N more" (comms-standard:
/// group, then point at the list).
fn text(fresh: &[&Need], again: usize, waiting: usize, top: usize) -> String {
    let n = fresh.len();
    let new = n - again;
    let mut parts: Vec<String> = Vec::new();
    if new > 0 {
        parts.push(agent_core::fmt::plural(
            new,
            "new needs you",
            "new need you",
        ));
    }
    if again > 0 {
        parts.push(agent_core::fmt::plural(
            again,
            "needs you again",
            "need you again",
        ));
    }
    let lead = format!("{}, {waiting} waiting.", parts.join(", "));
    let first = fresh[0];
    let s = first.score.clone().unwrap_or_default();
    let mut about: Vec<String> = Vec::new();
    if !first.project.is_empty() {
        about.push(first.project.clone());
    }
    about.push(age(s.age_min * 60));
    if !s.holds.is_empty() {
        about.push(format!("holds {}", s.holds));
    }
    let head = format!(
        "{lead} First: {} ({}).",
        cap(first.text.full(), FIRST_MAX),
        about.join(", ")
    );
    let mut then: Vec<String> = fresh[1..top.min(n)]
        .iter()
        .map(|r| cap(r.text.full(), THEN_MAX))
        .collect();
    loop {
        let more = n - 1 - then.len();
        let mut t = head.clone();
        if !then.is_empty() {
            t += &format!(" Then: {}", stop(&then.join("; ")));
        }
        if more > 0 {
            t += &format!(" +{more} more.");
        }
        t += " List: hub Home.";
        if t.chars().count() <= PAGE_MAX || then.is_empty() {
            return t;
        }
        then.pop();
    }
}

/// `s` ending as a sentence: a question keeps its own mark.
fn stop(s: &str) -> String {
    if s.ends_with(['.', '?', '!']) {
        s.to_string()
    } else {
        format!("{s}.")
    }
}

/// This sender's buzzing pages in the agent-notify ledger since `now - 1 day`.
pub fn buzzed(ledger: &str, now: i64, cfg: &Config) -> usize {
    let (pages, _) = crate::actions::parse_notify(ledger);
    pages
        .iter()
        .filter(|a| a.actor == SENDER && a.at > now - 86_400)
        .filter(|a| {
            a.priority
                .as_ref()
                .is_some_and(|p| cfg.buzz.iter().any(|b| b == p))
        })
        .count()
}

/// The pager's files, by the variables their owners resolve.
pub struct Paths {
    /// comms-lint's `channels.toml` (`COMMS_CHANNELS`).
    pub config: PathBuf,
    /// agent-notify's ledger (`AGENT_NOTIFY_LOG`).
    pub ledger: PathBuf,
    /// The ids already paged, one a line, and a `repage:<id>` line for an ask re-paged once;
    /// the pager is its only writer. It lives in the `pager` store, so it moves with the fleet
    /// lease: only the holder runs `hub needs --page` (fleet-state.service), and a new holder that
    /// read its own last-tenure copy paged again what the old one had paged (ar-7982).
    pub paged: PathBuf,
}

/// The paged file's name in the `pager` store.
const PAGED: &str = "needs-paged";

impl Paths {
    /// The live paths. Err when this file is not the `pager` store's registered writer, or
    /// the one-time move of the old file fails.
    pub fn from_env() -> Result<Paths, String> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let paged = agent_core::store_write_dir!("pager")
            .map_err(|e| e.to_string())?
            .join(PAGED);
        adopt_state_home(
            &agent_core::paths::state_home().join("hub/needs-paged"),
            &paged,
        )?;
        Ok(Paths {
            config: var("COMMS_CHANNELS")
                .unwrap_or_else(|| home.join(".config/comms-lint/channels.toml")),
            ledger: crate::actions::Paths::from_env().notify_log,
            paged,
        })
    }
}

/// Move the paged file from where it lived before the `pager` store (`old`, this machine's
/// state home) to `new`, once: only while `new` is missing, so the first holder to page after the
/// change carries its own record over and every later pass reads the store. Remove this once each
/// holder has paged since (a chore row filed from ar-7982).
fn adopt_state_home(old: &Path, new: &Path) -> Result<(), String> {
    if new.exists() || !old.exists() {
        return Ok(());
    }
    let body = std::fs::read_to_string(old).map_err(|e| format!("{}: {e}", old.display()))?;
    let ids: Vec<String> = body
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    write(new, &ids).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::remove_file(old).map_err(|e| format!("{}: {e}", old.display()))
}

/// Decide and send. A missing paged file or ledger is empty; one that cannot be read is an
/// error and sends nothing, so a fault never pages every row. The paged file is written after
/// the page goes out, so a failed send is tried again on the next pass.
///
/// `complete` is whether Home read every source. An empty list from a failed read is not "nothing
/// needs the human": it sends nothing, clears nothing and keeps the paged file.
pub fn run(
    needs: &[Need],
    complete: bool,
    now: i64,
    p: &Paths,
    r: &dyn Runner,
) -> Result<Option<Page>, String> {
    if needs.is_empty() && !complete {
        return Ok(None);
    }
    let read = |f: &Path| match std::fs::read_to_string(f) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", f.display())),
    };
    let cfg = config(&read(&p.config)?).map_err(|e| format!("{}: {e}", p.config.display()))?;
    let paged: HashSet<String> = read(&p.paged)?
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    let d = decide(needs, &paged, buzzed(&read(&p.ledger)?, now, &cfg), &cfg);
    if let Some(page) = &d.page {
        // A decision only the human can make: agent-notify's buzz budget never holds it, and
        // `max_buzz_day` above is this sender's own cap.
        let mut argv = vec![
            "agent-notify",
            "-p",
            page.priority,
            "-k",
            "decision",
            "-i",
            FACT,
            "-t",
            TITLE,
        ];
        if let Some(r) = &page.reference {
            argv.extend(["-r", r]);
        }
        argv.push(page.text.full());
        r.run(&argv.iter().map(|a| a.to_string()).collect::<Vec<_>>())?;
    }
    // The paged set only empties when no listed row is left, so the human has nothing to act
    // on: take the card down. A failed clear returns before the paged file is rewritten, so
    // the next pass tries again.
    if !paged.is_empty() && d.paged.is_empty() && d.page.is_none() {
        r.run(&[
            "agent-notify".into(),
            "clear".into(),
            "-i".into(),
            FACT.into(),
        ])?;
    }
    let mut now_paged: Vec<&String> = paged.iter().collect();
    now_paged.sort();
    if d.paged.iter().collect::<Vec<_>>() != now_paged {
        write(&p.paged, &d.paged).map_err(|e| format!("{}: {e}", p.paged.display()))?;
    }
    Ok(d.page)
}

fn write(f: &Path, ids: &[String]) -> std::io::Result<()> {
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = f.with_extension("tmp");
    let body: String = ids.iter().map(|i| format!("{i}\n")).collect();
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Shown;
    use crate::home::Score;

    fn cfg() -> Config {
        config(
            "[report]\nbuzz = [\"high\", \"urgent\"]\n\
             [pager.needs]\nmin_score = 60\nmax_buzz_day = 6\ntop = 3\nrepage_after_min = 1440\nrepage_before_min = 20160\n",
        )
        .unwrap()
    }

    fn row(kind: Kind, id: &str, human: bool, value: i64) -> Need {
        Need {
            queue_item: None,
            kind,
            need: crate::home::NeedKind::Ask,
            rank: 0,
            ask: None,
            project: "dotfiles".into(),
            text: Shown::note(&format!("Question {id}?")),
            id: id.into(),
            target: Some(format!("hub/{id}:1")),
            since: None,
            recommend: None,
            score: Some(Score {
                value,
                ..Score::new(human, true, 0, 0, 120)
            }),
        }
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_shipped_channels_file_carries_the_pager_numbers() {
        let f = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/comms-lint/channels.toml"
        );
        let c = config(&std::fs::read_to_string(f).unwrap()).unwrap();
        assert!(c.min_score > 0 && c.top > 0);
        assert_eq!(
            c.max_buzz_day, 2,
            "the human's cap: 1-2 critical pages a day (ar-4072)"
        );
        assert_eq!(c.buzz, ["high", "urgent"]);
        assert!(config("[report]\nbuzz = []\n").is_err());
    }

    #[test]
    fn new_rows_above_the_bar_page_once_as_one_grouped_page() {
        let needs = [
            row(Kind::Ask, "a1", true, 600),
            row(Kind::Ask, "a2", true, 90),
            row(Kind::Ask, "low", true, 59),
        ];
        let d = decide(&needs, &set(&[]), 0, &cfg());
        let p = d.page.unwrap();
        assert_eq!(p.priority, "high");
        assert_eq!(p.reference.as_deref(), Some("ask:a1"));
        assert_eq!(
            p.text,
            "2 new need you, 3 waiting. First: Question a1? (dotfiles, 2h, holds session). \
             Then: Question a2? List: hub Home."
        );
        assert_eq!(d.paged, ["a1", "a2"]);
        // The next pass has told the human already.
        let again = decide(&needs, &set(&["a1", "a2"]), 1, &cfg());
        assert_eq!(again.page, None);
        assert_eq!(again.paged, ["a1", "a2"]);
    }

    #[test]
    fn past_the_cap_the_page_goes_silent_and_is_never_dropped() {
        let needs = [row(Kind::Ask, "a1", true, 90)];
        let p = decide(&needs, &set(&[]), 6, &cfg()).page.unwrap();
        assert_eq!(p.priority, "normal");
        assert_eq!(p.reference.as_deref(), Some("ask:a1"));
        assert!(p.text.full().starts_with("1 new needs you, 1 waiting."));
    }

    #[test]
    fn an_answered_ask_leaves_the_paged_file() {
        let needs = [row(Kind::Ask, "a2", true, 10)];
        let d = decide(&needs, &set(&["gone", "a2"]), 0, &cfg());
        assert_eq!(d.page, None);
        assert_eq!(d.paged, ["a2"]);
    }

    #[test]
    fn an_ask_open_past_a_day_and_under_14_days_re_pages_once_at_high() {
        let mut ask = row(Kind::Ask, "a1", true, 1_440);
        ask.score.as_mut().unwrap().age_min = cfg().repage_after_min;

        let d = decide(&[ask.clone()], &set(&["a1"]), 0, &cfg());
        let p = d.page.unwrap();
        assert_eq!(p.priority, "high");
        assert_eq!(p.reference.as_deref(), Some("ask:a1"));
        assert!(
            p.text.full().starts_with("1 needs you again, 1 waiting."),
            "{}",
            p.text
        );
        assert_eq!(d.paged, ["a1", "repage:a1"]);

        // Once re-paged, the next pass stays quiet.
        let again = decide(&[ask], &set(&["a1", "repage:a1"]), 1, &cfg());
        assert_eq!(again.page, None);
        assert_eq!(again.paged, ["a1", "repage:a1"]);

        // Answering the ask drops both its id and its repage marker.
        let cleared = decide(&[], &set(&["a1", "repage:a1"]), 1, &cfg());
        assert_eq!(cleared.page, None);
        assert!(cleared.paged.is_empty());
    }

    #[test]
    fn an_ask_at_14_days_does_not_re_page_and_an_unpaged_day_old_ask_pages_once() {
        let mut old = row(Kind::Ask, "old", true, cfg().repage_before_min);
        old.score.as_mut().unwrap().age_min = cfg().repage_before_min;
        let d = decide(&[old], &set(&["old"]), 0, &cfg());
        assert_eq!(d.page, None);
        assert_eq!(d.paged, ["old"]);

        let mut fresh_day = row(Kind::Ask, "a2", true, cfg().repage_after_min + 60);
        fresh_day.score.as_mut().unwrap().age_min = cfg().repage_after_min + 60;
        let d = decide(std::slice::from_ref(&fresh_day), &set(&[]), 0, &cfg());
        assert_eq!(d.page.unwrap().reference.as_deref(), Some("ask:a2"));
        assert_eq!(d.paged, ["a2", "repage:a2"]);
    }

    #[test]
    fn a_page_with_a_new_row_and_a_re_page_says_both() {
        let mut old = row(Kind::Ask, "a1", true, 2_000);
        old.score.as_mut().unwrap().age_min = cfg().repage_after_min;
        let new = row(Kind::Ask, "a2", true, 90);
        let d = decide(&[old, new], &set(&["a1"]), 0, &cfg());
        let text = d.page.unwrap().text.full().to_string();
        assert!(
            text.starts_with("1 new needs you, 1 needs you again, 2 waiting."),
            "{text}"
        );
    }

    #[test]
    fn only_a_critical_ask_that_holds_work_pages() {
        // Negative controls: a decision (an ask below critical, a plan approval) and an ask that
        // holds nothing wait for the list and the briefing, however old. A session at a dialog is
        // not a decision and still pages.
        let ask = |level: &str, session: bool| {
            let mut n = row(Kind::Ask, "a", true, 9_000);
            n.ask = Some(crate::boards::Ask {
                kind: "question".into(),
                judge_level: level.into(),
                ..Default::default()
            });
            n.score = Some(Score {
                value: 9_000,
                ..Score::new(true, session, 0, 0, 600)
            });
            n
        };
        let plan = Need {
            need: crate::home::NeedKind::Plan,
            ..row(Kind::Session, "s1", true, 9_000)
        };
        let waiting = [
            ask("fleet", true),
            ask("repo", true),
            ask("critical", false),
            plan,
        ];
        assert_eq!(decide(&waiting, &set(&[]), 0, &cfg()).page, None);
        assert!(decide(
            &[row(Kind::Session, "s2", true, 9_000)],
            &set(&[]),
            0,
            &cfg()
        )
        .page
        .is_some());
        // The same asks with a critical one that holds a session: one page, for it alone.
        let p = decide(
            &[ask("fleet", true), ask("critical", true)],
            &set(&[]),
            0,
            &cfg(),
        )
        .page
        .unwrap();
        assert!(
            p.text.full().starts_with("1 new needs you, 1 waiting."),
            "{}",
            p.text
        );
        // An ask the judge never levelled pages as it did.
        assert!(decide(&[ask("", true)], &set(&[]), 0, &cfg())
            .page
            .is_some());
    }

    #[test]
    fn a_row_a_machine_can_answer_never_pages_however_old() {
        // Negative control: ten days old, far over the bar, and the judge said take-recommend.
        let needs = [row(Kind::Ask, "auto", false, 14_400 * 2)];
        let d = decide(&needs, &set(&[]), 0, &cfg());
        assert_eq!(d.page, None);
        assert!(d.paged.is_empty());
    }

    #[test]
    fn a_condition_never_pages_however_many_there_are() {
        // The briefing-only inputs are conditions: no score, so the pager leaves them to the
        // briefing and their own watches. Negative control: a scored ask beside them pages.
        let condition = |kind: Kind, id: &str| Need {
            score: None,
            ..row(kind, id, true, 0)
        };
        let mut needs = vec![
            condition(Kind::Stopped, "stopped:x"),
            condition(Kind::Budget, "budget:dream"),
            condition(Kind::Night, "night-1"),
            condition(Kind::Janitor, "janitor:pvc"),
            condition(Kind::Nightly, "repo"),
            condition(Kind::Red, "watch x"),
        ];
        assert_eq!(decide(&needs, &set(&[]), 0, &cfg()).page, None);
        needs.push(row(Kind::Ask, "a1", true, 600));
        let p = decide(&needs, &set(&[]), 0, &cfg()).page.unwrap();
        assert_eq!(p.reference.as_deref(), Some("ask:a1"));
    }

    #[test]
    fn a_long_page_folds_its_tail_into_more() {
        let mut needs: Vec<Need> = (0..6)
            .map(|i| row(Kind::Ask, &format!("a{i}"), true, 100))
            .collect();
        for n in &mut needs {
            n.text = Shown::note(&"word ".repeat(40));
        }
        let p = decide(&needs, &set(&[]), 0, &cfg()).page.unwrap();
        assert!(p.text.full().chars().count() <= PAGE_MAX, "{}", p.text);
        assert!(
            p.text.full().ends_with("more. List: hub Home."),
            "{}",
            p.text.full()
        );
    }

    #[test]
    fn the_cap_counts_this_senders_buzzes_in_the_last_day() {
        let now = 1_793_898_000;
        let line = |at: i64, prio: &str, title: &str| {
            let t = chrono::DateTime::from_timestamp(at, 0)
                .unwrap()
                .to_rfc3339();
            format!("{t}\t{prio}\t{title}\tmsg\task:x\n")
        };
        let ledger = [
            line(now - 60, "high", TITLE),
            line(now - 3600, "urgent", TITLE),
            line(now - 60, "normal", TITLE),
            line(now - 60, "high", "Sentinel: watch:x"),
            line(now - 90_000, "high", TITLE),
        ]
        .concat();
        assert_eq!(buzzed(&ledger, now, &cfg()), 2);
    }

    /// A Runner that records each argv and answers with `fail` when set.
    struct Record(std::cell::RefCell<Vec<Vec<String>>>, Option<&'static str>);
    impl Runner for Record {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.to_vec());
            self.1.map_or(Ok(String::new()), |e| Err(e.into()))
        }
    }

    fn paths(name: &str) -> Paths {
        let dir =
            std::env::temp_dir().join(format!("hub-core-pager-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("channels.toml");
        std::fs::write(
            &config,
            "[report]\nbuzz = [\"high\", \"urgent\"]\n[pager.needs]\nmin_score = 60\nmax_buzz_day = 6\ntop = 3\nrepage_after_min = 1440\nrepage_before_min = 20160\n",
        )
        .unwrap();
        Paths {
            config,
            ledger: dir.join("log"),
            paged: dir.join("state/needs-paged"),
        }
    }

    #[test]
    fn the_old_paged_file_moves_to_the_store_once_and_never_over_the_store_copy() {
        let dir = std::env::temp_dir().join(format!("pager-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new) = (
            dir.join("state/hub/needs-paged"),
            dir.join("agent/pager/needs-paged"),
        );
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "a1\nrepage:a1\n").unwrap();
        adopt_state_home(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "a1\nrepage:a1\n");
        assert!(!old.exists());
        // The negative control: with the store copy there, an old file stays where it is.
        std::fs::write(&old, "stale\n").unwrap();
        adopt_state_home(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "a1\nrepage:a1\n");
        assert!(old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn run_clears_the_card_once_when_no_row_is_left_and_not_before() {
        let p = paths("clear");
        let r = Record(Default::default(), None);
        // Nothing was ever paged: nothing to clear.
        run(&[], true, 0, &p, &r).unwrap();
        assert!(r.0.borrow().is_empty());
        let needs = [row(Kind::Ask, "a1", true, 600)];
        run(&needs, true, 0, &p, &r).unwrap();
        assert_eq!(r.0.borrow().len(), 1, "the page");
        // Still listed (even if now quiet): the card stays.
        run(&needs, true, 60, &p, &r).unwrap();
        assert_eq!(r.0.borrow().len(), 1);
        // The row is answered: the card goes, once.
        run(&[], true, 120, &p, &r).unwrap();
        run(&[], true, 180, &p, &r).unwrap();
        let sent = r.0.into_inner();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1], ["agent-notify", "clear", "-i", "needs-you"]);
        assert_eq!(std::fs::read_to_string(&p.paged).unwrap(), "");
    }

    #[test]
    fn run_leaves_the_card_and_the_paged_file_when_the_read_failed() {
        let p = paths("clear-incomplete");
        let needs = [row(Kind::Ask, "a1", true, 600)];
        run(&needs, true, 0, &p, &Record(Default::default(), None)).unwrap();
        let r = Record(Default::default(), None);
        assert_eq!(run(&[], false, 60, &p, &r).unwrap(), None);
        assert!(r.0.borrow().is_empty(), "no clear for an unread list");
        assert_eq!(std::fs::read_to_string(&p.paged).unwrap(), "a1\n");
    }

    #[test]
    fn run_retries_a_failed_clear_on_the_next_pass() {
        let p = paths("clear-retry");
        let needs = [row(Kind::Ask, "a1", true, 600)];
        run(&needs, true, 0, &p, &Record(Default::default(), None)).unwrap();
        let bad = Record(Default::default(), Some("ntfy down"));
        assert!(run(&[], true, 60, &p, &bad).is_err());
        assert_eq!(
            std::fs::read_to_string(&p.paged).unwrap(),
            "a1\n",
            "the paged file is kept, so the clear is tried again"
        );
        let ok = Record(Default::default(), None);
        run(&[], true, 120, &p, &ok).unwrap();
        assert_eq!(ok.0.into_inner().len(), 1);
    }

    #[test]
    fn run_pages_once_then_stays_quiet_and_its_page_passes_comms_lint() {
        let p = paths("once");
        let needs = [
            row(Kind::Ask, "a1", true, 600),
            row(Kind::Ask, "a2", true, 90),
        ];
        let r = Record(Default::default(), None);
        let page = run(&needs, true, 0, &p, &r).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&p.paged).unwrap(), "a1\na2\n");
        assert_eq!(
            run(&needs, true, 60, &p, &r).unwrap(),
            None,
            "the second pass has told the human"
        );
        let sent = r.0.into_inner();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0][..11],
            [
                "agent-notify",
                "-p",
                "high",
                "-k",
                "decision",
                "-i",
                "needs-you",
                "-t",
                TITLE,
                "-r",
                "ask:a1"
            ]
        );
        assert_eq!(sent[0][11], page.text.full());
        // comms-standard rule 12: the page as sent passes the page channel's lint.
        // The repo's channels file, not the stowed one: CI has no ~/.config.
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut c = std::process::Command::new(repo.join(".local/bin/comms-lint"))
            .env(
                "COMMS_CHANNELS",
                repo.join(".config/comms-lint/channels.toml"),
            )
            .args([
                "--channel",
                "page",
                "--priority",
                "high",
                "--title",
                TITLE,
                "-",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        c.stdin
            .take()
            .unwrap()
            .write_all(page.text.full().as_bytes())
            .unwrap();
        let out = c.wait_with_output().unwrap();
        let said = [out.stdout, out.stderr].concat();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&said));
    }

    #[test]
    fn a_failed_send_is_tried_again_and_an_unreadable_file_sends_nothing() {
        let p = paths("fail");
        let needs = [row(Kind::Ask, "a1", true, 600)];
        assert!(run(
            &needs,
            true,
            0,
            &p,
            &Record(Default::default(), Some("down"))
        )
        .is_err());
        assert!(
            !p.paged.exists(),
            "nothing is marked told when the page did not go out"
        );
        // Negative control: a paged file that cannot be read pages nothing, never every row.
        std::fs::create_dir_all(&p.paged).unwrap();
        let r = Record(Default::default(), None);
        assert!(run(&needs, true, 0, &p, &r).is_err());
        assert!(r.0.into_inner().is_empty());
    }
}
