//! What a landing reads from the PR body: the checks its gates call (`gate`), each Ok or the line the gate
//! fails on, and the reads and writes of the steps after the merge (`run`).
//!
//! - `review`: the body has a `Review: /code-review <level>, <what it found and what you did>`
//!   line (the review gate, a tier-3 item: fix-red step 5). The first `Review: ` line is the one read, and
//!   a what that says n/a, none, -, tbd or todo is no review.
//! - `removed`: the body has one `Removed:` line naming what the change deleted, and each
//!   name it gives in backticks is gone in the diff from the merge base with REF to HEAD (the subtract gate,
//!   Subtract First in the global CLAUDE.md). `Removed: none, <why>` (or `nothing`) names why nothing
//!   could go instead; a bare `none` or `n/a` is no why. When that change adds a code file (new_code), it
//!   needs a `Cleanup:` line too: `Cleanup: <row id> <old use>...`, an open row at #high or above that
//!   names each old use left behind and is none of the rows this landing closes, or `Cleanup: none, <why no old path exists>` (cleanup).
//! - `escapes`: each `Dup:` or `Bash:` line names an open row that names what it lists, and a
//!   `Bash:` line names no tool whose `.local/bin` entry at the merge base with REF is a Rust front
//!   (the shape gate; shape-grow refuses the same line).
//! - `steps`: the `After deploy:` steps deploy_steps files, each as `<at: hold>\x1f<slug key>\x1f<step>`.
//! - `stamp`: the body with its one `Item: ` line.
//! - `drop_scratch`: deletes each ~/.cache copy of the merged body, saying what went.
//! - `is_cmd`: whether a step is one shell command line, not prose (deploy_steps).
//! - `deploy_cmds`: every `After deploy:` step is one command line (the deploy-cmd gate), so each runs as a job.
//!
//! Why each piece is here:
//! - Only the review gate enforced a body line before; Subtract First ("the PR body names what went, or
//!   why nothing could") had only review behind it and fell under its own floor (25 of 40 public PR
//!   bodies, rules.jsonl), while ports landed the new code and kept the old (fleet-dispatch's four
//!   dispatch PRs added 3,329 lines of Rust for 349 of bash, 2026-12-20).
//! - A name counts as gone when it is on a line the diff deletes or names a file it deletes. Requiring
//!   it on no added line as well fails 9 of the 14 recent bodies that name things (a comment, a
//!   doc or the new home names the old name), so that is not asked. Replayed on the last 40 merged
//!   dotfiles PRs, this check failed one body that named on its Removed: line what it moved.
//! - Backticked words that are no code name are not checked: anything with a space, a row id
//!   (`ar-10469`) and a PR ref (`#6100`).
//! - `Removed: none, the old path stays for now` passed on a new file beside the old one, with no row
//!   owing the deletion (ar-11172). 3 of 32 `none` bodies in dotfiles added a code file, and two of
//!   those replaced nothing, so the second form of the line states that.
//! - A git that cannot answer refuses (exit 1 naming it), so a broken read never passes a claim.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use agent_core::{priority, sheet_rows};

const REVIEW_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// A what or a why that says nothing.
const SAYS_NOTHING: [&str; 6] = ["n/a", "na", "none", "-", "tbd", "todo"];

const REVIEW_WANT: &str =
    "no \"Review: /code-review <level>, <what it found and what you did>\" line in the PR body";
const REVIEW_FIX: &str = "Run /code-review high, fix or answer each finding, then add that line (~/.claude/skills/fix-red/SKILL.md step 5)";
const REMOVED_FIX: &str =
    "Edit the PR body (gh pr edit <N> --body-file <file>; no new commit) and re-run agent-land";

/// Ok when BODY carries a real review line, else the line the gate fails on.
pub fn review(body: &str) -> Result<(), String> {
    let line = body.lines().find(|l| l.starts_with("Review: "));
    let what = line.and_then(|l| {
        let rest = l.strip_prefix("Review: /code-review ")?;
        let (level, what) = rest.split_once(',')?;
        REVIEW_LEVELS.contains(&level).then(|| what.trim())
    });
    let real = what.is_some_and(|w| {
        let w = w.to_lowercase();
        !w.is_empty()
            && !SAYS_NOTHING.contains(&w.trim_end_matches(|c: char| c == '.' || c.is_whitespace()))
    });
    if real {
        return Ok(());
    }
    let found = line.map(|l| format!(" (found: {l})")).unwrap_or_default();
    Err(format!("{REVIEW_WANT}{found}. {REVIEW_FIX}"))
}

/// What a `Removed:` line claims.
#[derive(Debug, PartialEq)]
pub enum Claim {
    /// `Removed: none, <why>`: the why.
    None(String),
    /// The code names it gives in backticks.
    Names(Vec<String>),
}

/// The text after `<KEY>:` on each body line that leads with it, a list bullet allowed before it.
fn texts<'a>(body: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    body.lines().filter_map(move |l| {
        let l = l.trim_start();
        let item = l.strip_prefix("- ").or_else(|| l.strip_prefix("* "));
        let text = item.unwrap_or(l).strip_prefix(key)?;
        text.strip_prefix(':').map(str::trim)
    })
}

/// The why of a `none, <why>` or `nothing, <why>` text, empty when it says nothing; None for any other text.
fn none_why(text: &str) -> Option<&str> {
    let is = |w: &&str| text.to_lowercase().starts_with(*w);
    let why = &text[["none", "nothing"].iter().find(|w| is(w))?.len()..];
    let why = why.trim_start_matches(|c: char| ",:.;".contains(c) || c.is_whitespace());
    let nothing = SAYS_NOTHING.contains(&why.to_lowercase().trim_end_matches('.'));
    Some(if nothing { "" } else { why })
}

/// A backticked word that names code: no space, not a row id or a PR ref.
fn code_name(w: &str) -> bool {
    !w.is_empty()
        && !w.contains(char::is_whitespace)
        && !w.starts_with('#')
        && !sheet_rows::is_row_id(w)
}

