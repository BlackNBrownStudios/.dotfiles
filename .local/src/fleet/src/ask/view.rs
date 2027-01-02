//! An ask as the human reads it: the card (`agent-ask card <id>`: the ask, where its answer goes and
//! the story of the session that asked), the card's ask block that `post` shows in the asking pane,
//! the judge line, and the word wrap both share. Colour only on a terminal or with
//! AGENT_ASK_COLOR=1, from the panels' palette; a session's tool output gets plain text.

use super::due::Out;
use super::sys::{utc_z, Env};
use super::{session, EX_BAD_CALL, EX_MISSING};
use crate::child::{run, Opt};
use agent_core::asks::Ask;
use agent_core::fmt;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::io::IsTerminal;

/// The card width when neither COLUMNS nor the terminal gives one.
const WIDTH_DEFAULT: usize = 100; // mechanism: the card layout width when a card sets none
/// The narrowest and widest card: a pane too narrow still reads, a wide one keeps lines short.
const WIDTH_MIN: usize = 40; // mechanism: layout bounds of the card
const WIDTH_MAX: usize = 110; // limit(size): the widest card; no work waits on it
/// The narrowest a wrapped column gets, however deep its indent.
const WRAP_MIN: usize = 20; // mechanism: fold needs some room past the indent
/// The story's label column.
const LABEL: usize = 10; // mechanism: the card's label column

/// The palette and the width one card draws with.
pub struct Look {
    b: String,
    d: String,
    c: String,
    g: String,
    r: String,
    x: String,
    pub width: usize,
}

impl Look {
    /// Colour on a terminal or with AGENT_ASK_COLOR=1; the width from COLUMNS, else `tput cols`,
    /// held between 40 and 110.
    pub fn new(env: &Env) -> Look {
        Look::on(env, std::io::stdout().is_terminal())
    }

    /// The look for a stream that is a terminal or not: AGENT_ASK_COLOR=1 forces colour, any
    /// other set value turns it off.
    pub fn on(env: &Env, tty: bool) -> Look {
        let want = env.ctx.s("AGENT_ASK_COLOR");
        let on = want == "1" || (want.is_empty() && tty);
        let pal = |k: &str| {
            if on {
                env.ctx.s(k).to_string()
            } else {
                String::new()
            }
        };
        let cols = std::env::var("COLUMNS")
            .ok()
            .filter(|c| !c.is_empty())
            .or_else(|| Some(run(&["tput", "cols"], &Opt::quiet()).out.trim().to_string()))
            .and_then(|c| c.parse::<usize>().ok())
            .unwrap_or(WIDTH_DEFAULT);
        Look {
            b: pal("C_BOLD"),
            d: pal("C_DIM"),
            c: pal("C_INP"),
            g: pal("C_SEL"),
            r: pal("C_ERR"),
            x: pal("C_OFF"),
            width: cols.clamp(WIDTH_MIN, WIDTH_MAX),
        }
    }

    /// No colour, at a set width (trace).
    #[cfg(test)]
    pub fn plain(width: usize) -> Look {
        Look {
            b: String::new(),
            d: String::new(),
            c: String::new(),
            g: String::new(),
            r: String::new(),
            x: String::new(),
            width,
        }
    }
}

/// The column `c` ends at when it follows column `col`, as `fold` counts it.
fn adjust(col: usize, c: char) -> usize {
    if c == '\t' {
        col + 8 - col % 8
    } else {
        col + 1
    }
}

/// One line folded at blanks to `w` columns, as `fold -s -w <w>` does; a word longer than `w` is
/// cut. Columns count characters.
fn fold_s(line: &str, w: usize) -> Vec<String> {
    let blank = |c: &char| *c == ' ' || *c == '\t';
    let mut out = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    let mut col = 0;
    for c in line.chars() {
        loop {
            let next = adjust(col, c);
            if next <= w {
                buf.push(c);
                col = next;
                break;
            }
            if let Some(p) = buf.iter().rposition(blank) {
                let rest = buf.split_off(p + 1);
                out.push(buf.iter().collect());
                buf = rest;
                col = buf.iter().fold(0, |n, &ch| adjust(n, ch));
                continue;
            }
            if buf.is_empty() {
                buf.push(c);
                col = next;
                break;
            }
            out.push(buf.drain(..).collect());
            col = 0;
        }
    }
    out.push(buf.into_iter().collect());
    out
}

