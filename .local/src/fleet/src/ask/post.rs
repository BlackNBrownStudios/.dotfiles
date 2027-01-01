//! `agent-ask post [flags] <question>`: file one ask for the human. The checks that refuse a post
//! (its form, its options, one open ask per session, a check that already passes, a `--set` the
//! settings refuse), the blocker an ask shares with every session that hits the same human-only
//! action, the new ask file, the guard on work the human asked for, the judge's first pass, and
//! the delivery: the id on stdout, the card in an attended pane, or the answer with `--wait`.

use super::due::Out;
use super::sys::{self, run, Env, Opt};
use super::view::{render_ask, Facts, Look};
use super::{
    check, delay, due, floor, heldwait, judge, options, route, scope, EX_BAD_CALL, EX_MISSING,
};
use crate::store::set;
use crate::store::text::oneline;
use agent_core::asks::{self, Ask, Scope};
use fleet_base::var;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The judge step's "go on": the ask is still the human's, so deliver it.
const GO_ON: i32 = 10; // mechanism: the bash post's continue code
/// How often `--wait` reads the ask.
// mechanism: an answer is a write by another process and nothing signals a waiting poster, so the
// wait samples the file.
const WAIT_POLL: Duration = Duration::from_secs(5);
/// Tries at a fresh 6-character id before the post gives up.
const ID_TRIES: usize = 100; // mechanism: mktemp's retry on a taken name
const ID_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

type Res<T> = Result<T, i32>;

/// A refusal: its words on stderr, its exit.
fn no<T>(msg: &str, rc: i32) -> Res<T> {
    eprintln!("{msg}");
    Err(rc)
}

#[derive(Default)]
struct Post {
    project: String,
    profile: String,
    session: String,
    agent: String,
    task: String,
    kind: String,
    options: String,
    option_notes: String,
    recommend: String,
    /// --no-recommend: why a session's ask with options names no pick, `taste` or `knowledge`.
    no_recommend: String,
    why: String,
    resume: String,
    context: String,
    audit_of: String,
    check: String,
    sets: String,
    blocker: String,
    /// The blocker came from human-actions.conf's wording match, not --blocker.
    blocker_derived: bool,
    previews: String,
    /// --file-answer: the asker reads no answer, so one given at post goes out through delivery.
    file_answer: bool,
    wait: bool,
    question: String,
    owner: String,
}

/// `<owner/repo>:<cause>`, as the bash glob `?*/?*:?*` reads it.
fn blocker_shaped(b: &str) -> bool {
    let c: Vec<char> = b.chars().collect();
    let n = c.len();
    (1..n).any(|i| c[i] == '/' && (i + 2..n.saturating_sub(1)).any(|j| c[j] == ':'))
}

/// A blocker as one key: lower case, blanks as dashes, a GitHub URL as `owner/repo`, no `.git`
/// or trailing slash before the cause.
pub(crate) fn blocker_key(raw: &str) -> String {
    let mut k: String = oneline(raw)
        .chars()
        .map(|c| {
            if c == ' ' {
                '-'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    for pre in [
        "https://www.github.com/",
        "http://www.github.com/",
        "https://github.com/",
        "http://github.com/",
        "www.github.com/",
        "github.com/",
        "git@github.com:",
    ] {
        if let Some(rest) = k.strip_prefix(pre) {
            k = rest.to_string();
            break;
        }
    }
    if let Some(c) = k.find(':') {
        let head = k[..c].trim_end_matches('/');
        k = format!("{head}{}", &k[c..]);
    }
    if let Some(g) = k.find(".git:") {
        k.replace_range(g..g + 5, ":");
    }
    k
}

/// The `Post` field a flag that takes one plain value fills; none for any other flag.
fn slot<'a>(p: &'a mut Post, flag: &str) -> Option<&'a mut String> {
    Some(match flag {
        "--project" => &mut p.project,
        "--profile" => &mut p.profile,
        "--session" => &mut p.session,
        "--agent" => &mut p.agent,
        "--task" => &mut p.task,
        "--kind" => &mut p.kind,
        "--options" => &mut p.options,
        "--recommend" => &mut p.recommend,
        "--no-recommend" => &mut p.no_recommend,
        "--why" => &mut p.why,
        "--resume" => &mut p.resume,
        "--context" => &mut p.context,
        "--audit-of" => &mut p.audit_of,
        "--check" => &mut p.check,
        "--set" => &mut p.sets,
        _ => return None,
    })
}

/// A `--preview` file's real path: it must exist, and its path may not hold a `|`, tab or newline
/// (the field joins paths with `|`).
fn preview(f: &str) -> Res<String> {
    let real = (!f.contains(['|', '\t', '\n']) && Path::new(f).is_file())
        .then(|| fs::canonicalize(f).ok())
        .flatten();
    match real {
        Some(r) => Ok(r.to_string_lossy().into_owned()),
        None => no(
            &format!("agent-ask post: no preview file {f} (or its path has a |, tab or newline)"),
            EX_BAD_CALL,
        ),
    }
}

fn parse(words: &[String]) -> Res<Post> {
    let mut p = Post {
        kind: "question".into(),
        ..Post::default()
    };
    let mut i = 0;
    while i < words.len() {
        let flag = words[i].as_str();
        let value = || match words.get(i + 1) {
            Some(v) => Ok(v.clone()),
            None => no(
                &format!("agent-ask post: {flag} needs a value"),
                EX_BAD_CALL,
            ),
        };
        if let Some(slot) = slot(&mut p, flag) {
            *slot = value()?;
            i += 2;
            continue;
        }
        match flag {
            "--blocker" => {
                p.blocker = blocker_key(&value()?);
                if !blocker_shaped(&p.blocker) {
                    return no("agent-ask post: --blocker is <owner/repo>:<cause>, e.g. kblack0610/.dotfiles-private:billing", EX_BAD_CALL);
                }
                i += 2;
            }
            "--preview" => {
                let real = preview(words.get(i + 1).map_or("", String::as_str))?;
                if !p.previews.is_empty() {
                    p.previews.push('|');
                }
                p.previews.push_str(&real);
                i += 2;
            }
            "--wait" => {
                p.wait = true;
                i += 1;
            }
            "--file-answer" => {
                p.file_answer = true;
                i += 1;
            }
            "--" => {
                p.question = words[i + 1..].join(" ");
                break;
            }
            f if f.starts_with('-') => {
                return no(&format!("agent-ask post: unknown flag {f}"), EX_BAD_CALL);
            }
            _ => {
                p.question = words[i..].join(" ");
                break;
            }
        }
    }
    Ok(p)
}

// gate: aa-question-form
/// One line ending in `?`, at most AGENT_ASK_QUESTION_MAX characters.
fn question_form(q: &str, max: usize) -> Res<()> {
    let n = q.chars().count();
    if q.ends_with('?') && n <= max {
        return Ok(());
    }
    no(&format!("agent-ask post: the question is one line ending in '?', at most {max} characters (this one is {n}). Put the background in --context \"...\", what each option does in --options 'slug=meaning|slug=meaning', and why you recommend one in --why \"...\"."), EX_BAD_CALL)
}

/// A resume that names one of our commands is written `run: <command>`, or ask-resume would hand
/// it to a model as a prompt.
fn resume_form(resume: &str, bin: &str) -> Res<()> {
    let first = resume.split(char::is_whitespace).next().unwrap_or("");
    if resume.starts_with("run:") || first.is_empty() || first.contains('/') {
        return Ok(());
    }
    let ours = ["fleet-", "agent-", "ask-"]
        .iter()
        .any(|p| first.starts_with(p))
        && Path::new(bin).join(first).is_file();
    if !ours {
        return Ok(());
    }
    no(&format!("agent-ask post: --resume '{resume}' is a command, so ask-resume would hand it to a model as a prompt. Write it 'run: {resume}' to run it as one. A queue item that waits on this ask restarts when it is answered, with no resume; a 'start --item <slug>' of a requeued item is pointed at the live item of its row when it runs."), EX_BAD_CALL)
}

/// `slug=meaning` options: the slugs stay in `options`, the meanings go pipe-aligned into
/// `option_notes`. Every option carries its meaning: a bare label is what the judge defers on
/// and what the human cannot weigh from a board.
fn split_options(raw: &str) -> Res<(String, String)> {
    match options::option_pairs(raw) {
        Ok(pairs) => {
            let (slugs, notes): (Vec<String>, Vec<String>) = pairs.into_iter().unzip();
            Ok((slugs.join("|"), notes.join("|")))
        }
        Err(bare) => no(&format!("agent-ask post: every option needs its meaning, --options 'slug=what it does|slug=what it does' (no meaning: {bare})."), EX_BAD_CALL),
    }
}

/// A line with each `"..."` pair taken out.
fn unquote(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(q) = rest.find('"') {
        let Some(end) = rest[q + 1..].find('"') else {
            break;
        };
        out.push_str(&rest[..q]);
        rest = &rest[q + 1 + end + 1..];
    }
    out.push_str(rest);
    out
}

/// A matched term as the reader names it: a flag without what led it, a code span without its
/// backticks.
fn term_of(m: &str) -> String {
    let lead = m.find(['-', '`']);
    let m = match lead {
        Some(i) if m[i..].starts_with("--") => &m[i..],
        _ => m,
    };
    match m.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        Some(inner) => inner.to_string(),
        None => m.to_string(),
    }
}

