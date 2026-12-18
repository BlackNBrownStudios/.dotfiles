//! `store recs`: item files read into the records ITEM_JQ takes, the port of lib/list.sh `item_recs`
//! (an awk, kept as the reference until the active states move over too, `AQ_RECS_AWK=1`).
//!
//! The files come on stdin, one path per line. A record is `state US file US task US weight US comments US
//! (key US value US)*` and ends in RS, US being \x1f and RS \x1e. The header runs to the first `---` line; the
//! body after it is the task, cut of its `## Comments` block (hold::split_comments). A file that cannot be
//! opened is no item. A file with no `slug:` value outside done/ is named on stderr, once in the log, and left out.
//!
//! Flags: `--keys "k1 k2"` the header alone, only those keys, task empty; `--brief 1` the task cut to its first
//! line, its plan-phase lines and its last Blocked heading; `--recs-to FILE` the records appended to FILE and each
//! file's header_rows line (mtime 0) on stdout instead; `--headerless-log FILE`, `--now TS` for the log line.
//! Bytes are read lossily as UTF-8: jq replaces an invalid byte the same way when it reads the record.
//!
//! Exit: 0 done; 1 a record or log file that could not be written; 64 a bad call.

use super::addops::stdin_text;
use super::admitops::v;
use super::hold;
use crate::call::Call;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;

pub(crate) const OPS: [(&str, &[&str]); 1] = [(
    "recs",
    &[
        "--keys",
        "--brief",
        "--recs-to",
        "--headerless-log",
        "--now",
    ],
)];

const US: char = '\x1f';
const RS: char = '\x1e';

/// One item file as read: its header keys kept, its task and comments, the first value of each key.
#[derive(Default)]
struct Item {
    task: String,
    comments: String,
    weight: String,
    kv: Vec<(String, String)>,
    first: HashMap<String, String>,
    slugged: bool,
}

/// HDR_AWK hdr: a `key: value` line, the key up to the first colon (never empty), the value with its
/// leading spaces dropped.
fn hdr(line: &str) -> Option<(&str, &str)> {
    let i = line.find(':').filter(|i| *i > 0)?;
    Some((&line[..i], line[i + 1..].trim_start_matches(' ')))
}

/// The item a file's text is. `keys` empty keeps every key and reads the body; else only those keys, and
/// the header alone.
fn read_item(text: &str, keys: &[&str]) -> Item {
    let mut it = Item::default();
    let (mut body, mut sw) = (String::new(), false);
    let mut in_body = false;
    for line in text.split_terminator('\n') {
        if in_body {
            body.push_str(line);
            body.push('\n');
        } else if line == "---" {
            if !keys.is_empty() {
                break;
            }
            in_body = true;
        } else if let Some((k, val)) = hdr(line) {
            if keys.is_empty() || keys.contains(&k) {
                it.kv.push((k.to_string(), val.to_string()));
            }
            if k == "weight" && !sw {
                sw = true;
                it.weight = val.to_string();
            }
            if k == "slug" && !val.is_empty() {
                it.slugged = true;
            }
            it.first
                .entry(k.to_string())
                .or_insert_with(|| val.to_string());
        }
    }
    let (task, comments) = hold::split_comments(body.trim_end_matches('\n'));
    it.task = task.to_string();
    it.comments = comments.join("\n");
    it
}

/// `^## ([Uu]n)?[Bb]locked($|[^A-Za-z0-9_])`.
fn blocked_heading(l: &str) -> bool {
    let Some(r) = l.strip_prefix("## ") else {
        return false;
    };
    let r = match r.strip_prefix(['U', 'u']) {
        Some(x) => match x.strip_prefix('n') {
            Some(y) => y,
            None => return false,
        },
        None => r,
    };
    let Some(r) = r
        .strip_prefix(['B', 'b'])
        .and_then(|x| x.strip_prefix("locked"))
    else {
        return false;
    };
    !r.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

/// item_recs' brief: the first line, each later line that names a plan phase, then the last Blocked heading.
fn brief(task: &str) -> String {
    let mut lines = task.split('\n');
    let mut out = lines.next().unwrap_or("").to_string();
    let mut last = "";
    for l in lines {
        if hold::phase_brief(l).is_some() {
            out.push('\n');
            out.push_str(l);
        }
        if blocked_heading(l) {
            last = l;
        }
    }
    if !last.is_empty() {
        out.push('\n');
        out.push_str(last);
    }
    out
}

/// A file's state: `done` under the done dir, else the name of the dir it sits in (the file's own text with
/// no slash).
fn state_of<'a>(f: &'a str, done: &str) -> &'a str {
    if f.starts_with(done) {
        return "done";
    }
    let dir = f.rfind('/').map_or(f, |i| &f[..i]);
    dir.rfind('/').map_or(dir, |i| &dir[i + 1..])
}

