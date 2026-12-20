//! The PRs a Claude session opened or merged, read from its transcript and its subagents' (`agent-core
//! transcript prs`): the rule session-outcomes.sh's SO_PR_JQ holds for the other harnesses, hand-ported so a
//! claim reads the same from either.
//!
//! A PR counts when a PR call's own result printed it, so a PR merely viewed or pasted is not claimed, or
//! when Claude Code wrote a pr-link record for it: that record is how a PR made in a subagent, or whose
//! output was persisted to a file, reaches the transcript. Claude Code also rewrites the record every turn
//! after a `gh pr view` or `gh pr comment` of another session's PR (ar-2957 on #3239), so a pr-link for a
//! PR such a command named, as its first argument, is not claimed; the command must run (not sit in a
//! heredoc or quoted text). A coordinator's subagent opens and merges a PR the coordinator then views,
//! which drops the parent's pr-link (2c053b1c), so each subagent transcript under `<sid>/subagents/` is
//! read by the same rule, with its own looked-at set.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::read::{content_blocks, text_of};
use super::time_use::{past_wrapper, unquoted, COMMAND_STARTS};
use crate::paths::{self, JSONL};

/// One claimed PR. A GitHub repo is `owner/repo`; a Forgejo one is `host/owner/repo`, told by its URL
/// shape, `/pulls/N` on a host that is not github.com. Ordered by number, then repo, as jq's `unique`
/// sorts `{repo, number}`; serialized repo first, as the jq built it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
pub struct Claim {
    pub repo: String,
    pub number: u64,
}

impl Ord for Claim {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.number, &self.repo).cmp(&(o.number, &o.repo))
    }
}

impl PartialOrd for Claim {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// The session's claims: the transcript's, joined by every `*.jsonl` under `<transcript minus .jsonl>/subagents`
/// (symlinks skipped, as `grep -r` skips them), sorted and once each. Err names the file or directory that
/// could not be read: a session whose claims are unknown is never a session with none.
pub fn session_prs(transcript: &Path) -> Result<Vec<Claim>, String> {
    let mut all = file_claims(&read_lossy(transcript)?);
    let base = transcript.to_string_lossy();
    let dir = PathBuf::from(format!("{}/subagents", paths::stem(&base, JSONL)));
    if dir.is_dir() {
        subagent_claims(&dir, &mut all)?;
    }
    all.sort();
    all.dedup();
    Ok(all)
}

/// `{"prs":[...]}`, the object so_transcript_metrics' `prs` field and the fleet-sessions store op read.
pub fn prs_json(claims: &[Claim]) -> String {
    #[derive(serde::Serialize)]
    struct Prs<'a> {
        prs: &'a [Claim],
    }
    serde_json::to_string(&Prs { prs: claims }).expect("claims serialize")
}

fn read_lossy(path: &Path) -> Result<String, String> {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| format!("{}: unreadable ({e})", path.display()))
}

fn subagent_claims(dir: &Path, all: &mut Vec<Claim>) -> Result<(), String> {
    let unreadable = |e: std::io::Error| format!("{}: unreadable ({e})", dir.display());
    for entry in fs::read_dir(dir).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        let path = entry.path();
        let kind = entry.file_type().map_err(unreadable)?;
        if kind.is_dir() {
            subagent_claims(&path, all)?;
        } else if kind.is_file() && paths::has_suffix(&path, JSONL) {
            all.extend(file_claims(&read_lossy(&path)?));
        }
    }
    Ok(())
}

