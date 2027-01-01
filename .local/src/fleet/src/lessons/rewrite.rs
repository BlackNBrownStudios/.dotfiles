//! The verbs that rewrite a lessons file: archive (stale lessons out), supersede (chain targets out)
//! and compact (a long lesson swapped for its short text). Each reads the file once, writes the kept
//! lines only if the file still holds what it read, and appends what left to `_archive/`.

use super::{c_space, chains, find, first_date, key_of, nonblank, parse, Doc, SHOWN};
use agent_core::files;
use agent_core::seglog::Log;
use fleet_base::clock;
use fleet_base::text::say;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The `*.md` files of a directory, sorted, no dotfile, each a regular file.
pub(crate) fn md_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| !n.as_bytes().starts_with(b".") && n.as_bytes().ends_with(b".md"))
        .map(|n| dir.join(n))
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    v
}

/// The files of `dir` whose name matches `20[0-9][0-9]-[01][0-9].<ext>`, sorted.
fn month_files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let shape = |n: &[u8]| {
        n.len() == 8 + ext.len()
            && n.starts_with(b"20")
            && n[2..4].iter().all(u8::is_ascii_digit)
            && n[4] == b'-'
            && matches!(n[5], b'0' | b'1')
            && n[6].is_ascii_digit()
            && n[7] == b'.'
            && &n[8..] == ext.as_bytes()
    };
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| shape(e.file_name().as_bytes()))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

fn stem(f: &Path) -> String {
    let n = f.file_name().unwrap_or_default().to_string_lossy();
    agent_core::paths::stem(&n, "md").to_string()
}

/// Each line with its newline.
fn join(ls: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in ls {
        out.extend_from_slice(l);
        out.push(b'\n');
    }
    out
}

/// Replace `f` with `keep` only if it still holds `snap`, the bytes `keep` was made from: sessions
/// append lessons at any hour, and a lost lesson is worse than one moved a night late. A failed
/// write exits 1.
fn swap_in(snap: &[u8], keep: &[u8], f: &Path) -> bool {
    if fs::read(f).ok().as_deref() != Some(snap) {
        return false;
    }
    let mode = fs::metadata(f).map(|m| m.permissions().mode() & 0o7777);
    if mode.and_then(|m| files::replace_mode(f, keep, m)).is_err() {
        eprintln!("lessons: cannot replace {}", f.display());
        std::process::exit(1);
    }
    true
}

/// The kept lines and the moved ones when the lessons `gone` marks leave. A day-group heading goes
/// with its moved bullets, and stays while any bullet stays. `mark` writes what goes before a moved
/// lesson's first line; `keep_line` may rewrite or drop a kept line.
fn split(
    doc: &Doc,
    gone: &[bool],
    mark: impl Fn(usize) -> Vec<u8>,
    keep_line: impl Fn(usize, &[u8]) -> Option<Vec<u8>>,
) -> (Vec<u8>, Vec<u8>, usize) {
    let (mut keep, mut arch, mut moved) = (Vec::new(), Vec::new(), HashSet::new());
    let n = doc.raw.len();
    for l in 1..=n {
        let raw = &doc.raw[l - 1];
        if doc.head[l] {
            let (mut am, mut ak) = (false, false);
            for q in l + 1..=n {
                let s = &doc.raw[q - 1];
                if s.starts_with(b"# ") || s.starts_with(b"## ") {
                    break;
                }
                match doc.own(q) {
                    0 => {}
                    r if gone[r] => am = true,
                    _ => ak = true,
                }
            }
            if am {
                arch.extend(join(&[raw, b""]));
            }
            if ak || !am {
                keep.extend(join(&[raw]));
            }
            continue;
        }
        let r = doc.own(l);
        if r > 0 && gone[r] {
            if moved.insert(r) {
                arch.extend(mark(r));
            }
            arch.extend(join(&[raw]));
        } else if let Some(k) = keep_line(r, raw) {
            keep.extend(join(&[&k]));
        }
    }
    (keep, arch, moved.len())
}

