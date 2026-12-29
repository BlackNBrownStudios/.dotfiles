//! agent-request: gather file:line notes while you browse a repo, then send them as one request
//! (`usage.txt`, printed by `--help`). This is the only writer of the repo's draft,
//! `~/.agent/requests/<project>/<repo>.md`; nvim and the hunk extension call it.
//! `send --queue` pipes the brief to `agent-queue add`; `send --session` types one `@<archive>` line
//! through `agent-panel send`, behind the one-pane guard `one_pane` (agent-voice's bash copy is
//! `.local/lib/agent-pane.sh`).

mod draft;

use crate::json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REQUEST_HELP: &str = include_str!("usage.txt");
/// agent-queue's exit for a request the board took: it waits on a board row.
const QUEUE_HELD: i32 = 5; // mechanism: agent-queue's exit code, its contract
/// agent-panel send's exit when the line is typed but Enter was not taken.
const UNSENT: i32 = 3; // mechanism: agent-panel's exit code, its contract

type R = Result<i32, i32>;
/// The `--flag value` pairs of a command line.
type Pairs<'a> = Vec<(&'a str, &'a str)>;

fn fail<T>(msg: impl std::fmt::Display) -> Result<T, i32> {
    eprintln!("agent-request: {msg}");
    Err(1)
}

struct Repo {
    root: String,
    project: String,
    draft: PathBuf,
    requests: PathBuf,
}

impl Repo {
    /// The repo containing `dir`: its toplevel, project and draft path.
    fn open(dir: &str) -> Result<Repo, i32> {
        let Some(root) = agent_core::forge::remote::git(dir, &["rev-parse", "--show-toplevel"])
            .filter(|r| !r.is_empty())
        else {
            return fail(format!("not in a git repo: {dir}"));
        };
        let requests = match agent_core::store_write_dir!("requests") {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return Err(2);
            }
        };
        let project = project_map::project_for_path(&root);
        let draft = requests.join(&project).join(format!("{}.md", base(&root)));
        Ok(Repo {
            root,
            project,
            draft,
            requests,
        })
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.draft).unwrap_or_default()
    }

    fn git(&self, args: &[&str]) -> String {
        agent_core::forge::remote::git(&self.root, args).unwrap_or_else(|| "?".into())
    }

    /// Writes the brief to sent/ and returns its path; the caller removes the draft once the send went.
    fn archive(&self) -> Result<PathBuf, i32> {
        let out = self.requests.join(&self.project).join("sent").join(format!(
            "{}-{}.md",
            base(&self.root),
            crate::clock::local_stamp(crate::clock::now())
        ));
        let brief = draft::brief(
            &self.root,
            &self.git(&["rev-parse", "--abbrev-ref", "HEAD"]),
            &self.git(&["rev-parse", "--short", "HEAD"]),
            &self.text(),
        );
        match std::fs::create_dir_all(out.parent().unwrap_or(Path::new(".")))
            .and_then(|()| std::fs::write(&out, brief))
        {
            Ok(()) => Ok(out),
            Err(e) => fail(format!("{}: {e}", out.display())),
        }
    }
}

fn base(p: &str) -> &str {
    p.rsplit('/').find(|s| !s.is_empty()).unwrap_or("")
}

/// `--flag value` pairs and the rest: each of `valued` takes the next word, `flags` stand alone,
/// `--` ends the options, and the first other word starts the rest.
fn opts<'a>(
    cmd: &str,
    args: &'a [String],
    valued: &[&str],
    flags: &[&str],
    stop_at_word: bool,
) -> Result<(Pairs<'a>, &'a [String]), i32> {
    let (mut got, mut i) = (Vec::new(), 0);
    while let Some(a) = args.get(i).map(String::as_str) {
        if a == "--" {
            return Ok((got, &args[i + 1..]));
        } else if flags.contains(&a) {
            got.push((a, ""));
            i += 1;
        } else if valued.contains(&a) {
            let Some(v) = args.get(i + 1) else {
                return fail(format!("{cmd}: {a} needs a value"));
            };
            got.push((a, v));
            i += 2;
        } else if stop_at_word && !a.starts_with('-') {
            break;
        } else if stop_at_word {
            return fail(format!("{cmd}: unknown option {a}"));
        } else {
            return fail(format!("{cmd}: unknown argument {a}"));
        }
    }
    Ok((got, &args[i..]))
}

