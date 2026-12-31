//! `agent-core blind <verb>`: the mechanical steps of the blind-review skill
//! (`.claude/skills/research/blind-review/SKILL.md`). Snapshots live under
//! `~/.cache/blind-review/$CLAUDE_CODE_SESSION_ID/`, one folder per session.
//!
//! - `snapshot <repo> <rev>`: a history-free copy (`git archive`) of `<repo>` at `<rev>`, named by its
//!   sha alone; prints its path
//! - `audit <agent-id> [<live path>...]`: exit 1, naming each matched span, when the subagent's
//!   transcript read a plan, `~/.agent`, `~/.notes`, a live path or git history; else exit 0
//! - `clean`: delete this session's snapshots
//!
//! Exit 2 is a tool error (no session id, no such commit, a transcript that is missing or will not
//! parse, `HOME` unset): the audit never reads an unchecked transcript as clean. A bad call is the
//! usage error, as every `agent-core` group's.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{print_lines, usage};
use agent_core::session::{home, subagent_transcript_in};
use fleet_base::ere::{re_quote, Ere};
use fleet_base::json;

const FAIL: i32 = 2; // mechanism: the skill's exit contract, a tool error and never a verdict
const SHOWN: usize = 10; // mechanism: leaking calls printed, enough to judge a span without a flood
const BEFORE: usize = 80; // mechanism: characters of context before a matched span
const AFTER: usize = 40; // mechanism: characters of context after it
const USAGE: &str = "blind: snapshot <repo> <rev>, audit <agent-id> [<live path>...], or clean";

/// A verb's exit code and stdout lines, or the tool error for stderr.
type Out = Result<(i32, Vec<String>), String>;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let home = (!fleet_base::var("HOME").is_empty()).then(home);
    let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    verb(home.as_deref(), &sid, &a)
}

/// [`run`] with the home folder (`None` when `HOME` is unset) and the session id given.
fn verb(home: Option<&Path>, sid: &str, a: &[&str]) -> i32 {
    let root = || session_root(home, sid);
    let out = match a {
        ["snapshot", repo, rev] => root().and_then(|r| snapshot(&r, Path::new(repo), rev)),
        ["audit", id, live @ ..] => home
            .ok_or_else(|| "HOME is not set".to_string())
            .and_then(|h| audit(h, id, live)),
        ["clean"] => root().and_then(|r| clean(&r)),
        _ => return usage(USAGE),
    };
    match out {
        Ok((code, lines)) => {
            print_lines(lines);
            code
        }
        Err(e) => {
            eprintln!("agent-core blind: {e}");
            FAIL
        }
    }
}

/// This session's snapshot folder. The id is a name, never a path: `clean` removes the folder.
fn session_root(home: Option<&Path>, sid: &str) -> Result<PathBuf, String> {
    let home = home.ok_or("HOME is not set")?;
    if sid.is_empty() || sid.contains('/') || sid.starts_with('.') {
        return Err(format!("not a session id: '{sid}'"));
    }
    Ok(home.join(".cache/blind-review").join(sid))
}

/// `<root>/src-<sha9>`, the tree of `rev` with no `.git`, its path the one line out. The name is the
/// sha alone, as a worktree's basename can name the very plan the blind agent must not see. A copy
/// made before is reused; a failed one leaves nothing behind. A rev is never an option (`--output=x`).
fn snapshot(root: &Path, repo: &Path, rev: &str) -> Out {
    let git = || {
        let mut c = Command::new("git");
        c.arg("-C").arg(repo);
        c
    };
    let spec = format!("{rev}^{{commit}}");
    let sha = Some(rev)
        .filter(|r| !r.starts_with('-'))
        .and_then(|_| {
            fleet_base::stdout_of(git().args(["rev-parse", "--verify", "--quiet", spec.as_str()]))
        })
        .filter(|s| s.len() >= 9)
        .ok_or_else(|| format!("no such commit: {rev}"))?;
    let dir = root.join(format!("src-{}", &sha[..9]));
    if !dir.is_dir() {
        let tmp = root.join(format!(".partial-{}", std::process::id()));
        let tar = tmp.with_extension("tar");
        let _ = fs::remove_dir_all(&tmp);
        let extracted = fs::create_dir_all(&tmp).is_ok()
            && fleet_base::succeeds(git().args(["archive", "-o"]).arg(&tar).arg(&sha))
            && fleet_base::succeeds(Command::new("tar").arg("-xf").arg(&tar).arg("-C").arg(&tmp));
        // A parallel call that made the same copy first wins the rename; its copy is as good.
        #[allow(
            clippy::disallowed_methods,
            reason = "moves the finished snapshot dir into place"
        )]
        let ok = extracted && (fs::rename(&tmp, &dir).is_ok() || dir.is_dir());
        let _ = fs::remove_file(&tar);
        if !ok {
            let _ = fs::remove_dir_all(&tmp);
            return Err(format!("archive failed for {sha} into {}", dir.display()));
        }
    }
    Ok((0, vec![dir.display().to_string()]))
}