/// The claim BODY's one `Removed:` line makes, else the line the gate fails on.
pub fn claim(body: &str) -> Result<Claim, String> {
    let lines: Vec<&str> = texts(body, "Removed").collect();
    let text = match lines.as_slice() {
        [t] => *t,
        [] => {
            return Err(format!(
                "no \"Removed:\" line in the PR body (Subtract First: the body names what went, or why nothing could). \
                 Add one line: \"Removed: `old_fn`, `lib/old.sh`\" naming in backticks what this change deleted, or \"Removed: none, <why>\". {REMOVED_FIX}"
            ))
        }
        _ => return Err(format!("{} \"Removed:\" lines in the PR body: keep one. {REMOVED_FIX}", lines.len())),
    };
    if let Some(why) = none_why(text) {
        if why.is_empty() {
            return Err(format!("\"Removed: {text}\" gives no why: write \"Removed: none, <why nothing could go>\". {REMOVED_FIX}"));
        }
        return Ok(Claim::None(why.to_string()));
    }
    let names: Vec<String> = text
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|w| code_name(w))
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Err(format!(
            "\"Removed:\" names nothing in backticks, so nothing on it can be checked: name each deleted function, file or verb as `name`, or write \"Removed: none, <why>\". {REMOVED_FIX}"
        ));
    }
    Ok(Claim::Names(names))
}

/// The names of NAMES that `git diff -U0 --no-renames` output DIFF does not remove, TREE being the
/// `git ls-tree -r --name-only` paths of the base. A name that is a path of TREE (a file, a directory from the
/// root, or a `/<name>` tail with a dot or slash in it) is gone only when DIFF deletes its files or leaves them
/// with fewer lines: a deleted caller line that mentions a kept file does not remove it (ar-11173). Any other
/// name is gone when a deleted line mentions it, and a `Class.Member` or `mod::item` name also when a deleted
/// line holds its member as a word no `.` or `:` qualifies (the enum or method line, ar-12552). A file is gone by its `diff --git a/<p>` header and `deleted
/// file mode` line, which a binary or empty file has too (it prints no `---`/`+++` pair); with no renames, a
/// moved file's old path is a deletion. A `-` or `+` line counts only inside a hunk, so a deleted `-- x` line
/// is not taken for a header.
/// The identifier after the last `.` or `::` of N, when N has no `/` and both sides are identifiers.
fn member_of(n: &str) -> Option<&str> {
    let ident = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_');
    let (owner, member) = n.rsplit_once("::").or_else(|| n.rsplit_once('.'))?;
    (!n.contains('/') && ident(owner.rsplit(['.', ':']).next()?) && ident(member)).then_some(member)
}

/// Whether LINE holds M as a whole word that no `.` or `:` qualifies: `-    CloseUp,` declares `CloseUp`,
/// while `-stage.CloseUp()` calls it and `-. lib/kept.sh` names a file.
fn declares(line: &str, m: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(m).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let after = line[i + m.len()..].chars().next();
        !before.is_some_and(|c| word(c) || c == '.' || c == ':') && !after.is_some_and(word)
    })
}

pub fn not_gone<'a>(names: &'a [String], diff: &str, tree: &str) -> Vec<&'a str> {
    let (mut deleted_lines, mut deleted_files) = (Vec::new(), Vec::new());
    let mut net: Vec<(&str, i64)> = Vec::new();
    let (mut old, mut in_hunk) = ("", false);
    for l in diff.lines() {
        if let Some(h) = l.strip_prefix("diff --git a/") {
            old = h.rsplit_once(" b/").map_or(h, |(a, _)| a);
            in_hunk = false;
            net.push((old, 0));
        } else if !in_hunk && l.starts_with("deleted file mode ") {
            deleted_files.push(old);
        } else if l.starts_with("@@ ") {
            in_hunk = true;
        } else if in_hunk && l.starts_with('-') {
            deleted_lines.push(l);
            if let Some((_, n)) = net.last_mut() {
                *n -= 1;
            }
        } else if in_hunk && l.starts_with('+') {
            if let Some((_, n)) = net.last_mut() {
                *n += 1;
            }
        }
    }
    let under = |f: &str, n: &str| {
        f == n
            || f.starts_with(&format!("{n}/"))
            || (n.contains(['.', '/']) && f.ends_with(&format!("/{n}")))
    };
    let gone = |n: &str| {
        let tail = format!("/{n}");
        if deleted_files
            .iter()
            .any(|f| under(f, n) || f.ends_with(&tail))
        {
            return true;
        }
        if !tree.lines().any(|f| under(f, n)) {
            let member = member_of(n);
            return deleted_lines
                .iter()
                .any(|l| l.contains(n) || member.is_some_and(|m| declares(l, m)));
        }
        net.iter()
            .filter(|(f, _)| under(f, n))
            .map(|(_, d)| d)
            .sum::<i64>()
            < 0
    };
    names
        .iter()
        .map(String::as_str)
        .filter(|n| !gone(n))
        .collect()
}

pub(crate) fn git(args: &[&str]) -> Result<String, String> {
    super::gate::ctx::git(args).map_err(|why| format!("git {}: {why}", args.join(" ")))
}

/// The extensions of a code file.
const CODE_EXT: &str = "sh bash zsh awk jq py rb pl lua php ps1 rs go c h cc cpp hpp cs java kt swift js mjs cjs jsx ts tsx gd";
/// The directories, and the stems or their last words, of a test, vendored, generated or package marker file.
const NOT_CODE: &str =
    "test tests spec min d g __tests__ __init__ fixtures testdata vendor node_modules";

/// The code files `git diff --summary -M` output SUMMARY adds: a ` create mode <mode> <path>` line, which a
/// moved file has none of, whose path has a language's extension, or none and the executable mode. Git quotes
/// a path with a special character.
pub fn new_code(summary: &str) -> Vec<&str> {
    let lines = summary.lines();
    let added = lines.filter_map(|l| l.strip_prefix(" create mode ")?.split_once(' '));
    let added = added.map(|(mode, path)| (mode, path.trim_matches('"')));
    let code = added.filter(|(mode, path)| {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        let words = [stem, stem.rsplit(['.', '_', '-']).next().unwrap_or(stem)];
        let ours = |w: &str| !NOT_CODE.split(' ').any(|n| n == w) && !w.ends_with("Tests");
        let code = CODE_EXT.split(' ').any(|e| e == ext) || (ext.is_empty() && *mode == "100755");
        code && !name.starts_with("test_") && dir.split('/').chain(words).all(ours)
    });
    code.map(|(_, path)| path).collect()
}