fn get<'a>(got: &[(&str, &'a str)], k: &str) -> Option<&'a str> {
    got.iter().rev().find(|(f, _)| *f == k).map(|(_, v)| *v)
}

fn dir_of(got: &[(&str, &str)]) -> String {
    get(got, "--dir").map_or_else(
        || {
            std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default()
        },
        String::from,
    )
}

/// The end line `--end` keeps: none when it is not past `line`. Either not a number is the refusal.
fn span<'a>(line: &str, end: Option<&'a str>) -> Result<Option<&'a str>, String> {
    let num = |s: &str| {
        s.parse::<u64>()
            .ok()
            .filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
    };
    let Some(from) = num(line) else {
        return Err(format!("add: --line must be a number, got '{line}'"));
    };
    let end = end.filter(|e| !e.is_empty());
    if let Some(e) = end.filter(|e| num(e).is_none()) {
        return Err(format!("add: --end must be a number, got '{e}'"));
    }
    Ok(end.filter(|e| num(e).is_some_and(|e| e > from)))
}

/// `path` relative to the repo root, resolved through symlinks; a file not yet written resolves
/// through its directory. None when it is outside the root.
fn repo_rel(path: &str, root: &str) -> Option<String> {
    let p = Path::new(path);
    let real = p
        .canonicalize()
        .ok()
        .or_else(|| Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?)))?;
    real.strip_prefix(root)
        .ok()
        .map(|r| r.to_string_lossy().into_owned())
}

fn cmd_add(args: &[String]) -> R {
    let (o, rest) = opts(
        "add",
        args,
        &["--file", "--line", "--end", "--id", "--dir"],
        &[],
        true,
    )?;
    let text = crate::store::text::oneline(&rest.join(" "));
    let (file, line) = (
        get(&o, "--file").unwrap_or(""),
        get(&o, "--line").unwrap_or(""),
    );
    if file.is_empty() || text.is_empty() {
        return fail("add: needs --file, --line and a note");
    }
    let end = match span(line, get(&o, "--end")) {
        Ok(end) => end,
        Err(why) => return fail(why),
    };
    let id = get(&o, "--id").filter(|i| !i.is_empty());
    let path = if file.starts_with('/') {
        file.to_string()
    } else {
        format!("{}/{file}", dir_of(&o))
    };
    let parent = Path::new(&path)
        .parent()
        .map_or(".".into(), |p| p.to_string_lossy().into_owned());
    let repo = Repo::open(&parent)?;
    let Some(rel) = repo_rel(&path, &repo.root) else {
        return fail(format!("add: {path} is outside {}", repo.root));
    };
    let draft = repo.text();
    if id.is_some_and(|i| draft.contains(&format!("<!-- id:{i} -->"))) {
        println!("already in the request: {rel}:{line}");
        return Ok(0);
    }
    let src = std::fs::read(Path::new(&repo.root).join(&rel))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let mut add = if draft.is_empty() && !repo.draft.exists() {
        format!("# Request: {}\n\n", repo.root)
    } else {
        String::new()
    };
    add += &draft::entry(&rel, line, end, &text, id, src.as_deref());
    let wrote = std::fs::create_dir_all(repo.draft.parent().unwrap_or(Path::new(".")))
        .and_then(|()| agent_core::files::append(&repo.draft, &add));
    if let Err(e) = wrote {
        return fail(format!("{}: {e}", repo.draft.display()));
    }
    println!(
        "noted {rel}:{line} ({} in the request)",
        draft::count(&repo.text())
    );
    Ok(0)
}

fn cmd_list(args: &[String]) -> R {
    let (o, _) = opts("list", args, &["--dir"], &["--json"], false)?;
    let repo = Repo::open(&dir_of(&o))?;
    let draft = repo.text();
    if get(&o, "--json").is_some() {
        println!("{}", draft::list_json(&repo.root, &draft));
    } else {
        print!("{}", draft::list_text(&repo.root, &draft));
    }
    Ok(0)
}