fn record(st: &str, f: &str, it: &Item, task: &str) -> String {
    let mut r = format!(
        "{st}{US}{f}{US}{task}{US}{}{US}{}{US}",
        it.weight, it.comments
    );
    for (k, val) in &it.kv {
        r.push_str(k);
        r.push(US);
        r.push_str(val);
        r.push(US);
    }
    r.push(RS);
    r
}

/// HDR_AWK hdr_row(f, 0): header_rows' line of the file, the first value of each key.
fn header_row(f: &str, it: &Item) -> String {
    let get = |k: &str| it.first.get(k).map_or("", String::as_str);
    let mut r = format!("{f}{US}0");
    for k in [
        "slug", "finished", "status", "after", "tags", "project", "mode", "phases", "weight",
        "priority",
    ] {
        r.push(US);
        r.push_str(get(k));
    }
    r.push('\n');
    r
}

/// SKIP_AWK skip_headerless: the file named on stderr, and in the log once. A log that cannot be read or
/// written is no error.
fn skip_headerless(f: &str, log: &str, now: &str) {
    eprintln!("agent-queue: skipping {f}: no slug header (not listed; see {log})");
    if log.is_empty() {
        return;
    }
    let seen = std::fs::read(log).is_ok_and(|b| {
        String::from_utf8_lossy(&b)
            .split('\n')
            .any(|l| l.split('\t').nth(1) == Some(f))
    });
    if seen {
        return;
    }
    if let Ok(mut o) = OpenOptions::new().append(true).create(true).open(log) {
        let _ = writeln!(o, "{now}\t{f}\tno slug header");
    }
}