/// `text` word-wrapped to `width`, every line indented by `pad`, trailing blanks dropped, each line
/// ending in a newline.
pub fn wrap(width: usize, pad: &str, text: &str) -> String {
    let w = width.saturating_sub(pad.chars().count()).max(WRAP_MIN);
    let mut out = String::new();
    for piece in text.split('\n') {
        for seg in fold_s(piece, w) {
            out.push_str(format!("{pad}{seg}").trim_end_matches(' '));
            out.push('\n');
        }
    }
    out
}

/// [`wrap`] with the first line's indent taken off, so it follows a label on the same line.
fn hang(width: usize, pad: &str, text: &str) -> String {
    wrap(width, pad, text).trim_start_matches(' ').to_string()
}

/// "5m", "3h", "2d" since an ISO time; empty when it does not parse.
fn age_of(env: &Env, iso: &str) -> String {
    if iso.is_empty() {
        return String::new();
    }
    clock::epoch_of(iso).map_or(String::new(), |c| fmt::age(env.now() - c))
}

/// Chars `from..from+n` of `s`, short when `s` is.
fn chars(s: &str, from: usize, n: usize) -> String {
    s.chars().skip(from).take(n).collect()
}

/// The ask's judge verdict as one line, worded as agent-web's judgeText words it: what the judge
/// did or would do, the rule that decided it, an override, then its reason. "deferred" is a call
/// that left the ask to the human. An armed ask says its deadline, as the clock in `assume_at`.
pub fn judge_line(a: &Ask) -> String {
    let j = a.get("judge");
    if j.is_empty() {
        return "Judge: not judged".into();
    }
    let live = a.get("answered_by") == "judge";
    let at = a.get("assume_at");
    let assumes = (!at.is_empty() && a.get("status") == "pending").then(|| {
        format!(
            "assumes \"{}\" at {} unless you reply",
            a.get("assume_answer"),
            chars(at, 11, 5)
        )
    });
    let mut what = match j {
        "human" => assumes.map_or("deferred".into(), |a| format!("deferred, {a}")),
        "take-recommend" if live => "answered".into(),
        "take-recommend" => {
            assumes.unwrap_or_else(|| "would take the recommendation, type not proven".into())
        }
        _ => match j.strip_prefix("answer:") {
            Some(ans) if live => format!("answered \"{ans}\""),
            Some(ans) => {
                assumes.unwrap_or_else(|| format!("would answer \"{ans}\", type not proven"))
            }
            None => j.to_string(),
        },
    };
    match a.get("judge_override") {
        "" | "none" => {}
        "kept" => what.push_str(", kept by you"),
        ov => what.push_str(&format!(", overridden: {ov}")),
    }
    let rule = a.get("judge_rule");
    let reason = a.get("judge_reason");
    let mut line = format!("Judge: {what}");
    if !rule.is_empty() {
        line.push_str(&format!(" ({rule})"));
    }
    if !reason.is_empty() {
        line.push_str(&format!(" - {reason}"));
    }
    line
}

/// The N of an agent session's name (`agent-N` or `<prefix>-agent-N`), as the questions panel
/// row reads it.
pub fn agent_number(session: &str) -> Option<&str> {
    let p = session.rfind("agent-")?;
    let (pre, n) = (&session[..p], &session[p + 6..]);
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (digits && (pre.is_empty() || pre.ends_with('-'))).then_some(n)
}