/// What BODY says of the old path when `Removed: none` lands the new code FILES, else the line the gate fails
/// on. Its `Cleanup:` lines give a why there is no old path, or name a row that owes the deletion (owed), at
/// #high or above, that is none of CLOSES, the ids of the rows this landing closes.
fn cleanup(body: &str, files: &[&str], closes: &str, notes: &Path) -> Result<String, String> {
    let whys = texts(body, "Cleanup").filter_map(none_why);
    let whys = whys.filter(|w| !w.is_empty());
    let mut said: Vec<String> = whys.map(|w| format!("no old path: {w}")).collect();
    for (id, names, row) in owed(body, "Cleanup", notes)? {
        let rank = |w: &str| priority::rank(w.strip_prefix('#')?);
        let mut ranks = row.split(' ').filter_map(rank);
        if !ranks.any(|r| Some(r) <= rank("#high")) {
            return Err(format!("Cleanup: {id} is not #high: a kept old path is high-priority cleanup (notes ptask <project> --owner agent tag {id} --add high)"));
        }
        if closes.split(' ').any(|c| c == id) {
            return Err(format!("Cleanup: {id} is a row this landing closes: name the open row that will delete the old path"));
        }
        said.push(format!("{id} owes {}", names.join(", ")));
    }
    if said.is_empty() {
        return Err(format!("\"Removed: none\" but this change adds {}: name what it replaces, deleted here, on that line, or add \"Cleanup: <row id> <old use>...\", an open #high row that names each old use left behind, or \"Cleanup: none, <why there is no old path>\". {REMOVED_FIX}", files.join(", ")));
    }
    Ok(said.join("; "))
}

const DIFF: &str = "diff -U0 --no-color --no-ext-diff --no-renames --src-prefix=a/ --dst-prefix=b/";

/// The line subtract gate prints for BODY landing on REF, its rows read under NOTES, or the one it fails on.
pub(super) fn removed(
    body: &str,
    base_ref: &str,
    closes: &str,
    notes: &Path,
) -> Result<String, String> {
    let claimed = claim(body)?;
    let mb = git(&["merge-base", "HEAD", base_ref])?;
    let names = match claimed {
        Claim::None(why) => {
            let added = git(&["diff", "--summary", "-M", mb.trim(), "HEAD"])?;
            return match new_code(&added).as_slice() {
                [] => Ok(format!("none, {why}")),
                files => {
                    cleanup(body, files, closes, notes).map(|said| format!("none, {why}; {said}"))
                }
            };
        }
        Claim::Names(n) => n,
    };
    // `:/` is the whole tree whatever the cwd: `.` would cut the diff to the subdirectory agent-land runs in.
    let mut args: Vec<&str> = DIFF.split(' ').collect();
    args.extend([mb.trim(), "HEAD", "--", ":/"]);
    let diff = git(&args)?;
    let tree = git(&["ls-tree", "-r", "--name-only", "--full-tree", mb.trim()])?;
    let miss = not_gone(&names, &diff, &tree);
    if miss.is_empty() {
        return Ok(format!("{} gone", names.join(", ")));
    }
    Err(format!(
        "\"Removed:\" names {} but this change deletes no line of it, or neither deletes nor shrinks its file (a name that is no path is matched on deleted lines, a `Class.Member` name also by its member where declared): delete it here, or name only what went on that line (what moved or stays goes on another line). {REMOVED_FIX}",
        miss.join(", ")
    ))
}

/// The row id, the names and the row's line of each `<KIND>: <row id> <name>...` line of BODY, whose row owes the
/// fix for the names: it is open (`[ ]`) or started (`[/]`) on a sheet under NOTES (agent_core::sheet_rows, the
/// one sheet reader) and its line names each, so a made-up or closed id, or a row about something else, is no
/// escape; else the line the gate fails on. A line that leads with no `<letters>-<n>`, the id shape-grow takes as
/// cover, is skipped.
type Owed<'a> = (&'a str, Vec<&'a str>, String);
fn owed<'a>(body: &'a str, kind: &'a str, notes: &Path) -> Result<Vec<Owed<'a>>, String> {
    let mut all = Vec::new();
    for rest in texts(body, kind) {
        let end = rest.find(|c: char| !matches!(c, 'a'..='z' | '0'..='9' | '-'));
        let (id, names) = rest.split_at(end.unwrap_or(rest.len()));
        let n = id.trim_start_matches(|c: char| c.is_ascii_lowercase());
        let n = n.strip_prefix('-').unwrap_or("no number");
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let open = |head: &str| {
            matches!(head.as_bytes().get(3), Some(b' ' | b'/'))
                && sheet_rows::row_id(head).as_deref() == Some(id)
        };
        let row = sheet_rows::find_open_row(notes, &|head, _| open(head).then(|| head.to_string()))
            .ok_or_else(|| {
                format!(
                    "{kind}: {id} is not an open or started row on any sheet under ~/.notes/lab"
                )
            })?;
        let names: Vec<&str> = names.split([' ', ',']).filter(|n| !n.is_empty()).collect();
        if names.is_empty() {
            return Err(format!(
                "{kind}: {id} lists nothing it covers: the line is \"{kind}: <row id> <name>...\""
            ));
        }
        let mut miss = names.clone();
        miss.retain(|n| !has_word(&row, n));
        if !miss.is_empty() {
            return Err(format!("{kind}: {id} does not name {}: the row that owes the fix names each one its line lists", miss.join(" ")));
        }
        all.push((id, names, row));
    }
    Ok(all)
}

/// Ok when each `Dup: <row id> <name>...` and `Bash: <row id> <tool>...` line of BODY (shape_gate's escapes:
/// the copies, or the fleet tools whose bash it grows, that a row owes the fix for) names a row that owes it
/// (owed); else the line it fails on.
/// A `Bash:` line naming a tool FRONT says is a Rust front fails too: that tool's logic already runs in Rust,
/// so the fix goes there (reactive-castle P4: agent-land grew 2894 -> 3147 bash lines behind `Bash:` lines
/// after its Rust front landed).
pub fn escapes(
    body: &str,
    notes: &Path,
    front: &dyn Fn(&str) -> Result<bool, String>,
) -> Result<(), String> {
    owed(body, "Dup", notes)?;
    for (id, names, _) in owed(body, "Bash", notes)? {
        for n in &names {
            if front(n)? {
                return Err(format!("Bash: {id} names {n}, whose .local/bin entry is a Rust front: a Bash: line covers no such tool, so write the new logic in the fleet crate or delete as many lines of {n}'s bash"));
            }
        }
    }
    Ok(())
}

/// Whether TOOL's `.local/bin` entry at the merge base of HEAD and BASE_REF is a Rust front: a link into a
/// cargo target dir (`../src/target/release/agent-land`), the shape shape-grow's RUST_FRONT reads.
pub(super) fn rust_front(base_ref: &str, tool: &str) -> Result<bool, String> {
    let mb = git(&["merge-base", "HEAD", base_ref])?;
    let path = format!(".local/bin/{tool}");
    let entry = git(&["ls-tree", "--full-tree", mb.trim(), "--", &path])?;
    let Some(sha) = entry
        .strip_prefix("120000 blob ")
        .and_then(|r| r.split('\t').next())
    else {
        return Ok(false);
    };
    Ok(is_front(&git(&["cat-file", "blob", sha])?))
}