/// One transcript's claims, unsorted. A line that is not a JSON object is skipped: a transcript cut off by a
/// crash is the session this read most needs to see. Only lines `may_claim` keeps are parsed.
fn file_claims(text: &str) -> Vec<Claim> {
    let (mut pr_ids, mut looked) = (HashSet::new(), HashSet::new());
    let (mut prs, mut linked) = (Vec::new(), Vec::new());
    for line in text.split('\n').filter(|l| may_claim(l)) {
        let Ok(r) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !r.is_object() {
            continue;
        }
        let parts = || content_blocks(&r).iter();
        match r.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                for u in parts().filter(|u| {
                    kind(u) == Some("tool_use")
                        && u.get("name").and_then(Value::as_str) == Some("Bash")
                }) {
                    let c = u
                        .get("input")
                        .and_then(|i| i.get("command"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let (true, Some(id)) = (pr_cmd(c), u.get("id").and_then(Value::as_str)) {
                        pr_ids.insert(id.to_string());
                    }
                    for (repo, n) in looked_at(c) {
                        looked.insert((repo, n));
                    }
                }
            }
            Some("user") => {
                for t in parts().filter(|t| kind(t) == Some("tool_result")) {
                    let ok = t.get("is_error") != Some(&Value::Bool(true));
                    let id = t.get("tool_use_id").and_then(Value::as_str);
                    if ok && id.is_some_and(|id| pr_ids.contains(id)) {
                        prs.extend(pr_refs(&text_of(t.get("content"))));
                    }
                }
            }
            Some("pr-link") => {
                let n = r.get("prNumber").and_then(Value::as_u64);
                let repo = r
                    .get("prRepository")
                    .and_then(Value::as_str)
                    .filter(|s| is_slug(s));
                if let (Some(number), Some(repo)) = (n, repo) {
                    linked.push(Claim {
                        repo: repo.to_string(),
                        number,
                    });
                }
            }
            _ => {}
        }
    }
    prs.extend(linked.into_iter().filter(|c| {
        !looked.contains(&(c.repo.to_ascii_lowercase(), c.number))
            && !looked.contains(&(String::new(), c.number))
    }));
    prs
}

fn kind(v: &Value) -> Option<&str> {
    v.get("type").and_then(Value::as_str)
}

/// `owner/repo`, the shape a pr-link record's repository must have.
fn is_slug(s: &str) -> bool {
    let mut it = s.split('/');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && !p.contains(char::is_whitespace));
    ok(it.next()) && ok(it.next()) && it.next().is_none()
}

/// A raw line a claim can come from, a superset of what `file_claims` reads: a `gh ... pr` call (the space
/// between may be JSON-escaped or non-ASCII), `/pull` (the URLs `pr_refs` reads, the curl form of `pr_cmd`),
/// "merged pull request", or a pr-link record. A claim read from other text must widen it. Every live row
/// is read on every fleet-sessions tick, so the rest of a transcript is never parsed (ar-8333).
fn may_claim(line: &str) -> bool {
    line.contains("/pull")
        || line.contains("erged pull request")
        || line.contains("pr-link")
        || gh_then_pr(line.as_bytes())
}

fn gh_then_pr(b: &[u8]) -> bool {
    (0..b.len()).any(|i| {
        if !b[i..].starts_with(b"gh") {
            return false;
        }
        let (mut j, mut gap) = (i + 2, false);
        while j < b.len() {
            if b[j] <= 0x20 || b[j] >= 0x7f {
                j += 1;
            } else if b[j] == b'\\' && b.get(j + 1).is_some_and(u8::is_ascii_lowercase) {
                let hex = b[j + 1] == b'u'
                    && b.len() >= j + 6
                    && b[j + 2..j + 6].iter().all(u8::is_ascii_hexdigit);
                j += if hex { 6 } else { 2 };
            } else {
                break;
            }
            gap = true;
        }
        gap && b[j..].starts_with(b"pr")
    })
}

// --- the scan, hand-ported from SO_PR_JQ's regexes: `\s` is char::is_whitespace, `\w` alphanumeric or `_` ---

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn at(s: &str, i: usize) -> Option<char> {
    s.get(i..).and_then(|t| t.chars().next())
}

/// The end of the run of chars `ok` accepts from `i`.
fn run(s: &str, i: usize, ok: impl Fn(char) -> bool) -> usize {
    s[i..].find(|c| !ok(c)).map_or(s.len(), |k| i + k)
}

fn skip_ws(s: &str, i: usize) -> usize {
    run(s, i, char::is_whitespace)
}

/// `\b` after `i`: the end, or a char that is no word char.
fn word_ends(s: &str, i: usize) -> bool {
    at(s, i).is_none_or(|c| !is_word(c))
}