fn listing(proj: &str, doc: &Doc, gone: &[bool]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, l) in doc.ls.iter().enumerate() {
        if gone[i + 1] {
            out.extend(format!("{proj} {} ", l.key).into_bytes());
            out.extend_from_slice(&l.date);
            out.push(b' ');
            out.extend_from_slice(&l.title[..l.title.len().min(SHOWN)]);
            out.push(b'\n');
        }
    }
    out
}

/// Each month of the delivery log, as the one-file path `<YYYY-MM>.tsv` that names its segments
/// (`agent_core::seglog`), oldest first.
fn delivery_months(deliv: &Path) -> Vec<PathBuf> {
    let mut months = month_files(deliv, "tsv");
    months.extend(
        month_files(deliv, "d")
            .iter()
            .map(|d| d.with_extension("tsv")),
    );
    months.sort();
    months.dedup();
    months
}

fn delivery_log(month: &Path) -> Vec<u8> {
    Log::at(month)
        .and_then(|l| l.read())
        .unwrap_or_default()
        .into_bytes()
}

/// The keys the delivery log picked on or after `cutoff`.
fn delivered(deliv: &Path, cutoff: &str) -> HashSet<Vec<u8>> {
    let mut out = HashSet::new();
    for m in delivery_months(deliv) {
        for line in super::lines(&delivery_log(&m)) {
            let cells: Vec<&[u8]> = line.split(|&b| b == b'\t').collect();
            if cells[0] >= cutoff.as_bytes() {
                for k in cells.get(2).map_or(&b""[..], |c| c).split(|&b| b == b',') {
                    out.insert(k.to_vec());
                }
            }
        }
    }
    out
}

/// The sigs that hit in a session updated on or after `cutoff`: the `lesson_hits` keys of the
/// outcomes rows. A line that is not JSON is skipped.
fn hits(outcomes: &Path, cutoff: &str) -> HashSet<Vec<u8>> {
    let mut out = HashSet::new();
    let mut dirs: Vec<PathBuf> = fs::read_dir(outcomes)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().as_bytes().starts_with(b".") && e.path().is_dir())
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for f in dirs.iter().flat_map(|d| month_files(d, "jsonl")) {
        for line in String::from_utf8_lossy(&fs::read(f).unwrap_or_default()).lines() {
            let Some(v) = fleet_base::json::parse(line) else {
                continue;
            };
            if v.get("updated")
                .and_then(|u| u.as_str())
                .is_some_and(|u| u >= cutoff)
            {
                for (k, _) in v
                    .get("lesson_hits")
                    .map(|h| h.entries())
                    .unwrap_or_default()
                {
                    out.insert(k.as_bytes().to_vec());
                }
            }
        }
    }
    out
}

/// How archive runs.
pub(crate) struct Archive<'a> {
    pub days: i64,
    pub dry: bool,
    pub dir: &'a Path,
    pub deliv: &'a Path,
    pub outcomes: &'a Path,
}

/// Before the delivery log covers the window, the line a real run says instead of moving anything:
/// a lesson "nobody picked in N days" means something only once the log is N days old.
fn uncovered(a: &Archive, cutoff: &str) -> Option<String> {
    // The oldest line's day: each machine's lines start at its own first one.
    let since = delivery_months(a.deliv).first().and_then(|m| {
        let src = delivery_log(m);
        let days = super::lines(&src).into_iter().map(|l| {
            let day = l.split(|&b| b == b'\t').next().unwrap_or_default();
            String::from_utf8_lossy(day).into_owned()
        });
        days.min()
    });
    let since = since.unwrap_or_default();
    if a.dry || !(since.is_empty() || since.as_str() > cutoff) {
        return None;
    }
    let from = clock::day_num(&since).unwrap_or_else(clock::today_num) + a.days;
    let shown = if since.is_empty() {
        "today (empty)"
    } else {
        &since
    };
    Some(format!("lessons archive: the delivery log starts {shown}; nothing moves until it covers {} days (from {})\n", a.days, clock::day_of(from)))
}

