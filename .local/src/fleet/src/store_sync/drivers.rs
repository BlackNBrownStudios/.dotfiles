//! store-sync's whole-file merge drivers: `derived`, `overrides`, `note`, `lesson`, `ids`, `lease` and `mode`, and the
//! one table every `merge-<d>` verb dispatches from. Each leaves the merge in `<ours>` and answers 0, or 1 for a conflict.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

use super::{lines_of, merge_ask, merge_file, merge_hold, merge_item, merge_plan, read, Ctx};
use crate::text::records;

/// The verbs this module answers, `None` for any other.
pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    let f: fn(&Ctx, &Path, &Path, &Path, &str) -> i32 = match verb {
        "merge-derived" => derived,
        "merge-overrides" => overrides,
        "merge-note" => note,
        "merge-lesson" => lesson,
        "merge-ids" => ids,
        "merge-lease" => lease,
        "merge-mode" => mode,
        "merge-item" => merge_item::merge,
        "merge-ask" => merge_ask::merge,
        "merge-hold" => merge_hold::merge,
        "merge-plan" => merge_plan::plan,
        "merge-board" => merge_plan::board,
        _ => return None,
    };
    let [b, o, t, p] = args else {
        eprintln!("store-sync: {verb} needs <base> <ours> <theirs> <path>");
        return Some(2);
    };
    // The drivers read a side they cannot open as an empty one, and would merge its lines away.
    for side in [b, o, t] {
        if let Err(e) = std::fs::read(side) {
            eprintln!("store-sync: {verb}: {p}: cannot read a side: {e}");
            return Some(1);
        }
    }
    Some(f(ctx, Path::new(b), Path::new(o), Path::new(t), p))
}

/// Write the driver's result into `<ours>`: 0, or 1 when it cannot be written.
pub(super) fn put(ours: &Path, out: &[u8]) -> i32 {
    i32::from(std::fs::write(ours, out).is_err())
}

/// The text merge, as text, when it merges clean.
fn clean(b: &Path, o: &Path, t: &Path) -> Option<String> {
    merge_file(b, o, t).map(|m| String::from_utf8_lossy(&m).into_owned())
}

fn live(l: &str) -> bool {
    !l.trim().is_empty()
}

/// `derived` (ar-3364): regenerated files two peers rewrote ~43 times a day. A JSON snapshot, or a markdown file
/// whose frontmatter on either side says `generated: true` (the notes board feeds, a refs `_index.md`), keeps the
/// local copy whole, never a mix of two passes. Any other file keeps the local copy of each AUTO:START..AUTO:END
/// block (and STATUS:START..STATUS:END, a lab summary's agent note, ar-6890) and merges the lines around them as
/// text, so a hand edit beside an anchor's auto block survives and two clashing hand edits still conflict. The next
/// regen rewrites whatever the local side held.
fn derived(ctx: &Ctx, b: &Path, o: &Path, t: &Path, path: &str) -> i32 {
    if path.ends_with(".json") {
        return 0;
    }
    let generated = |f: &Path| {
        let s = read(f);
        let mut ls = records(&s);
        ls.next() == Some("---")
            && ls.take_while(|l| *l != "---").any(|l| {
                l.strip_prefix("generated: true")
                    .is_some_and(|r| r.trim_matches([' ', '\t', '\r']).is_empty())
            })
    };
    if generated(o) || generated(t) {
        return 0;
    }
    let Some(tmp) = ctx.scratch(true) else {
        return 1;
    };
    let mut sides = Vec::new();
    for (n, f) in [("base", b), ("ours", o), ("theirs", t)] {
        let p = tmp.0.join(n);
        // An unwritten side would merge as an empty one and drop its lines: git keeps the conflict.
        if !agent_core::files::report_write(&p, std::fs::write(&p, collapse(&read(f)))) {
            return 1;
        }
        sides.push(p);
    }
    let merged = clean(&sides[0], &sides[1], &sides[2]);
    drop(tmp);
    let Some(merged) = merged else { return 1 };
    let (os, ts) = (read(o), read(t));
    match restore(&merged, &blocks_of([&os, &ts])) {
        Some(out) => put(o, out.as_bytes()),
        None => 1,
    }
}

