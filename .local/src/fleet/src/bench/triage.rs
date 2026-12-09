//! The reds helpers fleet-triage calls that read files or the lines reds.sh hands them: the
//! stderr error signatures of the runners' logs (triage_log_rows' rows and log_recent's keys, one
//! aggregation for both), the failed units' rows and resets, the cc:red_now rows another host
//! watches, the spent-causes count, the queue items as one array and a watch's last trip.
//! reds.sh keeps the reads that run other programs (log_lines' runs ledger and byte ranges,
//! failed_units' systemctl, the Prometheus and agent-queue reads) and what rests on
//! sentinel-watch.sh. The log lines are bytes, as the awk and sed read them: a stderr log need
//! not be UTF-8, and its sample is cut at a byte, as `cut -c` cuts.

use crate::clock::c_space;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::time::SystemTime;

/// SHA-1 (FIPS 180-4), written out since the crate builds with no dependency.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// log_sig: the 8-hex signature a fix(logs) row key carries, of `<runner> TAB <normalized line>`.
fn log_sig(runner: &[u8], norm: &[u8]) -> String {
    let text = [runner, b"\t", norm].concat();
    sha1(&text)[..4].iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The row key of a fix(logs) row: `fix(logs): <runner> error <log_sig>:`.
fn row_key(runner: &[u8], norm: &[u8]) -> Vec<u8> {
    let sig = log_sig(runner, norm);
    [
        &b"fix(logs): "[..],
        runner,
        b" error ",
        sig.as_bytes(),
        b":",
    ]
    .concat()
}

/// Lines joined, each with its newline.
fn joined(lines: Vec<Vec<u8>>) -> Vec<u8> {
    lines
        .into_iter()
        .flat_map(|l| l.into_iter().chain([b'\n']))
        .collect()
}

/// One error signature: how many runs logged it, whether one of its runner's newest runs did,
/// and the first line it was seen as.
struct Sig {
    runs: usize,
    newest: bool,
    sample: Vec<u8>,
}

/// What log_lines read: the readable runs of each runner, and each signature by runner and line.
pub struct Logs {
    runs: BTreeMap<Vec<u8>, usize>,
    sigs: BTreeMap<(Vec<u8>, Vec<u8>), Sig>,
}

/// log_lines' output, read as the awk read it: a line of two fields is a run (`<name> TAB <err
/// start>`, oldest first), any other line an error (`<name> TAB <err start> TAB <normalized> TAB
/// <line>`). A signature counts each run (by its err start) once, and is newest when one of its
/// runner's newest `recur` runs logged it.
pub fn logs(text: &[u8], recur: usize) -> Logs {
    type Seen<'a> = (BTreeSet<&'a [u8]>, &'a [u8]);
    let mut starts: BTreeMap<&[u8], Vec<&[u8]>> = BTreeMap::new();
    let mut seen: BTreeMap<(&[u8], &[u8]), Seen> = BTreeMap::new();
    for line in text.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let f: Vec<&[u8]> = line.split(|&b| b == b'\t').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or_default();
        if f.len() == 2 {
            starts.entry(at(0)).or_default().push(at(1));
            continue;
        }
        let (runs, _) = seen
            .entry((at(0), at(2)))
            .or_insert_with(|| (BTreeSet::new(), at(3)));
        runs.insert(at(1));
    }
    let sigs = seen
        .into_iter()
        .map(|((name, norm), (logged, sample))| {
            let runs = starts.get(name).map_or(&[][..], Vec::as_slice);
            let newest = runs[runs.len().saturating_sub(recur)..]
                .iter()
                .any(|s| logged.contains(s));
            let sig = Sig {
                runs: logged.len(),
                newest,
                sample: sample.to_vec(),
            };
            ((name.to_vec(), norm.to_vec()), sig)
        })
        .collect();
    Logs {
        runs: starts
            .into_iter()
            .map(|(n, s)| (n.to_vec(), s.len()))
            .collect(),
        sigs,
    }
}

/// A sample as a row shows it: a leading `[...]` stamp and the space after it dropped, a `#`
/// (a tag on the board) as `no.`, cut to 80 bytes.
fn sample(line: &[u8]) -> Vec<u8> {
    let mut s = line;
    if s.first() == Some(&b'[') {
        if let Some(end) = s.iter().position(|&b| b == b']') {
            s = &s[end + 1..];
            let skip = s.iter().take_while(|&&b| c_space(b)).count();
            s = &s[skip..];
        }
    }
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        if b == b'#' {
            out.extend_from_slice(b"no.");
        } else {
            out.push(b);
        }
    }
    out.truncate(80);
    out
}