/// TARGET is `../src/target/<profile>/<bin>`, one name a part: the workspace's target dir. A merge base
/// from before the workspace (ar-10965) holds `../src/<crate dir>/target/<profile>/<bin>`, read the same.
fn is_front(target: &str) -> bool {
    let parts: Vec<&str> = target.trim().split('/').collect();
    match parts.as_slice() {
        ["..", "src", "target", p, b] => [p, b].iter().all(|s| !s.is_empty()),
        ["..", "src", d, "target", p, b] => [d, p, b].iter().all(|s| !s.is_empty()),
        _ => false,
    }
}

/// TEXT holds W with no word character ([A-Za-z0-9_]) on either side, as `grep -w` reads a word.
fn has_word(text: &str, w: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    text.match_indices(w)
        .any(|(i, _)| !word(text[..i].chars().last()) && !word(text[i + w.len()..].chars().next()))
}

/// BODY's `After deploy:` steps, each as `<at>\x1f<slug key>\x1f<step>` (keyed): a line in a code fence is none, and a
/// placeholder (`<command>`, none, n/a, nothing, -) is none. A step that leads with an `at:` hold
/// (`at:HH:MM` or `at:YYYY-MM-DDTHH:MM`, the shape agent-queue's check_tags takes, or a bare
/// `at:YYYY-MM-DD`, read as its T00:00) has it split off; any other stays in the step, ungated, so the
/// step is never lost.
pub fn steps(body: &str) -> Vec<String> {
    let (mut fence, mut out, body) = (false, Vec::new(), body.replace('\r', ""));
    for l in body.lines() {
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        let Some(step) = l.strip_prefix("After deploy:").filter(|_| !fence) else {
            continue;
        };
        let step = step.trim();
        let low = step.to_lowercase();
        if step.is_empty()
            || step.starts_with('<')
            || PLACEHOLDER.contains(&low.strip_suffix('.').unwrap_or(&low))
        {
            continue;
        }
        let (at, step) = at_hold(step).unwrap_or((String::new(), step));
        out.push((at, step));
    }
    keyed(&out)
}

/// Each `After deploy:` step of BODY whose dated `at:` hold is already past at NOW, as `<hold> <step>`; an `at:HH:MM` hold
/// is the next such minute, never past. A past hold holds nothing, so the step runs at the merge: #6795's
/// `at:2026-12-23T04:30`, written for a merge five days before the one it got, ran its check before the nightly pass
/// it waited on (ar-11811).
pub fn past_holds(body: &str, now: i64) -> Vec<String> {
    let past = |s: &String| {
        let (at, rest) = s.split_once('\x1f')?;
        let when = fleet_base::clock::local_epoch(at.strip_prefix("at:")?)?;
        let step = rest.split_once('\x1f').map_or(rest, |(_, step)| step);
        (when <= now).then(|| format!("{at} {step}"))
    };
    steps(body).iter().filter_map(past).collect()
}

/// Each (hold, step) as `<at>\x1f<slug key>\x1f<step>`. The key is what the item's slug hashes: the step
/// alone, so moving its `at:` files nothing twice, or the hold and the step when the body has the same
/// step under another hold first (a recheck a week on is its own item).
fn keyed(steps: &[(String, &str)]) -> Vec<String> {
    let first = |step: &str| steps.iter().find(|s| s.1 == step).map(|s| s.0.as_str());
    steps
        .iter()
        .map(|(at, step)| {
            if first(step) == Some(at.as_str()) {
                format!("{at}\x1f{step}\x1f{step}")
            } else {
                format!("{at}\x1f{at} {step}\x1f{step}")
            }
        })
        .collect()
}

const PLACEHOLDER: [&str; 4] = ["none", "n/a", "nothing", "-"];

/// STEP's leading `at:` hold, a time queue::tags::time_gate writes as the item's gate (land::run::after::at_gate), and the step after it.
/// A date with no time is held to its 00:00: read as no hold, trader#414's `at:2027-01-21` check started
/// on 2026-12-18 (ar-10279).
fn at_hold(step: &str) -> Option<(String, &str)> {
    let (tag, rest) = step.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let at = [tag.to_string(), format!("{tag}T00:00")]
        .into_iter()
        .find(|t| {
            t.strip_prefix("at:")
                .and_then(crate::queue::tags::time_gate)
                .is_some()
        })?;
    (!rest.is_empty()).then_some((at, rest))
}

/// Words that make a step prose, not a command line. None is a subcommand a CLI takes (`flux check`, `git show`,
/// `cosign verify` are commands): since the deploy-cmd gate refuses a prose step, a word here refuses a merge.
const PROSE: [&str; 26] = [
    "the", "a", "an", "and", "then", "shows", "confirm", "confirms", "lists", "returns", "during",
    "against", "once", "should", "is", "are", "its", "every", "when", "after", "before", "until",
    "reads", "prints", "it", "no",
];

/// STEP is one shell command line, not prose: it parses as bash, its first word after any NAME=VALUE is a
/// builtin or a program on PATH, and no bare word outside quotes and comments is an English one or ends a
/// clause (a trailing , : or . on a word with no /). A miss stays a session, which runs anything; a false
/// hit would run a sentence as shell. Of 398 past steps 211 read as commands, every one a command.
pub fn is_cmd(step: &str) -> bool {
    not_cmd(step).is_none()
}

/// Why STEP is no command line (is_cmd), None when it is one.
fn not_cmd(step: &str) -> Option<String> {
    let bare = bare_words(step);
    let words: Vec<&str> = bare.split_whitespace().collect();
    let first = words.iter().find(|w| !assigns(w)).copied().unwrap_or("");
    let prose = |w: &&str| {
        let clause = w.ends_with([',', ':', '.']) && !w.contains('/') && *w != ".." && *w != ".";
        PROSE.contains(w) || clause
    };
    if step.contains(['`', '\n']) {
        return Some("it has a backtick".into());
    }
    if first.is_empty() {
        return Some("it names no program".into());
    }
    if let Some(w) = words.iter().find(|w| prose(w)) {
        return Some(format!(
            "'{w}' reads as prose (quote it if the command needs it)"
        ));
    }
    (!runs(step, first)).then(|| format!("it does not parse as bash, or '{first}' is no program on this host's PATH (name a repo script by its path)"))
}

