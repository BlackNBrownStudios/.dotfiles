//! notes-version-summary: prepend a short, plain-ASCII "## Summary" block to a frozen project
//! version note (versions/ or changelog/ .md), drafted by the registered agent `version-summary`
//! (`agentctl-run --agent version-summary -p`; its conf picks the route, and its DATA_CLASS=personal
//! keeps the vault off any route not safe for it). The block lives between `<!-- summary:auto -->`
//! markers and is regenerable; the note's own body is never touched. Best-effort: on any model or
//! config failure it exits non-zero WITHOUT writing, so a roll still succeeds.

use super::{capture, projects, records};
use crate::release_state::{scope, tags};
use project_map::Registry;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const NOTES_VERSION_SUMMARY_HELP: &str = "\
notes-version-summary - prepend a short, plain-ASCII \"## Summary\" block to a frozen project
version note (versions/ or changelog/ .md), written by a local model.

Usage:
  notes-version-summary <profile> <project> <frozen-file.md>   # one version
  notes-version-summary --backfill <profile> <project>         # every version in a project
  notes-version-summary --backfill --all                       # every project, every profile
  flags: --dry-run (print, write nothing)  --force (regenerate an existing block)

Model calls: the registered agent `version-summary` (`agentctl-run --agent version-summary -p`,
NVS_RUN overrides the program). Its conf picks the route and model; its prompt is
~/.config/notes-cockpit/prompts/version-summary.md. Each call is a line in
~/.local/state/agentctl/calls.jsonl. The git-log source is the project's checkout and `path`
from the registry.
";

const OPEN: &str = "<!-- summary:auto -->";
const CLOSE: &str = "<!-- /summary:auto -->";

/// How many ticket IDs the block names before `(+N more)`, so the line stays scannable.
const TICKET_CAP: usize = 10; // mechanism: a display width

/// How many commit subjects of a version the model is handed.
const SUBJECT_CAP: &str = "60"; // mechanism: a prompt size bound, not an operator choice

struct Opts {
    dry_run: bool,
    force: bool,
    run: String,
}

fn die(msg: &str) -> i32 {
    eprintln!("notes-version-summary: {msg}");
    1
}

pub fn run(args: &[String]) -> i32 {
    let (mut dry_run, mut force, mut backfill, mut all) = (false, false, false, false);
    let mut pos = Vec::new();
    for a in args {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--force" => force = true,
            "--backfill" => backfill = true,
            "--all" => all = true,
            "-h" | "--help" => {
                print!("{NOTES_VERSION_SUMMARY_HELP}");
                return 0;
            }
            f if f.starts_with('-') => return die(&format!("unknown flag: {f}")),
            p => pos.push(p),
        }
    }
    let run = crate::var_or("NVS_RUN", "agentctl-run");
    let found = |p: &str| {
        if p.contains('/') {
            agent_core::paths::executable(Path::new(p))
        } else {
            crate::which(p).is_some()
        }
    };
    if !found(&run) {
        return die(&format!("{run} not found on PATH"));
    }
    if !found("notes") {
        return die("notes CLI not found");
    }
    let o = Opts {
        dry_run,
        force,
        run,
    };
    let reg = scope::registry();
    let ok = if backfill && all {
        backfill_all(&reg, &o)
    } else if backfill {
        let [profile, project, ..] = pos[..] else {
            return die("usage: --backfill <profile> <project>   (or --backfill --all)");
        };
        backfill_project(&reg, &o, profile, project)
    } else {
        let [profile, project, file, ..] = pos[..] else {
            return die("usage: notes-version-summary <profile> <project> <file.md>");
        };
        let up = format!("{}/..", dir_of(file));
        let mut list = all_versions(&root_of(profile, project).unwrap_or_else(|| up.clone()));
        if list.is_empty() {
            list = all_versions(&up);
        }
        process_file(&reg, &o, project, file, &list)
    };
    i32::from(!ok)
}