/// The one-pane guard: the `agent-panel list --json` rows (one JSON object a line) that sit in `where_`
/// name the one pane to type into. Errs with the exit and what to print: stderr says why, stdout lists
/// `pane<TAB>target<TAB>doing` when there are several. A session in a dialog is refused too, since a
/// line typed there answers the dialog.
fn one_pane(where_: &str, rows: &[Value]) -> Result<String, (String, String)> {
    let no = |why: String, list: String| Err((format!("agent-request: {why}\n"), list));
    match rows {
        [] => no(format!("no live Claude session in {where_}"), String::new()),
        [r] if r.str_at("status") == "waiting" => no(
            format!("the session in {where_} is in a dialog; answer it, then send again"),
            String::new(),
        ),
        [r] => Ok(r.str_at("pane").to_string()),
        _ => {
            let list = rows
                .iter()
                .map(|r| {
                    format!(
                        "{}\t{}\t{}\n",
                        json::tsv_escape(r.str_at("pane")),
                        json::tsv_escape(r.str_at("target")),
                        json::tsv_escape(r.str_at("doing"))
                    )
                })
                .collect();
            no(
                format!("{} Claude sessions in {where_}; pick one", rows.len()),
                list,
            )
        }
    }
}

/// Live sessions whose cwd is `root` or under it.
fn panes_in(root: &str) -> Vec<Value> {
    let (rc, out) = crate::code_and_out(Command::new("agent-panel").args(["list", "--json"]));
    let under = format!("{root}/");
    let ours = |r: &Value| r.str_at("cwd") == root || r.str_at("cwd").starts_with(&under);
    if rc != 0 {
        vec![]
    } else {
        json::values(&out).into_iter().filter(ours).collect()
    }
}

fn cmd_send(args: &[String]) -> R {
    let (o, _) = opts(
        "send",
        args,
        &["--title", "--pane", "--dir"],
        &["--queue", "--session"],
        false,
    )?;
    let queue = get(&o, "--queue").is_some();
    if !queue && get(&o, "--session").is_none() {
        return fail("send: --queue or --session");
    }
    let repo = Repo::open(&dir_of(&o))?;
    let n = draft::count(&repo.text());
    if n == 0 {
        return fail(format!("send: no notes in the request for {}", repo.root));
    }
    if queue {
        send_queue(&o, &repo, n)
    } else {
        send_pane(&o, &repo, n)
    }
}

/// `send --queue`: the brief goes to agent-queue as a human request; the draft is archived.
fn send_queue(o: &Pairs, repo: &Repo, n: usize) -> R {
    let brief = draft::brief(
        &repo.root,
        &repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]),
        &repo.git(&["rev-parse", "--short", "HEAD"]),
        &repo.text(),
    );
    let title = get(o, "--title")
        .filter(|t| !t.is_empty())
        .map_or_else(|| format!("{}: {n} notes", base(&repo.root)), String::from);
    let mut cmd = Command::new("agent-queue");
    cmd.args([
        "add",
        "--project",
        &repo.project,
        "--from",
        "human",
        "--want",
        "request",
        "--title",
        &crate::store::text::oneline(&title),
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    let ran = crate::spawn(&mut cmd).and_then(|mut c| {
        if let Some(mut w) = c.stdin.take() {
            let _ = std::io::Write::write_all(&mut w, brief.as_bytes());
        }
        c.wait_with_output()
    });
    let (rc, out) = ran.map_or((127, String::new()), |o| {
        (
            crate::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string(),
        )
    });
    if rc != 0 && rc != QUEUE_HELD {
        return fail("send: agent-queue add failed; the draft is kept");
    }
    repo.archive()?;
    let _ = std::fs::remove_file(&repo.draft);
    println!(
        "{}",
        if rc == QUEUE_HELD {
            "the board took the request: it waits on a board row, which dispatch promotes and starts as slots open"
        } else {
            &out
        }
    );
    Ok(0)
}

/// `send --session`: one line naming the archived notes is typed into the session's pane.
fn send_pane(o: &Pairs, repo: &Repo, n: usize) -> R {
    let pane = match get(o, "--pane").filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None => match one_pane(&repo.root, &panes_in(&repo.root)) {
            Ok(p) => p,
            Err((why, list)) => {
                eprint!("{why}");
                print!("{list}");
                return Ok(2);
            }
        },
    };
    let sent = repo.archive()?;
    let line = format!(
        "My notes from a pass over this repo ({n}): @{} - fold them into what we are doing.",
        sent.display()
    );
    let rc = crate::status(Command::new("agent-panel").args(["send", "--pane", &pane, &line]))
        .map_or(127, crate::rc_of);
    match rc {
        0 => println!("sent {n} notes to {pane}"),
        UNSENT => eprintln!("agent-request: the line is in {pane}'s input box; press Enter there"),
        _ => {
            let _ = std::fs::remove_file(&sent);
            return fail(format!(
                "send: agent-panel send failed ({rc}); the draft is kept"
            ));
        }
    }
    let _ = std::fs::remove_file(&repo.draft);
    Ok(if rc == UNSENT { UNSENT } else { 0 })
}