/// Each `After deploy:` step of BODY is one command line, so it runs as a deploy-step job and never takes a session
/// slot; Ok with how many there are, else the line the gate fails on. Why: on 2026-12-29 every oneshot after-deploy
/// item in the queue was a prose step (a session each, one holding a lab slot for a fleet-worker play), which the epic
/// ar-10179 says never waits on a session slot (ar-12004).
pub fn deploy_cmds(body: &str) -> Result<usize, String> {
    let steps = steps(body);
    let bad: Vec<String> = steps
        .iter()
        .filter_map(|s| {
            let step = s.rsplit('\x1f').next().unwrap_or("");
            not_cmd(step).map(|why| format!("\"After deploy: {step}\": {why}"))
        })
        .collect();
    if bad.is_empty() {
        return Ok(steps.len());
    }
    Err(format!(
        "{}. Each After deploy: line is one shell command that exits non-zero when the change is not live (a check: \
         `kubectl get ... -o json | jq -e '<test>'`), run as a job with no session; a step no command can \
         check is a board row of its own, not this line",
        bad.join("; ")
    ))
}

/// Each `After deploy:` step of BODY that resolves or rechecks WATCH, the aggregate alert watch (TRIAGE_ALERT_WATCH),
/// whose probe trips while any fleet=fix alert fires: its exit says whether every fleet alert is quiet, never whether
/// this change is live. A red alert item is proven on its own cause (agent-land's proves_at, then triage). Why: home-config#2837
/// fixed CoreHostRoom and its step `resolve alertmanager-fleet` failed on two other alerts' reds (ar-12714).
pub fn alert_watch_steps(body: &str, watch: &str) -> Vec<String> {
    steps(body)
        .iter()
        .filter_map(|s| s.rsplit('\x1f').next())
        .filter(|step| !watch.is_empty() && calls_watch(step, watch))
        .map(String::from)
        .collect()
}

/// STEP runs `watch-companion-loop resolve|recheck` naming WATCH in any of its commands: quotes are dropped, not their
/// text, and `;`, `&`, `|` and parens end a command, so `"alertmanager-fleet"`, `alertmanager-fleet;` and a second call
/// after `&&` all count; the verb is the call's first word that is no option.
fn calls_watch(step: &str, watch: &str) -> bool {
    let plain: String = step
        .chars()
        .filter(|c| !matches!(c, '\'' | '"'))
        .map(|c| {
            if matches!(c, ';' | '&' | '|' | '(' | ')') {
                '\n'
            } else {
                c
            }
        })
        .collect();
    plain.lines().any(|cmd| {
        let words: Vec<&str> = cmd
            .split_whitespace()
            .take_while(|w| !w.starts_with('#'))
            .collect();
        words.iter().enumerate().any(|(i, w)| {
            let rest = &words[i + 1..];
            w.rsplit('/').next() == Some("watch-companion-loop")
                && matches!(
                    rest.iter().find(|r| !r.starts_with('-')),
                    Some(&"resolve" | &"recheck")
                )
                && rest.contains(&watch)
        })
    })
}

/// STEP parses as bash and FIRST is a program on PATH or a builtin, one bash asked both. A FIRST with a `/` is a script
/// of the repo's own checkout on the tools host, where deploy-step runs it, so only the parse is asked.
fn runs(step: &str, first: &str) -> bool {
    const ASK: &str = "bash -n -c \"$1\" 2>/dev/null && case $2 in */*) exit 0 ;; esac && case $(type -t -- \"$2\") in file | builtin) ;; *) exit 1 ;; esac";
    let mut ask = Command::new("bash");
    fleet_base::output(ask.args(["-c", ASK, "_", step, first]).stdin(Stdio::null()))
        .is_ok_and(|o| o.status.success())
}