/// What the card reads about the asking session: whether it is alive (None when the running
/// sessions cannot be read, which the card says, never "ended"), its transcript, its
/// registry title, and the project's short name (project-map `slug`) when the session
/// is an agent's.
#[derive(Default)]
pub struct Facts {
    pub alive: Option<bool>,
    pub transcript: String,
    pub title: String,
    pub slug: String,
}

impl Facts {
    /// The facts of session `sid` for ask `a`: the project's short name only when an agent asked.
    pub fn of(a: &Ask, sid: &str) -> Facts {
        let agent = agent_number(a.get("session")).is_some();
        Facts::load(sid, if agent { a.get("project") } else { "" })
    }

    fn load(sid: &str, project: &str) -> Facts {
        if sid.is_empty() && project.is_empty() {
            return Facts::default();
        }
        let alive = if sid.is_empty() {
            Some(false)
        } else {
            session::alive(sid).ok()
        };
        let transcript = session::transcript(sid)
            .map(|t| t.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = session::titles(&[sid])
            .ok()
            .and_then(|t| t.into_iter().next())
            .map(|(_, t)| t)
            .unwrap_or_default();
        let slug = if project.is_empty() {
            String::new()
        } else {
            project_map::cached().map_or_else(|| project_map::slug_of(project), |r| r.slug(project))
        };
        Facts {
            alive,
            transcript,
            title,
            slug,
        }
    }
}

/// The project as the card's head line names it: an agent session as `slug:N`, then the project
/// in full; any other session after the project when it does not repeat it.
fn where_of(a: &Ask, slug: &str) -> String {
    let project = a.get("project");
    let sess = a.get("session");
    match agent_number(sess) {
        Some(n) if slug == project => format!("{slug}:{n}"),
        Some(n) => format!("{slug}:{n} . {project}"),
        None if !sess.is_empty() && sess != project => format!("{project} . {sess}"),
        None => project.to_string(),
    }
}

/// The card's first line: what it is asking (the kind when not a question, the state once it is
/// no longer pending, or parked), then one quiet line of where it came from, its age and id.
fn title(env: &Env, a: &Ask, k: &Look, slug: &str) -> String {
    let (b, d, x) = (&k.b, &k.d, &k.x);
    let st = a.get("status");
    let kind = a.get("kind");
    let mut whr = where_of(a, slug);
    let age = age_of(env, a.get("created"));
    if !age.is_empty() {
        whr.push_str(&format!(" . {age} ago"));
    }
    whr.push_str(&format!(" . {}", a.get("id")));
    let (mut head, mut hc) = ("asking you".to_string(), &k.c);
    if kind != "question" {
        head = format!("{kind} - asking you");
        hc = &k.r;
    }
    if st != "pending" {
        head = st.to_string();
        hc = d;
    }
    let parked = a.get("parked_until");
    if st == "pending" && !parked.is_empty() && parked > utc_z(env.now()).as_str() {
        let at = clock::epoch_of(parked).map_or(String::new(), clock::local_day_hm);
        head = format!("parked until {at}");
        hc = d;
    }
    format!("{b}{hc}{head}{x}  {d}{whr}{x}\n\n")
}

/// The numbered options, each with its note, the recommended one marked with its reason.
fn option_lines(a: &Ask, k: &Look) -> String {
    let (b, x) = (&k.b, &k.x);
    let rec = a.get("recommend");
    let opts = a.options();
    let notes = agent_core::asks::pipe_fields(a.get("option_notes"));
    let mut out = String::new();
    if opts.is_empty() {
        return out;
    }
    out.push('\n');
    let w = opts.iter().map(|o| o.chars().count()).max().unwrap_or(0);
    for (i, opt) in opts.iter().enumerate() {
        let n = i + 1;
        let mut note = notes.get(i).copied().unwrap_or("").to_string();
        if *opt == rec {
            if !note.is_empty() {
                note.push_str("  ");
            }
            note.push_str(&format!("{}(recommended){x}", k.g));
        }
        // A long meaning wraps under itself, so the numbers and slugs stay a clean column.
        if note.is_empty() {
            out.push_str(&format!("  {b}{n}{x}  {opt}\n"));
        } else {
            let pad = " ".repeat(w + 7);
            out.push_str(&format!("  {b}{n}{x}  {opt:<w$}  "));
            out.push_str(&hang(k.width, &pad, &note));
        }
        let why = a.get("recommend_why");
        if *opt == rec && !why.is_empty() {
            let because = wrap(k.width, "     ", &format!("because: {why}"));
            out.push_str(&format!("{}{because}{x}", k.g));
        }
    }
    out
}

/// The ask block of the card, in the asking session's pane (post) and the questions panel (card).
/// `slug`: the project's short name, read when the session is an agent's ([`Facts`]).
pub fn render_ask(env: &Env, a: &Ask, k: &Look, slug: &str) -> String {
    let (b, d, x) = (&k.b, &k.d, &k.x);
    let st = a.get("status");
    let mut out = title(env, a, k, slug);
    out.push_str(&format!("{b}{}{x}", wrap(k.width, "", a.get("question"))));
    out.push_str(&option_lines(a, k));
    // The tail, under one blank line: the asker's background, the answer once there is one, and
    // always the judge's verdict last, a deferral included (why it left the ask to you).
    out.push('\n');
    let ctx = a.get("context");
    if !ctx.is_empty() {
        let w = wrap(k.width, "     ", ctx);
        out.push_str(&format!("{d}why: {}{x}", &w[5..]));
    }
    let ans = a.get("answer");
    if st != "pending" && !ans.is_empty() {
        let w = hang(k.width, "        ", &format!("answer: {ans}"));
        out.push_str(&format!("{b}{w}{x}"));
    }
    let j = hang(k.width, "       ", &judge_line(a));
    out.push_str(&format!("{d}{j}{x}"));
    out
}

/// The queue items an answer releases, one line per hold spec (`a+b` reads "on a or b").
fn releases(held: &[&(String, String, String)]) -> String {
    let mut specs: Vec<&str> = held.iter().map(|(_, _, s)| s.as_str()).collect();
    specs.sort_unstable();
    specs.dedup();
    let mut out = String::new();
    for spec in specs {
        let items: Vec<&str> = held
            .iter()
            .filter(|(_, _, s)| s == spec)
            .map(|(slug, _, _)| slug.as_str())
            .collect();
        let on = if spec.is_empty() {
            String::new()
        } else {
            format!(" (on {})", spec.replace('+', " or "))
        };
        out.push_str(&format!("  answer releases: {}{on}\n", items.join(", ")));
    }
    out
}

/// Where the answer to a pending ask goes, first match wins: the queue items it releases, its
/// resume command, the asking session, a board row.
fn answer_route(env: &Env, a: &Ask, f: &Facts) -> String {
    if a.get("status") != "pending" {
        return String::new();
    }
    let sid = a.get("claude_session");
    let alive = !sid.is_empty() && f.alive == Some(true);
    let who = if sid.is_empty() {
        "no session is waiting: "
    } else if f.alive.is_none() {
        "if its session has ended (the running sessions cannot be read): "
    } else {
        "session gone: "
    };
    let id = a.get("id");
    let held: Vec<&(String, String, String)> = env
        .queue()
        .holds
        .iter()
        .filter(|(_, ask, _)| ask == id)
        .collect();
    let resume = a.get("resume");
    let mut out = String::new();
    if !held.is_empty() {
        out.push_str(&releases(&held));
    } else if resume == env.ctx.s("REOPEN_RESUME") {
        out.push_str(&if alive {
            "  the answer goes to the asking session\n".to_string()
        } else {
            format!("  {who}the answer reopens the session with it\n")
        });
    } else if !resume.is_empty() {
        out.push_str(&if alive && !resume.starts_with("run:") {
            format!(
                "  the answer goes to the asking session; `{resume}` starts only if it has ended\n"
            )
        } else if alive {
            format!("  the answer goes to the asking session and starts `{resume}`\n")
        } else {
            format!("  {who}the answer starts `{resume}`\n")
        });
    } else if alive {
        out.push_str("  the answer goes to the asking session\n");
    } else {
        out.push_str(&format!(
            "  {who}the answer becomes a row on the {} board\n",
            a.get("project")
        ));
    }
    if !sid.is_empty() && f.alive == Some(false) && !f.transcript.is_empty() {
        out.push_str("  g reopens the session\n");
    }
    out
}

/// The dim label, then the text wrapped beside it with a hanging indent, blank lines dropped, cut
/// to `max` lines with "..." on the last.
fn story_line(k: &Look, label: &str, text: &str, max: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let pad = " ".repeat(LABEL);
    let w = k.width.saturating_sub(LABEL).max(WRAP_MIN);
    let mut lines: Vec<String> = wrap(k.width, &pad, text)
        .lines()
        .filter(|l| !l.chars().all(|c| c == ' '))
        .map(String::from)
        .collect();
    if lines.len() > max {
        let mut l: String = lines[max - 1].chars().skip(LABEL).collect();
        if l.chars().count() > w - 4 {
            l = l.chars().take(w - 4).collect();
            l = drop_last_word(&l).to_string();
        }
        lines[max - 1] = format!("{pad}{} ...", l.trim_end_matches(' '));
        lines.truncate(max);
    }
    let mut out = format!("{}{label:<LABEL$}{}", k.d, k.x);
    for (i, l) in lines.iter().enumerate() {
        out.push_str(if i == 0 { l.trim_start_matches(' ') } else { l });
        out.push('\n');
    }
    out
}

/// `s` without its last blank run and the word after it (awk's `sub(/ +[^ ]*$/, "")`); as it is
/// when it has no blank.
fn drop_last_word(s: &str) -> &str {
    let Some(p) = s.rfind(' ') else {
        return s;
    };
    &s[..s[..p].trim_end_matches(' ').len()]
}

/// A line normalised for the match against the question: markdown marks out, trimmed, lower case.
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !"*_`#>".contains(*c))
        .collect::<String>()
        .trim_matches([' ', '\t'])
        .to_lowercase()
}