impl Logs {
    /// triage_log_rows: key, text and priority (tab-separated) for each signature seen in `recur`
    /// or more runs, one of them among its runner's newest `recur`; #high at twice that. Sorted,
    /// one a line.
    pub fn rows(&self, recur: usize) -> Vec<u8> {
        let mut rows: Vec<Vec<u8>> = self
            .sigs
            .iter()
            .filter(|(_, s)| s.runs >= recur && s.newest)
            .map(|((name, norm), s)| {
                let key = row_key(name, norm);
                let pri: &[u8] = if s.runs >= recur * 2 {
                    b"#high"
                } else {
                    b"#low"
                };
                [&key[..], b"\t", &key, b" ", &sample(&s.sample), b"\t", pri].concat()
            })
            .collect();
        rows.sort();
        joined(rows)
    }

    /// log_recent: `runner <name>` for each runner with `recur` or more readable runs, and the
    /// row key of each signature one of its runner's newest runs logged, lowercased as board keys
    /// are. Sorted, one a line.
    pub fn recent(&self, recur: usize) -> Vec<u8> {
        let runners = self
            .runs
            .iter()
            .filter(|(_, &n)| n >= recur)
            .map(|(name, _)| [&b"runner "[..], name].concat());
        let keys = self
            .sigs
            .iter()
            .filter(|(_, s)| s.newest)
            .map(|((name, norm), _)| row_key(name, norm));
        let mut out: Vec<Vec<u8>> = runners
            .chain(keys)
            .map(|l| l.to_ascii_lowercase())
            .collect();
        out.sort();
        joined(out)
    }
}

/// unit_reset_why: why a failed unit has nothing left to fix but its failed state, `None` when
/// it has a cause to fix. A transient service is a systemd-run job of any name, auto (run-u<N>)
/// or --unit (hd-proof-ucp-3449, ar-6975).
fn unit_reset_why(unit: &str, load: &str, transient: &str) -> Option<&'static str> {
    if load == "not-found" {
        Some("the unit file is gone")
    } else if unit.ends_with(".service") && transient == "yes" {
        Some("a hand systemd-run with no --collect")
    } else {
        None
    }
}

/// failed_units' lines, `<unit> TAB <Result> TAB <LoadState> TAB <Transient>`, as
/// (unit, Result or `unknown`, LoadState, Transient); a line with no unit is none.
fn units(text: &str) -> impl Iterator<Item = (&str, &str, &str, &str)> {
    text.lines().filter_map(|l| {
        let mut f = l.splitn(4, '\t');
        let u = f.next().filter(|u| !u.is_empty())?;
        let res = f.next().filter(|r| !r.is_empty()).unwrap_or("unknown");
        Some((u, res, f.next().unwrap_or(""), f.next().unwrap_or("")))
    })
}

/// triage_rows' unit rows: a #high fix(unit) row for each failed unit, its reset why as a
/// suffix, less the units in `gone` (the ones triage_reset_gone cleared, or on a dry run would).
pub fn unit_rows(failed: &str, gone: &BTreeSet<&str>) -> String {
    units(failed)
        .filter(|(u, ..)| !gone.contains(u))
        .map(|(u, res, load, trans)| {
            let why = unit_reset_why(u, load, trans).map_or(String::new(), |w| format!(", {w}"));
            format!("fix(unit): {u} failed\tfix(unit): {u} failed: {res}{why}\t#high\n")
        })
        .collect()
}

/// triage_reset_gone's units: `<unit> TAB <Result> TAB <why>` for each failed unit with nothing
/// left to fix but its failed state.
pub fn units_gone(failed: &str) -> String {
    units(failed)
        .filter_map(|(u, res, load, trans)| {
            unit_reset_why(u, load, trans).map(|w| format!("{u}\t{res}\t{w}\n"))
        })
        .collect()
}

/// triage_red_rows: a #low check(red) row for each cc:red_now item (one a line, `<kind> <name>`)
/// with no state on this machine, neither a watch's `<name>.state` in `watch_state` nor a runner's
/// `<name>.conf` in `confs`, the name's `_` read as `-`: a red another host watches.
pub fn red_rows(items: &str, watch_state: &Path, confs: &Path) -> String {
    items
        .lines()
        .filter(|i| !i.is_empty())
        .filter(|i| {
            let n = i.split_once(' ').map_or(*i, |(_, n)| n).replace('_', "-");
            !watch_state.join(format!("{n}.state")).exists()
                && !confs.join(format!("{n}.conf")).exists()
        })
        .map(|i| format!("check(red): {i} is red\tcheck(red): {i} is red\t#low\n"))
        .collect()
}

