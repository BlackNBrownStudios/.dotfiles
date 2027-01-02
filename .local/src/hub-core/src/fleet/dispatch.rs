//! The dispatch part: the tail of fleet-dispatch's `verdicts.jsonl`, and dispatch's day on the
//! chain record (`ingest.jsonl`).

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{ts, Paths, WEEK};
use crate::costs::DAY;
use crate::display::{read, Shown};
use crate::table::{Row, Summary, Val, View};

/// Verdicts listed, newest first.
const RECENT_VERDICTS: usize = 30;

/// How much of the end of each append-only log is read. the verdicts log grows about 400 bytes a
/// verdict, so 1 MiB is several weeks; a tail that still starts inside the week says so.
const VERDICT_TAIL: u64 = 1 << 20;

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Verdict {
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default, deserialize_with = "read::note")]
    pub reason: Shown,
    /// `agent` or `human`: who owned the row, so a held human row's skip reads as one. Empty on a
    /// record written before the field was `owner`.
    #[serde(default)]
    pub owner: String,
    pub tier: Option<f64>,
    pub clear: Option<bool>,
    /// RFC 3339 as written; `ts` is it in unix seconds.
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub ts: i64,
}

/// The dispatch judge's verdict list is a table on the shared table (docs/dashboards.md rule 7):
/// the chips are the verdict words dispatch writes, and `when` sorts on the verdict's time.
impl Row for Verdict {
    const COLUMNS: &'static [&'static str] = &[
        "when", "project", "owner", "row", "verdict", "tier", "defined", "reason",
    ];
    const STATES: &'static [&'static str] = &["all", "dispatch", "skip", "failed", "error"];
    const FACETS: &'static [&'static str] = &["project", "owner", "verdict"];
    const KEY: &'static [&'static str] = &["when", "project", "row"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "row";
    const GLANCE: &'static [&'static str] = &["when", "verdict", "reason"];
    const STATUS: &'static str = "verdict";
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("dispatch", "the row was started"),
        ("skip", "the row was left for a later pass"),
        ("failed", "the judge's call failed"),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => Val::Num(self.ts as f64),
            "project" => Val::word(&self.project),
            "owner" => Val::word(&self.owner),
            "row" => Val::word(&self.key),
            "verdict" => Val::word(&self.verdict),
            "tier" => self.tier.into(),
            "defined" => self
                .clear
                .map_or(Val::None, |c| Val::word(if c { "yes" } else { "no" })),
            "reason" => Val::word(self.reason.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.verdict == state
    }

    fn tone(&self, chip: &str) -> Option<crate::vocab::Level> {
        match chip {
            "dispatch" => Some(crate::vocab::Level::Ok),
            "skip" => Some(crate::vocab::Level::Neutral),
            _ => None,
        }
    }
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Dispatch {
    pub recent: Vec<Verdict>,
    /// The verdict list's table controls, counted over every verdict: set by [`Dispatch::view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
    pub counts_24h: BTreeMap<String, u32>,
    pub counts_7d: BTreeMap<String, u32>,
    /// The read tail starts inside the week, so `counts_7d` is a floor.
    pub partial: bool,
    /// Dispatch's events on the chain record in the last day, by verb: started, reaped, filled, settled
    /// (`dispatch_counts`).
    pub log_24h: BTreeMap<String, u32>,
}

impl Dispatch {
    /// Page `page` of `per` of the verdicts `view` keeps, with the summary over all of them.
    pub fn view(&mut self, view: &View, page: usize, per: usize) {
        let all = std::mem::take(&mut self.recent);
        let (mut shown, mut table) = view.summary(&all);
        crate::table::page(&mut shown, &mut table, page, per);
        self.recent = shown.into_iter().cloned().collect();
        self.table = Some(table);
    }
}

/// fleet-dispatch's verdicts and its day on the chain record, for the runner page.
pub(crate) fn read_dispatch(paths: &Paths, at: i64, errors: &mut Vec<String>) -> Dispatch {
    let log = paths.dispatch.join("verdicts.jsonl");
    let read = agent_core::seglog::Log::at(&log)
        .and_then(|l| l.tail_writers(VERDICT_TAIL))
        .map_err(|e| format!("{}: {e}", log.display()));
    let mut dispatch = match read {
        Ok(writers) => verdicts(&writers, at),
        Err(e) => {
            errors.push(format!("dispatch: {e}"));
            Dispatch::default()
        }
    };
    match record_day(&paths.notes_state, at - DAY) {
        Ok(text) => dispatch.log_24h = dispatch_counts(&text, at - DAY),
        Err(e) => errors.push(format!("chain record: {e}")),
    }
    dispatch
}

/// The verdicts tail: the newest first, and counts by verdict for the day and the week before
/// `at`. Each of `writers` is one machine's kept lines and whether its walk left older ones out.
pub fn verdicts(writers: &[(String, bool)], at: i64) -> Dispatch {
    let mut d = Dispatch::default();
    let mut all: Vec<Verdict> = Vec::new();
    for (text, cut) in writers {
        let mine: Vec<Verdict> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Verdict>(l).ok())
            .filter_map(|mut v| {
                v.ts = ts(&v.at)?;
                Some(v)
            })
            .collect();
        // Counts are a floor when a cut machine's kept lines begin inside the week.
        let oldest = mine.iter().map(|v| v.ts).min().unwrap_or(i64::MAX);
        d.partial |= *cut && oldest >= at - WEEK;
        all.extend(mine);
    }
    for v in &all {
        if v.ts >= at - WEEK {
            *d.counts_7d.entry(v.verdict.clone()).or_default() += 1;
        }
        if v.ts >= at - DAY {
            *d.counts_24h.entry(v.verdict.clone()).or_default() += 1;
        }
    }
    // The file is in write order; a stable sort keeps one pass's verdicts in that order.
    all.sort_by_key(|v| std::cmp::Reverse(v.ts));
    all.truncate(RECENT_VERDICTS);
    d.recent = all;
    d
}