/// Which lessons are stale: dated before the cutoff, not delivered since, and no sig hit since. pick
/// hides a chain target, so it is never delivered; the docs-cleanup pass folds it instead.
fn stale_of(
    doc: &Doc,
    cutoff: &str,
    dset: &HashSet<Vec<u8>>,
    hset: &HashSet<Vec<u8>>,
) -> Vec<bool> {
    let mut stale = vec![false; doc.ls.len() + 1];
    for (i, l) in doc.ls.iter().enumerate() {
        stale[i + 1] = !l.date.is_empty()
            && l.date.as_slice() < cutoff.as_bytes()
            && !dset.contains(l.key.as_bytes())
            && !l.sigs.iter().any(|s| hset.contains(s));
    }
    for (_, t) in chains(doc) {
        stale[t] = false;
    }
    stale
}

/// Moves one file's stale lessons to its `_archive/<proj>-stale.md`: how many moved, or the exit.
fn archive_file(
    a: &Archive,
    f: &Path,
    snap: &[u8],
    doc: &Doc,
    stale: &[bool],
) -> Result<usize, i32> {
    let proj = stem(f);
    let (keep, arch, moved) = split(doc, stale, |_| Vec::new(), |_, l| Some(l.to_vec()));
    if moved == 0 {
        return Ok(0);
    }
    if !swap_in(snap, &keep, f) {
        say(
            format!("lessons archive: {proj}: changed while reading, left for the next run\n")
                .as_bytes(),
        );
        return Ok(0);
    }
    let mut text = format!(
        "\n## Archived {}: no preflight pick and no sig hit in {} days\n\n",
        clock::today(),
        a.days
    )
    .into_bytes();
    text.extend(arch);
    let to = a.dir.join("_archive").join(format!("{proj}-stale.md"));
    if let Err(e) =
        fs::create_dir_all(a.dir.join("_archive")).and_then(|()| files::append(&to, &text))
    {
        eprintln!(
            "lessons archive: {proj}: cannot write {}: {e}",
            to.display()
        );
        return Err(1);
    }
    say(format!("lessons archive: {proj}: moved {moved} to _archive/{proj}-stale.md\n").as_bytes());
    Ok(moved)
}

/// Months wholly before the window are no longer read, but the newest of them stays: its oldest line
/// is what shows the log covers the window, and with it gone the next run would move nothing.
fn prune(deliv: &Path, cutoff: &str) {
    let before: Vec<PathBuf> = delivery_months(deliv)
        .into_iter()
        .filter(|m| {
            m.file_stem()
                .is_some_and(|s| s.as_bytes() < &cutoff.as_bytes()[..7])
        })
        .collect();
    for m in before.iter().rev().skip(1) {
        let _ = fs::remove_file(m);
        if let Ok(log) = Log::at(m) {
            let _ = fs::remove_dir_all(log.dir());
        }
    }
}

/// Move dated lessons older than `days` that no pick matched and no session repeated.
pub(crate) fn archive(a: &Archive) -> i32 {
    let cutoff = clock::day_of(clock::today_num() - a.days);
    if let Some(msg) = uncovered(a, &cutoff) {
        say(msg.as_bytes());
        return 0;
    }
    let (dset, hset) = (delivered(a.deliv, &cutoff), hits(a.outcomes, &cutoff));
    let mut total = 0;
    for f in md_files(a.dir) {
        let Ok(snap) = fs::read(&f) else { continue };
        let doc = parse(&snap);
        let stale = stale_of(&doc, &cutoff, &dset, &hset);
        if a.dry {
            say(listing(&stem(&f), &doc, &stale));
            continue;
        }
        match archive_file(a, &f, &snap, &doc, &stale) {
            Ok(n) => total += n,
            Err(code) => return code,
        }
    }
    if a.dry {
        return 0;
    }
    prune(a.deliv, &cutoff);
    say(format!(
        "lessons archive: moved {total} lesson(s) not picked or repeated since {cutoff}\n"
    )
    .as_bytes());
    0
}

