//! The session sample log: the sealed segments in `progress.d/`, then the live
//! file the sampler appends to, all under the bench dir. A sealed segment never changes, and a seal
//! takes the lock exclusive while a read takes it shared, so a read never sees a segment both moved
//! and not. Every sync of ~/.agent hashed, committed and pushed the whole log under the store's sync
//! lock: at 86 MB that was about 4 s of CPU a sync against 0.5 s with a 2 MB live tail (ar-6914). A
//! sealed segment never changes, so git reuses its blob and a sync carries only the tail.

use super::board;
use fleet_base::json::Value;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

/// The bench dir: FLEET_BENCH_DIR, else the `bench` store.
pub fn dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_BENCH_DIR", "bench")
}

/// The log under one bench dir.
pub struct Log {
    live: PathBuf,
    sealed: PathBuf,
    lock: PathBuf,
}

impl Log {
    pub fn at(dir: &Path) -> Log {
        Log {
            live: dir.join("progress.jsonl"),
            sealed: dir.join("progress.d"),
            lock: dir.join(".progress.lock"),
        }
    }

    /// The sealed segments in C order of their names (each is its first sample's epoch).
    fn segments(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(&self.sealed)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            // the glob `*.jsonl` skips a dotfile; names are ASCII (an epoch), so path order is C order
            .filter(|p| {
                p.extension().is_some_and(|x| x == "jsonl")
                    && !p
                        .file_name()
                        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
                    && p.is_file()
            })
            .collect();
        v.sort();
        v
    }

    /// The read lock; one that cannot be taken is a read with none, as `flock -s 7 || true`.
    fn shared(&self) -> Option<fs::File> {
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.lock)
            .ok()
            .and_then(|f| f.lock_shared().ok().map(|()| f))
    }

    /// Any sample at all: a live file with bytes, or a sealed segment.
    pub fn has(&self) -> bool {
        fs::metadata(&self.live).is_ok_and(|m| m.len() > 0) || !self.segments().is_empty()
    }

    /// Every sample row in epoch order. With `since`, a segment whose successor starts before it holds
    /// no row from `since` on and is skipped; the caller still filters rows.
    pub fn cat(&self, since: i64) -> String {
        if !self.has() {
            return String::new();
        }
        let _guard = self.shared();
        let segs = self.segments();
        let starts = |p: &Path| -> Option<i64> {
            let n = p.file_stem()?.to_str()?;
            n.split('_').next()?.parse().ok()
        };
        let mut out = Vec::new();
        for (i, p) in segs.iter().enumerate() {
            // the segment's successor starting before `since` leaves it nothing from `since` on
            let skip = segs
                .get(i + 1)
                .is_some_and(|next| starts(next).is_some_and(|s| s < since));
            if !skip {
                if let Ok(b) = fs::read(p) {
                    out.extend(b);
                }
            }
        }
        if let Ok(b) = fs::read(&self.live) {
            out.extend(b);
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// The rows that moved a session's (phases_done, phases_total), in file order (the retired forecast.sh's
    /// progress_pace): the first row of each session and plan, then each row whose pair differs from the
    /// one before it. The pace medians and the phases a plan has read only those, the 13k rows that
    /// carry them, not all 170k. A row the splitting cannot read is kept whole.
    pub fn pace(&self) -> String {
        if !self.has() {
            return String::new();
        }
        let _guard = self.shared();
        let mut last = std::collections::HashMap::new();
        let mut out = String::new();
        for p in self.segments().iter().chain([&self.live]) {
            if let Ok(b) = fs::read(p) {
                moved(&String::from_utf8_lossy(&b), &mut last, &mut out);
            }
        }
        out
    }

    /// The rows from an hour before `epoch` on, so a flow from that epoch has the sample before it and
    /// the whole history is not slurped.
    pub fn since(&self, epoch: i64) -> Result<Vec<Value>, String> {
        let a = (epoch - 3600) as f64;
        let rows = board::values_in(&self.cat(epoch - 3600), "progress")?;
        Ok(rows
            .into_iter()
            .filter(|r| r.at("epoch").as_f64().is_some_and(|e| e >= a))
            .collect())
    }

    /// Every row.
    pub fn all(&self) -> Result<Vec<Value>, String> {
        board::values_in(&self.cat(0), "progress")
    }

    /// Seal the live file once it holds `bytes` or more: move it to `progress.d/<first epoch>.jsonl`
    /// (`_<n>` after a name taken; `now` when its first row has no epoch) under the lock held
    /// exclusive. Each segment's name is its first sample's epoch (ten digits until 2286, so C order
    /// is time order). Err says why it could not, and the live file keeps growing.
    pub fn seal(&self, bytes: u64, now: i64) -> Result<(), String> {
        if fs::metadata(&self.live).map_or(0, |m| m.len()) < bytes {
            return Ok(());
        }
        let first = fs::read_to_string(&self.live)
            .ok()
            .and_then(|t| fleet_base::json::parse(t.lines().next()?))
            .and_then(|v| v.at("epoch").as_f64())
            .filter(|e| *e >= 0.0 && e.fract() == 0.0)
            .map_or(now, |e| e as i64);
        let mut seg = self.sealed.join(format!("{first}.jsonl"));
        let mut n = 0;
        while seg.exists() {
            n += 1;
            seg = self.sealed.join(format!("{first}_{n}.jsonl"));
        }
        let moved = fs::create_dir_all(&self.sealed).and_then(|()| {
            let lock = OpenOptions::new()
                .append(true)
                .create(true)
                .open(&self.lock);
            // a lock that cannot be taken is a move with none, as `flock -x 7 || true`
            let _guard = lock.ok().filter(|f| f.lock().is_ok());
            fs::rename(&self.live, &seg)
        });
        moved.map_err(|e| {
            format!(
                "could not seal {} into {} ({e}); it keeps growing",
                self.live.display(),
                seg.display()
            )
        })
    }

    /// Append one sample's rows to the live file in one write, so they never span two files: the
    /// newest sample is read from the newest file alone (reads.rs `progress_newest`).
    pub fn append(&self, rows: &str) -> Result<(), String> {
        use std::io::Write;
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.live)
            .and_then(|mut f| f.write_all(rows.as_bytes()))
            .map_err(|e| format!("{}: {e}", self.live.display()))
    }
}