/// `dirname`: a path's folder, `.` for a bare name.
fn dir_of(path: &str) -> String {
    match Path::new(path).parent() {
        Some(d) if !d.as_os_str().is_empty() => d.display().to_string(),
        _ => ".".into(),
    }
}

/// The project's folder: the dirname of the summary `notes projects` lists for it (name matched
/// case-blind); None when it lists none.
fn root_of(profile: &str, project: &str) -> Option<String> {
    let want = project.to_lowercase();
    projects(profile)
        .lines()
        .find(|l| crate::field(l, 0).to_lowercase() == want)
        .map(|l| crate::field(l, 1))
        .filter(|s| !s.is_empty())
        .map(dir_of)
}

/// `(version, path)` of every note under `<root>/versions` and `<root>/changelog`, newest first by
/// `sort -V` of the `version<TAB>path` line.
fn all_versions(root: &str) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = ["versions", "changelog"]
        .iter()
        .filter_map(|d| {
            std::fs::read_dir(format!("{root}/{d}"))
                .ok()
                .map(|r| (d, r))
        })
        .flat_map(|(d, r)| {
            r.flatten().filter_map(move |e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let ver = name.strip_suffix(".md")?.to_string();
                (!name.starts_with('.')).then(|| (ver, format!("{root}/{d}/{name}")))
            })
        })
        .collect();
    rows.sort_by(|a, b| tags::sort_v(&format!("{}\t{}", b.0, b.1), &format!("{}\t{}", a.0, a.1)));
    rows
}

fn backfill_project(reg: &Registry, o: &Opts, profile: &str, project: &str) -> bool {
    let Some(root) = root_of(profile, project) else {
        eprintln!("no such project: {profile}/{project}");
        return false;
    };
    let list = all_versions(&root);
    if list.is_empty() {
        println!("no versions for {profile}/{project}");
        return true;
    }
    let mut ok = true;
    for (_, path) in &list {
        ok &= process_file(reg, o, project, path, &list);
    }
    ok
}

fn backfill_all(reg: &Registry, o: &Opts) -> bool {
    let mut ok = true;
    for profile in capture("notes", &["config", "--profiles"]).1.lines() {
        if profile.is_empty() {
            continue;
        }
        for row in projects(profile).lines() {
            let name = crate::field(row, 0);
            if !name.is_empty() {
                ok &= backfill_project(reg, o, profile, name);
            }
        }
    }
    ok
}

/// One note: skipped when it has a block (unless --force), else summarized and spliced.
fn process_file(
    reg: &Registry,
    o: &Opts,
    project: &str,
    file: &str,
    list: &[(String, String)],
) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else {
        eprintln!("no such file: {file}");
        return false;
    };
    let base = Path::new(file)
        .file_name()
        .map_or_else(|| file.to_string(), |n| n.to_string_lossy().into_owned());
    if !o.force && text.contains(OPEN) {
        println!("skip (has summary): {base}");
        return true;
    }
    let ver = base.strip_suffix(".md").unwrap_or(&base);
    let prev = list
        .iter()
        .skip_while(|(v, _)| v != ver)
        .nth(1)
        .map_or("", |(v, _)| v.as_str());
    let body = note_body(&text);
    let canon = reg.canonical(project);
    let repo = scope::repo_path(reg, &canon);
    let pf = scope::field(reg, &canon, "path");
    let subjects = git_subjects(reg, &repo, project, &pf, prev, ver);
    let tickets = extract_tickets(&format!("{body}\n{subjects}"));

    let usr = prompt(project, ver, &body, &subjects);
    let Some(sum) = call_agent(&o.run, "version-summary", &usr).and_then(|r| summary_of(&r)) else {
        return false;
    };
    let block = build_block(&sum, &tickets);
    if o.dry_run {
        println!("=== {project} {ver} ({file}) ===");
        println!("{block}");
        return true;
    }
    match std::fs::write(file, splice(&text, &block)) {
        Ok(()) => {
            println!("summarized: {project} {ver}");
            true
        }
        Err(e) => {
            eprintln!("notes-version-summary: cannot write {file}: {e}");
            false
        }
    }
}