/// An option line under the question: `1.`, `2)`, `-` or `*`, then a blank.
fn option_line(l: &str) -> bool {
    let t = l.trim_start_matches([' ', '\t']);
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if digits > 0 && matches!(t.as_bytes().get(digits), Some(b'.' | b')')) {
        &t[digits + 1..]
    } else if t.starts_with(['-', '*']) {
        &t[1..]
    } else {
        return false;
    };
    rest.starts_with([' ', '\t'])
}

/// One block of plain text without the card's own parts: the question and the option list under it.
fn without_ask(q: &str, plain: &str) -> String {
    let nq = norm(q);
    let mut inq = false;
    let mut kept = Vec::new();
    for l in plain.lines() {
        if !nq.is_empty() && norm(l) == nq {
            inq = true;
            continue;
        }
        if inq && (l.trim_matches([' ', '\t']).is_empty() || option_line(l)) {
            continue;
        }
        inq = false;
        kept.push(l);
    }
    kept.join("\n").trim_end_matches('\n').to_string()
}

/// The newest text block of the asking turn that still says something once the card's own parts
/// are gone. Each block reads as plain text first (`agent-panel plain`, the panels' one markdown
/// cleaner). The newest block is where the session stands now; an older one only when the newest
/// just repeats the ask.
fn story_words(q: &str, said: &Value) -> String {
    for block in said.at("said").items().iter().rev() {
        let text = format!("{}\n", block.text());
        let plain = run(
            &["agent-panel", "plain", "--width", "0"],
            &Opt {
                stdin: Some(&text),
                ..Opt::default()
            },
        );
        let words = without_ask(q, &plain.out);
        if !words.trim().is_empty() {
            return words;
        }
    }
    String::new()
}

