//! What `notes log` and `notes log --trace` show: this record plus the agent rows other hosts' ledgers
//! hold, filtered and printed.

use super::*;

/// What `notes log` shows: every set field narrows it.
#[derive(Default)]
pub struct Filter {
    pub project: Option<String>,
    pub id: Option<String>,
    pub action: Option<String>,
    pub by: Option<String>,
    pub item: Option<String>,
}

impl Filter {
    /// A filter on the flags of `notes log`; a project is read through its canonical name.
    pub fn new(
        project: Option<String>,
        id: Option<String>,
        action: Option<String>,
        by: Option<String>,
        item: Option<String>,
    ) -> Self {
        Filter {
            project: project.map(|n| project_map::canonical(&n)),
            id,
            action,
            by,
            item,
        }
    }

    fn is_empty(&self) -> bool {
        self.project.is_none()
            && self.id.is_none()
            && self.action.is_none()
            && self.by.is_none()
            && self.item.is_none()
    }

    pub(super) fn hits(&self, e: &Event) -> bool {
        let is = |want: &Option<String>, got: &str| want.as_deref().is_none_or(|w| w == got);
        self.project
            .as_deref()
            .is_none_or(|w| e.from == w || e.to == w)
            && self
                .id
                .as_deref()
                .is_none_or(|w| e.id.as_deref() == Some(w))
            && is(&self.action, &e.action)
            && is(&self.by, &e.by)
            && self
                .item
                .as_deref()
                .is_none_or(|w| e.item.as_deref() == Some(w))
    }
}

/// One event as `notes log` prints it.
pub fn log_line(e: &Event) -> String {
    let at = e.ts.get(..16).unwrap_or(&e.ts).replace('T', " ");
    let id = e.id.as_deref().map(|i| format!(" {i}")).unwrap_or_default();
    let place = match (e.from.as_str(), e.to.as_str()) {
        (f, t) if t.is_empty() || t == f => f.to_string(),
        (f, t) => format!("{f} -> {t}"),
    };
    let lane = if e.lane.is_empty() {
        String::new()
    } else {
        format!(" ({})", e.lane)
    };
    let by = if e.by.is_empty() {
        String::new()
    } else {
        format!(" by {}", e.by)
    };
    let words = e.row.as_deref().unwrap_or(&e.text);
    let why = e
        .why
        .as_deref()
        .map(|w| format!(" [{w}]"))
        .unwrap_or_default();
    format!("{at} {}{id} {place}{lane}{by}: {words}{why}", e.action)
}

/// The events `notes log` prints: this machine's record of `day` or the last `days`, plus the
/// agent rows other hosts added or filed then ([`crate::intake_ledger::elsewhere`]), oldest first.
pub(crate) fn log_events(
    p: &Profile,
    day: Option<&str>,
    days: Option<i64>,
) -> (Vec<Event>, Vec<Reject>) {
    let today = chrono::Local::now().date_naive();
    let (mut events, rejects, span) = match day {
        Some(d) => {
            let (e, r) = read_day(p, d);
            let on = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
            (e, r, on.map(|d| (d, d)))
        }
        None => {
            // `--days 0` or less reads nothing, as it always has.
            let n = days.unwrap_or(1);
            let (e, r) = read_since(p, n);
            let span = (n >= 1).then(|| (today - chrono::Duration::days(n - 1), today));
            (e, r, span)
        }
    };
    if let Some((from, to)) = span {
        add_elsewhere(
            p,
            &mut events,
            crate::intake_ledger::elsewhere(p, from, to),
            from,
            to,
        );
    }
    (events, rejects)
}

/// Add `more`, the other hosts' ledger lines of `from..=to`, to `events`, this machine's record,
/// skipping each line the record already holds, and sort the result oldest first.
fn add_elsewhere(
    p: &Profile,
    events: &mut Vec<Event>,
    more: Vec<(String, Event)>,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) {
    if more.is_empty() {
        return;
    }
    // `import` copies a worker's record into this one word for word, and its ledger line
    // is that same line, so a row import already delivered is held and not added again.
    // Only the span's lines are hashed (the record keeps a week), a day wider each side: a line's
    // `ts` is its writer's zone and the ledger picks it by its local day (`intake_ledger::others`).
    let one = chrono::Duration::days(1);
    let (lo, hi) = ((from - one).to_string(), (to + one).to_string());
    // The bytes `read` took: a line it could not take is in no event, so its ledger copy is added;
    // a record that does not read gave no events, so every ledger line is new to them.
    let bytes = record_bytes(p).unwrap_or_default();
    let held: std::collections::HashSet<&str> = record_lines(&bytes)
        .filter_map(Result::ok)
        .filter(|l| l.get(7..17).is_some_and(|d| d >= &lo[..] && d <= &hi[..]))
        .collect();
    let before = events.len();
    events.extend(
        more.into_iter()
            .filter(|(l, _)| !held.contains(l.as_str()))
            .map(|(_, e)| e),
    );
    if events.len() > before {
        by_time(events);
    }
}