/// The user message: the note's body (or "(none)") and the version's commit subjects.
fn prompt(project: &str, ver: &str, body: &str, subjects: &str) -> String {
    let body = if body.is_empty() { "(none)" } else { body };
    let mut usr =
        format!("Project: {project}   Version: {ver}\n\nVersion notes / tasks:\n{body}");
    if !subjects.is_empty() {
        usr.push_str(&format!("\n\nCommits in this version:\n{subjects}"));
    }
    usr
}

/// The reply cleaned, its `## Summary` header guaranteed even if the model dropped it; None (said
/// on stderr) when nothing is left.
fn summary_of(reply: &str) -> Option<String> {
    let sum = clean(reply);
    if sum.is_empty() {
        eprintln!("empty summary (the model may have truncated inside <think>)");
        return None;
    }
    if sum.lines().any(|l| l.starts_with("## Summary")) {
        Some(sum)
    } else {
        Some(format!("## Summary\n{sum}"))
    }
}

/// The reply of `<run> --agent <agent> -p` to `input` on stdin (past ARG_MAX, #264); None when it
/// fails. Its stderr is the caller's.
fn call_agent(run: &str, agent: &str, input: &str) -> Option<String> {
    let mut child = crate::spawn(
        Command::new(run)
            .args(["--agent", agent, "-p"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    )
    .ok()?;
    let mut w = child.stdin.take()?;
    let input = input.to_string();
    let feed = std::thread::spawn(move || {
        let _ = w.write_all(input.as_bytes());
    });
    let out = child.wait_with_output().ok()?;
    let _ = feed.join();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The note's own content: its frontmatter and any summary block dropped.
fn note_body(text: &str) -> String {
    let (mut in_block, mut in_fm) = (false, false);
    let mut out = Vec::new();
    for (i, l) in records(text).into_iter().enumerate() {
        if l.contains(OPEN) {
            in_block = true;
        } else if l.contains(CLOSE) {
            in_block = false;
        } else if in_block {
        } else if i == 0 && l == "---" {
            in_fm = true;
        } else if in_fm {
            in_fm = l != "---";
        } else {
            out.push(l);
        }
    }
    out.join("\n").trim_end_matches('\n').to_string()
}

/// The commit subjects of a version: `<prev tag>..<tag>` (just `<tag>` with no previous one, capped
/// at [`SUBJECT_CAP`]), merges left out, under `pf` when the project is part of a repo. Each version
/// resolves to its tag in the project's family (`portfolio-v1.6.4` answers v1.6.4); nothing when the
/// version has no tag or there is no checkout.
fn git_subjects(reg: &Registry, repo: &str, proj: &str, pf: &str, prev: &str, ver: &str) -> String {
    if !tags::has_git(repo) {
        return String::new();
    }
    let glob = scope::tag_scope(reg, proj)
        .map(|s| s.glob)
        .unwrap_or_default();
    let tag = tags::tag_for_version(repo, proj, ver, &glob);
    if tag.is_empty() {
        return String::new();
    }
    let prev = match prev {
        "" => String::new(),
        p => tags::tag_for_version(repo, proj, p, &glob),
    };
    let range = if prev.is_empty() {
        tag
    } else {
        format!("{prev}..{tag}")
    };
    let mut args = vec![
        "log",
        "--no-merges",
        "--pretty=%s",
        "-n",
        SUBJECT_CAP,
        range.as_str(),
    ];
    if !pf.is_empty() {
        args.extend(["--", pf]);
    }
    tags::git(repo, &args).1.trim_end_matches('\n').to_string()
}

fn word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// The longest ticket reference at the start of `s` (`prev` the char before it): a tracker ID
/// (`\b[A-Z]{2,}-[0-9]+\b`, `\bCU-[a-z0-9]+\b`) or a `#[0-9]+` ref, as `grep -oE` finds them.
fn ticket_at(prev: Option<char>, s: &str) -> Option<usize> {
    let run = |s: &str, f: fn(&char) -> bool| -> usize {
        s.chars().take_while(f).map(char::len_utf8).sum()
    };
    if let Some(rest) = s.strip_prefix('#') {
        let n: usize = run(rest, char::is_ascii_digit);
        return (n > 0).then_some(1 + n);
    }
    if word(prev) {
        return None;
    }
    let ends = |len: usize| (!word(s[len..].chars().next())).then_some(len);
    let upper: usize = run(s, char::is_ascii_uppercase);
    let tracker = (upper >= 2 && s[upper..].starts_with('-'))
        .then(|| run(&s[upper + 1..], char::is_ascii_digit))
        .filter(|&n: &usize| n > 0)
        .and_then(|n| ends(upper + 1 + n));
    let cu = s
        .strip_prefix("CU-")
        .map(|r| run(r, |c: &char| c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|&n: &usize| n > 0)
        .and_then(|n| ends(3 + n));
    tracker.max(cu)
}

/// `VK-1, #490, #492 (+58 more)`: every ticket reference once, tracker IDs first, then `#` refs,
/// capped at [`TICKET_CAP`]; empty when there are none.
fn extract_tickets(text: &str) -> String {
    let mut found: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let prev = text[..i].chars().next_back();
        match ticket_at(prev, &text[i..]) {
            Some(n) => {
                let t = &text[i..i + n];
                if !found.contains(&t) {
                    found.push(t);
                }
                i += n;
            }
            None => i += text[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    let (refs, ids): (Vec<&str>, Vec<&str>) = found.into_iter().partition(|t| t.starts_with('#'));
    let all: Vec<&str> = ids.into_iter().chain(refs).collect();
    let head = all
        .iter()
        .take(TICKET_CAP)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    match all.len().checked_sub(TICKET_CAP) {
        Some(more) if more > 0 => format!("{head} (+{more} more)"),
        _ => head,
    }
}

/// A model reply made fit for the note: `<think>` spans out, plain ASCII, trailing blanks off each
/// line, and no leading or trailing blank lines.
fn clean(reply: &str) -> String {
    let text = sanitize(&strip_think(reply));
    let lines: Vec<&str> = records(&text)
        .into_iter()
        .map(str::trim_end)
        .skip_while(|l| l.is_empty())
        .collect();
    lines.join("\n").trim_end_matches('\n').to_string()
}

/// `<think>...</think>` spans out: reasoning models (Qwen3 etc.) emit them. Handles same-line,
/// multi-line, and a trailing unclosed span (truncated thinking).
fn strip_think(text: &str) -> String {
    let mut thinking = false;
    let mut out = String::new();
    for l in records(text) {
        let mut line = l.to_string();
        if thinking {
            match line.rfind("</think>") {
                Some(at) => {
                    line = line[at + "</think>".len()..].to_string();
                    thinking = false;
                }
                None => continue,
            }
        }
        if line.contains("<think>") {
            if line.contains("</think>") {
                line = drop_closed_spans(&line);
            } else {
                line.truncate(line.find("<think>").unwrap_or(line.len()));
                thinking = true;
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// awk's `gsub(/<think>[^<]*<\/think>/, "")`: each span with no `<` inside it removed.
fn drop_closed_spans(line: &str) -> String {
    let (open, close) = ("<think>", "</think>");
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(open) {
        let inner = &rest[at + open.len()..];
        let lt = inner.find('<').unwrap_or(inner.len());
        if inner[lt..].starts_with(close) {
            out.push_str(&rest[..at]);
            rest = &inner[lt + close.len()..];
        } else {
            out.push_str(&rest[..at + 1]);
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// The plain-ASCII rule on model text: the typographic tells mapped to their ASCII spellings,
/// anything else outside ASCII dropped.
fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{2014}' => out.push_str(" - "),
            '\u{2013}' | '\u{2022}' => out.push('-'),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            '\u{2026}' => out.push_str("..."),
            '\u{2192}' => out.push_str("->"),
            '\u{2190}' => out.push_str("<-"),
            '\u{00A0}' => out.push(' '),
            c if c.is_ascii() => out.push(c),
            _ => {}
        }
    }
    out
}

/// The marker-wrapped block, no final newline.
fn build_block(sum: &str, tickets: &str) -> String {
    let tickets = match tickets {
        "" => String::new(),
        t => format!("Tickets: {t}\n"),
    };
    format!("{OPEN}\n{sum}\n{tickets}{CLOSE}")
}

/// The note with any old block replaced by `block`, right after its frontmatter, else at the top.
fn splice(text: &str, block: &str) -> String {
    let mut in_block = false;
    let kept: Vec<&str> = records(text)
        .into_iter()
        .filter(|l| {
            if l.contains(OPEN) {
                in_block = true;
                false
            } else if l.contains(CLOSE) {
                in_block = false;
                false
            } else {
                !in_block
            }
        })
        .collect();
    let fm_end = (kept.first() == Some(&"---"))
        .then(|| kept.iter().skip(1).position(|l| *l == "---").map(|i| i + 2))
        .flatten();
    let lines = |ls: &[&str]| -> String {
        ls.iter()
            .skip_while(|l| l.is_empty())
            .map(|l| format!("{l}\n"))
            .collect()
    };
    match fm_end {
        Some(end) => {
            let fm: String = kept[..end].iter().map(|l| format!("{l}\n")).collect();
            format!("{fm}\n{block}\n{}", lines(&kept[end..]))
        }
        None => format!("{block}\n\n{}", lines(&kept)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tickets_list_tracker_ids_first_then_refs_capped() {
        assert_eq!(
            extract_tickets("fix #12 for VK-1, CU-8xk2 and #12 again, AB-3x no, ab-4 no"),
            "VK-1, CU-8xk2, #12"
        );
        let many: String = (1..=13).map(|n| format!("#{n} ")).collect();
        assert_eq!(
            extract_tickets(&many),
            "#1, #2, #3, #4, #5, #6, #7, #8, #9, #10 (+3 more)"
        );
        assert_eq!(extract_tickets("no refs here"), "");
        // NEGATIVE CONTROL: an ID glued to a word is no ID
        assert_eq!(extract_tickets("xVK-1 VK-1_ VK-"), "");
    }

    #[test]
    fn think_spans_go_on_one_line_across_lines_and_unclosed() {
        assert_eq!(strip_think("a<think>x</think>b\n"), "ab\n");
        assert_eq!(strip_think("a<think>x\ny\nz</think>b\nc\n"), "a\nb\nc\n");
        assert_eq!(strip_think("keep\n<think>cut\nall of it\n"), "keep\n\n");
        // a span holding a `<` is not awk's [^<]* match, so it stays
        assert_eq!(
            strip_think("a<think>x<y</think>b\n"),
            "a<think>x<y</think>b\n"
        );
    }

    #[test]
    fn a_reply_comes_out_plain_ascii_with_no_outer_blank_lines() {
        let reply = "<think>hm</think>\n\n## Summary  \nA \u{2014} b \u{2192} c\u{2026} \u{201C}q\u{201D} \u{e9}\n\n";
        assert_eq!(clean(reply), "## Summary\nA  -  b -> c... \"q\"");
    }

    #[test]
    fn the_block_replaces_the_old_one_after_the_frontmatter() {
        let note =
            "---\nt: 1\n---\n\n<!-- summary:auto -->\nold\n<!-- /summary:auto -->\n\n# v1\nbody\n";
        let block = build_block("## Summary\nnew", "VK-1");
        assert_eq!(
            splice(note, &block),
            "---\nt: 1\n---\n\n<!-- summary:auto -->\n## Summary\nnew\nTickets: VK-1\n<!-- /summary:auto -->\n# v1\nbody\n"
        );
        assert_eq!(
            splice("\n# v1\n", &build_block("s", "")),
            "<!-- summary:auto -->\ns\n<!-- /summary:auto -->\n\n# v1\n"
        );
        assert_eq!(note_body(note), "\n\n# v1\nbody");
    }
}