/// The text after the first `marker` in `row`, empty with none; with `field`, up to its first comma
/// (empty with none).
fn after<'a>(row: &'a str, marker: &str, field: bool) -> &'a str {
    let rest = row.find(marker).map_or("", |i| &row[i + marker.len()..]);
    match (field, rest.find(',')) {
        (false, _) => rest,
        (true, Some(i)) => &rest[..i],
        (true, None) => "",
    }
}

/// `rows` less the repeats: into `out` each row whose session, plan and (done, total) pair differ from
/// the last one seen for that session and plan. The plan is the rest of the row from `plan_file`.
fn moved(rows: &str, last: &mut std::collections::HashMap<String, String>, out: &mut String) {
    for row in rows.split('\n').filter(|r| !r.is_empty()) {
        let (s, d) = (
            after(row, "\"session_id\":", true),
            after(row, "\"phases_done\":", true),
        );
        let (t, p) = (
            after(row, "\"phases_total\":", true),
            after(row, "\"plan_file\":", false),
        );
        let keep = if [s, d, t, p].contains(&"") {
            true
        } else {
            let (k, v) = (format!("{s}\x1c{p}"), format!("{d}\x1c{t}"));
            last.insert(k, v.clone()).is_none_or(|old| old != v)
        };
        if keep {
            out.push_str(row);
            out.push('\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("progress-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("progress.d")).unwrap();
        d
    }

    fn row(epoch: i64) -> String {
        format!("{{\"epoch\":{epoch}}}\n")
    }

    #[test]
    fn cat_reads_sealed_segments_then_the_live_file_and_skips_what_since_leaves_out() {
        let d = bench("cat");
        fs::write(d.join("progress.d/100.jsonl"), row(100)).unwrap();
        fs::write(d.join("progress.d/200_1.jsonl"), row(200)).unwrap();
        fs::write(d.join("progress.jsonl"), row(300)).unwrap();
        let log = Log::at(&d);
        assert!(log.has());
        assert_eq!(log.cat(0), row(100) + &row(200) + &row(300));
        // the segment before one that starts under `since` holds nothing from `since` on
        assert_eq!(log.cat(250), row(200) + &row(300));
        assert_eq!(log.cat(150), row(100) + &row(200) + &row(300));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn since_keeps_the_rows_from_an_hour_before_its_epoch() {
        let d = bench("since");
        fs::write(
            d.join("progress.jsonl"),
            row(1000) + &row(4000) + &row(9000),
        )
        .unwrap();
        let rows = Log::at(&d).since(7600).unwrap();
        let epochs: Vec<f64> = rows.iter().filter_map(|r| r.at("epoch").as_f64()).collect();
        assert_eq!(epochs, vec![4000.0, 9000.0]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn seal_moves_the_live_file_past_its_size_by_first_epoch_and_append_starts_a_new_one() {
        let d = bench("seal");
        let log = Log::at(&d);
        log.append(&row(100)).unwrap();
        log.seal(1 << 20, 1).unwrap();
        assert!(d.join("progress.jsonl").exists(), "under the size it stays");
        log.seal(1, 1).unwrap();
        assert_eq!(
            fs::read_to_string(d.join("progress.d/100.jsonl")).unwrap(),
            row(100)
        );
        log.append(&row(100)).unwrap();
        log.seal(1, 1).unwrap();
        assert!(
            d.join("progress.d/100_1.jsonl").exists(),
            "a name taken gets _1"
        );
        fs::write(d.join("progress.jsonl"), "not a row\n").unwrap();
        log.seal(1, 7).unwrap();
        assert!(
            d.join("progress.d/7.jsonl").exists(),
            "no epoch: the clock names it"
        );
        log.append(&row(300)).unwrap();
        assert_eq!(log.cat(0), row(100) + &row(100) + "not a row\n" + &row(300));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_dir_with_no_sample_has_no_progress() {
        let d = bench("none");
        assert!(!Log::at(&d).has());
        assert_eq!(Log::at(&d).cat(0), "");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn pace_keeps_each_sessions_first_row_and_each_move_and_a_row_it_cannot_split() {
        let d = bench("pace");
        let r = |n: i64, s: &str, done: u32| {
            format!(
                "{{\"epoch\":{n},\"session_id\":\"{s}\",\"phases_done\":{done},\"phases_total\":3,\"plan_file\":\"/p/{s}.md\"}}\n"
            )
        };
        fs::write(
            d.join("progress.d/100.jsonl"),
            r(1, "a", 0) + &r(2, "a", 0) + &r(3, "b", 1),
        )
        .unwrap();
        fs::write(
            d.join("progress.jsonl"),
            r(4, "a", 1) + &r(5, "b", 1) + "not a row\n" + &r(6, "a", 1),
        )
        .unwrap();
        // 2, 5 and 6 repeat the pair their session had; the line it cannot split stays whole
        let want = r(1, "a", 0) + &r(3, "b", 1) + &r(4, "a", 1) + "not a row\n";
        assert_eq!(Log::at(&d).pace(), want);
        let _ = fs::remove_dir_all(&d);
    }
}