/// Each block collapsed to one fixed line of its kind, so blocks that differ merge as unchanged text.
fn collapse(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut skip = false;
    for l in records(s) {
        if let Some(k) = block(l, "START") {
            out.push(format!("<!-- {k}:BLOCK -->"));
            skip = true;
        } else if skip && block(l, "END").is_some() {
            skip = false;
        } else if !skip {
            out.push(l.to_string());
        }
    }
    lines_of(&out.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Each side's blocks, keyed by (side 1 or 2, kind, n-th block of that kind), each with its lines.
fn blocks_of(sides: [&str; 2]) -> HashMap<(usize, &str, usize), String> {
    let mut blk = HashMap::new();
    for (fi, s) in [(1, sides[0]), (2, sides[1])] {
        let mut c: HashMap<&str, usize> = HashMap::new();
        let mut at = None;
        for l in records(s) {
            if let Some(k) = block(l, "START") {
                let n = c.entry(k).or_default();
                *n += 1;
                at = Some((fi, k, *n));
            }
            if let Some(id) = at {
                let e: &mut String = blk.entry(id).or_default();
                e.push_str(l);
                e.push('\n');
                if block(l, "END").is_some() {
                    at = None;
                }
            }
        }
    }
    blk
}

/// The blocks put back into the merge, in order: each kind's n-th block from this side, or from the other side when
/// only it holds one (the first STATUS note written there); `None` when a placeholder neither side fills, a conflict.
fn restore<'a>(merged: &'a str, blk: &HashMap<(usize, &'a str, usize), String>) -> Option<String> {
    let mut u: HashMap<&str, usize> = HashMap::new();
    let mut out = String::new();
    for l in records(merged) {
        let k = l
            .strip_prefix("<!-- ")
            .and_then(|r| r.strip_suffix(":BLOCK -->"));
        match k.filter(|k| *k == "AUTO" || *k == "STATUS") {
            Some(k) => {
                let j = u.entry(k).or_default();
                *j += 1;
                out.push_str(blk.get(&(1, k, *j)).or_else(|| blk.get(&(2, k, *j)))?);
            }
            None => {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    Some(out)
}

/// The kind (`AUTO` or `STATUS`) of a line that opens with `<!-- <kind>:<edge>`.
fn block<'a>(l: &'a str, edge: &str) -> Option<&'a str> {
    let r = l.strip_prefix("<!-- ")?;
    ["AUTO", "STATUS"].into_iter().find(|k| {
        r.strip_prefix(k)
            .and_then(|r| r.strip_prefix(':'))
            .is_some_and(|r| r.starts_with(edge))
    })
}

/// `overrides` (settings-page P1): the settings overrides (`key|value|from|until|by`, bin/settings) by row, never as
/// text. A row is a key's standing override (one a key) or one of its windows (by its start). A row on one side only
/// stays unless the base holds it as it is (the other side ended it); a row both sides hold differently is the side
/// that changed it from the base, else the newer start, else this side's. A line that is no row is kept unless one
/// side removed it. Sorted by key, then start, so two hosts' merges match. Why: two hosts each setting a key between
/// syncs added one line each at the end, a text conflict. The row test is `agent-core settings row-ok`'s shape, less
/// the type, which needs the registry.
fn overrides(_ctx: &Ctx, b: &Path, o: &Path, t: &Path, _path: &str) -> i32 {
    let texts = [read(b), read(o), read(t)];
    let mut rows: [HashMap<String, String>; 3] = Default::default();
    let mut raw: [HashSet<&str>; 3] = Default::default();
    let (mut ids, mut rawl) = (Vec::new(), Vec::new());
    for (f, s) in texts.iter().enumerate() {
        for l in records(s).filter(|l| !l.is_empty()) {
            if let Some(id) = row_id(l) {
                if f > 0 && !rows[1].contains_key(&id) && !rows[2].contains_key(&id) {
                    ids.push(id.clone());
                }
                rows[f].insert(id, l.to_string());
            } else {
                if f > 0 && !raw[1].contains(l) && !raw[2].contains(l) {
                    rawl.push(l);
                }
                raw[f].insert(l);
            }
        }
    }
    let [rb, ro, rt] = &rows;
    let start = |r: &str| {
        r.split('|')
            .nth(2)
            .unwrap_or("")
            .parse::<u64>()
            .unwrap_or(0)
    };
    let mut out: Vec<&str> = Vec::new();
    for k in &ids {
        let (bv, ov, tv) = (rb.get(k), ro.get(k), rt.get(k));
        let pick = match (ov, tv) {
            (Some(o), None) => (bv != Some(o)).then_some(o),
            (None, Some(t)) => (bv != Some(t)).then_some(t),
            (Some(o), Some(t)) if o == t || bv == Some(t) => Some(o),
            (Some(_), Some(t)) if bv == ov => Some(t),
            (Some(o), Some(t)) => Some(if start(t) > start(o) { t } else { o }),
            (None, None) => None,
        };
        out.extend(pick.map(String::as_str));
    }
    out.extend(
        rawl.into_iter()
            .filter(|l| (raw[1].contains(l) && raw[2].contains(l)) || !raw[0].contains(l)),
    );
    out.retain(|l| l.contains(|c| c != ' ' && c != '\t'));
    sort_rows(&mut out);
    put(o, &lines_of(&out))
}

/// A row's id: `<key>|` for a standing override, `<key>|<start>` for a window; `None` for a line that is no row.
fn row_id(l: &str) -> Option<String> {
    let digits =
        |s: &str, empty: bool| (empty || !s.is_empty()) && s.bytes().all(|c| c.is_ascii_digit());
    let key_ok = |k: &str| {
        k.split_once('.').is_some_and(|(a, r)| {
            a.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
                && a.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
                && !r.is_empty()
                && r.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        })
    };
    let x: Vec<&str> = l.split('|').collect();
    if !(x.len() == 5 && key_ok(x[0]) && digits(x[2], false) && digits(x[3], true)) {
        return None;
    }
    Some(if x[3].is_empty() {
        format!("{}|", x[0])
    } else {
        format!("{}|{}", x[0], x[2])
    })
}

/// LC_ALL=C sort -t'|' -k1,1 -k3,3n, then whole lines.
fn sort_rows(out: &mut [&str]) {
    let num = |l: &str| {
        let f = l.split('|').nth(2).unwrap_or("").trim_start();
        let (neg, f) = f.strip_prefix('-').map_or((false, f), |r| (true, r));
        let n: i128 = f.bytes().take_while(u8::is_ascii_digit).fold(0, |a, c| {
            a.saturating_mul(10).saturating_add(i128::from(c - b'0'))
        });
        if neg {
            -n
        } else {
            n
        }
    };
    out.sort_by(|a, b| {
        let key = |l: &str| l.split('|').next().unwrap_or("").to_string();
        key(a).cmp(&key(b)).then(num(a).cmp(&num(b))).then(a.cmp(b))
    });
}

/// `note` (ar-4023, ar-6890): a day's wind-down note, or the notes store's continuous log (a `### <YYYY-MM-DD>`
/// block a day). A clean text merge stands. Otherwise the local note stays whole and each block the other side added
/// follows, a blank line apart, so it never conflicts: a block counts as added when the other side holds more copies
/// of it than both the base and this side do, so a base block is never re-added and one this side already took from a
/// third peer is not doubled. A base block the other side edited in place comes back as its edited copy after this
/// side's blocks: a duplicate, never a loss. The union merge this replaces folded two hosts' blocks under one header.
fn note(_ctx: &Ctx, b: &Path, o: &Path, t: &Path, path: &str) -> i32 {
    if let Some(m) = clean(b, o, t) {
        return put(o, m.as_bytes());
    }
    let day = path.starts_with("journal/summaries/continuous/");
    let ours = read(o);
    let mut lead = records(&ours).last().is_some_and(live);
    let mut out = ours.clone();
    if !ours.is_empty() && !ours.ends_with('\n') {
        out.push('\n');
    }
    let (mut inbase, mut inours, mut seen) = (
        HashMap::new(),
        HashMap::new(),
        HashMap::<String, usize>::new(),
    );
    for (f, s) in [read(b), ours, read(t)].iter().enumerate() {
        for blk in note_blocks(s, day) {
            let k = format!("{}\n", blk.trim_end_matches('\n'));
            if !live(&k) {
                continue;
            }
            match f {
                0 => *inbase.entry(k).or_insert(0) += 1,
                1 => *inours.entry(k).or_insert(0) += 1,
                _ => {
                    let n = seen.entry(k.clone()).or_insert(0);
                    *n += 1;
                    if *n > (*inours.get(&k).unwrap_or(&0)).max(*inbase.get(&k).unwrap_or(&0)) {
                        if lead {
                            out.push('\n');
                        }
                        out.push_str(&k);
                        lead = true;
                    }
                }
            }
        }
    }
    put(o, out.as_bytes())
}

/// A note's blocks, each opening at a header: `# Session wrap-up`, or `### <YYYY-MM-DD>` in the continuous log (`day`).
fn note_blocks(s: &str, day: bool) -> Vec<String> {
    let hdr = |l: &str| {
        if !day {
            return l.starts_with("# Session wrap-up");
        }
        let d = l.as_bytes();
        l.starts_with("### ")
            && d.len() >= 14
            && d[4..14].iter().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    *c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
    };
    let mut blocks: Vec<String> = Vec::new();
    for l in records(s) {
        if blocks.is_empty() || hdr(l) {
            blocks.push(String::new());
        }
        let cur = blocks.last_mut().expect("pushed above");
        cur.push_str(l);
        cur.push('\n');
    }
    blocks
}

/// `lesson` (ar-6684): every session appends a bullet to its project's lessons file, so two hosts' appends clash at
/// its end. A clean text merge stands. Otherwise, by line: this side's file, less each line the other side removed
/// from the base (a bullet `lessons supersede`, `archive` or `compact` moved out), then each line the other side
/// added, in its order, that neither the base nor this side already holds as many copies of (a heading or an
/// `<!-- archived` mark gets a blank line before it). Blank lines are not counted. A bullet both sides edited stays as
/// two copies: a duplicate, never a loss. The union merge kept a removed bullet the other side touched beside.
fn lesson(_ctx: &Ctx, b: &Path, o: &Path, t: &Path, _path: &str) -> i32 {
    if let Some(m) = clean(b, o, t) {
        return put(o, m.as_bytes());
    }
    let (bs, os, ts) = (read(b), read(o), read(t));
    let count = |s: &str| {
        let mut c: HashMap<String, usize> = HashMap::new();
        records(s)
            .filter(|l| live(l))
            .for_each(|l| *c.entry(l.to_string()).or_default() += 1);
        c
    };
    let (cb, co, ct) = (count(&bs), count(&os), count(&ts));
    let n = |c: &HashMap<String, usize>, k: &str| *c.get(k).unwrap_or(&0);
    let mut del: HashMap<&str, usize> = cb
        .keys()
        .map(|k| {
            (
                k.as_str(),
                (n(&cb, k).saturating_sub(n(&ct, k))).min(n(&co, k)),
            )
        })
        .collect();
    let mut add: HashMap<&str, usize> = ct
        .keys()
        .map(|k| {
            (
                k.as_str(),
                n(&ct, k).saturating_sub(n(&cb, k).max(n(&co, k))),
            )
        })
        .collect();
    let mut out: Vec<&str> = Vec::new();
    for l in records(&os) {
        match del.get_mut(l).filter(|d| live(l) && **d > 0) {
            Some(d) => *d -= 1,
            None => out.push(l),
        }
    }
    for l in records(&ts) {
        if let Some(a) = add.get_mut(l).filter(|a| live(l) && **a > 0) {
            *a -= 1;
            if l.starts_with("<!--") || l.starts_with('#') {
                out.push("");
            }
            out.push(l);
        }
    }
    put(o, &lines_of(&out))
}

/// `ids` (ar-6829): a project's `.ids` (`id:<code>-<n>`, one line per code) keeps the higher n of each code, as
/// `notes ptask` raises it. Two hosts that each minted ids moved it on both sides, and a text merge stopped on it.
fn ids(_ctx: &Ctx, _b: &Path, o: &Path, t: &Path, _path: &str) -> i32 {
    let both = read(o) + &read(t);
    let mut top: HashMap<&str, u128> = HashMap::new();
    for l in records(&both) {
        let Some(s) = l.strip_prefix("id:").map(str::trim_end) else {
            continue;
        };
        let Some((c, n)) = s.rsplit_once('-') else {
            continue;
        };
        if c.is_empty() || n.is_empty() || !n.bytes().all(|d| d.is_ascii_digit()) {
            continue;
        }
        let n = n.parse().unwrap_or(u128::MAX);
        let e = top.entry(c).or_insert(n);
        *e = (*e).max(n);
    }
    let mut out: Vec<String> = top
        .into_iter()
        .map(|(c, n)| format!("id:{c}-{n}"))
        .collect();
    out.sort();
    put(
        o,
        &lines_of(&out.iter().map(String::as_str).collect::<Vec<_>>()),
    )
}

/// `lease` (ar-3625): singleton state the lease holder regenerates every pass, so its copy wins whole: on the holder
/// this side's stands, on a machine another holds it on the other side's does, and one that cannot tell keeps its own,
/// as `derived` does. Only an edit on both sides reaches a driver; an edit against a delete is settle_lease's.
fn lease(_ctx: &Ctx, _b: &Path, o: &Path, t: &Path, _path: &str) -> i32 {
    if !lease_theirs() {
        return 0;
    }
    match std::fs::read(t) {
        Ok(x) => put(o, &x),
        Err(_) => 1,
    }
}

/// `mode` (ar-11122): machine-mode.env. A mode the human set (no `MODE_BY=clock` line) stands over a clock's write
/// from another machine, which read the mode before that switch reached it. Two clocks, or two hand switches, go by
/// the lease rule.
fn mode(ctx: &Ctx, b: &Path, o: &Path, t: &Path, path: &str) -> i32 {
    let clock = |f: &Path| records(&read(f)).any(|l| l == "MODE_BY=clock");
    match (clock(o), clock(t)) {
        (x, y) if x == y => lease(ctx, b, o, t, path),
        (true, false) => std::fs::read(t).map_or(1, |x| put(o, &x)),
        _ => 0,
    }
}

/// Another machine holds the fleet lease, so the other side of a merge of singleton state wins; false when this
/// machine holds it or cannot tell (no fleet-lease, no live holder known). `fleet-lease held` reads the lease this
/// machine last saw, with no network; renew refreshes it every minute, so a holder that lost the lease can win for at
/// most that long. Under systemd the login PATH is absent, hence the ~/.local/bin fallback.
pub fn lease_theirs() -> bool {
    let l = crate::which("fleet-lease")
        .unwrap_or_else(|| Path::new(&fleet_base::var("HOME")).join(".local/bin/fleet-lease"));
    if !agent_core::paths::executable(&l) {
        return false;
    }
    let mut c = Command::new(l);
    c.arg("held")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::status(&mut c).is_ok_and(|s| s.code() == Some(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a driver over base, ours and theirs in a temp dir; its code and the merged ours.
    fn drive(verb: &str, path: &str, b: &str, o: &str, t: &str) -> (i32, String) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "drivers-test.{}.{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        assert!(
            fleet_base::status(Command::new("git").args(["init", "-q"]).arg(&d))
                .unwrap()
                .success()
        );
        let p = |n: &str, s: &str| {
            let f = d.join(n);
            std::fs::write(&f, s).unwrap();
            f.to_string_lossy().into_owned()
        };
        let (pb, po, pt) = (p("base", b), p("ours", o), p("theirs", t));
        let ctx = Ctx {
            store: d.clone(),
            sync_dir: d.clone(),
            host: "h".into(),
            name: "agent".into(),
        };
        let rc = run(&ctx, verb, &[&pb, &po, &pt, path]).unwrap();
        let out = std::fs::read_to_string(&po).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        (rc, out)
    }

    #[test]
    fn a_wrong_call_is_the_die_and_another_verb_is_not_ours() {
        let ctx = Ctx {
            store: "/".into(),
            sync_dir: "/".into(),
            host: "h".into(),
            name: "agent".into(),
        };
        assert_eq!(run(&ctx, "merge-note", &["a"]), Some(2));
        assert_eq!(run(&ctx, "keep-ours", &["a", "b"]), None);
    }

    #[test]
    fn a_side_that_cannot_be_read_is_a_conflict_and_ours_stays() {
        let d = fleet_base::test_util::Scratch::new("drivers-unread");
        let ours = d.0.join("ours");
        std::fs::write(&ours, "- kept\n").unwrap();
        let ctx = Ctx {
            store: d.0.clone(),
            sync_dir: d.0.clone(),
            host: "h".into(),
            name: "agent".into(),
        };
        let (o, gone) = (ours.to_string_lossy(), d.0.join("gone"));
        let gone = gone.to_string_lossy();
        for verb in ["merge-derived", "merge-lesson", "merge-ids", "merge-item"] {
            let rc = run(&ctx, verb, &[&o, &o, &gone, "lessons/p.md"]);
            assert_eq!(rc, Some(1), "{verb}");
            assert_eq!(
                std::fs::read_to_string(&ours).unwrap(),
                "- kept\n",
                "{verb}"
            );
        }
    }

    #[test]
    fn merge_note_adds_only_the_other_sides_new_blocks() {
        let blk = |bs: &[&str]| {
            bs.iter()
                .map(|b| format!("# Session wrap-up\n\n{b}\n\n"))
                .collect::<String>()
        };
        let (rc, out) = drive(
            "merge-note",
            "sessions/p/d-wind-down.md",
            &blk(&["block 0"]),
            &blk(&["block 0", "block c", "block a"]),
            &blk(&["block 0", "block c", "block b"]),
        );
        assert_eq!(rc, 0);
        assert!(!out.contains("<<<<<<<"));
        assert_eq!(out.matches("# Session wrap-up").count(), 4);
        assert_eq!(out.lines().filter(|l| *l == "block c").count(), 1);
        assert!(out.lines().any(|l| l == "block a") && out.lines().any(|l| l == "block b"));
        assert!(
            out.ends_with("block a\n\n# Session wrap-up\n\nblock b\n"),
            "{out:?}"
        );
    }

    #[test]
    fn a_continuous_log_merges_by_day_block() {
        let (rc, out) = drive(
            "merge-note",
            "journal/summaries/continuous/2026.md",
            "### 2026-12-01\nx\n",
            "### 2026-12-01\nx\n### 2026-12-02\nmine\n",
            "### 2026-12-01\nx\n### 2026-12-02\ntheirs\n",
        );
        assert_eq!(rc, 0);
        assert_eq!(
            out,
            "### 2026-12-01\nx\n### 2026-12-02\nmine\n\n### 2026-12-02\ntheirs\n"
        );
    }

    #[test]
    fn a_lesson_keeps_both_appends_and_a_removal_from_either_side() {
        let (rc, out) = drive(
            "merge-lesson",
            "lessons/p.md",
            "# L\n- a\n- b\n",
            "# L\n- a\n- b\n- mine\n",
            "# L\n- b\n- theirs\n# H\n",
        );
        assert_eq!(rc, 0);
        assert_eq!(out, "# L\n- b\n- mine\n- theirs\n\n# H\n");
    }

    #[test]
    fn ids_keep_the_higher_number_of_each_code() {
        let (rc, out) = drive(
            "merge-ids",
            "x/.ids",
            "id:ar-1\n",
            "id:ar-5\nid:hc-2\n",
            "id:ar-7\nid:hc-1 \njunk\n",
        );
        assert_eq!((rc, out.as_str()), (0, "id:ar-7\nid:hc-2\n"));
    }

    #[test]
    fn overrides_merge_by_row_and_sort() {
        let b = "a.x|1|100||me\nb.y|1|5|9|me\nold line\n";
        let o = "a.x|2|100||me\nb.y|1|5|9|me\nold line\nmine\n";
        let t = "a.x|1|100||me\nc.z|3|50||you\nb.y|2|7|9|you\n";
        let (rc, out) = drive("merge-overrides", "settings/overrides", b, o, t);
        assert_eq!(rc, 0);
        // a.x: only ours changed it; b.y|5 ended there (ours kept it as the base had it); b.y|7 and c.z new there;
        // the raw line `old line` was removed there, `mine` added here.
        assert_eq!(out, "a.x|2|100||me\nb.y|2|7|9|you\nc.z|3|50||you\nmine\n");
    }

    #[test]
    fn overrides_both_changed_keep_the_newer_start() {
        let (_, out) = drive(
            "merge-overrides",
            "s",
            "k.a|0|1||x\n",
            "k.a|1|2||x\n",
            "k.a|2|3||x\n",
        );
        assert_eq!(out, "k.a|2|3||x\n");
    }

    #[test]
    fn derived_json_and_generated_keep_ours_and_blocks_come_back_from_this_side() {
        assert_eq!(
            drive(
                "merge-derived",
                "daylog/d.json",
                "{}",
                "{\"a\":1}",
                "{\"b\":2}"
            )
            .1,
            "{\"a\":1}"
        );
        let g = "---\ngenerated: true\n---\nmine\n";
        assert_eq!(
            drive("merge-derived", "status/x.md", "", g, "---\n---\ntheirs\n"),
            (0, g.to_string())
        );
        let b = "top\n<!-- AUTO:START -->\nold\n<!-- AUTO:END -->\nmid\nend\n";
        let o = "top\n<!-- AUTO:START -->\nmine\n<!-- AUTO:END -->\nmid\nend\n";
        let t = "top edited\n<!-- AUTO:START -->\ntheirs\n<!-- AUTO:END -->\nmid\nend\n";
        assert_eq!(
            drive("merge-derived", "anchors/a.md", b, o, t),
            (
                0,
                "top edited\n<!-- AUTO:START -->\nmine\n<!-- AUTO:END -->\nmid\nend\n".to_string()
            )
        );
        let (rc, _) = drive("merge-derived", "anchors/a.md", "x\n", "y\n", "z\n");
        assert_eq!(rc, 1);
    }

    #[test]
    fn a_hand_mode_stands_over_a_clock_one() {
        assert_eq!(
            drive(
                "merge-mode",
                "machine-mode.env",
                "",
                "MODE=a\nMODE_BY=clock\n",
                "MODE=b\n"
            )
            .1,
            "MODE=b\n"
        );
        assert_eq!(
            drive(
                "merge-mode",
                "machine-mode.env",
                "",
                "MODE=a\n",
                "MODE=b\nMODE_BY=clock\n"
            )
            .1,
            "MODE=a\n"
        );
    }
}
