//! lessons' verbs and arguments (`usage.txt`). This file is the lessons store's writer
//! (`.config/agent-stores/stores.json`).

use super::rank::{dup, pick, Pick};
use super::rewrite::{archive, compact, dump, md_files, supersede, Archive, Compact};
use super::{chains, cut, parse, Doc, SHOWN};
use fleet_base::clock::today;
use fleet_base::env_set as env;
use fleet_base::text::say;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::budget::awk_num;
use agent_core::caller::base;
use agent_core::digits;
use agent_core::seglog::{cap_bytes, Log};

/// The byte cap fat and compact read when LESSON_MAX_BYTES is unset.
const MAX_BYTES: &str = "1500"; // mechanism: a rule, its why and one pointer fit in it
/// The days archive looks back when --days is not given.
const ARCHIVE_DAYS: i64 = 90; // mechanism: a quarter of sessions

fn usage(code: i32) -> i32 {
    say(include_str!("usage.txt").as_bytes());
    code
}

/// The lessons store, or exit 2 when this file may not write it.
fn store() -> Result<PathBuf, i32> {
    agent_core::store_write_dir!("lessons").map_err(|e| {
        eprintln!("lessons: {e}");
        2
    })
}

fn readable(p: &str) -> Option<Vec<u8>> {
    (!p.is_empty()).then(|| fs::read(p).ok()).flatten()
}

/// Each FILE, or each `*.md` in a DIR, as (the name printed, its path); none given is the store.
fn targets(args: &[String]) -> Result<Vec<(String, PathBuf)>, i32> {
    let args = if args.is_empty() {
        vec![store()?.to_string_lossy().into_owned()]
    } else {
        args.to_vec()
    };
    let mut out = Vec::new();
    for a in &args {
        let p = Path::new(a);
        if p.is_dir() {
            for f in md_files(p) {
                let name = f
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                out.push((format!("{a}/{name}"), f));
            }
        } else if p.is_file() {
            out.push((a.clone(), p.to_path_buf()));
        }
    }
    Ok(out)
}

fn row(cells: &[&[u8]]) -> Vec<u8> {
    let mut v = cells.join(&b'\t');
    v.push(b'\n');
    v
}

fn shown(t: &[u8]) -> &[u8] {
    &t[..t.len().min(SHOWN)]
}

/// The lessons tool: every verb native.
pub fn cli(args: &[String]) -> i32 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str).unwrap_or("") {
        "pick" => cmd_pick(rest),
        "dup" => cmd_dup(rest),
        "chains" => cmd_chains(rest),
        "key" => cmd_key(rest),
        "log" => cmd_log(rest),
        "archive" => cmd_archive(rest),
        "supersede" => cmd_supersede(rest),
        "seen" => cmd_seen(rest),
        "fat" => cmd_fat(rest),
        "compact" => cmd_compact(rest),
        "" | "-h" | "--help" => usage(0),
        other => {
            eprintln!("lessons: unknown command '{other}'");
            usage(2)
        }
    }
}

fn cmd_pick(args: &[String]) -> i32 {
    let mut o = Pick {
        want: 5.0,
        only: false,
        mint: 2,
    };
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "-n" => {
                let Some(v) = args.get(i + 1) else {
                    return usage(2);
                };
                o.want = awk_num(v);
                i += 2;
            }
            "--matched" => {
                o.only = true;
                i += 1;
            }
            "--min-terms" => {
                let v = args.get(i + 1).map_or("", String::as_str);
                if !digits(v) || v.starts_with('0') {
                    eprintln!("lessons pick: --min-terms takes a number above 0");
                    return 2;
                }
                o.mint = v.parse().unwrap_or(u64::MAX);
                i += 2;
            }
            "-h" | "--help" => return usage(0),
            _ => break,
        }
    }
    let file = args.get(i).map_or("", String::as_str);
    if file.is_empty() {
        return usage(2);
    }
    let Some(src) = readable(file) else { return 0 };
    say(pick(&parse(&src), &args[i + 1..].join(" "), &o));
    0
}

fn cmd_dup(args: &[String]) -> i32 {
    let at = |i: usize| readable(args.get(i).map_or("", String::as_str));
    let (Some(mem), Some(src)) = (at(0), at(1)) else {
        return usage(2);
    };
    say(dup(&mem, &parse(&src)));
    0
}

/// "<file>:<corrector line>\t<target line, or ->\t<first line>" per correction chain, over each
/// FILE or each lessons file in a DIR (its _archive/ is not read).
fn cmd_chains(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return usage(0);
    }
    let files = match targets(args) {
        Ok(f) => f,
        Err(c) => return c,
    };
    for (name, f) in files {
        let doc = parse(&fs::read(f).unwrap_or_default());
        let mut out = Vec::new();
        for (c, t) in chains(&doc) {
            let s = doc.l(c).start;
            let target = if t > 0 {
                doc.l(t).start.to_string()
            } else {
                "-".into()
            };
            out.extend(row(&[
                format!("{}:{s}", base(&name)).as_bytes(),
                target.as_bytes(),
                shown(&doc.raw[s - 1]),
            ]));
        }
        say(&out);
    }
    0
}