/// Each `<!--[^>]*-->` span dropped.
fn drop_closed_comments(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(b"<!--") {
            let g = s[i + 4..]
                .iter()
                .position(|&b| b == b'>')
                .map(|g| i + 4 + g);
            if let Some(g) = g.filter(|&g| g >= i + 6 && s[g - 2..g] == *b"--") {
                i = g + 1;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// The corrector's first line as the archive names it: cut to the listing width, its markers gone
/// (one cut open at the end too), trailing space dropped.
fn replaced_by(first: &[u8]) -> Vec<u8> {
    let mut by = drop_closed_comments(&first[..first.len().min(SHOWN)]);
    if let Some(i) = find(&by, b"<!--") {
        by.truncate(i);
    }
    while by.last().is_some_and(|&b| c_space(b)) {
        by.pop();
    }
    by
}

/// Which lessons a supersedes chain retires: the gone flags, each target's "replaced by" text, and
/// the supersedes keys to strip from each chain head.
#[allow(clippy::type_complexity)]
fn retired(
    doc: &Doc,
) -> (
    Vec<bool>,
    BTreeMap<usize, Vec<u8>>,
    BTreeMap<usize, Vec<String>>,
) {
    let mut gone = vec![false; doc.ls.len() + 1];
    let mut by: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut drop: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (c, t) in chains(doc) {
        if t == 0 {
            continue;
        }
        gone[t] = true;
        by.insert(t, replaced_by(&doc.raw[doc.l(c).start - 1]));
        let keys = drop.entry(c).or_default();
        if !keys.contains(&doc.l(t).key) {
            keys.push(doc.l(t).key.clone());
        }
    }
    (gone, by, drop)
}

/// Append `arch` to the project's superseded archive and swap `keep` into `f`. Ok(true) when both
/// landed, Ok(false) when the file changed while reading, Err(1) when a write failed.
#[allow(
    clippy::disallowed_methods,
    reason = "commits the staged archive once the lesson file has swapped"
)]
fn stage_superseded(
    dir: &Path,
    proj: &str,
    f: &Path,
    snap: &[u8],
    keep: &[u8],
    arch: Vec<u8>,
    moved: usize,
) -> Result<bool, i32> {
    // The archive is staged whole before the lesson file is swapped, so a full disk or a read-only
    // _archive loses nothing: the target stays where it was and the next run moves it.
    let to = dir.join("_archive").join(format!("{proj}-superseded.md"));
    let new = to.with_file_name(format!("{proj}-superseded.md.new"));
    let mut text = match fs::read(&to) {
        Ok(b) if !b.is_empty() => b,
        _ => format!("# {proj} lessons: superseded entries\n\nArchived by docs-cleanup; each block names what replaced it.\n").into_bytes(),
    };
    text.extend(arch);
    if fs::create_dir_all(dir.join("_archive"))
        .and_then(|()| fs::write(&new, &text))
        .is_err()
    {
        let _ = fs::remove_file(&new);
        eprintln!("lessons supersede: {proj}: cannot write {}", to.display());
        return Err(1);
    }
    if swap_in(snap, keep, f) {
        if fs::rename(&new, &to).is_err() {
            eprintln!(
                "lessons supersede: {proj}: cannot replace {}; the moved text is in {}",
                to.display(),
                new.display()
            );
            return Err(1);
        }
        say(
            format!("lessons supersede: {proj}: moved {moved} to _archive/{proj}-superseded.md\n")
                .as_bytes(),
        );
        Ok(true)
    } else {
        let _ = fs::remove_file(&new);
        say(
            format!("lessons supersede: {proj}: changed while reading, left for the next run\n")
                .as_bytes(),
        );
        Ok(false)
    }
}

/// For each chain whose target is still in a file: move the target verbatim to
/// `_archive/<project>-superseded.md` under "replaced by: <corrector's first line>" and drop the
/// corrector's marker, so no dangling chain is left behind. A dangling marker is left for a session.
pub(crate) fn supersede(dir: &Path, dry: bool) -> i32 {
    let today = clock::today();
    let mut total = 0;
    for f in md_files(dir) {
        let proj = stem(&f);
        let Ok(snap) = fs::read(&f) else { continue };
        let doc = parse(&snap);
        let (gone, by, drop) = retired(&doc);
        if dry {
            say(listing(&proj, &doc, &gone));
            continue;
        }
        let mark = |r: usize| {
            let mut m =
                format!("\n<!-- archived {today} by lessons supersede: replaced by: ").into_bytes();
            m.extend_from_slice(&by[&r]);
            m.extend_from_slice(b" -->\n");
            m
        };
        let keep_line = |r: usize, raw: &[u8]| {
            let mut line = raw.to_vec();
            for k in drop.get(&r).into_iter().flatten() {
                let mk = format!("<!-- supersedes:{k} -->").into_bytes();
                while let Some(i) = find(&line, &mk) {
                    let pre = if i > 0 && line[i - 1] == b' ' {
                        i - 1
                    } else {
                        i
                    };
                    line = [&line[..pre], &line[i + mk.len()..]].concat();
                }
            }
            // The marker was the whole line.
            (line == raw || nonblank(&line)).then_some(line)
        };
        let (keep, arch, moved) = split(&doc, &gone, mark, keep_line);
        if moved == 0 {
            continue;
        }
        match stage_superseded(dir, &proj, &f, &snap, &keep, arch, moved) {
            Err(code) => return code,
            Ok(true) => total += moved,
            Ok(false) => {}
        }
    }
    if !dry {
        say(format!("lessons supersede: moved {total} superseded lesson(s)\n").as_bytes());
    }
    0
}

/// How compact runs: `max` is the byte cap (`max_shown` as the human wrote it).
pub(crate) struct Compact<'a> {
    pub file: &'a Path,
    pub dir: &'a Path,
    pub max: f64,
    pub max_shown: &'a str,
    pub dry: bool,
}