/// The session terms (code spans, camelCase, dotted and snake names, flags, ticket ids) of
/// `texts` that `ctx` never names as a word.
fn undefined_terms(ctx: &str, texts: &[&String]) -> Vec<String> {
    let input: String = texts
        .iter()
        .flat_map(|t| t.split('\n'))
        .map(|l| unquote(l) + "\n")
        .collect();
    let r = run(
        &[
            "grep",
            "-oE",
            "-e",
            "`[^`]+`",
            "-e",
            r"\b[a-z][a-z0-9]+[A-Z][a-z][A-Za-z0-9]*\b",
            "-e",
            r"\b[A-Za-z_][A-Za-z0-9_-]+(\.[A-Za-z_][A-Za-z0-9_-]+)+",
            "-e",
            r"\b[A-Za-z][A-Za-z0-9]*(_[A-Za-z0-9]+)+\b",
            "-e",
            "(^|[^A-Za-z0-9-])--[a-z][a-z0-9-]*",
            "-e",
            r"\b[a-z]{2,5}-[0-9]{2,}\b",
        ],
        &Opt {
            stdin: Some(&input),
            ..Opt::quiet()
        },
    );
    let hay: Vec<char> = ctx.chars().collect();
    let mut seen: Vec<String> = Vec::new();
    for m in r.out.lines() {
        let t = term_of(m);
        if seen.contains(&t) {
            continue;
        }
        seen.push(t);
    }
    seen.into_iter()
        .filter(|t| {
            let w: Vec<char> = t.chars().collect();
            !asks::word_in(&w, &hay)
        })
        .collect()
}

/// A term the human reads before the context (the question, each option's meaning, the why) that
/// --context never names is a warning, not a refusal (the human released that gate, 2026-11-22:
/// it refused 318 posts).
fn warn_undefined(p: &Post) {
    let notes = p.option_notes.replace('|', " ");
    let undefined = undefined_terms(&p.context, &[&p.question, &notes, &p.why]);
    if !undefined.is_empty() {
        eprintln!("agent-ask post: warning: the human reads this ask cold, and its session terms ({}) are not defined: open --context with one plain-words line naming each and saying what it is and why it matters to them, or say it in plain words instead.", undefined.join(", "));
    }
}

/// `text` matches the extended regex `re` (grep -E, `-i` with `ci`).
fn grep_e(re: &str, text: &str, ci: bool) -> bool {
    let flags = if ci { "-qiE" } else { "-qE" };
    run(
        &["grep", flags, "--", re],
        &Opt {
            stdin: Some(text),
            ..Opt::silent()
        },
    )
    .ok()
}

/// An ask that says the gh login is gone: a `gh:auth` blocker, or words that say so.
fn gh_login_ask(question: &str, blocker: &str) -> bool {
    blocker.ends_with("/gh:auth")
        || grep_e(
            r"you (please )?run gh auth login|(^|[^a-z])(gh|github)([^a-z][^.?]{0,40})?((signed|logged) out|lost (its|the) login)|(signed|logged) out of (gh|github)",
            &unquote(&question.to_ascii_lowercase()),
            false,
        )
}

/// The human-only action the ask is about, from AGENT_ASK_ACTIONS_CONF (`key=regex` rows): one
/// row matches `text`, and `floortext` asks to drop no work the human asked for. A given blocker
/// stands; a resume, an audit or an approval derives none.
fn derive_blocker(env: &Env, p: &Post, text: &str, floortext: &str) -> String {
    let conf = env.ctx.s("AGENT_ASK_ACTIONS_CONF");
    if !p.blocker.is_empty()
        || !p.resume.is_empty()
        || !p.audit_of.is_empty()
        || p.kind == "approval"
    {
        return p.blocker.clone();
    }
    let Ok(rows) = fs::read_to_string(conf) else {
        return String::new();
    };
    let keys: Vec<&str> = rows
        .lines()
        .filter(|r| !r.is_empty() && !r.starts_with('#'))
        .filter(|r| grep_e(r.split_once('=').map_or(*r, |(_, re)| re), text, true))
        .map(|r| r.split_once('=').map_or(r, |(k, _)| k))
        .collect();
    match keys.as_slice() {
        [k] if floor::human_floor(env, floortext, None, None).is_none() => (*k).to_string(),
        _ => String::new(),
    }
}

/// An ask from inside tmux names its tmux session unless told otherwise: a label for people.
fn session_name(given: &str) -> String {
    if !given.is_empty() || var("TMUX").is_empty() {
        return given.to_string();
    }
    let pane = var("TMUX_PANE");
    let mut w = vec!["tmux", "display-message", "-p"];
    if !pane.is_empty() {
        w.extend(["-t", pane.as_str()]);
    }
    w.push("#{session_name}");
    run(&w, &Opt::quiet())
        .out
        .trim_end_matches('\n')
        .to_string()
}