/// One line from the session's nightly outcome row, the one `agentctl-session-outcomes card` prints.
/// Friction's terms are its own "why"; the rest is size. Nothing when the session has no row yet.
fn story_telemetry(env: &Env, sid: &str) -> String {
    let Ok(row) = crate::outcome_rows::session(sid) else {
        return String::new();
    };
    let zero = Value::Num(0.0);
    let mut parts = vec![format!("friction {}", row.or("friction", &zero).text())];
    let why = row.at("why");
    if why.truthy() && why.text() != "" {
        parts[0].push_str(&format!(": {}", why.text()));
    }
    if row.at("cost_usd").truthy() {
        parts.push(fmt::usd(row.at("cost_usd").f()));
    }
    if let Some(d) = row.at("duration_s").as_f64() {
        parts.push(fmt::dur_secs(d));
    }
    let merged = row.at("prs_merged");
    parts.push(if matches!(merged, Value::Null) {
        "PRs unknown".into()
    } else {
        let open = row.or("prs_open", &zero).f();
        let more = if open > 0.0 {
            format!(", {} open", row.at("prs_open").text())
        } else {
            String::new()
        };
        format!("{} PRs merged{more}", merged.text())
    });
    let seen = age_of(env, row.at("observed").as_str().unwrap_or(""));
    if !seen.is_empty() {
        parts.push(format!("seen {seen} ago"));
    }
    parts.join(" . ")
}