/// `DIR/<key>.orig` per lesson over the cap, its first line to its last that is not blank.
pub(crate) fn dump(c: &Compact) -> i32 {
    let proj = stem(c.file);
    let doc = parse(&fs::read(c.file).unwrap_or_default());
    let _ = fs::create_dir_all(c.dir);
    let mut n = 0;
    for l in doc.ls.iter().filter(|l| l.bytes as f64 > c.max) {
        let ls: Vec<&[u8]> = (l.start..=l.end)
            .map(|i| doc.raw[i - 1].as_slice())
            .collect();
        if fs::write(c.dir.join(format!("{}.orig", l.key)), join(&ls)).is_ok() {
            n += 1;
        }
    }
    say(format!(
        "lessons compact: {proj}: dumped {n} lesson(s) over {} bytes to {}\n",
        c.max_shown,
        c.dir.display()
    )
    .as_bytes());
    0
}

/// The text a compacted lesson becomes: the short text, trailing space and any old pointer dropped,
/// then one pointer to its evidence.
fn with_pointer(text: &[u8], ptr: &[u8], key: &str) -> Vec<u8> {
    let mut t = text.to_vec();
    while t.last().is_some_and(|&b| c_space(b)) {
        t.pop();
    }
    const OLD: &[u8] = b"\n  Evidence: `_archive/";
    let mut at = 0;
    while let Some(i) = find(&t[at..], OLD).map(|i| at + i) {
        let rest = &t[i + OLD.len()..];
        let ends = rest.iter().position(|&b| b == b'`').is_some_and(|b| {
            let tail = &rest[b + 1..];
            tail.len() >= 3
                && tail[0] == b' '
                && tail.ends_with(b".")
                && tail[1..tail.len() - 1]
                    .iter()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        if ends {
            t.truncate(i);
            break;
        }
        at = i + 1;
    }
    t.extend_from_slice(b"\n  ");
    t.extend_from_slice(ptr);
    t.extend_from_slice(key.as_bytes());
    t.push(b'.');
    t
}

/// The first continuation line of `tl` that would open a lesson or a section on its own.
fn opens_lesson(tl: &[&[u8]]) -> Option<String> {
    for (i, line) in tl.iter().enumerate().skip(1) {
        let opens = line.starts_with(b"#")
            || line.starts_with(b"- ")
            || (line.len() >= 5
                && line.starts_with(b"20")
                && line[2..4].iter().all(u8::is_ascii_digit)
                && line[4] == b'-');
        if opens {
            return Some(format!(
                "line {} would open a lesson or section; indent it",
                i + 1
            ));
        }
    }
    None
}

/// The first `<!-- -->` marker of `old` that the new text `t` drops.
fn dropped_marker(old: &[u8], t: &[u8]) -> Option<String> {
    let mut s = old;
    while let Some(i) = find(s, b"<!--") {
        let Some(j) = find(&s[i..], b"-->") else {
            break;
        };
        let m = &s[i..i + j + 3];
        if find(t, m).is_none() {
            return Some(format!(
                "it drops the marker {}",
                String::from_utf8_lossy(m)
            ));
        }
        s = &s[i + j + 3..];
    }
    None
}

/// Why the text `t` cannot replace lesson `r`, if it cannot. It keeps the lesson's marker, the
/// first 160 chars after it and every `<!-- marker -->` other tools key on.
fn refusal(doc: &Doc, r: usize, t: &[u8], old: &[u8], shared: bool, c: &Compact) -> Option<String> {
    let l = doc.l(r);
    let p: &[u8] = if old.starts_with(b"## ") {
        b"## "
    } else {
        b"- "
    };
    let tl: Vec<&[u8]> = t.split(|&b| b == b'\n').collect();
    if let Some(why) = opens_lesson(&tl).or_else(|| dropped_marker(old, t)) {
        return Some(why);
    }
    let first = tl[0];
    let date = first_date(&l.title);
    Some(if shared {
        "two lessons share that key".into()
    } else if !first.starts_with(p) {
        format!(
            "the first line does not start with \"{}\"",
            String::from_utf8_lossy(p)
        )
    } else if key_of(&first[p.len()..]) != l.key {
        "the first 160 chars of the first line changed (the key)".into()
    } else if let Some(d) = date.filter(|d| find(first, d).is_none()) {
        format!(
            "the first line drops its date {}",
            String::from_utf8_lossy(d)
        )
    } else if t.len() >= old.len() {
        format!(
            "not shorter than the lesson ({} >= {} bytes)",
            t.len(),
            old.len()
        )
    } else if (t.len() + 1) as f64 > c.max {
        format!(
            "{} bytes with the pointer, over {}",
            t.len() + 1,
            c.max_shown
        )
    } else {
        return None;
    })
}

/// The keys in `dir` that name a compacted text: `<8 hex>.md`.
fn evidence_keys(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let k = n.strip_suffix(".md")?;
            (k.len() == 8 && k.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
                .then(|| k.to_string())
        })
        .collect()
}

/// The compacted text for each lesson a key names, and the refusal line for each key it cannot take.
fn texts(
    doc: &Doc,
    c: &Compact,
    keys: &[String],
    ptr: &[u8],
) -> (BTreeMap<usize, Vec<u8>>, Vec<String>) {
    let mut refused: Vec<String> = Vec::new();
    let mut new: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    for k in keys {
        let with_key: Vec<usize> = (1..=doc.ls.len()).filter(|&r| doc.l(r).key == *k).collect();
        let Some(&r) = with_key.last() else {
            refused.push(format!("refused {k}: no lesson with that key"));
            continue;
        };
        let t = with_pointer(
            &fs::read(c.dir.join(format!("{k}.md"))).unwrap_or_default(),
            ptr,
            k,
        );
        let l = doc.l(r);
        let old = doc.raw[l.start - 1..l.end].join(&b'\n');
        if t == old {
            continue;
        }
        match refusal(doc, r, &t, &old, with_key.len() > 1, c) {
            Some(why) => refused.push(format!("refused {k}: {why}")),
            None => {
                new.insert(r, t);
            }
        }
    }
    (new, refused)
}

/// The lesson file with each compacted text in place, and the old text for the evidence archive.
fn rebuild(doc: &Doc, new: &BTreeMap<usize, Vec<u8>>) -> (Vec<u8>, Vec<u8>) {
    let today = clock::today();
    let (mut keep, mut arch) = (Vec::new(), Vec::new());
    for l in 1..=doc.raw.len() {
        let r = doc.own(l);
        match new.get(&r) {
            Some(t) if l <= doc.l(r).end => {
                if l == doc.l(r).start {
                    keep.extend(join(&[t]));
                    arch.extend(
                        format!("\n<!-- {} compacted {today} -->\n", doc.l(r).key).into_bytes(),
                    );
                }
                arch.extend(join(&[&doc.raw[l - 1]]));
            }
            _ => keep.extend(join(&[&doc.raw[l - 1]])),
        }
    }
    (keep, arch)
}

/// Replace each lesson that has a `DIR/<key>.md` with that text plus a pointer to its evidence, and
/// move the old text verbatim to `_archive/<project>-evidence.md`. Exit 1 when any text is refused.
pub(crate) fn compact(c: &Compact) -> i32 {
    let proj = stem(c.file);
    let Ok(snap) = fs::read(c.file) else {
        eprintln!("lessons compact: cannot read {}", c.file.display());
        return 1;
    };
    let doc = parse(&snap);
    let ptr = format!("Evidence: `_archive/{proj}-evidence.md` ").into_bytes();
    let keys = evidence_keys(c.dir);
    let (new, mut refused) = texts(&doc, c, &keys, &ptr);
    refused.sort();
    for r in &refused {
        say(format!("{r}\n").as_bytes());
    }
    let (keep, arch) = rebuild(&doc, &new);
    let count = new.len();
    if count > 0 {
        // The per-text line check catches a split; this catches any parse it missed.
        let (before, after) = (doc.ls.len(), parse(&keep).ls.len());
        if before != after {
            say(format!("lessons compact: {proj}: the texts turn {before} lessons into {after}; nothing written\n").as_bytes());
            return 1;
        }
    }
    if c.dry {
        say(format!("lessons compact: {proj}: would compact {count}\n").as_bytes());
    } else if count > 0 {
        if !swap_in(&snap, &keep, c.file) {
            say(format!(
                "lessons compact: {proj}: changed while reading, nothing written; run it again\n"
            )
            .as_bytes());
            return 1;
        }
        let parent = c
            .file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let to = parent.join("_archive");
        if let Err(e) = fs::create_dir_all(&to)
            .and_then(|()| files::append(&to.join(format!("{proj}-evidence.md")), &arch))
        {
            eprintln!("lessons compact: {proj}: cannot write the evidence archive: {e}");
            return 1;
        }
        say(format!(
            "lessons compact: {proj}: compacted {count}, old text in _archive/{proj}-evidence.md\n"
        )
        .as_bytes());
    } else {
        say(format!("lessons compact: {proj}: compacted 0\n").as_bytes());
    }
    i32::from(!refused.is_empty())
}