/// Every intake record of `day` the fleet holds: this machine's, plus the agent rows other hosts
/// added or filed ([`log_events`]). The daily note's Intake reads it, so it agrees with `notes log`.
pub fn fleet_day(p: &Profile, day: &str) -> Vec<Event> {
    log_events(p, Some(day), None).0
}

/// Oldest first, stable: a stamp that does not read takes the one before it, so a malformed line
/// stays beside its neighbours instead of jumping to the top.
fn by_time(events: &mut Vec<Event>) {
    let mut last = None;
    let mut keyed: Vec<_> = std::mem::take(events)
        .into_iter()
        .map(|e| {
            let at = chrono::DateTime::parse_from_rfc3339(&e.ts).ok().or(last);
            last = at;
            (at, e)
        })
        .collect();
    keyed.sort_by_key(|(at, _)| *at);
    events.extend(keyed.into_iter().map(|(_, e)| e));
}

/// `notes log`: the events of `day`, or of the last `days`, today when neither is given.
pub fn log(
    p: &Profile,
    day: Option<&str>,
    days: Option<i64>,
    filter: &Filter,
    json: bool,
) -> anyhow::Result<i32> {
    let (events, rejects) = log_events(p, day, days);
    print(events.iter().filter(|e| filter.hits(e)), json)?;
    // A line that does not read has no fields to filter on, so only the unfiltered log has it.
    if json && filter.is_empty() {
        for r in &rejects {
            println!("{}", serde_json::to_string(r)?);
        }
    }
    Ok(0)
}

/// `notes log --trace`: one line's whole path, capture to merge. The seeds are the events whose
/// words hold `words` (any case) or whose row id is `words`; the trace is every event of the
/// rows they were filed as or joined, and of the queue items those rows became, oldest first.
/// It reads this whole record plus every event the other hosts' ledgers keep
/// ([`crate::intake_ledger::for_trace`]), so a line triaged on another machine shows its verdict
/// here: a dropped `epic: new` proposal read `pending` on every machine but the triager's (ar-8474).
pub fn trace(p: &Profile, words: &str, json: bool) -> anyhow::Result<i32> {
    let hits = trace_events(p, words);
    if hits.is_empty() {
        // `--json` is the machine read (plan_epic_verdicts): no event is an empty stream, a result
        // and not a failure, so a caller reads the exit code alone and never this message's words,
        // which changed once (#5294) and made every `epic: new` plan read unknown.
        if json {
            return Ok(0);
        }
        eprintln!(
            "no event matches '{words}' in this record ({KEEP_DAYS} days) or the other hosts' intake ledgers ({} days)",
            crate::intake_ledger::KEEP_DAYS
        );
        return Ok(1);
    }
    print(&hits, json)?;
    Ok(0)
}

/// The events `notes log --trace <words>` prints, oldest first.
pub(crate) fn trace_events(p: &Profile, words: &str) -> Vec<Event> {
    let mut events = all(p);
    let to = chrono::Local::now().date_naive();
    let from = to - chrono::Duration::days(crate::intake_ledger::KEEP_DAYS);
    let more = crate::intake_ledger::for_trace(p, from, to);
    add_elsewhere(p, &mut events, more, from, to);
    traced(&events, words).into_iter().cloned().collect()
}

/// The events as `notes log` prints them: a line each, or one JSON object each.
fn print<'a>(events: impl IntoIterator<Item = &'a Event>, json: bool) -> anyhow::Result<()> {
    for e in events {
        if json {
            println!("{}", serde_json::to_string(e)?);
        } else {
            println!("{}", log_line(e));
        }
    }
    Ok(())
}

pub(super) fn traced<'a>(events: &'a [Event], words: &str) -> Vec<&'a Event> {
    use std::collections::HashSet;
    let want = words.trim().to_lowercase();
    if want.is_empty() {
        return vec![];
    }
    let says = |e: &Event| {
        e.text.to_lowercase().contains(&want)
            || e.row
                .as_deref()
                .is_some_and(|r| r.to_lowercase().contains(&want))
    };
    let ids: HashSet<&str> = events
        .iter()
        .filter(|e| says(e) || e.id.as_deref() == Some(want.as_str()))
        .filter_map(|e| e.id.as_deref())
        .collect();
    let of_ids = |e: &&Event| e.id.as_deref().is_some_and(|i| ids.contains(i));
    let items: HashSet<&str> = events
        .iter()
        .filter(of_ids)
        .filter_map(|e| e.item.as_deref())
        .collect();
    // The words the rows were filed from, so an id's trace starts at the capture (its `moved`).
    let lines: HashSet<&str> = events
        .iter()
        .filter(of_ids)
        .filter(|e| matches!(e.action.as_str(), "filed" | "dup"))
        .map(|e| e.text.as_str())
        .collect();
    events
        .iter()
        .filter(|e| {
            says(e)
                || of_ids(e)
                || (e.is_intake() && lines.contains(e.text.as_str()))
                || e.item.as_deref().is_some_and(|i| items.contains(i))
        })
        .collect()
}
