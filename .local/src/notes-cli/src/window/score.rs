//! scoring a window: tally, slip, cut line, freeze and open

use super::*;
use agent_core::fmt;

/// The window's counts. At a cut, `open` is what was carried.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub(crate) struct Tally {
    pub committed: usize,
    pub delivered: usize,
    pub open: usize,
    /// The `#size/` weight of the `open` rows, 1 unsized: what the hub's project state divides
    /// by the net weight rate.
    pub open_weight: u32,
    /// Committed rows closed as dropped or duplicate, or gone from both lanes.
    pub dropped: usize,
    /// Rows tagged `#interrupt` in the version that the snapshot does not hold.
    pub interrupted: usize,
}

/// How a window's rows stand against its snapshot, as sets of row keys: the one place a row is
/// classed, so [`tally`] and [`page`] cannot disagree.
pub(super) struct Classes {
    pub(super) shipped: HashSet<String>,
    pub(super) open: HashSet<String>,
    pub(super) interrupted: HashSet<String>,
}

impl Classes {
    pub(super) fn of(snap: &Snapshot, rows: &Rows) -> Classes {
        let shipped = rows
            .closed
            .iter()
            .filter(|l| !md::is_dropped(l))
            .map(|l| key(l))
            .collect();
        let open = rows
            .open
            .iter()
            .chain(&rows.later)
            .map(|l| key(l))
            .collect();
        let interrupted = rows
            .open
            .iter()
            .chain(rows.closed.iter().filter(|l| !md::is_dropped(l)))
            .filter(|l| has_interrupt(l))
            .map(|l| key(l))
            .filter(|k| !snap.keys.contains(k))
            .collect();
        Classes {
            shipped,
            open,
            interrupted,
        }
    }

    /// What became of a committed row: delivered, still open (carried once the window is cut), or
    /// dropped, which includes a row gone from both lanes.
    pub(super) fn committed(&self, k: &str) -> Outcome {
        if self.shipped.contains(k) {
            Outcome::Delivered
        } else if self.open.contains(k) {
            Outcome::Open
        } else {
            Outcome::Dropped
        }
    }
}

pub(super) fn tally(snap: &Snapshot, rows: &Rows) -> Tally {
    let c = Classes::of(snap, rows);
    let count = |o: Outcome| snap.keys.iter().filter(|k| c.committed(k) == o).count();
    let mut weighed = HashSet::new();
    let open_weight = rows
        .open
        .iter()
        .chain(&rows.later)
        .filter(|l| {
            let k = key(l);
            snap.keys.contains(&k) && c.committed(&k) == Outcome::Open && weighed.insert(k)
        })
        .map(|l| projects::size_weight(l))
        .sum();
    Tally {
        committed: snap.keys.len(),
        delivered: count(Outcome::Delivered),
        open: count(Outcome::Open),
        open_weight,
        dropped: count(Outcome::Dropped),
        interrupted: c.interrupted.len(),
    }
}

/// How a cut on `cut` stands against `day`: `ok` on or before it, else `late` and the days.
pub(super) fn slip(cut: NaiveDate, day: NaiveDate, late: &str, ok: &str) -> String {
    match (cut - day).num_days() {
        n if n > 0 => format!("{late} {}", fmt::counted(n as usize, "day")),
        _ => ok.to_string(),
    }
}

/// The score a cut writes: the counts, then the window's due day and the human's target
/// (when one was promised for this version) against the day it was cut. A cut of a window that
/// committed rows and delivered none of them, or carried more than it delivered, did not ship
/// the promise, so its target reads `not shipped`, plus the days when it was also late (ar-3641:
/// v0.5.3 delivered 1 of 71 and read `met`). A dropped row is a scope cut, not a carried promise.
pub(super) fn cut_line(
    snap: &Snapshot,
    t: &Tally,
    cut: NaiveDate,
    target: Option<(V, NaiveDate)>,
) -> String {
    let mut line = format!(
        "committed {}, delivered {}, carried {}, dropped {}, interrupted {}; opened {}",
        t.committed, t.delivered, t.open, t.dropped, t.interrupted, snap.opened
    );
    match snap.due {
        Some(due) => line.push_str(&format!(
            ", due {due}, cut {cut} ({})",
            slip(cut, due, "late by", "on time")
        )),
        None => line.push_str(&format!(", cut {cut}")),
    }
    if let Some((v, on)) = target {
        let day = slip(cut, on, "missed by", "met");
        let unshipped = t.committed > 0 && (t.delivered == 0 || t.delivered < t.open);
        line.push_str(&format!(
            "; target {} {on} {}",
            projects::fmt_version(v),
            match (unshipped, day.as_str()) {
                (false, _) => day.clone(),
                (true, "met") => "not shipped".to_string(),
                (true, late) => format!("not shipped, {late}"),
            }
        ));
    }
    line
}