/// The key of the lesson whose first line is LINE. A line inside a lesson exits 1: a marker hides the
/// whole lesson, so naming one bullet of a section would hide the rest of it.
fn cmd_key(args: &[String]) -> i32 {
    let ln = args.get(1).map_or("", String::as_str);
    let src = readable(args.first().map_or("", String::as_str));
    let (Some(src), true) = (src, digits(ln) && !ln.starts_with('0')) else {
        return usage(2);
    };
    let doc = parse(&src);
    let r = ln
        .parse::<usize>()
        .ok()
        .filter(|&l| l <= doc.raw.len())
        .map_or(0, |l| doc.own(l));
    if r == 0 {
        eprintln!("lessons key: no lesson owns line {ln}");
        return 1;
    }
    let l = doc.l(r);
    if l.start.to_string() != ln {
        eprintln!("lessons key: line {ln} is inside the lesson at line {}; a marker hides that whole lesson, so edit it instead", l.start);
        return 1;
    }
    say(format!("{}\n", l.key).as_bytes());
    0
}

/// The keys of the lessons whose digest line pick matched to the work. Only the matched lines count;
/// the newest-N fill is exposure, not retrieval.
fn logged(doc: &Doc, digest: &[u8]) -> Vec<String> {
    let d: Vec<&[u8]> = if digest.is_empty() {
        Vec::new()
    } else {
        digest.split(|&b| b == b'\n').collect()
    };
    let nm = d.first().and_then(|h| {
        let h = String::from_utf8_lossy(h);
        h.match_indices('(').find_map(|(i, _)| {
            let n = h[i + 1..].bytes().take_while(u8::is_ascii_digit).count();
            (n > 0 && h[i + 1 + n..].starts_with(" matched"))
                .then(|| h[i + 1..i + 1 + n].parse::<usize>().unwrap_or(usize::MAX))
        })
    });
    let given: Vec<&[u8]> = d.iter().skip(1).take(nm.unwrap_or(0)).copied().collect();
    let mut keys: Vec<String> = Vec::new();
    for l in &doc.ls {
        if !keys.contains(&l.key)
            && given.contains(&cut(&[b"- ", &l.title[..]].concat()).as_slice())
        {
            keys.push(l.key.clone());
        }
    }
    keys
}

/// Appends one delivery line to this machine's segment of the month's log, so concurrent preflights are
/// safe.
fn cmd_log(args: &[String]) -> i32 {
    let (project, file) = (
        args.first().map_or("", String::as_str),
        args.get(1).map_or("", String::as_str),
    );
    if project.is_empty() || file.is_empty() {
        return usage(2);
    }
    let Some(src) = readable(file) else { return 0 };
    let mut digest = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut digest);
    while digest.last() == Some(&b'\n') {
        digest.pop();
    }
    let keys = logged(&parse(&src), &digest);
    if keys.is_empty() {
        return 0;
    }
    let day = today();
    let dir = env("LESSONS_DELIVERED_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let p = Path::new(file)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            p.join("_delivered")
        });
    let line = format!("{day}\t{project}\t{}", keys.join(","));
    let wrote = fs::create_dir_all(&dir).and_then(|()| {
        Log::at(&dir.join(format!("{}.tsv", &day[..7])))?.append(
            &fleet_store::hosts::this_host(),
            line,
            cap_bytes(),
        )
    });
    match wrote {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("lessons log: {}: {e}", dir.display());
            1
        }
    }
}

fn cmd_archive(args: &[String]) -> i32 {
    let (mut days, mut dry, mut i) = (ARCHIVE_DAYS, false, 0);
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "--days" => {
                let v = args.get(i + 1).map_or("", String::as_str);
                let Some(n) = agent_core::whole(v).and_then(|n| i64::try_from(n).ok()) else {
                    eprintln!("lessons archive: --days takes a count");
                    return usage(2);
                };
                days = n;
                i += 2;
            }
            "--dry-run" => {
                dry = true;
                i += 1;
            }
            "-h" | "--help" => return usage(0),
            _ => break,
        }
    }
    let dir = match args.get(i).filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => match store() {
            Ok(d) => d,
            Err(c) => return c,
        },
    };
    let deliv = env("LESSONS_DELIVERED_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("_delivered"));
    let outcomes = agent_core::store::env_dir("LESSONS_OUTCOMES_DIR", "outcomes");
    archive(&Archive {
        days,
        dry,
        dir: &dir,
        deliv: &deliv,
        outcomes: &outcomes,
    })
}