/// reds_spent: `reds_spent=<lines>` of the spent-causes file a triage pass rewrites, `?` when
/// none wrote it in the last `stale_min` minutes or it cannot be read.
pub fn reds_spent(file: &Path, stale_min: u64, now: SystemTime) -> String {
    let fresh = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| now.duration_since(t).map_or(0, |d| d.as_secs()) < stale_min * 60);
    let Some(b) = fresh.then(|| std::fs::read(file).ok()).flatten() else {
        return "reds_spent=?\n".into();
    };
    let n = b.split(|&c| c == b'\n').filter(|l| !l.is_empty()).count();
    format!("reds_spent={n}\n")
}

/// watch_since: the epoch Sentinel's `<watch>.since` holds, when its first line is all digits;
/// `Ok(None)` when it is not or the file is missing (a watch that never tripped), `Err` when it
/// cannot be read.
pub fn watch_since(watch_state: &Path, watch: &str) -> Result<Option<String>, String> {
    let p = watch_state.join(format!("{watch}.since"));
    let b = match std::fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let first = b.split(|&c| c == b'\n').next().unwrap_or_default();
    Ok((!first.is_empty() && first.iter().all(u8::is_ascii_digit))
        .then(|| String::from_utf8_lossy(first).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};
    use std::time::Duration;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_matches_the_fips_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // a message that pads into a second block
        assert_eq!(
            hex(&sha1(&[b'a'; 64])),
            "0098ba824b5c16427bd7a1122a5a442a25ec644d"
        );
    }

    #[test]
    fn log_sig_is_the_head_of_sha1sum_of_runner_tab_line() {
        // printf 'alpha\t%s' 'error: seen once' | sha1sum | cut -c1-8
        assert_eq!(
            log_sig(b"alpha", b"error: seen once"),
            hex(&sha1(b"alpha\terror: seen once"))[..8]
        );
        assert_eq!(log_sig(b"alpha", b"error: seen once").len(), 8);
    }

    /// log_lines' output: each run `(name, start, error lines)` in the order given.
    fn lines(runs: &[(&str, u32, &[&str])]) -> Vec<u8> {
        let mut out = String::new();
        for (name, start, errs) in runs {
            out.push_str(&format!("{name}\t{start}\n"));
            for e in *errs {
                out.push_str(&format!("{name}\t{start}\t{}\t{e}\n", e.to_lowercase()));
            }
        }
        out.into_bytes()
    }

    fn text(rows: Vec<u8>) -> String {
        String::from_utf8(rows).unwrap()
    }

    #[test]
    fn a_signature_in_recur_runs_one_of_them_newest_is_a_row() {
        let l = lines(&[
            ("alpha", 0, &["error: A"]),
            ("alpha", 10, &["error: A", "error: B"]),
            ("alpha", 20, &[]),
            ("beta", 0, &["fatal: C"]),
        ]);
        let logs = logs(&l, 2);
        let a = log_sig(b"alpha", b"error: a");
        // A is in two runs and in the newest two; B once; C once in beta's one run
        assert_eq!(
            text(logs.rows(2)),
            format!("fix(logs): alpha error {a}:\tfix(logs): alpha error {a}: error: A\t#low\n")
        );
        let b = log_sig(b"alpha", b"error: b");
        let c = log_sig(b"beta", b"fatal: c");
        let mut want = [
            format!("fix(logs): alpha error {a}:\n"),
            format!("fix(logs): alpha error {b}:\n"),
            format!("fix(logs): beta error {c}:\n"),
            "runner alpha\n".into(),
        ];
        want.sort();
        assert_eq!(text(logs.recent(2)), want.concat());
    }

    #[test]
    fn a_signature_none_of_the_newest_runs_logged_is_no_row_and_not_recent() {
        let l = lines(&[
            ("alpha", 0, &["error: A"]),
            ("alpha", 10, &["error: A"]),
            ("alpha", 20, &[]),
            ("alpha", 30, &[]),
        ]);
        let logs = logs(&l, 2);
        assert!(logs.rows(2).is_empty());
        assert_eq!(text(logs.recent(2)), "runner alpha\n");
    }

    #[test]
    fn a_run_counts_once_and_twice_recur_runs_is_high() {
        let l = lines(&[
            ("a", 0, &["error: x", "error: x"]),
            ("a", 1, &["error: x"]),
            ("a", 2, &["error: x"]),
            ("a", 3, &["error: x"]),
        ]);
        let rows = text(logs(&l, 2).rows(2));
        assert!(rows.ends_with(": error: x\t#high\n"), "{rows}");
        let once = lines(&[("a", 0, &["error: x"]), ("a", 1, &[])]);
        assert!(logs(&once, 2).rows(2).is_empty());
    }

    #[test]
    fn the_sample_drops_its_stamp_reads_a_hash_as_no_and_is_cut_at_80_bytes() {
        assert_eq!(
            sample(b"[12:00:01]  error: issue #4 failed"),
            b"error: issue no.4 failed"
        );
        assert_eq!(sample(b"[no close error"), b"[no close error");
        let long = [b'x'; 100];
        assert_eq!(sample(&long).len(), 80);
        // cut -c cuts bytes, so a two-byte character at the edge is split as it was
        let mut wide = vec![b'x'; 79];
        wide.extend_from_slice("e\u{301}".as_bytes());
        wide.extend_from_slice("\u{e9}".as_bytes());
        assert_eq!(sample(&wide), [&[b'x'; 79][..], b"e"].concat());
    }

    #[test]
    fn the_runners_and_keys_are_lowercased_as_board_keys_are() {
        let l = lines(&[("Delta", 0, &["Error: X"]), ("Delta", 5, &["Error: X"])]);
        let sig = log_sig(b"Delta", b"error: x");
        assert_eq!(
            text(logs(&l, 2).recent(2)),
            format!("fix(logs): delta error {sig}:\nrunner delta\n")
        );
    }

    #[test]
    fn a_unit_row_names_its_result_and_reset_why_less_the_gone_ones() {
        let failed = "foo.service\texit-code\tloaded\tno\n\
                      gone.service\texit-code\tnot-found\tno\n\
                      run-u7.service\t\tloaded\tyes\n\
                      run-p1.scope\tresources\tloaded\tyes\n";
        let gone: BTreeSet<&str> = ["gone.service"].into();
        assert_eq!(
            unit_rows(failed, &gone),
            "fix(unit): foo.service failed\tfix(unit): foo.service failed: exit-code\t#high\n\
             fix(unit): run-u7.service failed\tfix(unit): run-u7.service failed: unknown, a hand systemd-run with no --collect\t#high\n\
             fix(unit): run-p1.scope failed\tfix(unit): run-p1.scope failed: resources\t#high\n"
        );
        assert_eq!(
            units_gone(failed),
            "gone.service\texit-code\tthe unit file is gone\n\
             run-u7.service\tunknown\ta hand systemd-run with no --collect\n"
        );
        assert_eq!(unit_reset_why("x.scope", "loaded", "yes"), None);
    }

    #[test]
    fn a_red_item_with_local_state_files_no_row() {
        let d = Scratch::new("triage-red-rows");
        let (state, confs) = (d.0.join("state"), d.0.join("agents"));
        write(&state.join("voice-puck.state"), "TRIP");
        write(&confs.join("dream.conf"), "NAME=dream");
        let items = "watch voice_puck\nrunner dream\nwatch kitchen_puck\n\nlone\n";
        assert_eq!(
            red_rows(items, &state, &confs),
            "check(red): watch kitchen_puck is red\tcheck(red): watch kitchen_puck is red\t#low\n\
             check(red): lone is red\tcheck(red): lone is red\t#low\n"
        );
    }

    #[test]
    fn reds_spent_counts_a_fresh_file_and_reads_a_stale_or_missing_one_as_unknown() {
        let d = Scratch::new("triage-reds-spent");
        let f = d.0.join("triage-spent");
        write(&f, "a\tk\tx\n\nb\tk\ty");
        let now = SystemTime::now();
        assert_eq!(reds_spent(&f, 60, now), "reds_spent=2\n");
        assert_eq!(
            reds_spent(&f, 60, now + Duration::from_secs(3600)),
            "reds_spent=?\n"
        );
        // a file written ahead of the clock is fresh, as find -mmin reads it
        assert_eq!(
            reds_spent(&f, 60, now - Duration::from_secs(600)),
            "reds_spent=2\n"
        );
        assert_eq!(reds_spent(&d.0.join("none"), 60, now), "reds_spent=?\n");
    }

    #[test]
    fn watch_since_reads_a_first_line_of_digits_only() {
        let d = Scratch::new("triage-watch-since");
        for (n, body) in [
            ("a", "1796741527\n"),
            ("b", "12 \n"),
            ("c", ""),
            ("e", "17\nx"),
        ] {
            write(&d.0.join(format!("{n}.since")), body);
        }
        assert_eq!(watch_since(&d.0, "a"), Ok(Some("1796741527".into())));
        assert_eq!(watch_since(&d.0, "b"), Ok(None));
        assert_eq!(watch_since(&d.0, "c"), Ok(None));
        assert_eq!(watch_since(&d.0, "e"), Ok(Some("17".into())));
        assert_eq!(watch_since(&d.0, "none"), Ok(None));
        std::fs::create_dir(d.0.join("dir.since")).unwrap();
        assert!(watch_since(&d.0, "dir").is_err());
    }
}