/// A NAME=VALUE word.
fn assigns(w: &str) -> bool {
    w.split_once('=').is_some_and(|(n, _)| {
        n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// S's words outside quotes and before a comment: a `'` span ends at the next `'`, a `"` span at the next
/// unescaped `"`, an unclosed quote runs to the end, and a `#` at the start or after a space starts a comment.
fn bare_words(s: &str) -> String {
    let (mut out, mut quote, mut esc) = (String::new(), None, false);
    for c in s.chars() {
        match quote {
            Some(_) if esc => esc = false,
            Some(q) if c == q => quote = None,
            Some(q) => esc = q == '"' && c == '\\',
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '#' && out.chars().last().is_none_or(char::is_whitespace) => break,
            None => out.push(c),
        }
    }
    out
}

/// BODY with its work item on one `Item: ITEM` line: each `Item: ` line rewritten, else the line appended.
/// None when BODY has that line already (CRs aside), so it is left as it is.
pub fn stamp(body: &str, item: &str) -> Option<String> {
    let body = body.trim_end_matches('\n');
    let line = format!("Item: {item}");
    if body.lines().any(|l| l.trim_end_matches('\r') == line) {
        return None;
    }
    if !body.lines().any(|l| l.starts_with("Item: ")) {
        return Some(format!("{body}\n\n{line}"));
    }
    let lines: Vec<&str> = body
        .split('\n')
        .map(|l| if l.starts_with("Item: ") { &line } else { l })
        .collect();
    Some(lines.join("\n"))
}

/// A merged body shorter than this is no scratch copy to look for: a short file could match it by chance.
const SCRATCH_BODY_MIN: usize = 200; // mechanism: the shortest text no unrelated file matches by chance

/// Text as a scratch copy of a body compares: no CRs, `Item:` lines (item-line adds or rewrites one) or
/// trailing blanks.
fn body_norm(text: &str) -> String {
    let text = text.replace('\r', "");
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("Item: "))
        .map(str::trim_end)
        .collect();
    kept.join("\n").trim_end_matches('\n').to_string()
}

/// Delete each *.md or *.txt file at the top of DIR (~/.cache), under 64 KiB, whose text is BODY's (body_norm
/// on both): the PR keeps that text. A file that differs stays, and so does a short body's match. The lines say
/// what went.
pub fn drop_scratch(body: &str, dir: &Path) -> Vec<String> {
    let want = body_norm(body);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let copy = |p: &Path| {
        let small = fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() <= 63 * 1024);
        let named = p.extension().is_some_and(|e| e == "md" || e == "txt");
        small && named && fs::read(p).is_ok_and(|t| body_norm(&String::from_utf8_lossy(&t)) == want)
    };
    let long = want.chars().count() >= SCRATCH_BODY_MIN;
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| long && copy(p) && fs::remove_file(p).is_ok())
        .map(|p| {
            format!(
                "scratch: deleted {}, a copy of the merged body",
                p.display()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Claim {
        Claim::Names(v.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn review_takes_a_real_line_and_refuses_the_rest() {
        assert_eq!(
            review("x\n\nReview: /code-review high, 2 findings fixed\n"),
            Ok(())
        );
        for b in [
            "no line",
            "Review: n/a",
            "Review: /code-review high, n/a",
            "Review: /code-review high,",
            "Review: /code-review high, TODO.",
            "Review: /code-review huge, 2 fixed",
            "Review: looked at it",
        ] {
            let e = review(b).unwrap_err();
            assert!(e.starts_with(REVIEW_WANT), "{b:?}: {e}");
        }
        assert!(review("Review: n/a")
            .unwrap_err()
            .contains("(found: Review: n/a)"));
    }

    #[test]
    fn claim_reads_one_line_of_names_or_a_why() {
        assert_eq!(
            claim("x\nRemoved: `old_fn` and `lib/old.sh` (`ar-10469`, `#6100`, `a b`)\n"),
            Ok(names(&["old_fn", "lib/old.sh"]))
        );
        assert_eq!(claim("- Removed: `x`"), Ok(names(&["x"])));
        assert_eq!(
            claim("Removed: none, a new verb with no old path"),
            Ok(Claim::None("a new verb with no old path".into()))
        );
        assert_eq!(
            claim("Removed: Nothing: the fix edits one guard"),
            Ok(Claim::None("the fix edits one guard".into()))
        );
        assert!(claim("The change.")
            .unwrap_err()
            .starts_with("no \"Removed:\" line"));
        assert!(claim("Removed: `a`\nRemoved: `b`")
            .unwrap_err()
            .starts_with("2 \"Removed:\" lines"));
        assert!(claim("Removed: none").unwrap_err().contains("gives no why"));
        assert!(claim("Removed: none, n/a")
            .unwrap_err()
            .contains("gives no why"));
        assert!(claim("Removed: the jq bodies of those five")
            .unwrap_err()
            .contains("names nothing in backticks"));
        // Removed: inside prose is not the line.
        assert!(claim("We Removed: `x` here").is_err());
    }

    #[test]
    fn a_name_is_gone_on_a_deleted_line_or_file_only() {
        let diff = "diff --git a/lib/old.sh b/lib/old.sh\ndeleted file mode 100644\n--- a/lib/old.sh\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
                    diff --git a/a.sh b/a.sh\n--- a/a.sh\n+++ b/a.sh\n@@ -3 +3 @@\n-old_fn() { :; }\n+new_fn() { :; }\n";
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tree = "lib/old.sh\na.sh\nimg/old.png\nq.sql\nlib/kept.sh\n";
        assert!(not_gone(&n(&["old_fn", "lib/old.sh", "old.sh", "lib"]), diff, tree).is_empty());
        // A binary or empty file deleted prints only its header; a deleted `-- x` line is a deletion, and a
        // file left with fewer lines is gone too.
        let bin = "diff --git a/img/old.png b/img/old.png\ndeleted file mode 100644\nindex 1..0\nBinary files a/img/old.png and /dev/null differ\n\
                   diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -2 +1,0 @@\n-- old_view\n";
        assert!(not_gone(
            &n(&["img/old.png", "old.png", "old_view", "q.sql"]),
            bin,
            tree
        )
        .is_empty());
        assert_eq!(
            not_gone(&n(&["new_fn", "a.sh", "kept"]), diff, tree),
            vec!["new_fn", "a.sh", "kept"]
        );
        // ar-11173: the only caller of lib/kept.sh moves off it and the file stays; the deleted caller line
        // names it, but the file is the path, so it is not gone.
        let moved = "diff --git a/main.sh b/main.sh\n--- a/main.sh\n+++ b/main.sh\n@@ -1 +1 @@\n-. lib/kept.sh\n+. lib/new.sh\n";
        assert_eq!(
            not_gone(&n(&["lib/kept.sh", "kept.sh", "lib"]), moved, tree),
            vec!["lib/kept.sh", "kept.sh", "lib"]
        );
        // A name that is no path of the tree keeps the deleted-line rule: on a deleted line it is gone, on an
        // added one it is not.
        assert!(not_gone(&n(&["lib/kept"]), moved, tree).is_empty());
        assert_eq!(
            not_gone(&n(&["lib/new.sh"]), moved, tree),
            vec!["lib/new.sh"]
        );
    }

    #[test]
    fn a_class_member_name_is_gone_on_its_members_declaration() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tree = "Assets/CustomizeStage.cs\nlib/kept.sh\n";
        // ar-12552: the enum member's deleted line holds only `CloseUp`.
        let enum_line = "diff --git a/Assets/CustomizeStage.cs b/Assets/CustomizeStage.cs\n--- a/Assets/CustomizeStage.cs\n+++ b/Assets/CustomizeStage.cs\n@@ -5 +4,0 @@\n-    CloseUp,\n";
        assert!(not_gone(
            &n(&["CustomizeStage.CloseUp", "Stage::CloseUp"]),
            enum_line,
            tree
        )
        .is_empty());
        // A qualified call, a longer word, or a file extension is no declaration of the member.
        let uses = "diff --git a/a.cs b/a.cs\n--- a/a.cs\n+++ b/a.cs\n@@ -1,3 +1,0 @@\n-stage.CloseUp();\n-    CloseUpFar,\n-. lib/kept.sh\n";
        assert_eq!(
            not_gone(
                &n(&["CustomizeStage.CloseUp", "new.sh", "lib/new.sh"]),
                uses,
                tree
            ),
            vec!["CustomizeStage.CloseUp", "new.sh", "lib/new.sh"]
        );
    }

    #[test]
    fn new_code_is_an_added_file_that_is_no_test_doc_or_move() {
        let got = |mode: &str, p: &str| !new_code(&format!(" create mode {mode} {p}\n")).is_empty();
        for p in [
            "lib/new.sh",
            "src/a b.rs",
            "\"src/\\303\\251.py\"",
            "Assets/Latest.cs",
            "lib/area.sh",
        ] {
            assert!(got("100644", p), "{p}");
        }
        for p in [
            "docs/new.md",
            "LICENSE",
            "conf/a.json",
            "tests/unit/new.sh",
            "src/lanes/tests.rs",
            "py/test_a.py",
            "Assets/PlayTests/A.cs",
            "Assets/ATests.cs",
            "web/a.test.mjs",
            "web/vendor/lib.js",
            "web/app.min.js",
            "web/x.d.ts",
            "py/__init__.py",
        ] {
            assert!(!got("100644", p), "{p}");
        }
        assert!(got("100755", "bin/tool") && !got("120000", "bin/link"));
        let rest = " rename lib/{old.sh => new.sh} (95%)\n delete mode 100644 a.sh\n mode change 100644 => 100755 b.sh\n";
        assert!(new_code(rest).is_empty());
    }

    #[test]
    fn new_code_with_none_removed_needs_a_cleanup_line_that_holds() {
        let notes = std::env::temp_dir().join(format!("body-cleanup-{}", std::process::id()));
        let sheet = notes.join("lab/p/x");
        fs::create_dir_all(&sheet).unwrap();
        let rows = "- [ ] delete old_fn and lib/old.sh #high <!-- id:hc-1 -->\n- [/] delete old_fn #urgent <!-- id:hc-2 -->\n\
                    - [ ] delete old_fn #normal <!-- id:hc-3 -->\n  was: delete old_fn #high\n- [ ] delete old_fn <!-- id:hc-4 -->\n\
                    - [x] delete old_fn #high <!-- id:hc-5 -->\n- [ ] delete old_fn #urgent <!-- id:hc-10 -->\n";
        fs::write(sheet.join("README.md"), rows).unwrap();
        let c = |b: &str| cleanup(b, &["lib/new.sh", "b.rs"], "hc-6 hc-2", &notes);
        let bare = c("Removed: none, the old path stays for now").unwrap_err();
        assert!(
            bare.contains("adds lib/new.sh, b.rs: name what it replaces"),
            "{bare}"
        );
        assert_eq!(
            c("- Cleanup: hc-1 old_fn, lib/old.sh\r").unwrap(),
            "hc-1 owes old_fn, lib/old.sh"
        );
        assert_eq!(c("Cleanup: hc-10 old_fn").unwrap(), "hc-10 owes old_fn");
        assert_eq!(
            c("Cleanup: none, a new verb").unwrap(),
            "no old path: a new verb"
        );
        for (b, why) in [
            ("Cleanup: hc-3 old_fn", "hc-3 is not #high"),
            ("Cleanup: hc-4 old_fn", "hc-4 is not #high"),
            ("Cleanup: hc-5 old_fn", "hc-5 is not an open or started row"),
            ("Cleanup: hc-1", "hc-1 lists nothing it covers"),
            ("Cleanup: hc-1 other_fn", "hc-1 does not name other_fn"),
            ("Cleanup: hc-2 old_fn", "hc-2 is a row this landing closes"),
            (
                "Cleanup: hc-1 old_fn\nCleanup: hc-5 old_fn",
                "hc-5 is not an open",
            ),
            ("Cleanup: none", "but this change adds"),
            ("Cleanup: none, n/a.", "but this change adds"),
            ("Cleanup: tidied the imports", "but this change adds"),
        ] {
            let e = c(b).unwrap_err();
            assert!(e.contains(why), "{b:?}: {e}");
        }
        fs::remove_dir_all(&notes).unwrap();
    }

    #[test]
    fn steps_skip_fences_and_placeholders_and_split_a_hold() {
        let body = "x\r\nAfter deploy:   notes doctor  \r\n```\nAfter deploy: in a fence\n```\nAfter deploy: <command>\n\
                    After deploy: None.\nAfter deploy: n/a\nAfter deploy:\n> After deploy: quoted\n\
                    After deploy: at:2026-12-10T09:00 agent-usage burn\nAfter deploy: at:09:30   notes sync\n\
                    After deploy: at:2026-13-01T09:00 kept\nAfter deploy: at:24:00 kept\nAfter deploy: at:09:00\n\
                    After deploy: at:2027-01-21 notes check\nAfter deploy: at:2027-13-21 kept\nAfter deploy: at:2027-01-21\n";
        assert_eq!(
            steps(body),
            vec![
                "\x1fnotes doctor\x1fnotes doctor",
                "at:2026-12-10T09:00\x1fagent-usage burn\x1fagent-usage burn",
                "at:09:30\x1fnotes sync\x1fnotes sync",
                "\x1fat:2026-13-01T09:00 kept\x1fat:2026-13-01T09:00 kept",
                "\x1fat:24:00 kept\x1fat:24:00 kept",
                "\x1fat:09:00\x1fat:09:00",
                "at:2027-01-21T00:00\x1fnotes check\x1fnotes check",
                "\x1fat:2027-13-21 kept\x1fat:2027-13-21 kept",
                "\x1fat:2027-01-21\x1fat:2027-01-21",
            ]
        );
    }

    #[test]
    fn a_dated_hold_at_or_before_now_is_past_and_a_clock_hold_never_is() {
        let body = "After deploy: at:2026-12-23T04:30 fleet-bench models\nAfter deploy: at:2026-12-29T01:00 later\n\
                    After deploy: at:2026-12-28 today\nAfter deploy: at:04:30 nightly\nAfter deploy: plain\n";
        let now = fleet_base::clock::local_epoch("2026-12-28T12:00").unwrap();
        assert_eq!(
            past_holds(body, now),
            [
                "at:2026-12-23T04:30 fleet-bench models",
                "at:2026-12-28T00:00 today"
            ]
        );
        let at = fleet_base::clock::local_epoch("2026-12-29T01:00").unwrap();
        assert_eq!(past_holds(body, at).len(), 3);
        assert_eq!(past_holds(body, at - 1).len(), 2);
    }

    #[test]
    fn a_step_under_a_second_hold_has_its_own_slug_key() {
        let body = "After deploy: at:2027-01-21 check\nAfter deploy: at:2027-01-28 check\n\
                    After deploy: at:2027-01-21 check\nAfter deploy: other\n";
        assert_eq!(
            steps(body),
            vec![
                "at:2027-01-21T00:00\x1fcheck\x1fcheck",
                "at:2027-01-28T00:00\x1fat:2027-01-28T00:00 check\x1fcheck",
                "at:2027-01-21T00:00\x1fcheck\x1fcheck",
                "\x1fother\x1fother",
            ]
        );
    }

    #[test]
    fn a_command_line_is_one_and_prose_is_not() {
        for s in [
            "true",
            "FOO=1 ls -la | grep -c ok",
            "ls \"the a\" 'is it' # check it",
            "cd .. && ls ./x.",
            "git show HEAD",
            "scripts/no-such-check-12004.sh --live",
        ] {
            assert!(is_cmd(s), "{s:?}");
        }
        for s in [
            "notes-no-such-program-x",
            "ls, then confirm the count",
            "ls the dir",
            "ls `pwd`",
            "ls \"unclosed",
            "if true",
            "ls done.",
            "",
        ] {
            assert!(!is_cmd(s), "{s:?}");
        }
        assert_eq!(bare_words("a \"b \\\" c\" d 'e f"), "a  d ");
        assert!(not_cmd("ls the dir")
            .unwrap()
            .contains("'the' reads as prose"));
        assert_eq!(bare_words("a#b 'x # y' # c"), "a#b  ");
    }

    #[test]
    fn deploy_cmds_takes_command_steps_and_names_each_prose_one() {
        assert_eq!(
            deploy_cmds("x\nAfter deploy: true\nAfter deploy: at:09:30 ls -la\n"),
            Ok(2)
        );
        assert_eq!(deploy_cmds("no steps\nAfter deploy: none\n"), Ok(0));
        let e = deploy_cmds("After deploy: true\nAfter deploy: confirm the alert resolves\n```\nAfter deploy: in a fence\n```\n")
            .unwrap_err();
        assert!(
            e.starts_with("\"After deploy: confirm the alert resolves\": 'confirm' reads as prose"),
            "{e}"
        );
        assert!(
            !e.contains("in a fence") && !e.contains("After deploy: true\""),
            "{e}"
        );
        let e = deploy_cmds("After deploy: run `ls`\n").unwrap_err();
        assert!(e.contains("it has a backtick"), "{e}");
    }

    #[test]
    fn alert_watch_steps_names_each_resolve_or_recheck_of_the_alert_watch() {
        let body = "After deploy: watch-companion-loop resolve alertmanager-fleet --pr o/r#2837\n\
                    After deploy: at:09:30 ~/.local/bin/watch-companion-loop recheck alertmanager-fleet\n\
                    After deploy: watch-companion-loop resolve gw-errors --pr o/r#5\n\
                    After deploy: watch-companion-loop list alertmanager-fleet\n\
                    After deploy: watch-companion-loop resolve \"alertmanager-fleet\"; true\n\
                    After deploy: watch-companion-loop list x && watch-companion-loop -q recheck alertmanager-fleet\n\
                    After deploy: watch-companion-loop resolve\n\
                    ```\nAfter deploy: watch-companion-loop recheck alertmanager-fleet\n```\n";
        assert_eq!(
            alert_watch_steps(body, "alertmanager-fleet"),
            [
                "watch-companion-loop resolve alertmanager-fleet --pr o/r#2837",
                "~/.local/bin/watch-companion-loop recheck alertmanager-fleet",
                "watch-companion-loop resolve \"alertmanager-fleet\"; true",
                "watch-companion-loop list x && watch-companion-loop -q recheck alertmanager-fleet",
            ]
        );
        assert!(alert_watch_steps(body, "").is_empty());
    }

    #[test]
    fn stamp_rewrites_each_item_line_or_appends_one() {
        assert_eq!(
            stamp("Body.\n", "ship").as_deref(),
            Some("Body.\n\nItem: ship")
        );
        assert_eq!(
            stamp("Body.\nItem: old\nTask: t\nItem: <slug>\n", "ship").as_deref(),
            Some("Body.\nItem: ship\nTask: t\nItem: ship")
        );
        assert_eq!(stamp("Body.\r\nItem: ship\r\n", "ship"), None);
    }

    #[test]
    fn scratch_drops_only_a_long_bodys_copies() {
        let dir = std::env::temp_dir().join(format!("body-scratch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let long = "word ".repeat(50);
        let body = format!("{long}\nItem: ship\n");
        let w = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        w("copy.md", &format!("{long}  \r\nItem: stale\n\n"));
        w("other.txt", "different");
        w("copy.json", &body);
        let got = drop_scratch(&body, &dir);
        assert_eq!(
            got,
            vec![format!(
                "scratch: deleted {}, a copy of the merged body",
                dir.join("copy.md").display()
            )]
        );
        assert!(dir.join("other.txt").exists() && dir.join("copy.json").exists());
        w("short.md", "Item: ship\n");
        assert!(drop_scratch("Item: ship\n", &dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rust_front_is_a_link_into_a_cargo_target_dir() {
        assert!(is_front("../src/target/release/agent-land\n"));
        assert!(is_front("../src/fleet/target/release/agent-land\n"));
        assert!(!is_front("../src/target/agent-land"));
        assert!(!is_front("../src/fleet-triage/fleet-triage"));
        assert!(!is_front("../src/fleet/target/agent-land"));
        assert!(!is_front("../lib/x/target/release/y"));
    }

    #[test]
    fn an_escape_needs_an_open_row_naming_each_name() {
        let notes = std::env::temp_dir().join(format!("body-escapes-{}", std::process::id()));
        let sheet = notes.join("lab/p/x");
        fs::create_dir_all(&sheet).unwrap();
        let rows = "- [x] split decide and run <!-- id:hc-7 -->\n- [/] split decide, rerun_it later <!-- id:hc-8 -->\n- [-] decide <!-- id:hc-9 -->\n- [ ] carry agent-land and fleet-bench to Rust <!-- id:hc-3 -->\n";
        fs::write(sheet.join("README.md"), rows).unwrap();
        fs::write(
            sheet.join("doc.md"),
            "- [ ] quoted decide <!-- id:hc-1 -->\n",
        )
        .unwrap();
        let e = |b: &str| escapes(b, &notes, &|t| Ok(t == "agent-land"));
        assert_eq!(
            e("Dup: hc-8 decide, rerun_it\r\nBash: hc-8x run\nSplit: hc-1 a"),
            Ok(())
        );
        for id in ["hc-1", "hc-7", "hc-9", "ar-2", "bogus-1"] {
            assert!(
                e(&format!("Dup: {id} decide"))
                    .unwrap_err()
                    .contains("is not an open or started row"),
                "{id}"
            );
        }
        assert!(e("Bash: hc-8")
            .unwrap_err()
            .contains("lists nothing it covers"));
        assert_eq!(e("Bash: hc-3 fleet-bench"), Ok(()));
        assert!(e("Bash: hc-3 fleet-bench agent-land")
            .unwrap_err()
            .starts_with("Bash: hc-3 names agent-land, whose .local/bin entry is a Rust front"));
        assert_eq!(e("Dup: hc-3 agent-land"), Ok(()));
        assert!(
            escapes("Bash: hc-3 fleet-bench", &notes, &|_| Err("git: no".into()))
                .unwrap_err()
                .contains("git: no")
        );
        assert!(e("  Dup: hc-8 decide run rerun").unwrap_err().ends_with(
            "does not name run rerun: the row that owes the fix names each one its line lists"
        ));
        fs::remove_dir_all(&notes).unwrap();
    }
}