/// The ask files that hold the exact line `line`, in name order.
fn files_with(env: &Env, line: &str) -> Vec<PathBuf> {
    let mut fs_: Vec<PathBuf> = asks::files(&env.root, Scope::All)
        .into_iter()
        .filter(|f| {
            fs::read(f).is_ok_and(|b| String::from_utf8_lossy(&b).lines().any(|l| l == line))
        })
        .collect();
    fs_.sort();
    fs_
}

/// The characters an ask's question may hold when AGENT_ASK_QUESTION_MAX sets no other number.
pub const QUESTION_MAX: usize = 150; // limit(size): a question is read on a phone; no work waits on it

/// How the refusal of a session's second open ask starts; the open ask's id and question follow.
pub const HOLDS_ONE: &str = "agent-ask post: this session already has pending ask ";

/// One open question per session: a pending ask of this session (that no queue item waits on)
/// refuses the post, unless both share no blocker... the same blocker joins it instead.
fn one_per_session(env: &Env, owner: &str, blocker: &str) -> Res<()> {
    if owner.is_empty() {
        return Ok(());
    }
    for f in files_with(env, &format!("claude_session: {owner}")) {
        let a = env.ask(&f);
        if a.get("status") != "pending" {
            continue;
        }
        let mine = agent_core::paths::file_stem(&f);
        if env.queue().waits(&mine) {
            continue;
        }
        let b = a.get("blocker");
        if !b.is_empty() && (blocker.is_empty() || b == blocker) {
            continue;
        }
        eprintln!("{HOLDS_ONE}{mine}: \"{}\"", a.get("question"));
        return no(&format!("One open question per session. Fold this decision into that one: agent-ask drop {mine} superseded, then post one question that covers both (several decisions -> options like 'take-all=<each recommendation>|one-by-one=go through them here', the per-decision detail in --context). If {mine} is moot, drop it and post this one."), EX_BAD_CALL);
    }
    Ok(())
}

/// question, gate or approval; an ask that would take work the human asked for off the queue is
/// an approval.
fn kind_floor(env: &Env, kind: &str, text: &str) -> Res<String> {
    let kind = if matches!(kind, "question" | "gate" | "approval") {
        kind
    } else {
        "question"
    };
    if kind == "approval" {
        return Ok(kind.into());
    }
    match floor::human_floor(env, text, None, None) {
        Some(floor) => {
            eprintln!("agent-ask post: the ask {floor}, so it is an approval for the human");
            Ok("approval".into())
        }
        None => Ok(kind.into()),
    }
}

fn check_recommend(options: &str, recommend: &str, why: &str) -> Res<()> {
    if !recommend.is_empty() && !options.split('|').any(|o| o == recommend) {
        return no(
            &format!("agent-ask post: --recommend '{recommend}' is not one of '{options}'"),
            EX_BAD_CALL,
        );
    }
    if !why.is_empty() && recommend.is_empty() {
        return no("agent-ask post: --why says why the --recommend option is the one; give --recommend too", EX_BAD_CALL);
    }
    Ok(())
}

/// What `--no-recommend` may say: a choice only the human's taste or a fact only they hold settles.
const NO_RECOMMEND: [&str; 2] = ["taste", "knowledge"];

/// A session's question or gate with options names its pick (`--recommend`), so the judge, the
/// daily batch's `--take` and a reply of "go with your rec" can settle it; only a taste or
/// knowledge question is left open, said with `--no-recommend` (a `--recommend` beside it wins). An approval is never taken by its
/// recommendation (`batch_take`), and a question with no options has no pick to name.
fn session_recommend(p: &Post) -> Res<()> {
    if !p.no_recommend.is_empty() && !NO_RECOMMEND.contains(&p.no_recommend.as_str()) {
        return no(
            &format!(
                "agent-ask post: --no-recommend is one of {} (this is '{}')",
                NO_RECOMMEND.join(" "),
                p.no_recommend
            ),
            EX_BAD_CALL,
        );
    }
    let open = p.owner.is_empty()
        || p.kind == "approval"
        || p.options.is_empty()
        || !p.recommend.is_empty()
        || !p.no_recommend.is_empty();
    if open {
        return Ok(());
    }
    no("agent-ask post: no ask filed: it has options (a gate's default approve|hold counts) and no --recommend, so neither the judge nor the daily batch can settle it and the human answers it one reply at a time. Name the option you would pick with --recommend <option> --why \"<one sentence>\". Only a choice of the human's taste or a fact only they hold goes without one: --no-recommend taste|knowledge.", EX_BAD_CALL)
}

/// A session's approval names why it is the human's: a `capability: <key>` of its context that is
/// a key of the human-only table (capabilities.md) or a go hard gate (`HARD_GATES`). The table
/// unreadable counts as named, as `route::capability_unkeyed` reads it, so a moved doc cannot keep
/// a human-only act from the human.
fn names_human_act(env: &Env, context: &str) -> bool {
    let keys = route::keys_of(env);
    let gates: Vec<&str> = env.ctx.s("HARD_GATES").split_whitespace().collect();
    keys.is_empty()
        || route::named_capabilities(context)
            .iter()
            .any(|k| keys.contains(k) || gates.contains(&k.as_str()))
}

/// An approval goes to the human with no judge, so a session files one only for an act that is
/// theirs alone (capabilities.md's human-only table, or a go hard gate) and names it; any other
/// is a gate, which the judge settles. The consent gate's own ask (`consent::asks_for_one`), an
/// audit (the human's review of the judge) and an approval the human floor raised keep theirs.
fn session_approval(env: &Env, p: &Post, raised: bool) -> Res<()> {
    if p.owner.is_empty() || p.kind != "approval" || raised || !p.audit_of.is_empty() {
        return Ok(());
    }
    let stored = Ask::parse(&format!(
        "kind: approval\ncontext: {}\n",
        oneline(&p.context)
    ));
    if super::consent::asks_for_one(&stored) || names_human_act(env, &p.context) {
        return Ok(());
    }
    let gates = env.ctx.s("HARD_GATES");
    let keys = route::keys_of(env).join(" ");
    no(&format!("agent-ask post: no ask filed: an approval goes to the human with no judge, so it is only for an act that is theirs alone, named on a line of its own in --context: capability: <key>, a key of the human-only table of {} ({keys}) or a go hard gate ({gates}). Anything else is a gate: post it --kind gate with --recommend, and the judge settles it or sends it on.", env.ctx.s("AGENT_ASK_CAPABILITIES_DOC")), EX_BAD_CALL)
}

/// A gate that only waits on a machine is refused, with a check or without one (`heldwait`).
fn machine_wait(p: &Post) -> Res<()> {
    let wait = heldwait::Wait {
        kind: &p.kind,
        options: &p.options,
        question: &p.question,
        context: &p.context,
        blocker: &p.blocker,
        check: &p.check,
    };
    match wait.belongs() {
        Some(home) => no(
            &format!("agent-ask post: this asks the human nothing, it waits on a machine. That wait is {home}. If only the human can end it, ask them for that act."),
            EX_BAD_CALL,
        ),
        None => Ok(()),
    }
}