fn clean(root: &Path) -> Out {
    match fs::remove_dir_all(root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", root.display()))
        }
        _ => Ok((0, vec![format!("removed {}", root.display())])),
    }
}

/// Each tool call of an assistant turn in a transcript, as `<tool> <input as compact JSON>` (jq's
/// `"\(.name) \(.input|tostring)"`); Err for a line that is not JSON.
fn tool_calls(text: &str) -> Result<Vec<String>, String> {
    let mut calls = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let row = json::parse(line).ok_or_else(|| format!("line {} is not JSON", n + 1))?;
        if row.str_at("type") == "assistant" {
            let content = row.dig(&["message", "content"]).items();
            for c in content.iter().filter(|c| c.str_at("type") == "tool_use") {
                calls.push(format!(
                    "{} {}",
                    c.at("name").text(),
                    c.at("input").to_json()
                ));
            }
        }
    }
    Ok(calls)
}

/// The ERE a forbidden call matches: a plans folder of any account, `~/.agent` and `~/.notes`, any
/// git verb that reads history (after any global options), and each live path, absolute or from `~`
/// or `$HOME`.
fn forbidden(home: &Path, live: &[&str]) -> String {
    // Any character no path name continues with (`;`, `)`, a JSON escape's `\`), so `~/.dotfiles`
    // never matches `~/.dotfiles-private`.
    let end = "([^[:alnum:]_.-]|$)";
    let h = re_quote(&home.to_string_lossy());
    let mut pat = format!(r#"\.claude[^/" ]*/plans|(~|\$HOME|{h})/\.(agent|notes){end}"#);
    pat += r"|(^|[^[:alnum:]_])git( +-[^ ]+( +[^- ][^ ]*)?)* +(log|show|blame|reflog|diff|rev-list|shortlog|whatchanged|cat-file)([^[:alnum:]_]|$)";
    for l in live {
        let given = match l.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                home.join(rest.trim_start_matches('/'))
            }
            _ => PathBuf::from(l),
        };
        // As given and with its links resolved, each also spelt from the home folder.
        let abs = std::path::absolute(&given).unwrap_or(given);
        for p in [abs.canonicalize().unwrap_or_else(|_| abs.clone()), abs] {
            let mut forms = vec![p.to_string_lossy().trim_end_matches('/').to_string()];
            if let Ok(rest) = p.strip_prefix(home) {
                forms.extend(["~", "$HOME"].map(|r| {
                    format!("{r}/{}", rest.display())
                        .trim_end_matches('/')
                        .to_string()
                }));
            }
            for f in forms {
                pat += &format!("|{}{end}", re_quote(&f));
            }
        }
    }
    pat
}

/// The verdict on subagent `id`'s transcript: exit 1 with up to [`SHOWN`] leaking calls, each its
/// tool and its first matched span in context, else exit 0 naming the file read.
fn audit(home: &Path, id: &str, live: &[&str]) -> Out {
    let f =
        subagent_transcript_in(home, id).ok_or_else(|| format!("no transcript for agent {id}"))?;
    let read = fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    let calls = tool_calls(&read).map_err(|e| format!("could not parse {}: {e}", f.display()))?;
    let pat = forbidden(home, live);
    let re = Ere::new(&pat);
    if !re.ok() {
        return Err(format!("bad audit pattern: {pat}"));
    }
    let hits: Vec<&String> = calls.iter().filter(|c| re.is_match(c)).collect();
    if hits.is_empty() {
        return Ok((0, vec![format!("clean: {}", f.display())]));
    }
    let mut out = vec![format!(
        "LEAK in {}: {} calls, first {SHOWN}:",
        f.display(),
        hits.len()
    )];
    for c in hits.into_iter().take(SHOWN) {
        out.push(format!(
            "{}: {}",
            c.split(' ').next().unwrap_or(c),
            span(&re, c)
        ));
    }
    Ok((1, out))
}