/// How far behind the record's newer lines `notes ingest import` can append a worker's line: an older one
/// goes in at its stamp's place (notes-cli `ingest.rs` `IMPORT_OVERLAP_SECS` and `catch_up_at`).
pub(super) const IMPORT_LATE: i64 = 2 * 3600; // mechanism: notes-cli's import overlap, not an operator choice

/// The bytes [`record_day`] reads at a time, back from the end of the record.
const RECORD_CHUNK: u64 = 256 << 10; // mechanism: a read size, which no count or window depends on

/// The stages whose events `dispatch_counts` reads, as the notes CLI writes them (compact JSON).
const DISPATCH_STAGES: [&str; 3] = [
    r#""stage":"dispatch""#,
    r#""stage":"promote""#,
    r#""stage":"land""#,
];

/// The dispatch, promote and land lines of the chain record (`ingest.jsonl`) stamped at or after `since` (unix
/// seconds), oldest first, whatever the record's size. It is read back from the end a chunk at a time and stops
/// at the first line stamped more than [`IMPORT_LATE`] before `since`: the record is in stamp order but for the
/// lines an import appends late, so a busy day is read whole and a quiet one reads only its own bytes. A worker
/// out of reach for longer comes back with older lines, which the import puts in at their stamps' place. It is
/// this machine's: the fleet lease holder's holds every dispatch event, since dispatch runs there and imports its workers' lines.
pub(crate) fn record_day(notes_state: &Path, since: i64) -> Result<String, String> {
    let p = notes_state.join("ingest.jsonl");
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    let mut f = match std::fs::File::open(&p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(err(e)),
    };
    let mut pos = f.metadata().map_err(err)?.len();
    let mut carry: Vec<u8> = vec![]; // the bytes from `pos` not yet read as lines
    let mut kept: Vec<String> = vec![]; // newest first
    'read: while pos > 0 {
        let n = RECORD_CHUNK.min(pos);
        pos -= n;
        let mut chunk = vec![0u8; n as usize];
        f.seek(SeekFrom::Start(pos)).map_err(err)?;
        f.read_exact(&mut chunk).map_err(err)?;
        chunk.append(&mut carry);
        carry = chunk;
        // Above the chunk the first line may be cut, so it waits for the next chunk.
        let whole = if pos == 0 {
            0
        } else {
            match carry.iter().position(|&b| b == b'\n') {
                Some(i) => i + 1,
                None => continue,
            }
        };
        for line in carry[whole..].rsplit(|&b| b == b'\n') {
            let Some(at) = record_stamp(line) else {
                continue;
            };
            if at < since - IMPORT_LATE {
                break 'read;
            }
            if at >= since
                && DISPATCH_STAGES
                    .iter()
                    .any(|s| line.windows(s.len()).any(|w| w == s.as_bytes()))
            {
                kept.push(format!("{}\n", String::from_utf8_lossy(line)));
            }
        }
        carry.truncate(whole);
    }
    Ok(kept.iter().rev().map(String::as_str).collect())
}

/// The `ts` a chain record line opens with (`{"ts":"<RFC 3339>",...`, as the notes CLI writes it), in unix seconds.
fn record_stamp(line: &[u8]) -> Option<i64> {
    let rest = line.strip_prefix(br#"{"ts":""#)?;
    let end = rest.iter().position(|&b| b == b'"')?;
    ts(std::str::from_utf8(&rest[..end]).ok()?)
}

/// Dispatch's events on the chain record at or after `since` (unix seconds), by verb: `started` and `reaped`
/// (dispatch's own), `filled` (a promote `promoted`, board to queue) and `settled` (a land `settled`). The notes
/// CLI writes the record compact, so a line of no such stage is passed over before it is parsed.
pub fn dispatch_counts(text: &str, since: i64) -> BTreeMap<String, u32> {
    #[derive(Deserialize)]
    struct Event {
        #[serde(default)]
        ts: String,
        #[serde(default)]
        stage: String,
        #[serde(default)]
        action: String,
    }
    let mut out = BTreeMap::new();
    for l in text
        .lines()
        .filter(|l| DISPATCH_STAGES.iter().any(|s| l.contains(s)))
    {
        let Ok(e) = serde_json::from_str::<Event>(l) else {
            continue;
        };
        let verb = match (e.stage.as_str(), e.action.as_str()) {
            ("dispatch", "started") => "started",
            ("dispatch", "reaped") => "reaped",
            ("promote", "promoted") => "filled",
            ("land", "settled") => "settled",
            _ => continue,
        };
        if ts(&e.ts).is_some_and(|t| t >= since) {
            *out.entry(verb.to_string()).or_default() += 1;
        }
    }
    out
}