/// `--check`: a command whose pass settles the ask. A gh-login ask gets the login check unasked.
/// It is one line, only on a question or gate, and must fail now.
fn post_check(env: &Env, p: &mut Post) -> Res<()> {
    if p.check.is_empty()
        && p.kind != "approval"
        && p.audit_of.is_empty()
        && gh_login_ask(&p.question, &p.blocker)
    {
        p.check = env.ctx.s("GH_CHECK").to_string();
    }
    if p.check.is_empty() {
        return Ok(());
    }
    if p.check.contains('\n') {
        return no(
            "agent-ask post: --check is one line, run with bash -c",
            EX_BAD_CALL,
        );
    }
    if p.kind == "approval" || !p.audit_of.is_empty() {
        return no("agent-ask post: --check settles a question or gate; an approval and an audit are the human's own review", EX_BAD_CALL);
    }
    let host = env.ctx.s("FLEET_HOST");
    if check::passes(env, host, &p.check) {
        return no(&format!("agent-ask post: its check passes on {host} ({}), so what it asks for is done already and the ask would wait on nothing. Rerun the step that failed; if it still fails, the cause is something else, so find it and ask about that.", p.check), EX_BAD_CALL);
    }
    Ok(())
}

/// The setting keys `check` reads with `settings get <key>`.
fn settings_read(check: &str) -> Vec<String> {
    let c: Vec<char> = check.chars().collect();
    let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-');
    let not_key =
        |ch: char| ch.is_whitespace() || matches!(ch, ']' | '\'' | '"' | '|' | ';' | '&' | ')');
    let at = |i: usize, s: &str| {
        s.chars()
            .enumerate()
            .all(|(k, ch)| c.get(i + k) == Some(&ch))
    };
    let blanks = |mut i: usize| {
        let from = i;
        while c.get(i).is_some_and(|ch| ch.is_whitespace()) {
            i += 1;
        }
        (i > from).then_some(i)
    };
    let mut keys = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let led = i == 0 || !word(c[i - 1]);
        let m = (led && at(i, "settings"))
            .then(|| blanks(i + 8))
            .flatten()
            .filter(|&j| at(j, "get"))
            .and_then(|j| blanks(j + 3))
            .map(|j| {
                if matches!(c.get(j), Some('"' | '\'')) {
                    j + 1
                } else {
                    j
                }
            })
            .map(|j| {
                let mut e = j;
                while c.get(e).is_some_and(|&ch| !not_key(ch)) {
                    e += 1;
                }
                (j, e)
            })
            .filter(|(j, e)| e > j);
        match m {
            Some((j, e)) => {
                keys.push(c[j..e].iter().collect());
                i = e;
            }
            None => i += 1,
        }
    }
    keys
}

/// `--set`: one `key=value` per option, in order, that the human's answer applies; each passes
/// the settings' own checks, and a check that reads a `who: human` setting needs one.
fn sets_check(p: &mut Post) -> Res<()> {
    if p.sets.replace('|', "").is_empty() {
        p.sets.clear();
    }
    if !p.sets.is_empty() {
        apply_sets(p)?;
    }
    let named = format!("|{}|", p.sets);
    let settings = fleet_base::checkout::settings().ok();
    for k in settings_read(&p.check) {
        if !settings.as_ref().is_some_and(|s| s.who_human(&k)) || named.contains(&format!("|{k}="))
        {
            continue;
        }
        return no(&format!("agent-ask post: its --check reads {k}, a who: human setting that only the human moves, and no --set names it: add --set '{k}=<value>|' (one entry per option, in --options order) so their answer on agent-web applies it; without it the answer applies nothing and the ask could only be asked again"), EX_BAD_CALL);
    }
    Ok(())
}

/// Each `--set` entry checked against the settings, then named on its option's note.
fn apply_sets(p: &mut Post) -> Res<()> {
    if p.options.is_empty() {
        return no("agent-ask post: --set needs --options: one key=value per option, in the same order, '|' between", EX_BAD_CALL);
    }
    let opts = p.options.split('|').count();
    let ss: Vec<&str> = p.sets.split('|').collect();
    if ss.len() > opts {
        return no(&format!("agent-ask post: --set has {} entries and --options {opts} options; one entry per option, empty for an option that sets nothing (a value holds no '|')", ss.len()), EX_BAD_CALL);
    }
    let mut notes: Vec<String> = p.option_notes.split('|').map(String::from).collect();
    let settings = match fleet_base::checkout::settings() {
        Ok(s) => s,
        Err(e) => return no(&format!("agent-ask post: --set: {e}"), EX_BAD_CALL),
    };
    for (i, e) in ss.iter().enumerate() {
        if e.is_empty() {
            continue;
        }
        let Some((k, v)) = e.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            return no(
                &format!("agent-ask post: --set entry '{e}' is not key=value"),
                EX_BAD_CALL,
            );
        };
        if settings.locked(k) {
            return no(
                &format!("agent-ask post: --set: {}", settings.locked_words(k)),
                EX_BAD_CALL,
            );
        }
        if let Err(why) = settings.check(k, v) {
            return no(&format!("agent-ask post: --set: {why}"), EX_BAD_CALL);
        }
        if notes.len() <= i {
            notes.resize(i + 1, String::new());
        }
        notes[i].push_str(&format!(", sets {k} to {v}"));
    }
    p.option_notes = notes.join("|");
    Ok(())
}

/// The pending ask (or the routed one whose sheet row is still open) that already carries the post's
/// blocker, the oldest first; one a reopen made is that ask again. With none, the answered one whose
/// answer to the same question is still being carried out (`answer_holds`).
fn blocker_ask(env: &Env, p: &Post) -> Option<PathBuf> {
    let reopen = env.ctx.s("REOPEN_RESUME");
    files_with(env, &format!("blocker: {}", p.blocker))
        .into_iter()
        .filter_map(|f| {
            let a = env.ask(&f);
            let open = still_open(&a);
            let stands = open || answer_holds(p, &a);
            let resume = a.get("resume");
            (stands && (resume.is_empty() || resume == reopen))
                .then(|| (!open, a.get("created").to_string(), f))
        })
        .min()
        .map(|(_, _, f)| f)
}

/// A `--file-answer` post asks what `ask` was answered, and that answer is still being carried out
/// (`route::answer_stands`): its asker is a script on any machine, and only this store knows the
/// question was answered. The same question has the same options and names no capability the ask did
/// not; its words carry counts that move. A session's post is never held, since it waits for its own answer.
fn answer_holds(p: &Post, ask: &Ask) -> bool {
    p.file_answer
        && ask.get("options") == oneline(&p.options)
        && names_every_capability(ask.get("context"), &p.context)
        && route::answer_stands(ask)
}

/// Every human-only step `context` names is one the answered context named: joined reds each add theirs.
fn names_every_capability(answered: &str, context: &str) -> bool {
    let known = route::named_capabilities(answered);
    route::named_capabilities(context)
        .iter()
        .all(|c| known.contains(c))
}

/// The ask still open: pending, or routed with its sheet row still open (`routed_stands`).
fn still_open(a: &Ask) -> bool {
    a.get("status") == "pending" || route::routed_stands(a)
}