fn cmd_supersede(args: &[String]) -> i32 {
    let (mut dry, mut i) = (false, 0);
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "--dry-run" => {
                dry = true;
                i += 1;
            }
            "-h" | "--help" => return usage(0),
            _ => break,
        }
    }
    match args
        .get(i)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .map_or_else(store, Ok)
    {
        Ok(dir) => supersede(&dir, dry),
        Err(c) => c,
    }
}

/// The leading `--NAME N` / `--json` flags of seen and fat: (the value, json, where the files start),
/// or the exit when a flag asks for usage or the value is not a count.
fn count_flag(
    args: &[String],
    name: &str,
    json_ok: bool,
    mut v: String,
    bad: &str,
) -> Result<(String, bool, usize), i32> {
    let (mut json, mut i) = (false, 0);
    while let Some(a) = args.get(i) {
        if a == name {
            v = args.get(i + 1).cloned().unwrap_or_default();
            i += if i + 1 < args.len() { 2 } else { 1 };
        } else if a == "--json" && json_ok {
            json = true;
            i += 1;
        } else if a == "-h" || a == "--help" {
            return Err(usage(0));
        } else {
            break;
        }
    }
    if !digits(&v) {
        eprintln!("{bad}");
        return Err(usage(2));
    }
    Ok((v, json, i))
}

/// "<file>:<line>\t<N>\t<enforced_by or ->\t<first line>" per lesson the dream sweep found at least
/// --min times.
fn cmd_seen(args: &[String]) -> i32 {
    let (min, _, i) = match count_flag(
        args,
        "--min",
        false,
        "1".into(),
        "lessons seen: --min takes a count",
    ) {
        Ok(v) => v,
        Err(c) => return c,
    };
    let min = awk_num(&min);
    let files = match targets(&args[i..]) {
        Ok(f) => f,
        Err(c) => return c,
    };
    for (name, f) in files {
        let doc = parse(&fs::read(f).unwrap_or_default());
        let mut out = Vec::new();
        for l in doc.ls.iter().filter(|l| l.swept as f64 >= min) {
            let enf: &[u8] = if l.enf.is_empty() { b"-" } else { &l.enf };
            out.extend(row(&[
                format!("{name}:{}", l.start).as_bytes(),
                l.swept.to_string().as_bytes(),
                enf,
                shown(&l.title),
            ]));
        }
        say(&out);
    }
    0
}

/// "<file>:<line>\t<bytes>\t<first line>" per lesson over the cap, or with --json one count line a file.
fn cmd_fat(args: &[String]) -> i32 {
    let max = env("LESSON_MAX_BYTES").unwrap_or_else(|| MAX_BYTES.into());
    let (max, json, i) = match count_flag(
        args,
        "--max",
        true,
        max,
        "lessons fat: --max takes a byte count",
    ) {
        Ok(v) => v,
        Err(c) => return c,
    };
    let max: u64 = max.parse().unwrap_or(u64::MAX);
    let files = match targets(&args[i..]) {
        Ok(f) => f,
        Err(c) => return c,
    };
    for (name, f) in files {
        let doc = parse(&fs::read(f).unwrap_or_default());
        let over: Vec<_> = doc.ls.iter().filter(|l| l.bytes as u64 > max).collect();
        if json {
            let total: usize = doc.ls.iter().map(|l| l.bytes).sum();
            let ob: usize = over.iter().map(|l| l.bytes).sum();
            let line = format!(
                "{{\"file\":{},\"max\":{max},\"lessons\":{},\"over\":{},\"over_bytes\":{ob},\"bytes\":{total}}}\n",
                fleet_base::json::quote(&name),
                doc.ls.len(),
                over.len()
            );
            say(line.as_bytes());
            continue;
        }
        let mut out = Vec::new();
        for l in over {
            out.extend(row(&[
                format!("{name}:{}", l.start).as_bytes(),
                l.bytes.to_string().as_bytes(),
                shown(&l.title),
            ]));
        }
        say(&out);
    }
    0
}

fn cmd_compact(args: &[String]) -> i32 {
    let max_shown = env("LESSON_MAX_BYTES").unwrap_or_else(|| MAX_BYTES.into());
    let (mut want_dump, mut dry, mut i) = (false, false, 0);
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "--dump" => want_dump = true,
            "--dry-run" => dry = true,
            "-h" | "--help" => return usage(0),
            _ => break,
        }
        i += 1;
    }
    let [f, dir] = &args[i..] else {
        return usage(2);
    };
    let (file, dir) = (Path::new(f), Path::new(dir));
    if !file.is_file() {
        eprintln!("lessons compact: no file {f}");
        return 2;
    }
    let c = Compact {
        file,
        dir,
        max: awk_num(&max_shown),
        max_shown: &max_shown,
        dry,
    };
    if want_dump {
        return dump(&c);
    }
    if !dir.is_dir() {
        eprintln!("lessons compact: no dir {}", dir.display());
        return 2;
    }
    compact(&c)
}