/// The first match in `call` with up to [`BEFORE`] characters before it and [`AFTER`] after: a
/// match can sit far past the call's start.
fn span(re: &Ere, call: &str) -> String {
    let Some((a, b)) = re.captures(call).and_then(|g| g[0]) else {
        return String::new();
    };
    let from = call[..a]
        .char_indices()
        .rev()
        .nth(BEFORE - 1)
        .map_or(0, |(i, _)| i);
    let to = call[b..]
        .char_indices()
        .nth(AFTER)
        .map_or(call.len(), |(i, _)| b + i);
    call[from..to].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git as fx;
    use fleet_base::test_util::{write, Scratch};

    fn code(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    /// The snapshot's path, from its one line out.
    fn snap(root: &Path, repo: &Path, rev: &str) -> Result<PathBuf, String> {
        snapshot(root, repo, rev).map(|(_, l)| PathBuf::from(&l[0]))
    }

    /// One assistant `Bash` call per command, as subagent `id`'s transcript under `home`.
    fn transcript(home: &Path, id: &str, cmds: &[&str]) {
        let rows: Vec<String> = cmds
            .iter()
            .map(|c| format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"Bash","input":{{"command":{}}}}}]}}}}"#, json::quote(c)))
            .collect();
        write(
            &home.join(format!(".claude-x/projects/p/s/subagents/agent-{id}.jsonl")),
            &(rows.join("\n") + "\n"),
        );
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bogus"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["snapshot", "r"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["audit"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["clean", "x"]), fleet_base::EX_USAGE);
    }

    #[test]
    fn the_exit_codes_are_the_skills_contract() {
        let home = Scratch::new("blind-codes");
        let v = |sid: &str, a: &[&str]| verb(Some(&home), sid, a);
        transcript(&home, "ok", &["ls /snap"]);
        transcript(&home, "leak", &["ls ~/.agent"]);
        assert_eq!(v("s", &["audit", "ok"]), 0);
        assert_eq!(v("s", &["audit", "leak"]), 1);
        assert_eq!(v("s", &["audit", "missing"]), FAIL);
        assert_eq!(v("s", &["snapshot", "/no/such/repo", "HEAD"]), FAIL);
        assert_eq!(v("", &["clean"]), FAIL, "no session id");
        assert_eq!(v("../x", &["clean"]), FAIL, "an id is never a path");
        assert_eq!(v("s", &["clean"]), 0);
        assert_eq!(verb(None, "s", &["audit", "ok"]), FAIL, "HOME unset");
        assert_eq!(verb(None, "s", &["clean"]), FAIL);
    }

    #[test]
    fn a_snapshot_is_the_tree_at_the_commit_with_no_git_and_a_neutral_name() {
        let s = Scratch::new("blind-snap");
        let repo = s.join("plan-x-repo");
        fs::create_dir_all(&repo).unwrap();
        fx(&repo, &["init", "-q"]);
        fs::write(repo.join("f"), "a\n").unwrap();
        fx(&repo, &["add", "f"]);
        fx(&repo, &["commit", "-qm", "one"]);
        let root = s.join("cache/test-session");
        let dir = snap(&root, &repo, "HEAD").unwrap();
        assert!(
            dir.starts_with(&root)
                && dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("src-")
        );
        assert!(dir.join("f").is_file() && !dir.join(".git").exists());
        assert!(!dir.to_string_lossy()[root.to_string_lossy().len()..].contains("plan-x"));
        assert_eq!(
            snap(&root, &repo, "HEAD").unwrap(),
            dir,
            "made once, reused"
        );
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            1,
            "no partial copy left"
        );
        let (rc, out) = clean(&root).unwrap();
        assert_eq!((rc, root.exists()), (0, false), "{out:?}");
        assert!(
            clean(&root).is_ok(),
            "a second clean finds nothing and is fine"
        );
    }

    #[test]
    fn a_bad_rev_fails_and_leaves_nothing_behind() {
        let s = Scratch::new("blind-badrev");
        let repo = s.join("r");
        fs::create_dir_all(&repo).unwrap();
        fx(&repo, &["init", "-q"]);
        let root = s.join("cache/test-session");
        assert!(snapshot(&root, &repo, "nope").is_err());
        assert!(
            snapshot(&root, &repo, "--output=x").is_err(),
            "a rev is never an option"
        );
        assert!(!root.exists() || fs::read_dir(&root).unwrap().next().is_none());
    }

    #[test]
    fn clean_calls_pass() {
        let home = Scratch::new("blind-clean");
        transcript(
            &home,
            "ok",
            &[
                "ls /snap/src",
                "rg -n foo /snap/src",
                "git -C /snap archive HEAD",
                "cat ~/.agentrc-not",
                "digit log",
            ],
        );
        let live = format!("{}/.dotfiles", home.display());
        let (rc, out) = audit(&home, "ok", &[live.as_str()]).unwrap();
        assert_eq!(rc, 0, "{out:?}");
        assert!(out[0].starts_with("clean: "));
    }

    #[test]
    fn each_forbidden_form_is_a_leak() {
        let home = Scratch::new("blind-leak");
        let h = home.display().to_string();
        for c in [
            "cat ~/.claude-max4/plans/x.md".to_string(),
            "ls ~/.agent".into(),
            "cd ~/.agent; ls plans".into(),
            "(cd ~/.notes)".into(),
            "cat \"$HOME/.agent\"".into(),
            "cd ~/.dotfiles\nls".into(),
            "ls $HOME/.agent/queue".into(),
            format!("cd {h}/.notes && cat a"),
            "git log --oneline".into(),
            "git -C /r log".into(),
            "git --no-pager show HEAD".into(),
            "git -c a=b blame f".into(),
            "cat ~/.dotfiles/CLAUDE.md".into(),
            format!("ls {h}/.dotfiles"),
        ] {
            transcript(&home, "leak", &["ls /snap", c.as_str()]);
            let (rc, out) = audit(&home, "leak", &["~/.dotfiles"]).unwrap();
            assert_eq!(rc, 1, "{c}: {out:?}");
            assert!(out[0].starts_with("LEAK in "), "{c}");
        }
    }

    #[test]
    fn a_leak_shows_its_tool_and_the_span_however_far_into_the_call() {
        let home = Scratch::new("blind-many");
        let pad = "x".repeat(300);
        let calls: Vec<String> = (1..=400)
            .map(|i| format!("echo {pad}; cat ~/.agent/plans/p{i}.md"))
            .collect();
        transcript(
            &home,
            "many",
            &calls.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let (rc, out) = audit(&home, "many", &[]).unwrap();
        assert_eq!(rc, 1);
        assert!(out[0].ends_with("400 calls, first 10:"), "{}", out[0]);
        assert_eq!(out.len(), 11);
        assert!(
            out[1].starts_with("Bash: ") && out[1].contains("cat ~/.agent/plans/p1.md"),
            "{}",
            out[1]
        );
        assert!(!out.join("\n").contains("p11.md"));
    }

    #[test]
    fn a_live_path_does_not_match_its_prefix_sibling_and_is_escaped() {
        let home = Scratch::new("blind-sib");
        transcript(&home, "sib", &["cat ~/.dotfiles-private/x"]);
        for live in [
            format!("{}/.dotfiles", home.display()),
            format!("{}/a+b(c)[d]", home.display()),
        ] {
            assert_eq!(
                audit(&home, "sib", &[live.as_str()]).unwrap().0,
                0,
                "{live}"
            );
        }
        transcript(&home, "var", &["cat $HOME/.dotfiles/x"]);
        assert_eq!(
            audit(&home, "var", &["~/.dotfiles"]).unwrap().0,
            1,
            "the $HOME spelling too"
        );
    }

    #[test]
    fn an_unreadable_transcript_or_an_unknown_agent_is_an_error_never_clean() {
        let home = Scratch::new("blind-bad");
        write(
            &home.join(".claude-x/projects/p/s/subagents/agent-bad.jsonl"),
            "{\"type\":\"assistant\",\"message\":{\"content\":[\n",
        );
        assert!(audit(&home, "bad", &[]).is_err());
        assert!(audit(&home, "missing", &[]).is_err());
    }
}