/// This session waits on the shared ask too: its id on the ask, under the project lock.
fn attach_session(env: &Env, file: &Path, sid: &str) -> bool {
    let line = format!("claude_session: {sid}");
    let r = set::locked(file, false, || {
        if !still_open(&env.ask(file)) {
            return Err(io::Error::other("closed"));
        }
        let text = fs::read_to_string(file)?;
        if !text.lines().any(|l| l == line) {
            fs::OpenOptions::new()
                .append(true)
                .open(file)?
                .write_all(format!("{line}\n").as_bytes())?;
        }
        Ok(())
    });
    if r.is_ok() {
        env.changed();
    }
    r.is_ok()
}

/// The part of a context entry that names it: `<thing> #N` before its first `: `, else the whole.
fn context_key(e: &str) -> &str {
    let head = e.split_once(": ").map_or(e, |(h, _)| h);
    let tail = head.rsplit_once('#').map(|(_, n)| n);
    if tail.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        head
    } else {
        e
    }
}

/// The context with `text` as its newest entry, an older entry of the same key dropped.
fn context_with(cur: &str, text: &str) -> String {
    let key = context_key(text);
    let mut out: Vec<&str> = cur
        .split("; ")
        .filter(|e| !e.is_empty() && context_key(e) != key)
        .collect();
    out.push(text);
    out.join("; ")
}

/// The joining session's context on the shared ask: best-effort, a failed write never files a
/// second ask.
fn add_context(env: &Env, file: &Path, context: &str) {
    let text = oneline(context);
    if text.is_empty() {
        return;
    }
    let _ = set::locked(file, false, || {
        let cur = env.ask(file).get("context").to_string();
        let out = context_with(&cur, &text);
        if out != cur {
            set::set_fields(file, &[set::pair("context", &out)], true)?;
        }
        Ok(())
    });
    env.changed();
}

/// The card of `a`, for the asking pane's stderr.
fn shown(env: &Env, a: &Ask) -> String {
    let slug = Facts::of(a, "").slug;
    render_ask(env, a, &Look::on(env, io::stderr().is_terminal()), &slug)
}

fn attended() -> bool {
    var("CLAUDE_CODE_SESSION_ATTENDED") == "1"
}

/// The session joined ask `file`: say so, then its id, or its answer with `--wait`.
fn joined_reply(env: &Env, file: &Path, subj: &str, head: &str, wait: bool) -> Out {
    let a = env.ask(file);
    let id = agent_core::paths::file_stem(file);
    if a.routed() {
        eprintln!("agent-ask post: no ask filed: {head} is already an action on the human's sheet; ask {id} stands for it while the row is open, and closing the row answers it and tells this session.");
        return (String::new(), EX_BAD_CALL);
    }
    if attended() {
        eprint!("{}", shown(env, &a));
        eprintln!("{subj} is already ask {id}; this session waits on it too, and its answer comes here. End your turn on this question and its numbered options as written above.");
    } else {
        eprintln!("agent-ask post: {head} is already ask {id}; this session waits on it too");
    }
    if wait {
        wait_answer(env, file)
    } else {
        (format!("{id}\n"), 0)
    }
}

/// The answer of ask `file`, once it has one; a join follows the ask it joined.
fn wait_answer(env: &Env, file: &Path) -> Out {
    let mut file = file.to_path_buf();
    loop {
        let a = env.ask(&file);
        match a.get("status") {
            "answered" => return (format!("{}\n", a.get("answer")), 0),
            "cancelled" => {
                let to = a
                    .get("closed_reason")
                    .strip_prefix("joined ")
                    .and_then(|r| r.split_once(':'))
                    .and_then(|(id, _)| env.find(id));
                if let Some(to) = to {
                    file = to;
                    continue;
                }
                eprintln!("agent-ask: {} cancelled", a.get("id"));
                return (String::new(), EX_MISSING);
            }
            _ => std::thread::sleep(WAIT_POLL),
        }
    }
}