/// `\b` before a word starting at `i`.
fn word_starts(s: &str, i: usize) -> bool {
    s[..i].chars().next_back().is_none_or(|c| !is_word(c))
}

/// Whether command `c` opens or merges a PR: `gh pr create|merge` in command position (at a line start,
/// after a shell separator, `sh -c` or `ssh host`, past assignments and wrappers like env, sudo, timeout,
/// xargs), so a search or quoted pattern naming it is not one; or a curl POST to a Forgejo `.../pulls` or
/// `.../pulls/N/merge` URL (a POST to a PR's comments or reviews is not one).
fn pr_cmd(c: &str) -> bool {
    starts(c)
        .into_iter()
        .any(|e| past_wrappers_gh(c, skip_ws(c, e)))
        || curl_pr_write(c)
}

/// Where a command can start: the string's start, after one of `\n;&|({`!`, past `(ba|z)?sh -[a-z]*c` and
/// `ssh [-opts] HOST`, each with an optional opening quote.
fn starts(c: &str) -> Vec<usize> {
    let mut out = vec![0];
    for (i, ch) in c.char_indices() {
        if "\n;&|({`!".contains(ch) {
            out.push(i + ch.len_utf8());
        }
        if !is_word(ch) || !word_starts(c, i) {
            continue;
        }
        let t = &c[i..];
        if let Some(sh) = ["bash", "zsh", "sh"].iter().find(|w| t.starts_with(**w)) {
            shell_c_ends(c, i + sh.len(), &mut out);
        }
        if t.starts_with("ssh") {
            ssh_ends(c, i + 3, &mut out);
        }
    }
    out
}

/// The ends of `\s+["']?` at `q`, pushed when there is whitespace.
fn after_gap(c: &str, q: usize, out: &mut Vec<usize>) -> bool {
    let e = skip_ws(c, q);
    if e == q {
        return false;
    }
    out.push(e);
    if matches!(at(c, e), Some('"' | '\'')) {
        out.push(e + 1);
    }
    true
}

/// `\s+-[a-z]*c\s+["']?` from `q`.
fn shell_c_ends(c: &str, q: usize, out: &mut Vec<usize>) {
    let w = skip_ws(c, q);
    if w == q || at(c, w) != Some('-') {
        return;
    }
    let l = run(c, w + 1, |ch| ch.is_ascii_lowercase());
    if l > w + 1 && c.as_bytes()[l - 1] == b'c' {
        after_gap(c, l, out);
    }
}

/// `\s+(-\S+\s+)*\S+\s+["']?` from `q`: every count of options, the next word as the host.
fn ssh_ends(c: &str, q: usize, out: &mut Vec<usize>) {
    let mut w = skip_ws(c, q);
    if w == q {
        return;
    }
    loop {
        let word_end = run(c, w, |ch| !ch.is_whitespace());
        if word_end == w {
            return;
        }
        let gap = after_gap(c, word_end, out);
        if !(gap && at(c, w) == Some('-') && word_end > w + 1) {
            return;
        }
        w = skip_ws(c, word_end);
    }
}

/// `((WRAPPER)\s+)*gh\s+pr\s+(create|merge)\b` at `pos`.
fn past_wrappers_gh(c: &str, pos: usize) -> bool {
    gh_pr(c, pos, &["create", "merge"]).is_some()
        || wrapper_ends(c, pos).into_iter().any(|q| {
            let n = skip_ws(c, q);
            n > q && past_wrappers_gh(c, n)
        })
}

/// `gh\s+pr\s+(VERB)\b` at `pos`: where it ends.
fn gh_pr(c: &str, pos: usize, verbs: &[&str]) -> Option<usize> {
    let word = |i: usize, w: &str| c[i..].starts_with(w).then_some(i + w.len());
    let gap = |i: usize| Some(skip_ws(c, i)).filter(|&n| n > i);
    let v = gap(word(pos, "gh")?)
        .and_then(|i| word(i, "pr"))
        .and_then(gap)?;
    verbs
        .iter()
        .filter_map(|w| word(v, w))
        .find(|&e| word_ends(c, e))
}