/// From the transcript, through `agent-panel said`: the session's request (its first typed prompt),
/// the prompt the asking turn answered, and that turn's own words; empty when it cannot be read.
fn said_turn(a: &Ask, transcript: &str) -> (String, String, String) {
    let none = (String::new(), String::new(), String::new());
    if transcript.is_empty() {
        return none;
    }
    let r = run(
        &["agent-panel", "said", transcript, "--around", a.get("id")],
        &Opt::quiet(),
    );
    let Some(said) = r.ok().then(|| json::parse(r.out.trim())).flatten() else {
        return none;
    };
    let s = |k: &str| {
        if !said.at(k).truthy() {
            return String::new();
        }
        said.at(k)
            .as_str()
            .map_or_else(|| said.at(k).text(), String::from)
    };
    (
        s("first"),
        s("prompt"),
        story_words(a.get("question"), &said),
    )
}

/// What a panel's card adds under the ask, one labelled block per line of story, each only with
/// data: where the ask came from, the request that started the session, the prompt the asking
/// turn answered, the agent's newest words in that turn, and the session's nightly telemetry.
/// Each block is capped so the whole card reads on one screen; the session (g in the questions
/// panel) holds the rest. post leaves it out of the asking pane's copy: that session already
/// holds all of it.
fn render_story(env: &Env, a: &Ask, k: &Look, f: &Facts) -> String {
    let sid = a.get("claude_session");
    let mut src: Vec<String> = Vec::new();
    for (key, label) in [
        ("task", "queue item"),
        ("agent", "runner"),
        ("session", "tmux"),
    ] {
        if !a.get(key).is_empty() {
            src.push(format!("{label} {}", a.get(key)));
        }
    }
    if !sid.is_empty() {
        let state = match f.alive {
            Some(true) => "live",
            Some(false) => "ended",
            None => "unknown",
        };
        src.push(format!("claude {} ({state})", chars(sid, 0, 8)));
    }
    let mut out = String::new();
    if !src.is_empty() {
        out.push('\n');
    }
    out.push_str(&story_line(k, "from", &src.join(", "), 2));
    if sid.is_empty() {
        return out;
    }
    // The registry's title names the session; the transcript tells the rest.
    let (first, mut prompt, words) = said_turn(a, &f.transcript);
    if prompt == first {
        prompt.clear();
    }
    let request = match (f.title.is_empty(), first.is_empty()) {
        (true, _) => first.clone(),
        (false, true) => f.title.clone(),
        (false, false) => format!("{}: {first}", f.title),
    };
    out.push_str(&story_line(k, "request", &request, 3));
    out.push_str(&story_line(k, "you said", &prompt, 2));
    out.push_str(&story_line(k, "it said", &words, 6));
    out.push_str(&story_line(k, "telemetry", &story_telemetry(env, sid), 2));
    out
}