/// The records and header lines of `files`, and the files left out for no slug.
fn read_all(
    files: &[&str],
    keys: &[&str],
    brief_on: bool,
    done: &str,
) -> (String, String, Vec<String>) {
    let (mut recs, mut rows, mut headerless) = (String::new(), String::new(), Vec::new());
    for f in files {
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        let it = read_item(&String::from_utf8_lossy(&bytes), keys);
        let st = state_of(f, done);
        if !it.slugged && st != "done" {
            headerless.push(f.to_string());
            continue;
        }
        let task = if brief_on {
            brief(&it.task)
        } else {
            it.task.clone()
        };
        recs.push_str(&record(st, f, &it, &task));
        rows.push_str(&header_row(f, &it));
    }
    (recs, rows, headerless)
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let input = stdin_text(&c.op)?;
    let files: Vec<&str> = input.split_terminator('\n').collect();
    let keys: Vec<&str> = v(c, "--keys").split_whitespace().collect();
    let done = format!("{}/done/", c.need("--dir")?);
    let (recs, rows, headerless) = read_all(&files, &keys, !v(c, "--brief").is_empty(), &done);
    let (log, now) = (v(c, "--headerless-log"), v(c, "--now"));
    for f in &headerless {
        skip_headerless(f, log, now);
    }
    let mut out = std::io::stdout().lock();
    match v(c, "--recs-to") {
        "" => {
            let _ = out.write_all(recs.as_bytes());
        }
        to => {
            OpenOptions::new()
                .append(true)
                .create(true)
                .open(to)
                .and_then(|mut o| o.write_all(recs.as_bytes()))
                .map_err(|e| format!("recs: {to}: {e}"))?;
            let _ = out.write_all(rows.as_bytes());
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    const DONE: &str = "/q/done/";

    fn item(text: &str, keys: &[&str]) -> Item {
        read_item(text, keys)
    }

    #[test]
    fn a_header_value_drops_its_leading_spaces_and_keeps_later_colons() {
        let it = item(
            "slug: a\ntags:   x: y\nweight: 3\nweight: 9\n---\nbody\n",
            &[],
        );
        assert_eq!(it.kv[1], ("tags".into(), "x: y".into()));
        assert_eq!(it.weight, "3");
        assert_eq!(it.first["weight"], "3");
        assert!(it.slugged);
        assert_eq!(it.task, "body");
    }

    #[test]
    fn a_line_with_a_leading_colon_or_none_is_no_header() {
        let it = item(": x\nnocolon\nslug:\n", &[]);
        assert!(it.kv.len() == 1 && !it.slugged);
        assert_eq!(it.kv[0], ("slug".into(), String::new()));
    }

    #[test]
    fn keys_keep_only_those_and_read_no_body() {
        let it = item("slug: a\nafter: b\n---\nbody\n", &["after"]);
        assert_eq!(it.kv, [("after".to_string(), "b".to_string())]);
        assert_eq!(it.task, "");
        assert!(it.slugged);
        assert_eq!(it.first["slug"], "a");
    }

    #[test]
    fn a_file_with_no_divider_is_all_header() {
        let it = item("slug: a\nnot a header\n", &[]);
        assert_eq!((it.task.as_str(), it.kv.len()), ("", 1));
    }

    #[test]
    fn the_comment_block_is_cut_from_the_task() {
        let t = "slug: a\n---\nDo it.\n\n## Comments\n2026-01-02T03:04:05Z me: hi\n\n";
        let it = item(t, &[]);
        assert_eq!(it.task, "Do it.");
        assert_eq!(it.comments, "2026-01-02T03:04:05Z me: hi");
    }

    #[test]
    fn brief_keeps_the_first_line_phase_lines_and_the_last_blocked_heading() {
        let t = "first\nx\nPhase 2 of the plan /p/a.md: go\n## Blocked on y\nz\n## Unblocked\nw";
        assert_eq!(
            brief(t),
            "first\nPhase 2 of the plan /p/a.md: go\n## Unblocked"
        );
        assert_eq!(brief("only"), "only");
        assert_eq!(brief(""), "");
        assert_eq!(brief("a\n## blockedness"), "a");
        assert_eq!(brief("a\n## Blocked"), "a\n## Blocked");
    }

    #[test]
    fn a_blocked_heading_is_the_awk_regex() {
        for (l, want) in [
            ("## Blocked", true),
            ("## Blocked: x", true),
            ("## unblocked -", true),
            ("## Unblocked", true),
            ("## Blockedx", false),
            ("## Blocked_", false),
            ("## nblocked", false),
            ("##Blocked", false),
            (" ## Blocked", false),
        ] {
            assert_eq!(blocked_heading(l), want, "{l}");
        }
    }

    #[test]
    fn a_state_is_done_or_the_dir_the_file_sits_in() {
        assert_eq!(state_of("/q/done/a.md", DONE), "done");
        assert_eq!(state_of("/q/queued/a.md", DONE), "queued");
        assert_eq!(state_of("queued/a.md", DONE), "queued");
        assert_eq!(state_of("a.md", DONE), "a.md");
    }

    #[test]
    fn a_record_and_its_header_row() {
        let it = item("slug: a\nafter: b\n---\nTask\n", &[]);
        assert_eq!(
            record("queued", "/q/queued/a.md", &it, "Task"),
            "queued\x1f/q/queued/a.md\x1fTask\x1f\x1f\x1fslug\x1fa\x1fafter\x1fb\x1f\x1e"
        );
        assert_eq!(
            header_row("/q/done/a.md", &it),
            "/q/done/a.md\x1f0\x1fa\x1f\x1f\x1fb\x1f\x1f\x1f\x1f\x1f\x1f\n"
        );
    }

    #[test]
    fn done_files_list_without_a_slug_and_active_ones_do_not() {
        let s = Scratch::new("recs");
        let (d, q) = (s.0.join("done/a.md"), s.0.join("queued/b.md"));
        let e = s.0.join("queued/gone.md");
        write(&d, "finished: t\n---\nx\n");
        write(&q, "slug:\n---\nx\n");
        let (a, b, e) = (
            d.to_str().unwrap(),
            q.to_str().unwrap(),
            e.to_str().unwrap(),
        );
        let done = format!("{}/done/", s.0.display());
        let (recs, rows, skipped) = read_all(&[a, b, e], &[], false, &done);
        assert_eq!(
            recs,
            format!("done\x1f{a}\x1fx\x1f\x1f\x1ffinished\x1ft\x1f\x1e")
        );
        assert_eq!(rows.lines().count(), 1);
        assert_eq!(skipped, [b]);
    }

    #[test]
    fn an_empty_file_is_an_item_and_a_missing_one_is_not() {
        let s = Scratch::new("recs-empty");
        let f = s.0.join("done/e.md");
        write(&f, "");
        let f = f.to_str().unwrap();
        let done = format!("{}/done/", s.0.display());
        let (recs, _, _) = read_all(&[f, "/no/such/file"], &[], false, &done);
        assert_eq!(recs, format!("done\x1f{f}\x1f\x1f\x1f\x1f\x1e"));
    }

    #[test]
    fn a_headerless_file_is_logged_once() {
        let s = Scratch::new("recs-log");
        let log = s.0.join("log.tsv");
        for _ in 0..2 {
            skip_headerless("/q/queued/x.md", log.to_str().unwrap(), "T");
        }
        skip_headerless("/q/queued/y.md", log.to_str().unwrap(), "T");
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "T\t/q/queued/x.md\tno slug header\nT\t/q/queued/y.md\tno slug header\n"
        );
    }
}