/// Words that run the command after them, in pr_cmd's list.
const PR_WRAPPERS: [&str; 9] = [
    "env", "command", "exec", "time", "then", "do", "else", "sudo", "nohup",
];

/// The ends a wrapper at `pos` can have: an assignment, whose value is an atomic run of `$(...)`, quoted
/// strings and other non-space characters (a stray quote included), so it matches one way and is never
/// re-split (ar-920); a PR_WRAPPERS word; `timeout ARG`; `xargs` past each count of its options.
fn wrapper_ends(c: &str, pos: usize) -> Vec<usize> {
    let t = &c[pos..];
    let mut out = Vec::new();
    let name = run(c, pos, is_word);
    if name > pos && at(c, name) == Some('=') {
        let mut i = name + 1;
        loop {
            let s = &c[i..];
            let closed = |open: &str, close: char| {
                s.strip_prefix(open)
                    .and_then(|r| r.find(close))
                    .map(|k| i + open.len() + k + 1)
            };
            if let Some(e) = closed("$(", ')')
                .or_else(|| closed("\"", '"'))
                .or_else(|| closed("'", '\''))
            {
                i = e;
            } else if let Some(ch) = at(c, i).filter(|&ch| !ch.is_whitespace()) {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        out.push(i);
    }
    out.extend(
        PR_WRAPPERS
            .iter()
            .filter(|w| t.starts_with(**w))
            .map(|w| pos + w.len()),
    );
    if t.starts_with("timeout") {
        let n = skip_ws(c, pos + 7);
        let e = run(c, n, |ch| !ch.is_whitespace());
        if n > pos + 7 && e > n {
            out.push(e);
        }
    }
    if t.starts_with("xargs") {
        let mut q = pos + 5;
        out.push(q);
        loop {
            let n = skip_ws(c, q);
            let e = run(c, n, |ch| !ch.is_whitespace());
            if n == q || at(c, n) != Some('-') || e <= n + 1 {
                break;
            }
            q = e;
            out.push(q);
        }
    }
    out
}

/// A curl that POSTs to `.../pulls` or `.../pulls/N/merge`.
fn curl_pr_write(c: &str) -> bool {
    let curl = c
        .match_indices("curl")
        .any(|(i, _)| word_starts(c, i) && word_ends(c, i + 4));
    let url_end = |q: usize| at(c, q).is_none_or(|ch| ch.is_whitespace() || "\"'?".contains(ch));
    let pulls = c.match_indices("/pulls").any(|(i, _)| {
        let q = i + 6;
        url_end(q) || {
            let d = run(c, q + 1, |ch| ch.is_ascii_digit());
            at(c, q) == Some('/') && d > q + 1 && c[d..].starts_with("/merge") && url_end(d + 6)
        }
    });
    curl && pulls && post(c)
}

/// `(-X\s*|--request[=\s]+)POST\b`, or `\s(-d|--data[a-z-]*)([=\s@'"]|$)`.
fn post(c: &str) -> bool {
    let post_at = |q: usize| c[q..].starts_with("POST") && word_ends(c, q + 4);
    let data_end = |q: usize| at(c, q).is_none_or(|ch| ch.is_whitespace() || "=@'\"".contains(ch));
    c.match_indices("-X")
        .any(|(i, _)| post_at(skip_ws(c, i + 2)))
        || c.match_indices("--request").any(|(i, _)| {
            let n = run(c, i + 9, |ch| ch == '=' || ch.is_whitespace());
            n > i + 9 && post_at(n)
        })
        || c.char_indices()
            .filter(|&(_, ch)| ch.is_whitespace())
            .any(|(i, ch)| {
                let d = i + ch.len_utf8();
                (c[d..].starts_with("-d") && data_end(d + 2))
                    || (c[d..].starts_with("--data")
                        && data_end(run(c, d + 6, |ch| ch.is_ascii_lowercase() || ch == '-')))
            })
}

/// The PRs a call's output names: `github.com/O/R/pull/N`, "[Mm]erged pull request O/R#N", and
/// `http[s]://HOST/O/R/pulls/N` on a host that is not github.com, each scanned left to right.
fn pr_refs(t: &str) -> Vec<Claim> {
    let mut out = Vec::new();
    scan(
        t,
        "https://github.com/",
        |i| {
            let (o, r, n, e) = owner_repo_number(t, i, '/', "/pull/")?;
            Some((
                Claim {
                    repo: format!("{o}/{r}"),
                    number: n?,
                },
                e,
            ))
        },
        &mut out,
    );
    scan(
        t,
        "erged pull request ",
        |i| {
            let (o, r, n, e) = owner_repo_number(t, i, '#', "#")?;
            Some((
                Claim {
                    repo: format!("{o}/{r}"),
                    number: n?,
                },
                e,
            ))
        },
        &mut out,
    );
    let mut forgejo = Vec::new();
    scan(
        t,
        "http",
        |i| {
            let p = if t[i..].starts_with("s://") {
                i + 4
            } else {
                i + t[i..].starts_with("://").then_some(3)?
            };
            let host_end = run(t, p, |ch| ch != '/' && ch != '"' && !ch.is_whitespace());
            if host_end == p || at(t, host_end) != Some('/') {
                return None;
            }
            let part = |s: usize| {
                Some(run(t, s, |ch| {
                    ch != '/' && ch != '"' && !ch.is_whitespace()
                }))
                .filter(|&e| e > s)
            };
            let o = part(host_end + 1)?;
            let r = part(o + 1).filter(|_| at(t, o) == Some('/'))?;
            let d0 = t[r..].starts_with("/pulls/").then_some(r + 7)?;
            let d = run(t, d0, |ch| ch.is_ascii_digit());
            (d > d0).then_some(())?;
            Some((
                Claim {
                    repo: t[p..r].to_string(),
                    number: t[d0..d].parse().ok()?,
                },
                d,
            ))
        },
        &mut forgejo,
    );
    // github.com's /pulls/ is its API, read by R1's /pull/ form; the match still consumes its text
    out.extend(
        forgejo
            .into_iter()
            .filter(|c| !c.repo.starts_with("github.com/")),
    );
    out.sort();
    out.dedup();
    out
}

/// Every non-overlapping match of `lit` plus what `rest` reads after it, left to right; `rest` takes the
/// index past `lit` and gives the claim and where its match ends. "erged" is preceded by `[Mm]`.
fn scan(t: &str, lit: &str, rest: impl Fn(usize) -> Option<(Claim, usize)>, out: &mut Vec<Claim>) {
    let mut from = 0;
    while let Some(k) = t[from..].find(lit) {
        let i = from + k;
        let lead =
            lit != "erged pull request " || matches!(t[..i].chars().next_back(), Some('M' | 'm'));
        match lead.then(|| rest(i + lit.len())).flatten() {
            Some((c, e)) => {
                out.push(c);
                from = e;
            }
            None => from = i + 1,
        }
    }
}

/// `([^/\s]+)/([^SEP\s]+)MID([0-9]+)` at `i`: owner, repo, the number (None past u64), where it ends.
fn owner_repo_number<'a>(
    t: &'a str,
    i: usize,
    sep: char,
    mid: &str,
) -> Option<(&'a str, &'a str, Option<u64>, usize)> {
    let o = run(t, i, |ch| ch != '/' && !ch.is_whitespace());
    if o == i || at(t, o) != Some('/') {
        return None;
    }
    let r = run(t, o + 1, |ch| ch != sep && !ch.is_whitespace());
    if r == o + 1 || !t[r..].starts_with(mid) {
        return None;
    }
    let d0 = r + mid.len();
    let d = run(t, d0, |ch| ch.is_ascii_digit());
    (d > d0).then(|| (&t[i..o], &t[o + 1..r], t[d0..d].parse().ok(), d))
}

/// The PRs a `gh pr view|comment` in command `c` names, as (repo, number): its first argument after the
/// flags, a number or a /pull/N URL, the repo from -R or the URL, lower-cased ("" when neither names one).
/// A command starts where time_use.rs `runs` says one does, past the same wrappers.
fn looked_at(c: &str) -> Vec<(String, u64)> {
    let u = unquoted(c);
    let s = u.as_str();
    let mut out = Vec::new();
    let mut from = 0;
    let firsts = std::iter::once((None, 0));
    let after_sep = s
        .char_indices()
        .filter(|(_, ch)| COMMAND_STARTS.contains(ch))
        .map(|(i, ch)| (Some(i), i + ch.len_utf8()));
    for (sep, start) in firsts.chain(after_sep) {
        if sep.is_some_and(|i| i < from) {
            continue;
        }
        let mut rest = s[start..].trim_start();
        loop {
            if let Some(end) = gh_pr(rest, 0, &["view", "comment"]) {
                let args = &rest[end..];
                let args = &args[..args.find(['\n', ';', '&', '|']).unwrap_or(args.len())];
                out.extend(named_pr(args));
                from = args.as_ptr() as usize - s.as_ptr() as usize + args.len();
                break;
            }
            match past_wrapper(rest) {
                Some(next) => rest = next,
                None => break,
            }
        }
    }
    out
}

/// A `gh pr view|comment`'s arguments -> the PR they name first.
fn named_pr(args: &str) -> Option<(String, u64)> {
    let repo = (0..args.len())
        .filter(|&i| args.is_char_boundary(i))
        .find_map(|i| repo_flag(args, i))
        .map(|(v, _)| args[v.0..v.1].to_string())
        .unwrap_or_default();
    let no_repo = replace_each(args, |i| repo_flag(args, i).map(|(_, e)| e));
    let bare = replace_each(&no_repo, |i| {
        let d = i + at(&no_repo, i).filter(|&ch| ch.is_whitespace())?.len_utf8();
        (at(&no_repo, d) == Some('-')).then_some(())?;
        Some(run(&no_repo, d + 1, |ch| !ch.is_whitespace())).filter(|&e| e > d + 1)
    });
    let t = &bare[skip_ws(&bare, 0)..];
    let (ur, digits) =
        match pull_url(t).and_then(|(ur, rest)| number_arg(rest).map(|n| (Some(ur), n))) {
            Some(found) => found,
            None => (None, number_arg(t)?),
        };
    Some((ur.unwrap_or(repo).to_ascii_lowercase(), digits))
}

/// `(-R|--repo)[=\s]+(\S+)` at `i`: the value's span and the match's end.
fn repo_flag(s: &str, i: usize) -> Option<((usize, usize), usize)> {
    let q = ["-R", "--repo"]
        .iter()
        .find(|f| s[i..].starts_with(**f))
        .map(|f| i + f.len())?;
    let k = run(s, q, |ch| ch == '=' || ch.is_whitespace());
    let v = if k == q {
        return None;
    } else if k < s.len() {
        k
    } else {
        // At the end the value can only be a trailing `=` the gap gave back.
        s[q + 1..k].rfind('=').map(|j| q + 1 + j)?
    };
    let e = run(s, v, |ch| !ch.is_whitespace());
    Some(((v, e), e))
}

/// `s` with each match `at` finds (the match's end from its start) replaced by one space, left to right.
fn replace_each(s: &str, end_at: impl Fn(usize) -> Option<usize>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(ch) = at(s, i) {
        match end_at(i) {
            Some(e) => {
                out.push(' ');
                i = e;
            }
            None => {
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// `https?://HOST/(O/R)/pull/` at the start: `O/R` and what follows.
fn pull_url(t: &str) -> Option<(String, &str)> {
    let r = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))?;
    let part = |s: &str| Some(run(s, 0, |ch| ch != '/' && !ch.is_whitespace())).filter(|&e| e > 0);
    let h = part(r)?;
    let r = r[h..].strip_prefix('/')?;
    let o = part(r)?;
    let rr = r[o..].strip_prefix('/')?;
    let n = part(rr)?;
    let rest = rr[n..].strip_prefix("/pull/")?;
    Some((format!("{}/{}", &r[..o], &rr[..n]), rest))
}

/// `([0-9]+)(?![\w-])` at the start.
fn number_arg(t: &str) -> Option<u64> {
    let d = run(t, 0, |ch| ch.is_ascii_digit());
    (d > 0 && at(t, d).is_none_or(|ch| !is_word(ch) && ch != '-')).then(|| t[..d].parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::super::test_util::tmpfile;
    use super::*;

    fn assignments(tail: &str) -> String {
        (0..20)
            .map(|i| format!("A{i}=\"x\" B{i}=$(y) C{i}='z' "))
            .collect::<String>()
            + tail
    }

    // The SO_PR_JQ cases of session_outcomes_prs.bats, so both readers hold the same rule.
    #[test]
    fn pr_cmd_matches_the_jq_cases() {
        let yes = [
            "gh pr create --fill",
            "gh pr merge 3 --squash",
            "curl -X POST https://h/api/v1/repos/o/r/pulls",
            "curl --data @b.json \"$API/pulls\" # API=...",
            "curl -s -X POST -H \"Authorization: token $TOKEN\" -d @/tmp/pr.json \"$API/pulls\" | jq -r .html_url",
            "curl -s -d'{\"Do\":\"squash\"}' \"$API/pulls/12/merge\"",
            "cd w && GH_TOKEN=$(t) gh pr create --title \"a b\"",
            "bash -lc \"gh pr merge 3\"",
            "ssh mini 'gh pr create --fill'",
            "ssh -t mini gh pr merge 4",
            "if x; then timeout 30 gh pr merge 3; fi",
            "GH_TOKEN=$(rbw get x) sudo gh pr create",
            "git push\ngh pr create --fill",
            "git commit -m \"$(cat <<'E'\nsay \"hi\nE\n)\" && gh pr create",
            "X=\"a\"b Y=a\"b c\" Z= gh pr merge 3",
            "MSG=don't gh pr create",
            "X=$(a P=$HOME gh pr merge 3",
            "ls | xargs -0 -n1 gh pr merge",
        ];
        for c in yes
            .iter()
            .map(|s| s.to_string())
            .chain([assignments("gh pr create")])
        {
            assert!(pr_cmd(&c), "should open or merge: {c}");
        }
        let no = [
            "curl -s https://h/api/v1/repos/o/r/pulls/7",
            "curl -X POST https://h/api/v1/repos/o/r/issues",
            "curl -X POST -d @r.json \"$API/pulls/12/reviews\"",
            "curl -X POST -d @c.json \"$API/issues/12/comments\"",
            "gh pr view 9",
            "rg -n 'gh pr create|pull/' tests/unit/session_outcomes.bats",
            "grep -c \"gh pr merge\" x",
            "echo gh pr create",
            "gh pr created",
        ];
        for c in no
            .iter()
            .map(|s| s.to_string())
            .chain([assignments("gh pr view 9")])
        {
            assert!(!pr_cmd(&c), "should not open or merge: {c}");
        }
    }

    fn claims(v: &[(&str, u64)]) -> Vec<Claim> {
        v.iter()
            .map(|(r, n)| Claim {
                repo: r.to_string(),
                number: *n,
            })
            .collect()
    }

    #[test]
    fn pr_refs_matches_the_jq_cases() {
        assert_eq!(
            pr_refs("https://github.com/o/r/pull/10"),
            claims(&[("o/r", 10)])
        );
        assert_eq!(
            pr_refs("Squashed and merged pull request o/r#11 (x)"),
            claims(&[("o/r", 11)])
        );
        assert_eq!(
            pr_refs(
                r#"{"html_url":"https://git.example.test/o/audio/pulls/12","diff_url":"https://git.example.test/o/audio/pulls/12.diff"}"#
            ),
            claims(&[("git.example.test/o/audio", 12)])
        );
        assert_eq!(
            pr_refs("https://github.com/o/r/pulls/3 https://h/api/v1/repos/o/r/pulls/4"),
            vec![]
        );
        // jq's unique: by number, then repo
        assert_eq!(
            pr_refs("https://github.com/z/r/pull/2 https://github.com/a/r/pull/2 https://github.com/o/r/pull/1"),
            claims(&[("o/r", 1), ("a/r", 2), ("z/r", 2)])
        );
    }

    #[test]
    fn looked_at_reads_the_first_argument_of_a_view_or_comment() {
        let l = |c: &str| looked_at(c);
        assert_eq!(l("gh pr view 33 -R o/r"), vec![("o/r".into(), 33)]);
        assert_eq!(
            l("gh pr view --repo=O/R 7 --json state"),
            vec![("o/r".into(), 7)]
        );
        assert_eq!(
            l("cd x && gh pr comment https://github.com/A/B/pull/9 -b hi"),
            vec![("a/b".into(), 9)]
        );
        assert_eq!(l("gh pr view 12abc"), vec![]);
        // as the jq: a flag's value is the first argument
        assert_eq!(l("gh pr view --json state 7"), vec![]);
        assert_eq!(l("echo 'gh pr view 5'"), vec![]);
        assert_eq!(
            l("gh pr view 1; gh pr view 2 -R o/r"),
            vec![("".into(), 1), ("o/r".into(), 2)]
        );
    }

    #[test]
    fn may_claim_keeps_escaped_and_non_ascii_gaps() {
        assert!(may_claim(r#""command":"cd /x &&\tgh\tpr create""#));
        assert!(may_claim(r#""command":"gh\u00a0pr merge 3""#));
        assert!(may_claim("gh\u{a0}pr merge 3"));
        assert!(!may_claim(r#""command":"ghpr""#));
    }

    const T1: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cd /x &&\tgh\tpr create --fill"}}]}}"#;
    const R1: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"https://github.com/o/r/pull/31\n"}]}}"#;

    #[test]
    fn a_pr_call_result_and_an_unviewed_pr_link_are_claimed() {
        let f = tmpfile(
            "prs",
            &[
                T1,
                R1,
                r#"{"type":"pr-link","prNumber":32,"prRepository":"o/r"}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"gh pr view 33 -R o/r"}}]}}"#,
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"url: https://github.com/o/r/pull/33"}]}}"#,
                r#"{"type":"pr-link","prNumber":33,"prRepository":"O/R"}"#,
                "not json /pull",
            ],
        );
        assert_eq!(
            prs_json(&session_prs(&f).unwrap()),
            r#"{"prs":[{"repo":"o/r","number":31},{"repo":"o/r","number":32}]}"#
        );
        let _ = fs::remove_file(f);
    }

    #[test]
    fn an_errored_result_claims_nothing() {
        let err = R1.replace(
            r#""tool_use_id":"t1","#,
            r#""tool_use_id":"t1","is_error":true,"#,
        );
        let f = tmpfile("prs-err", &[T1, &err]);
        assert_eq!(session_prs(&f).unwrap(), vec![]);
        let _ = fs::remove_file(f);
    }

    #[test]
    fn subagents_join_and_an_unreadable_file_or_missing_transcript_fails() {
        let f = tmpfile(
            "prs-sub",
            &[r#"{"type":"pr-link","prNumber":41,"prRepository":"o/r"}"#],
        );
        let dir = PathBuf::from(format!(
            "{}/subagents/nested",
            f.to_string_lossy().strip_suffix(".jsonl").unwrap()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("agent-1.jsonl"), format!("{T1}\n{R1}\n")).unwrap();
        fs::write(
            dir.join("notes.txt"),
            format!("{T1}\n{R1}\n").replace("31", "77"),
        )
        .unwrap();
        assert_eq!(
            session_prs(&f).unwrap(),
            claims(&[("o/r", 31), ("o/r", 41)])
        );
        assert!(session_prs(Path::new("/nonexistent/x.jsonl"))
            .unwrap_err()
            .contains("/nonexistent/x.jsonl: unreadable"));
        let _ = fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
        let _ = fs::remove_file(f);
    }

    #[test]
    fn a_nul_or_invalid_utf8_line_is_skipped() {
        let f = tmpfile(
            "prs-nul",
            &[
                "{\"type\":\"user\",\"message\":{\"content\":\"x\0y\"}}",
                r#"{"type":"pr-link","prNumber":51,"prRepository":"o/r"}"#,
            ],
        );
        let mut bytes = fs::read(&f).unwrap();
        bytes.extend_from_slice(b"\xff\xfe /pull\n");
        fs::write(&f, bytes).unwrap();
        assert_eq!(session_prs(&f).unwrap(), claims(&[("o/r", 51)]));
        let _ = fs::remove_file(f);
    }
}