/// `clear` and `path` read only a leading `--dir D`.
fn cmd_draft(cmd: &str, args: &[String]) -> R {
    let dir = if args.first().is_some_and(|a| a == "--dir") {
        args.get(1)
            .cloned()
            .map_or_else(|| fail("--dir needs a value"), Ok)?
    } else {
        dir_of(&[])
    };
    let repo = Repo::open(&dir)?;
    if cmd == "clear" {
        let _ = std::fs::remove_file(&repo.draft);
        println!("cleared");
    } else {
        println!("{}", repo.draft.display());
    }
    Ok(0)
}

pub fn main(args: &[String]) -> i32 {
    let cmd = args.first().map_or("", String::as_str);
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "add" => cmd_add(rest),
        "list" => cmd_list(rest),
        "send" => cmd_send(rest),
        "clear" | "path" => cmd_draft(cmd, rest),
        "-h" | "--help" | "help" | "" => {
            print!("{REQUEST_HELP}");
            Ok(0)
        }
        _ => fail(format!("unknown command '{cmd}' (see --help)")),
    }
    .unwrap_or_else(|c| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cwd: &str, pane: &str, status: &str) -> Value {
        json::parse(&format!(
            r#"{{"cwd":"{cwd}","pane":"{pane}","target":"hub/x:1","doing":"","status":"{status}"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn one_pane_wants_exactly_one_idle_session() {
        assert_eq!(
            one_pane("/r", &[row("/r", "hub/%7", "idle")]),
            Ok("hub/%7".into())
        );
        let (why, list) = one_pane("/r", &[]).unwrap_err();
        assert_eq!(
            (why.as_str(), list.as_str()),
            ("agent-request: no live Claude session in /r\n", "")
        );
        let (why, list) = one_pane(
            "/r",
            &[row("/r", "hub/%7", "idle"), row("/r/c", "hub/%8", "idle")],
        )
        .unwrap_err();
        assert!(why.contains("2 Claude sessions in /r; pick one"));
        assert_eq!(list, "hub/%7\thub/x:1\t\nhub/%8\thub/x:1\t\n");
        assert!(one_pane("/r", &[row("/r", "hub/%7", "waiting")])
            .unwrap_err()
            .0
            .contains("is in a dialog"));
    }

    #[test]
    fn opts_split_flags_from_the_note_words() {
        let a: Vec<String> = ["--file", "f", "--", "--odd", "note"]
            .map(String::from)
            .to_vec();
        let (o, rest) = opts("add", &a, &["--file"], &[], true).unwrap();
        assert_eq!(
            (get(&o, "--file"), rest.join(" ")),
            (Some("f"), "--odd note".into())
        );
        let a: Vec<String> = ["--file", "f", "words", "--x"].map(String::from).to_vec();
        assert_eq!(opts("add", &a, &["--file"], &[], true).unwrap().1.len(), 2);
        assert!(opts("add", &["--bad".to_string()], &[], &[], true).is_err());
    }
}