/// A fresh `<root>/<project>/<6 chars>.md`, made 0600 so no other post takes its name, with `body`.
fn new_file(env: &Env, project: &str, body: impl Fn(&str) -> String) -> Res<PathBuf> {
    let dir = env.root.join(project);
    if fs::create_dir_all(&dir).is_err() {
        return no(
            &format!("agent-ask: cannot mkdir {}", dir.display()),
            EX_MISSING,
        );
    }
    let mut rnd = fs::File::open("/dev/urandom").ok();
    for _ in 0..ID_TRIES {
        let mut b = [0u8; 6];
        if rnd
            .as_mut()
            .and_then(|r| r.read_exact(&mut b).ok())
            .is_none()
        {
            break;
        }
        let id: String = b
            .iter()
            .map(|x| ID_CHARS[usize::from(*x) % ID_CHARS.len()] as char)
            .collect();
        let f = dir.join(format!("{id}.md"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&f)
        {
            Ok(mut h) => {
                if h.write_all(body(&id).as_bytes()).is_err() {
                    let _ = fs::remove_file(&f);
                    break;
                }
                return Ok(f);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    no("agent-ask: mktemp failed", EX_MISSING)
}

/// The ask file's text, in the order every reader expects.
fn body(env: &Env, p: &Post, id: &str) -> String {
    let task = if p.task.is_empty() {
        var("AGENT_QUEUE_ITEM")
    } else {
        p.task.clone()
    };
    let mut rows: Vec<(&str, String)> = vec![
        ("id", id.into()),
        ("project", p.project.clone()),
        ("profile", oneline(&p.profile)),
        ("session", oneline(&p.session)),
        ("claude_session", oneline(&p.owner)),
        ("agent", oneline(&p.agent)),
        ("task", oneline(&task)),
        ("kind", p.kind.clone()),
        ("created", env.now_iso()),
        ("status", "pending".into()),
        ("question", oneline(&p.question)),
        ("options", oneline(&p.options)),
        ("option_notes", p.option_notes.clone()),
        ("context", oneline(&p.context)),
        ("recommend", oneline(&p.recommend)),
        ("recommend_why", oneline(&p.why)),
        ("answer", String::new()),
        ("answered_at", String::new()),
        ("answered_by", String::new()),
        ("resume", oneline(&p.resume)),
        ("resumed_at", String::new()),
    ];
    for (k, v) in [
        ("audit_of", oneline(&p.audit_of)),
        ("previews", oneline(&p.previews)),
        ("blocker", p.blocker.clone()),
    ] {
        if !v.is_empty() {
            rows.push((k, v));
        }
    }
    if p.file_answer {
        rows.push(("file_answer", "yes".into()));
    }
    if !p.check.is_empty() {
        rows.push(("check", p.check.clone()));
        rows.push(("host", env.ctx.s("FLEET_HOST").into()));
    }
    if !p.sets.is_empty() {
        rows.push(("set", p.sets.clone()));
    }
    let notes = agent_core::sheet_rows::notes_dir();
    if let Some((row, opt)) = row_wait(&due::project_codes(), &notes, p, &task) {
        rows.push(("waits_row", row));
        rows.push(("waits_option", opt));
    }
    rows.iter().map(|(k, v)| format!("{k}: {v}\n")).collect()
}

/// Whether an option's note says it waits: one of after, once, until, when, as a whole word.
fn says_a_wait(note: &str) -> bool {
    note.to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase())
        .any(|w| matches!(w, "after" | "once" | "until" | "when"))
}

/// The board row the ask waits on and the option it answers: the one option whose note says a
/// wait and names one open board row (`<code>-<n>`, not the ask's own task row), as "land after
/// you run the deploy-key script (row ar-8847)" does; a note that only mentions a row links none. The row's close answers that option (`settle_released`), so the ask never
/// outlives the step it waited on (F465ZV stayed open 7 days after ar-8847 was done, ar-12069).
/// None when no option, or more than one, names an open row, or the sheets cannot be read.
fn row_wait(codes: &[String], notes: &Path, p: &Post, task: &str) -> Option<(String, String)> {
    if codes.is_empty() || !agent_core::sheet_rows::sheets_readable(notes) {
        return None;
    }
    let mut hits = asks::pipe_fields(&p.options)
        .into_iter()
        .zip(asks::pipe_fields(&p.option_notes))
        .filter(|(_, note)| says_a_wait(note))
        .filter_map(|(opt, note)| {
            let mut rows = due::rows_named(codes, note);
            rows.retain(|r| r != task && agent_core::sheet_rows::board_row_open(notes, r));
            (rows.len() == 1).then(|| (rows.remove(0), opt.to_string()))
        });
    let one = hits.next()?;
    hits.next().is_none().then_some(one)
}

/// An ask whose `--text` hit work with evidence it needs no run (a duplicate, already done) is
/// a drop, not an approval: refuse it and say the drop.
fn drop_evidence_refusal(env: &Env, file: &Path, floor: &str) -> Res<()> {
    let a = env.ask(file);
    if !grep_e(
        env.ctx.s("AGENT_ASK_DROP_EVIDENCE_WORDS"),
        a.get("question"),
        true,
    ) {
        return Ok(());
    }
    let text = ["question", "context", "option_notes", "recommend_why"]
        .map(|k| a.get(k))
        .join("\n");
    let text = text.trim_end_matches('\n');
    let qcmd = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    for h in floor.split([',', '\n']).map(|h| h.trim_start_matches(' ')) {
        if h.is_empty()
            || !h
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
        {
            continue;
        }
        let r = run(
            &sys::with(qcmd, &["drop-evidence", h, "--text", text]),
            &Opt::quiet(),
        );
        let ev = r.out.lines().next().unwrap_or("");
        if ev.is_empty() {
            continue;
        }
        let _ = fs::remove_file(file);
        let ev = match ev.strip_prefix("dup-of ") {
            Some(d) => format!("--dup-of {d}"),
            None => format!("--done-by {}", ev.strip_prefix("done-by ").unwrap_or(ev)),
        };
        return no(&format!("agent-ask post: {h} has evidence it needs no run, so there is nothing to approve: agent-queue drop {h} {ev} --why \"<what is the same>\" closes it, and its board row with it. If it is not that work, say so in the question"), EX_BAD_CALL);
    }
    Ok(())
}

/// An option slug that drops or cancels work.
fn drops(options: &str) -> bool {
    options
        .split('|')
        .any(|o| o.eq_ignore_ascii_case("cancel") || o.eq_ignore_ascii_case("drop"))
}

// gate: aa-human-work
/// An ask whose answer could take work the human asked for off the queue offers a drop or a
/// cancel, so agent-queue drops it only on that answer: an approve/hold pair becomes drop/keep,
/// other options refuse the post.
fn human_work_options(env: &Env, file: &Path) -> Res<()> {
    let Some(floor) = floor::human_cancel(env, file, None) else {
        return Ok(());
    };
    drop_evidence_refusal(env, file, &floor)?;
    let a = env.ask(file);
    let opts = a.get("options");
    if drops(opts) {
        return Ok(());
    }
    if opts.is_empty() || opts == "approve|hold" {
        let mut pairs = vec![set::pair("options", "drop|keep")];
        match a.get("recommend") {
            "approve" => pairs.push(set::pair("recommend", "drop")),
            "hold" => pairs.push(set::pair("recommend", "keep")),
            _ => {}
        }
        return set::set_fields(file, &pairs, false)
            .or_else(|e| no(&format!("agent-ask post: {e}"), EX_MISSING));
    }
    let _ = fs::remove_file(file);
    no(&format!("agent-ask post: the ask could take {floor} off the queue, work the human asked for, and agent-queue drops it only on a drop or cancel answer: post it again with --options 'drop=<what dropping does>|keep=<what keeping does>'"), EX_BAD_CALL)
}

/// The judge's first pass: a verdict that joins another ask, a knowledge route, a standing
/// answer, or a live answer settles the post here; `GO_ON` delivers it to the human.
fn judge_step(env: &Env, file: &Path, kind: &str, extra: &str, wait: bool) -> Out {
    let rc = route::route_unjudged(env, file, kind, extra);
    if rc != 1 {
        return (String::new(), rc);
    }
    if env.runner_off("ask-judge") {
        return (String::new(), GO_ON);
    }
    judge::guarded(env, file, &judge::timed_out_reason(env, false));
    if let Some(to) = route::settle_by_verdict(env, file)
        .as_deref()
        .and_then(|s| s.strip_prefix("joined "))
        .and_then(|id| env.find(id))
    {
        return joined_reply(env, &to, "This question", "the same question", wait);
    }
    let rc = route::route_knowledge(env, file, kind, extra);
    if rc != 1 {
        return (String::new(), rc);
    }
    if let Some(s) = route::standing_settle(env, file, extra, wait) {
        return (format!("{s}\n"), 0);
    }
    if delay::answer_live(env, file) {
        let a = env.ask(file);
        let out = if wait {
            a.get("answer").to_string()
        } else {
            agent_core::paths::file_stem(file)
        };
        return (format!("{out}\n"), 0);
    }
    (String::new(), GO_ON)
}

/// The id on stdout (the card first in an attended pane), or the answer with `--wait`.
fn deliver(env: &Env, file: &Path, wait: bool) -> Out {
    let id = agent_core::paths::file_stem(file);
    if attended() {
        eprint!("{}", shown(env, &env.ask(file)));
        eprintln!("End your turn on this question and its numbered options as written above, never on 'filed as ask {id}'.");
    }
    if wait {
        wait_answer(env, file)
    } else {
        (format!("{id}\n"), 0)
    }
}

/// Every check before the file: the form, the options, the project, the session, the kind.
fn ready(env: &Env, words: &[String]) -> Res<Post> {
    let mut p = parse(words)?;
    if p.question.is_empty() {
        return no("agent-ask post: no question given", EX_BAD_CALL);
    }
    p.question = oneline(&p.question);
    let max = env.ctx.s("AGENT_ASK_QUESTION_MAX").trim().parse();
    let max = max.unwrap_or(QUESTION_MAX);
    question_form(&p.question, max)?;
    resume_form(&p.resume, env.ctx.s("ASK_BIN"))?;
    if !p.options.is_empty() {
        (p.options, p.option_notes) = split_options(&p.options)?;
    }
    let notes = p.option_notes.replace('|', " ");
    let all = format!(
        "{} {} {} {} {} {}",
        p.task, p.question, p.context, p.options, p.option_notes, p.why
    );
    let given = !p.blocker.is_empty();
    p.blocker = derive_blocker(env, &p, &format!("{} {notes}", p.question), &all);
    p.blocker_derived = !given && !p.blocker.is_empty();
    warn_undefined(&p);
    if p.project.is_empty() {
        let cwd = std::env::current_dir()
            .map_or_else(|_| ".".into(), |d| d.to_string_lossy().into_owned());
        p.project = project_map::project_for_path(&cwd);
    } else if project_map::cached().is_some_and(|r| !r.known(&p.project)) {
        return no(
            &format!(
                "agent-ask post: '{}' is not a canonical project (project-map.json)",
                p.project
            ),
            EX_BAD_CALL,
        );
    }
    if p.agent.is_empty() {
        p.agent = var("AGENTCTL_NAME");
    }
    p.owner = var("CLAUDE_CODE_SESSION_ID");
    p.session = session_name(&p.session);
    one_per_session(env, &p.owner, &p.blocker)?;
    let asked = p.kind.clone();
    p.kind = kind_floor(env, &p.kind, &all)?;
    session_approval(env, &p, asked != p.kind)?;
    if p.kind != "question" && p.options.is_empty() {
        p.options = "approve|hold".into();
    }
    check_recommend(&p.options, &p.recommend, &p.why)?;
    machine_wait(&p)?;
    session_recommend(&p)?;
    post_check(env, &mut p)?;
    sets_check(&mut p)?;
    if scope_question(&p) {
        scope::requeue(env, &p.blocker)?;
    }
    Ok(p)
}

/// A post carrying a `--set` that a join onto an ask with this `set` and `options` would drop: a set is
/// positional against its options, so only the same pair joins.
fn set_would_drop(p: &Post, set: &str, options: &str) -> bool {
    !p.sets.is_empty() && (set != p.sets || options != oneline(&p.options))
}

/// A question on the gh workflow-scope blocker from an unattended session, which `scope::requeue`
/// may route to a worker instead of the human: the blocker given, or derived from words that name
/// the gh scope (`scope::WORDS`). An attended session's live item is never requeued under it.
fn scope_question(p: &Post) -> bool {
    p.blocker.ends_with(scope::CAUSE)
        && p.resume.is_empty()
        && p.kind == "question"
        && !attended()
        && (!p.blocker_derived
            || grep_e(
                scope::WORDS,
                &format!("{} {}", p.question, p.option_notes),
                true,
            ))
}

/// The reply of a post whose blocker ask `shared` already carries, `held` let go before any wait; none
/// when the session could not be added to it, so the post files its own.
fn take_shared(env: &Env, p: &Post, shared: &Path, held: &mut Option<fs::File>) -> Option<Out> {
    let theirs = env.ask(shared);
    let id = theirs.get("id");
    if answer_holds(p, &theirs) {
        // No id on stdout: a caller that kept it would read this post as asked, and never ask again.
        eprintln!("agent-ask post: no ask filed: blocker {} was answered \"{}\" in ask {id}, and that answer is still being carried out; post again once its board row is closed", p.blocker, theirs.get("answer"));
        return Some((String::new(), EX_BAD_CALL));
    }
    // A join writes no set: line, and a set is positional against --options: a post whose set or options
    // differ from the shared ask's would be dropped silently.
    if set_would_drop(p, theirs.get("set"), theirs.get("options")) {
        eprintln!(
            "agent-ask post: blocker {} already has ask {id}, whose --options or --set differ from this post, and a join keeps the ask's own; post the same --options and --set to join it",
            p.blocker
        );
        return Some((String::new(), EX_BAD_CALL));
    }
    if !p.owner.is_empty() && !attach_session(env, shared, &p.owner) {
        return None;
    }
    add_context(env, shared, &p.context);
    *held = None;
    let head = format!("blocker {}", p.blocker);
    Some(joined_reply(env, shared, "This blocker", &head, p.wait))
}

pub fn post(env: &Env, words: &[String]) -> Out {
    let p = match ready(env, words) {
        Ok(p) => p,
        Err(rc) => return (String::new(), rc),
    };
    // One post at a time per blocker: two sessions that hit the same action file one ask.
    let mut held = None;
    if !p.blocker.is_empty() && p.resume.is_empty() {
        let _ = fs::create_dir_all(&env.root);
        held = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(env.root.join(".blocker.lock"))
            .ok()
            .filter(|f| f.lock().is_ok());
        if let Some(shared) = blocker_ask(env, &p) {
            if let Some(out) = take_shared(env, &p, &shared, &mut held) {
                return out;
            }
        }
    }
    let file = match new_file(env, &p.project, |id| body(env, &p, id)) {
        Ok(f) => f,
        Err(rc) => return (String::new(), rc),
    };
    drop(held);
    if let Err(rc) = human_work_options(env, &file) {
        return (String::new(), rc);
    }
    env.changed();
    let extra = format!("{}{}{}", p.blocker, p.audit_of, p.resume);
    let (out, rc) = judge_step(env, &file, &p.kind, &extra, p.wait);
    if rc != GO_ON {
        return (out, rc);
    }
    deliver(env, &file, p.wait)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_one_option_whose_note_names_an_open_row_waits_on_it() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("row-wait");
        let sheet = s.0.join("lab/projects/current/agent-runtime/README.md");
        let rows = |mark: &str| {
            format!("- [{mark}] run(deploy): add the deploy key #owner/human <!-- id:ar-8847 -->\n- [ ] fix(x): the asker's own row <!-- id:ar-5 -->\n")
        };
        write(&sheet, &rows(" "));
        let codes = vec!["ar".to_string()];
        let post = |options: &str, notes: &str| Post {
            options: options.into(),
            option_notes: notes.into(),
            ..Post::default()
        };
        // F465ZV's shape: land waits on the human's row, close names none.
        let f465 = post("land|close", "land #67 after you run the deploy-key script (row ar-8847)|close #67 and keep the mirror off");
        assert_eq!(
            row_wait(&codes, &s.0, &f465, "pr-67"),
            Some(("ar-8847".into(), "land".into()))
        );
        // Negative controls: the row closed, the asker's own task row, two options on rows, one note
        // naming two rows, no tracker codes, unreadable sheets.
        let mention = post("land|close", "land #67|close #67, tracked in ar-8847");
        assert_eq!(row_wait(&codes, &s.0, &mention, ""), None);
        let own = post("go|stop", "go once ar-5 is done|stop");
        assert_eq!(row_wait(&codes, &s.0, &own, "ar-5"), None);
        let two = post("a|b", "a after ar-8847|b after ar-5");
        assert_eq!(row_wait(&codes, &s.0, &two, ""), None);
        let both = post("a|b", "a after ar-8847 and ar-5|b");
        assert_eq!(row_wait(&codes, &s.0, &both, ""), None);
        assert_eq!(row_wait(&[], &s.0, &f465, ""), None);
        assert_eq!(row_wait(&codes, &s.0.join("none"), &f465, ""), None);
        write(&sheet, &rows("x"));
        assert_eq!(row_wait(&codes, &s.0, &f465, ""), None);
    }

    #[test]
    fn a_join_keeps_only_the_same_set_and_options() {
        let post = |sets: &str, options: &str| Post {
            sets: sets.into(),
            options: options.into(),
            ..Post::default()
        };
        let p = post("k=1|", "on=a|off=b");
        assert!(!set_would_drop(&p, "k=1|", "on=a|off=b"));
        assert!(set_would_drop(&p, "k=2|", "on=a|off=b"));
        assert!(set_would_drop(&p, "", "on=a|off=b"));
        assert!(set_would_drop(&p, "k=1|", "off=b|on=a"));
        // no --set: nothing to drop
        assert!(!set_would_drop(&post("", "on=a"), "k=1|", "on=a"));
    }

    use super::*;

    #[test]
    fn an_answered_context_covers_only_the_steps_it_named() {
        let answered = "Red a capability: sudo-workstation What Red b capability: physical What";
        assert!(names_every_capability(answered, "capability: physical"));
        assert!(names_every_capability(answered, "no step"));
        assert!(!names_every_capability(
            answered,
            "capability: outside-credential"
        ));
        assert!(!names_every_capability("no step", "capability: physical"));
    }

    #[test]
    fn blocker_key_names_the_repo_and_cause() {
        assert_eq!(
            blocker_key("https://github.com/Me/Repo.git:Billing Lapsed"),
            "me/repo:billing-lapsed"
        );
        assert_eq!(
            blocker_key("git@github.com:me/repo/:gh:auth"),
            "me/repo:gh:auth"
        );
        assert_eq!(blocker_key(" me/repo:x "), "me/repo:x");
    }

    #[test]
    fn blocker_shape_is_owner_repo_cause() {
        assert!(blocker_shaped("me/repo:billing"));
        assert!(blocker_shaped("a/b:c"));
        assert!(!blocker_shaped("/b:c"));
        assert!(!blocker_shaped("a/:c"));
        assert!(!blocker_shaped("a/b:"));
        assert!(!blocker_shaped("billing"));
    }

    #[test]
    fn context_key_is_the_numbered_head() {
        assert_eq!(context_key("PR #12: red again"), "PR #12");
        assert_eq!(context_key("the build: red"), "the build: red");
        assert_eq!(
            context_with("PR #12: red; other", "PR #12: green"),
            "other; PR #12: green"
        );
        assert_eq!(context_with("", "first"), "first");
    }

    #[test]
    fn options_carry_their_meaning() {
        assert_eq!(
            split_options("go=ship it| hold = wait a day"),
            Ok(("go|hold".into(), "ship it|wait a day".into()))
        );
        assert_eq!(split_options("go=ship it|hold"), Err(EX_BAD_CALL));
    }

    #[test]
    fn question_and_resume_forms() {
        assert!(question_form("Ship it?", 150).is_ok());
        assert!(question_form("Ship it.", 150).is_err());
        assert!(question_form("Ship it today?", 5).is_err());
        assert!(resume_form("run: fleet-x go", "/nonexistent").is_ok());
        assert!(resume_form("carry on with the plan", "/nonexistent").is_ok());
        assert!(resume_form("fleet-x go", "/nonexistent").is_ok());
    }

    #[test]
    fn settings_get_keys_are_found() {
        assert_eq!(
            settings_read("settings get 'fleet.pace' | grep 1; x settings  get a.b&&y"),
            ["fleet.pace", "a.b"]
        );
        assert!(settings_read("mysettings get a").is_empty());
        assert!(settings_read("settings get").is_empty());
    }

    #[test]
    fn terms_drop_their_lead_and_quotes() {
        assert_eq!(unquote(r#"say "a.b" and "c"d"#), "say  and d");
        assert_eq!(unquote(r#"one " left"#), r#"one " left"#);
        assert_eq!(term_of(" --wait"), "--wait");
        assert_eq!(term_of("`fleet go`"), "fleet go");
        assert_eq!(term_of("a.b"), "a.b");
    }

    /// A session's approval: refused unless it names a human-only key or a hard gate; the consent
    /// gate's ask, an audit, a floor-raised one and a post from no session pass (ar-13076).
    #[test]
    fn a_sessions_approval_names_a_human_only_act_or_is_refused() {
        use super::sys::Env;
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("approval-act");
        let doc = s.0.join("capabilities.md");
        write(
            &doc,
            "## The human's\n\n| Key | Action |\n| --- | --- |\n| `pay` | pay anything |\n",
        );
        let doc = doc.to_string_lossy().into_owned();
        let env = Env::for_test(
            s.0.clone(),
            &[
                ("AGENT_ASK_CAPABILITIES_DOC", &doc),
                ("HARD_GATES", "release external-send"),
            ],
        );
        let ask = |owner: &str, context: &str| Post {
            owner: owner.into(),
            kind: "approval".into(),
            context: context.into(),
            ..Post::default()
        };
        let ok = |p: &Post, raised: bool| session_approval(&env, p, raised).is_ok();
        assert!(ok(&ask("sid", "drives for CI.\ncapability: pay"), false));
        assert!(ok(
            &ask("sid", "the week 51 post. capability: external-send"),
            false
        ));
        assert!(ok(
            &ask("sid", "Its lines: x. (change 0123456789ab of o/r#5)"),
            false
        ));
        assert!(ok(&ask("sid", "it drops your row"), true));
        assert!(ok(&ask("", "a dispatch ask"), false));
        let audit = Post {
            audit_of: "q1".into(),
            ..ask("sid", "the judge's answer")
        };
        assert!(ok(&audit, false));
        // Negative controls: no key, a key of neither list, a key inside a word.
        assert!(!ok(
            &ask("sid", "PR 1986 has 2 findings: fix both, then land"),
            false
        ));
        assert!(!ok(&ask("sid", "capability: merge"), false));
        assert!(!ok(&ask("sid", "nocapability: pay"), false));
        // The table unreadable leaves the approval with the human.
        let gone = Env::for_test(
            s.0.clone(),
            &[("AGENT_ASK_CAPABILITIES_DOC", "/nonexistent")],
        );
        assert!(session_approval(&gone, &ask("sid", "no key"), false).is_ok());
    }

    /// A session's question or gate with options names its pick or says why it has none.
    #[test]
    fn a_sessions_ask_with_options_needs_a_recommend_or_a_reason_for_none() {
        let ask = |owner: &str, kind: &str, rec: &str, none: &str| Post {
            owner: owner.into(),
            kind: kind.into(),
            options: "a|b".into(),
            recommend: rec.into(),
            no_recommend: none.into(),
            ..Post::default()
        };
        let ok = |p: Post| session_recommend(&p).is_ok();
        assert!(ok(ask("sid", "question", "a", "")));
        assert!(ok(ask("sid", "question", "a", "taste")));
        assert!(ok(ask("sid", "gate", "", "taste")));
        assert!(ok(ask("sid", "question", "", "knowledge")));
        assert!(ok(ask("sid", "approval", "", "")));
        assert!(ok(ask("", "gate", "", "")));
        assert!(ok(Post {
            options: String::new(),
            ..ask("sid", "question", "", "")
        }));
        // Negative controls: no pick and no reason, an unknown reason.
        assert!(!ok(ask("sid", "question", "", "")));
        assert!(!ok(ask("sid", "gate", "", "")));
        assert!(!ok(ask("sid", "question", "", "lazy")));
        assert!(!ok(ask("", "question", "", "lazy")));
    }
}