/// The score line a cut of version `cur` on `cut` writes, `None` when the window was never
/// recorded. Read before the cut moves a row. A window kept outside `sprints/` is moved there
/// first, so its score is not lost.
pub(crate) fn scored(
    dir: &Path,
    cur: V,
    ix: &Index,
    cut: NaiveDate,
    target: Option<(V, NaiveDate)>,
) -> Result<Option<String>> {
    migrate_sprints(dir)?;
    Ok(score(dir, cur, ix, cut, target))
}

pub(super) fn score(
    dir: &Path,
    cur: V,
    ix: &Index,
    cut: NaiveDate,
    target: Option<(V, NaiveDate)>,
) -> Option<String> {
    let snap = read(dir, cur)?;
    let rows = rows_for(dir, cur, ix, &snap);
    Some(cut_line(&snap, &tally(&snap, &rows), cut, target))
}

/// Write `line` as the `## Score` of version `cur`'s sprint file.
pub(super) fn write_score(dir: &Path, cur: V, line: &str) -> Result<()> {
    let project = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    put_section(
        &sprint_path(dir, cur),
        project,
        &projects::fmt_version(cur),
        SCORE,
        &format!("## {SCORE}\n{line}\n"),
    )
}

/// The frozen version note of `cur`: `body` and `prs`, then a link to the window's file in place
/// of its score (nothing when the window was never recorded). The `score` is written to the
/// sprint file first, before the freeze, so a failure leaves no row moved.
pub(crate) fn freeze(
    dir: &Path,
    cur: V,
    body: &str,
    prs: &str,
    score: Option<&str>,
) -> Result<String> {
    let link = match score {
        Some(line) => {
            write_score(dir, cur, line)?;
            frozen_link(cur)
        }
        None => String::new(),
    };
    Ok(format!("{}\n{prs}{link}", body.trim_end()))
}

pub(super) fn frozen_link(cur: V) -> String {
    let v = projects::fmt_version(cur);
    format!("\nSprint: [{v}](../{SPRINTS_DIR}/{v}.md)\n")
}

/// The open window as `--stats --json` emits it.
#[derive(Debug, serde::Serialize)]
pub(crate) struct OpenWindow {
    pub version: String,
    pub opened: String,
    pub due: Option<String>,
    /// A locked sprint's cut, `YYYY-MM-DDTHH:MM`; absent for a window recorded at a cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<String>,
    /// When the sprint lock was taken, `YYYY-MM-DDTHH:MM`: present while a sprint runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
    #[serde(flatten)]
    pub tally: Tally,
}

/// The open version's window counted so far, `None` when it has no snapshot.
pub(crate) fn open(dir: &Path, cur: V, ix: &Index) -> Option<OpenWindow> {
    let snap = read(dir, cur)?;
    Some(OpenWindow {
        version: projects::fmt_version(cur),
        opened: snap.opened.to_string(),
        due: snap.due.map(|d| d.to_string()),
        cut: snap.cut.map(|c| c.format(CUT_FORMAT).to_string()),
        locked: snap.locked.map(|c| c.format(CUT_FORMAT).to_string()),
        tally: tally(&snap, &rows_for(dir, cur, ix, &snap)),
    })
}

/// What the open version's window promises: the weight of the rows it holds still open in the
/// version (its committed rows and every interrupt that entered; a row re-aimed later is that
/// version's), and the interrupt rows that entered, open or shipped, its only scope growth.
/// `None` when it has no snapshot. What `projects::TargetWork` weighs for the open version in
/// place of its whole sheet (ar-3540).
pub(crate) fn promise(dir: &Path, cur: V, ix: &Index) -> Option<(u32, Vec<String>)> {
    let snap = read(dir, cur)?;
    let rows = rows_for(dir, cur, ix, &snap);
    let c = Classes::of(&snap, &rows);
    let mut weighed = HashSet::new();
    let open = rows
        .open
        .iter()
        .filter(|l| {
            let k = key(l);
            let held = (snap.keys.contains(&k) && c.committed(&k) == Outcome::Open)
                || c.interrupted.contains(&k);
            held && weighed.insert(k)
        })
        .map(|l| projects::size_weight(l))
        .sum();
    let mut seen = HashSet::new();
    let interrupts = rows
        .open
        .iter()
        .chain(rows.closed.iter().filter(|l| !md::is_dropped(l)))
        .filter(|l| {
            let k = key(l);
            c.interrupted.contains(&k) && seen.insert(k)
        })
        .cloned()
        .collect();
    Some((open, interrupts))
}