/// `agent-ask card <id>`: the ask, where its answer goes, and the story of the session that asked.
pub fn card(env: &Env, words: &[String]) -> Out {
    let Some(id) = words.first().filter(|w| !w.is_empty()) else {
        eprintln!("usage: agent-ask card <id>");
        return (String::new(), EX_BAD_CALL);
    };
    let Some(file) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), EX_MISSING);
    };
    let a = env.ask(&file);
    let k = Look::new(env);
    let f = Facts::of(&a, a.get("claude_session"));
    let mut out = render_ask(env, &a, &k, &f.slug);
    out.push_str(&answer_route(env, &a, &f));
    out.push_str(&render_story(env, &a, &k, &f));
    (out, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold(s: &str, w: usize) -> String {
        fleet_base::spawn(
            std::process::Command::new("fold")
                .args(["-s", "-w", &w.to_string()])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped()),
        )
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(s.as_bytes())?;
            c.wait_with_output()
        })
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
    }

    #[test]
    fn fold_s_breaks_at_the_last_blank_and_cuts_a_long_word() {
        assert_eq!(
            fold_s("ship it to every store today", 10),
            ["ship it ", "to every ", "store ", "today"]
        );
        assert_eq!(fold_s("abcdefghijkl mn", 5), ["abcde", "fghij", "kl mn"]);
        assert_eq!(fold_s("", 5), [""]);
        // The same text through coreutils, when this machine has it.
        let text =
            "ship it to every store today, after the last check is green and the notes are in";
        let gnu = fold(text, 37);
        if !gnu.is_empty() {
            assert_eq!(fold_s(text, 37).join("\n"), gnu);
        }
    }

    #[test]
    fn wrap_indents_every_line_and_drops_trailing_blanks() {
        assert_eq!(
            wrap(30, "   ", "aaa bbb ccc ddd eee fff ggg hhh"),
            "   aaa bbb ccc ddd eee fff\n   ggg hhh\n"
        );
        assert_eq!(wrap(100, "     ", ""), "\n");
        assert_eq!(wrap(100, "", "a\nb"), "a\nb\n");
        // A width under the floor wraps at the floor, never narrower.
        assert_eq!(
            wrap(5, "", "aaaa bbbb cccc dddd eeee ffff"),
            "aaaa bbbb cccc dddd\neeee ffff\n"
        );
    }

    #[test]
    fn judge_line_says_what_the_judge_did_or_would_do() {
        let a = |t: &str| Ask::parse(t);
        assert_eq!(judge_line(&a("status: pending\n")), "Judge: not judged");
        assert_eq!(
            judge_line(&a(
                "judge: human\njudge_rule: taste\njudge_reason: only you know\n"
            )),
            "Judge: deferred (taste) - only you know"
        );
        assert_eq!(
            judge_line(&a(
                "status: pending\njudge: take-recommend\njudge_reason: the policy says wait\n"
            )),
            "Judge: would take the recommendation, type not proven - the policy says wait"
        );
        assert_eq!(
            judge_line(&a(
                "answered_by: judge\njudge: answer:go\njudge_override: wrong\n"
            )),
            "Judge: answered \"go\", overridden: wrong"
        );
        assert_eq!(
            judge_line(&a("status: pending\njudge: answer:go\nassume_answer: go\nassume_at: 2026-12-10T13:05:00Z\n")),
            "Judge: assumes \"go\" at 13:05 unless you reply"
        );
        // A deferral armed by a grace row (GRACE_RULES, ar-8710) says when it takes the recommendation.
        assert_eq!(
            judge_line(&a("status: pending\njudge: human\njudge_rule: knowledge\nassume_answer: fix\nassume_at: 2026-12-10T13:05:00Z\n")),
            "Judge: deferred, assumes \"fix\" at 13:05 unless you reply (knowledge)"
        );
        assert_eq!(
            judge_line(&a("judge: error\njudge_reason: the call failed\n")),
            "Judge: error - the call failed"
        );
        let live =
            "answered_by: judge\njudge: take-recommend\njudge_rule: ship_deploy\njudge_reason: r\n";
        assert_eq!(judge_line(&a(live)), "Judge: answered (ship_deploy) - r");
        assert_eq!(
            judge_line(&a(&format!("{live}judge_override: wrong\n"))),
            "Judge: answered, overridden: wrong (ship_deploy) - r"
        );
        assert_eq!(
            judge_line(&a(
                "status: pending\njudge: take-recommend\njudge_rule: ship_deploy\njudge_reason: landing is standing\n"
            )),
            "Judge: would take the recommendation, type not proven (ship_deploy) - landing is standing"
        );
    }

    #[test]
    fn agent_number_reads_agent_sessions_only() {
        assert_eq!(agent_number("big-platform-agent-60"), Some("60"));
        assert_eq!(agent_number("agent-3"), Some("3"));
        assert_eq!(agent_number("myagent-3"), None);
        assert_eq!(agent_number("agent-"), None);
        assert_eq!(agent_number("demo"), None);
    }

    #[test]
    fn story_line_caps_its_lines_with_an_ellipsis() {
        let k = Look::plain(60);
        let text = "word ".repeat(40);
        let out = story_line(&k, "it said", text.trim(), 3);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("it said   word"));
        assert!(lines[2].ends_with(" ..."));
        assert!(lines.iter().all(|l| l.chars().count() <= 60));
        assert_eq!(drop_last_word("a b  cd"), "a b");
        assert_eq!(drop_last_word("abc"), "abc");
    }

    #[test]
    fn without_ask_drops_the_question_and_its_options() {
        let q = "Keep it?";
        let plain = "**Keep it?**\n1. keep\n2) drop\n- other\n\nthe sweep is done";
        assert_eq!(without_ask(q, plain), "the sweep is done");
        assert_eq!(without_ask("", "a\n1. b"), "a\n1. b");
    }

    #[test]
    fn a_card_says_who_asked_how_long_ago_and_what() {
        let s = fleet_base::test_util::Scratch::new("view-card");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let born = clock::utc_z(env.now() - 2 * 3600 - 60);
        assert_eq!(age_of(&env, &born), "2h");
        assert_eq!(age_of(&env, "soon"), "");
        let at = |session: &str, slug: &str| {
            let a = Ask::parse(&format!("project: demo\nsession: {session}\n"));
            where_of(&a, slug)
        };
        assert_eq!(at("x-agent-4", "demo"), "demo:4");
        assert_eq!(at("x-agent-4", "dm"), "dm:4 . demo");
        assert_eq!(at("side", "demo"), "demo . side");
        assert_eq!(at("demo", "demo"), "demo");
        let a = Ask::parse("id: A1\nproject: demo\nstatus: pending\nquestion: Keep it?\n");
        let card = render_ask(&env, &a, &Look::plain(80), "demo");
        assert!(card.contains("Keep it?"), "{card}");
    }

    #[test]
    fn the_story_is_the_newest_words_that_are_not_the_ask_itself() {
        let sh = fleet_base::test_util::calls::Script::new();
        sh.ok("agent-panel plain", "Keep it?\n1. keep\n");
        sh.ok("agent-panel plain", "the sweep is done\n");
        let said = json::parse(r#"{"said":["old","Keep it?"]}"#).unwrap();
        assert_eq!(story_words("Keep it?", &said).trim(), "the sweep is done");
        assert_eq!(sh.count("agent-panel plain"), 2);
    }
}
