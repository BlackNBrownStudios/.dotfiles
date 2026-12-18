//! The `answer` verb's guards and the relay: who is calling (`agent-panel caller`, the one
//! derivation), the human's own words in this session's transcript (`agent-panel human`), the proof
//! an attended session gives to record the human's answer, and `said`, the same check for a command
//! that takes the human's word for something no ask carries (agent-hold set --by human).

use super::answer::{self, first, session_sets, BAD_BY, BY};
use super::due::SHEET_Q;
use super::reply::{oneline, quote_picks};
use super::sys::{self, Env, Opt, EX_NO_RUN};
use super::{floor, session, EX_BAD_CALL, EX_MISSING};
use crate::json;
use agent_core::asks::named_options;
use agent_core::lines::one_line;
use std::collections::HashSet;

/// The caller as `agent-panel caller --json` derives it (agent-core caller.rs): the process's
/// cgroup, its claude ancestor and the fleet tool above it, never a variable a caller sets. With no
/// agent-panel or no answer the kind is `unknown`, which no test below reads as the human.
pub struct Caller {
    pub kind: String,
    pub item: String,
    pub session: String,
    pub claude: bool,
    /// The claude is headless (`claude -p`): no human sits at it.
    pub headless: bool,
    /// The fleet tool between the caller and its claude (fleet-dispatch, agent-land), else empty.
    pub tool: String,
}

impl Caller {
    pub fn load() -> Caller {
        let r = sys::run(&["agent-panel", "caller", "--json"], &Opt::quiet());
        Caller::parse(if r.ok() { &r.out } else { "" })
    }

    pub fn parse(out: &str) -> Caller {
        let v = json::parse(out.trim()).unwrap_or(json::Value::Null);
        let s = |k: &str| v.at(k).as_str().unwrap_or("").to_string();
        let kind = Some(s("kind"))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "unknown".into());
        Caller {
            kind,
            item: s("item"),
            session: s("session"),
            claude: matches!(v.get("claude"), Some(json::Value::Bool(true))),
            headless: matches!(v.get("headless"), Some(json::Value::Bool(true))),
            tool: s("tool"),
        }
    }

    pub fn human(&self) -> bool {
        self.kind == "human"
    }

    /// Some Claude session runs this, the human's own or an agent's, or the caller works a queue item.
    pub fn in_session(&self) -> bool {
        self.claude || !self.item.is_empty()
    }
}

/// An entry of the human's own in the transcript: what they typed, and what they were shown.
pub struct Hit {
    pub text: String,
    pub shown: String,
}

/// Lowercase (ASCII), blanks run together, none at either end: the match the words are read by.
fn norm(s: &str) -> String {
    one_line(&s.to_ascii_lowercase())
}

/// The human's entries in `agent-panel human`'s JSON lines whose words contain `quote`. The quote
/// is 3+ characters unless it is the whole entry, so a stray "a" cannot stand for a message.
fn hits_of(lines: &str, quote: &str) -> Vec<Hit> {
    let q = norm(quote);
    lines
        .lines()
        .filter_map(|l| json::parse(l.trim()))
        .filter_map(|v| {
            let text = v.get("text").map(json::Value::text)?;
            let shown = v.at("shown").as_str().unwrap_or("").to_string();
            let t = norm(&text);
            (t.contains(&q) && (q.chars().count() >= 3 || t == q)).then_some(Hit { text, shown })
        })
        .collect()
}

/// The human's own entries in this session's transcript newer than `since` whose words contain
/// `quote` (a typed prompt or a dialog answer, never a paste or what the fleet typed), or what is
/// missing. The transcript is the harness's record, so an agent's own "the human said yes" proves
/// nothing, and a dispatched session has no human at it.
pub fn human_words(c: &Caller, quote: &str, since: &str) -> Result<Vec<Hit>, String> {
    if !c.human() {
        return Err(format!("the caller is a {} (agent-panel caller), and a dispatched session or a machine has no human at it", c.kind));
    }
    let sid = c.session.as_str();
    if sid.is_empty() {
        return Err("no Claude session above this process to find the transcript by".into());
    }
    let Some(t) = session::transcript(sid) else {
        return Err(format!("no transcript for session {sid}"));
    };
    let t = t.to_string_lossy();
    let r = sys::run(
        &["agent-panel", "human", &t, "--since", since],
        &Opt::default(),
    );
    if r.code == EX_NO_RUN {
        return Err("agent-panel is not installed".into());
    }
    if !r.ok() {
        return Err(format!("agent-panel human failed on {t}"));
    }
    let hits = hits_of(&r.out, quote);
    if hits.is_empty() {
        return Err(format!(
            "no words of the human's in this session since {since} contain: {quote}"
        ));
    }
    Ok(hits)
}

/// Why an attended session may record the human's answer to `id` (Ok: the note's lead, empty
/// unless the session read which option their words mean), or what is missing. The quote passes
/// `human_words` since the ask was posted, so a go typed before the ask was shown counts; only an
/// ask at the human floor also needs its id in that entry's words or in what they were shown. The
/// answer is one of the ask's options when it has any (on a decision sheet, one per line:
/// `answer_picks`), and the words do not contradict it: neither the quote nor the human's whole
/// entry names another option ("don't keep them, drop them" does not pick keep). Words that name no
/// option ("yes, go off your recs") are the human answering in the session, which reads which
/// option they mean; an answer of several options takes no reading. Only a pending ask, or one the
/// judge or a hold answered, takes it.
fn relay_proof(env: &Env, c: &Caller, id: &str, quote: &str, said: &str) -> Result<String, String> {
    let f = env.find(id).ok_or(format!("no ask '{id}'"))?;
    let ask = env.ask(&f);
    let id = ask.get("id");
    let made = Some(ask.get("created"))
        .filter(|c| !c.is_empty())
        .and_then(sys::utc_of)
        .ok_or(format!("ask {id} has no created time to look after"))?;
    if said.is_empty() {
        return Err("no answer given, only the words".into());
    }
    match (ask.get("status"), ask.get("answered_by")) {
        ("pending", _) | ("answered", "judge" | "hold") => {}
        (st, _) => return Err(format!("ask {id} is {st}, not waiting on the human")),
    }
    let (opts, notes) = (ask.get("options"), ask.get("option_notes"));
    let (picked, mut reading) = if opts.is_empty() {
        (Vec::new(), false)
    } else {
        quote_reading(ask.get("question"), opts, notes, id, said, quote)?
    };
    let hits = human_words(c, quote, &made)?;
    if !opts.is_empty() && entries_pick(opts, notes, &picked, id, &hits)? {
        reading = false;
    }
    // Only an ask at the human floor needs its id in what the human was shown or typed: an "okay,
    // do it" given before the session showed it is no yes to a decision the human reserved.
    let text = format!("{} {opts}", ask.get("question"));
    let floor = floor::human_floor(env, &text, Some(&f), Some(said))
        .map_err(|rc| format!("ask {id} could not be checked against the human floor (exit {rc}), so it takes no relay"))?;
    if floor.is_some() {
        let n = norm(id);
        if !hits
            .iter()
            .any(|h| norm(&h.shown).contains(&n) || norm(&h.text).contains(&n))
        {
            return Err(format!("ask {id} is at the human floor: its id is in neither what the human was shown nor their words, so show it and take their yes"));
        }
    }
    Ok(if reading {
        format!(
            "the session's reading of their words as '{}': ",
            picked.join(", ")
        )
    } else {
        String::new()
    })
}

/// The options the answer `said` names and whether the session reads them (true when the quote
/// names no option and misses its note), or why the quote refuses them.
fn quote_reading(
    question: &str,
    opts: &str,
    notes: &str,
    id: &str,
    said: &str,
    quote: &str,
) -> Result<(Vec<String>, bool), String> {
    let picked = answer_picks(question, opts, said).ok_or(format!(
        "the answer '{said}' names none (or more than one) of ask {id}'s options: {opts}"
    ))?;
    match quote_picks_all(opts, notes, &picked, quote) {
        Ok(()) => Ok((picked, false)),
        Err((2, _)) if picked.len() == 1 => Ok((picked, true)),
        Err((_, why)) => Err(format!(
            "the quote '{quote}' does not pick '{}': {why}",
            picked.join(", ")
        )),
    }
}

/// The options of `opts` an answer `said` names, or None when it names none or more than it may:
/// one, except on a decision sheet (its question opens with SHEET_Q), whose answer gives one option
/// per line, as fleet-dispatch's sheet_pick reads it: "demo inbox, rest leave-all" is project demo's
/// line and the rest's. Why (ar-10104): such a relayed answer named two options and was refused.
fn answer_picks(question: &str, opts: &str, said: &str) -> Option<Vec<String>> {
    let names = named_options(opts, said);
    let per_line = question.starts_with(SHEET_Q)
        && names
            .iter()
            .map(|o| sheet_line(o))
            .collect::<HashSet<_>>()
            .len()
            == names.len();
    (names.len() == 1 || (names.len() > 1 && per_line)).then_some(names)
}

/// The decision-sheet line an option answers: a project line's "demo inbox" is line demo's, a
/// one-word option (recs, start-all, sheet-all, leave-all) the rest's, so two of them clash.
fn sheet_line(opt: &str) -> String {
    opt.split_once(' ')
        .map_or(String::new(), |(w, _)| w.to_ascii_lowercase())
}

/// `quote_picks` for every option of one answer: one is `quote_picks`; several need the words to
/// name exactly those (code 1 when they name others, 2 when none), so the human said each one.
fn quote_picks_all(
    opts: &str,
    notes: &str,
    picked: &[String],
    quote: &str,
) -> Result<(), (i32, String)> {
    if let [one] = picked {
        return quote_picks(opts, notes, one, quote);
    }
    let mut names = named_options(opts, quote);
    if names.is_empty() {
        return Err((2, format!("they name none of {}", picked.join(", "))));
    }
    let mut want = picked.to_vec();
    names.sort();
    want.sort();
    if names == want {
        Ok(())
    } else {
        Err((
            1,
            format!(
                "they name {}, not {}",
                names.join(" and "),
                want.join(" and ")
            ),
        ))
    }
}

/// Whether one of the human's entries picks the options `picked` in its own words, or why one names another
/// option. Lines naming the id that name no option ("<id>:" then "keep" below it) are read as the
/// whole entry.
fn entries_pick(
    opts: &str,
    notes: &str,
    picked: &[String],
    id: &str,
    hits: &[Hit],
) -> Result<bool, String> {
    let mut picks = false;
    for h in hits {
        let (mine, whole) = id_lines(&h.text, id);
        let mut r = quote_picks_all(opts, notes, picked, &mine);
        if matches!(r, Err((2, _))) && mine != whole {
            r = quote_picks_all(opts, notes, picked, &whole);
        }
        match r {
            Ok(()) => picks = true,
            Err((1, why)) => {
                return Err(format!(
                    "the human's whole message does not pick '{}': {why}",
                    picked.join(", ")
                ))
            }
            Err(_) => {}
        }
    }
    Ok(picks)
}

/// An entry's words as `relay_proof` reads them, blanks squeezed: the lines naming ask `id` (an entry
/// that answers several asks a line each), else the whole entry; and the whole entry. Why
/// (2026-12-07): "jP2iY3 drop" on its own line refused "2cwwjk return".
fn id_lines(text: &str, id: &str) -> (String, String) {
    let low = id.to_lowercase();
    let lines: Vec<&str> = text
        .split('\n')
        .filter(|l| l.to_lowercase().contains(&low))
        .collect();
    let whole = one_line(text);
    let mine = if lines.is_empty() {
        whole.clone()
    } else {
        one_line(&lines.join(" "))
    };
    (mine, whole)
}

/// `said --since <time> <words...>`: exit 0 when the human typed those words in this attended
/// session since <time>, else say what is missing and exit 1.
pub fn said(args: &[String]) -> i32 {
    let (since, rest) = match args {
        [flag, since, rest @ ..] if flag == "--since" => (since.as_str(), rest),
        [flag] if flag == "--since" => ("", &[][..]),
        _ => ("", args),
    };
    let quote = oneline(&rest.join(" "));
    if since.is_empty() || quote.is_empty() {
        eprintln!("usage: agent-ask said --since <time> <the human's words>");
        return EX_BAD_CALL;
    }
    let Some(since) = sys::utc_of(since) else {
        eprintln!("agent-ask said: --since does not read as a time");
        return EX_BAD_CALL;
    };
    match human_words(&Caller::load(), &quote, &since) {
        Ok(_) => 0,
        Err(why) => {
            eprintln!("{why}");
            EX_MISSING
        }
    }
}

/// The `answer` verb's flags: who answers, and the human's words an attended session relays.
struct Args<'a> {
    by: String,
    quote: Option<String>,
    rest: &'a [String],
}

fn parse<'a>(args: &'a [String], by: &str) -> Args<'a> {
    let (mut by, mut quote, mut i) = (by.to_string(), None, 0);
    while let Some(flag) = args.get(i).filter(|a| *a == "--by" || *a == "--quote") {
        let v = args.get(i + 1).map_or("", String::as_str);
        if flag == "--by" {
            by = v.to_string();
        } else {
            quote = Some(oneline(v));
        }
        i = (i + 2).min(args.len());
    }
    Args {
        by,
        quote,
        rest: &args[i..],
    }
}

/// `answer [--by who] [--quote words] <id> <answer...>`. `human` needs the human's own channel (a
/// board, or the reply typed into the session). Called from inside an agent session (a claude
/// ancestor or a queue item) the answer is the agent's: `agent` is the default, and `human` is
/// accepted only as a relay with proof: `--by human --quote` from an attended session passes
/// relay_proof, and the ask records the human, `relayed_by` the session and their words in
/// `answer_note`. A session may not answer as `judge` or `shepherd` (the judge and the sweeps
/// answer in-process, through `answer::answer`), and a dispatched session never relays. 2026-11-20 ask 5ZRfWB read
/// answered_by human with no human answer; a bare `--by human` is still refused, so an agent's own
/// claim proves nothing.
pub fn cli(env: &Env, args: &[String]) -> i32 {
    cli_as(env, &Caller::load(), args)
}

/// `cli` for caller `c`, read once by a caller that answers many (the due pass's batch).
pub fn cli_as(env: &Env, c: &Caller, args: &[String]) -> i32 {
    let in_agent = c.in_session();
    // Only the human's own hand answers as the human: a terminal, a board or the hub (kind human, no
    // session). A session, a machine or a caller of unknown kind answers as the agent.
    let a = parse(
        args,
        if c.human() && !in_agent {
            "human"
        } else {
            "agent"
        },
    );
    let by = a.by.as_str();
    if !BY.contains(&by) {
        eprintln!("{BAD_BY}");
        return EX_BAD_CALL;
    }
    if !in_agent && by == "human" && !c.human() {
        eprintln!("agent-ask: only the human's own hand answers as human, and this caller is a {} (agent-panel caller)", c.kind);
        return EX_BAD_CALL;
    }
    let quote = a.quote.as_deref().unwrap_or("");
    if a.quote.is_some() && (by != "human" || !in_agent || quote.is_empty()) {
        eprintln!("agent-ask: --quote is the words of the human an attended session relays, with --by human, from inside a session");
        return EX_BAD_CALL;
    }
    let (id, words) = match a.rest {
        [id, words @ ..] => (id.as_str(), words),
        [] => ("", a.rest),
    };
    if in_agent && by != "agent" {
        if by == "human" && !quote.is_empty() {
            return relay(env, c, id, words, quote);
        }
        eprintln!("agent-ask: an agent session answers as agent, not {by}; the human answers from a board or in the session, and an attended session relays their words with --by human --quote '<their words>'");
        return EX_BAD_CALL;
    }
    if by == "human" {
        if let Err(why) = answer::setting(env, id, words, false) {
            eprintln!("{why}");
            return EX_MISSING;
        }
    }
    answer::answer(env, by, id, words, false)
}

/// Record the human's answer an attended session relays: the proof first, the fields only once the
/// answer is recorded, so a refused answer leaves no "relayed" note on a pending ask.
fn relay(env: &Env, c: &Caller, id: &str, words: &[String], quote: &str) -> i32 {
    let said = oneline(&words.join(" "));
    let note = match relay_proof(env, c, id, quote, &said) {
        Ok(n) => n,
        Err(why) => {
            eprintln!("{why}");
            eprintln!("agent-ask: cannot record this as the human's answer (why: above)");
            return EX_MISSING;
        }
    };
    let Some(f) = env.find(id) else {
        return EX_MISSING;
    };
    let ask = env.ask(&f);
    // An option that sets a who: human key is the human's own pick: a relay would close it with
    // nothing applied.
    let picks = answer_picks(ask.get("question"), ask.get("options"), &said).unwrap_or_default();
    if let Some(line) = picks.iter().find_map(|o| session_sets(&ask, o)) {
        eprintln!("{line}");
        return EX_MISSING;
    }
    let rc = answer::answer(env, "human", id, words, false);
    if rc != 0 {
        return rc;
    }
    let sid = c.session.as_str();
    let note = format!("relayed in session {sid}: {note}{}", first(quote, 300));
    sys::fm_set(&f, &[("relayed_by", sid), ("answer_note", &note)]);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_reads_its_kind_and_session_and_unknown_without_one() {
        let c = Caller::parse(r#"{"kind":"human","session":"s1","claude":true,"item":""}"#);
        assert!(c.human() && c.in_session());
        assert_eq!(c.session, "s1");
        let none = Caller::parse("");
        assert_eq!(none.kind, "unknown");
        assert!(!none.in_session());
        assert!(Caller::parse(r#"{"kind":"session","item":"x-p1"}"#).in_session());
    }

    #[test]
    fn a_hit_holds_the_quote_and_a_short_one_only_whole() {
        let lines = concat!(
            "{\"text\":\"Yes,   GO  ahead\",\"shown\":\"ask Ab12\"}\n",
            "{\"text\":\"a\"}\n",
            "not json\n",
            "{\"text\":\"something else\"}\n",
        );
        let h = hits_of(lines, "go ahead");
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].shown, "ask Ab12");
        assert_eq!(hits_of(lines, "A").len(), 1);
        assert_eq!(hits_of(lines, "e").len(), 0);
    }

    #[test]
    fn an_entry_is_read_by_the_lines_naming_the_id_else_whole() {
        let text = "jP2iY3  drop\n2CWWJK return\nthanks";
        assert_eq!(
            id_lines(text, "2cwwjk"),
            (
                "2CWWJK return".into(),
                "jP2iY3 drop 2CWWJK return thanks".into()
            )
        );
        assert_eq!(id_lines("yes,\tgo", "Ab12").0, "yes, go");
    }

    #[test]
    fn a_sheet_answer_takes_one_option_per_line_and_any_other_ask_one() {
        let (q, opts) = (
            "Decision sheet: start each?",
            "recs|leave-all|demo start|demo inbox",
        );
        let picks = |q: &str, said: &str| answer_picks(q, opts, said);
        assert_eq!(
            picks(q, "demo inbox, rest leave-all"),
            Some(vec!["leave-all".into(), "demo inbox".into()])
        );
        assert_eq!(picks(q, "demo start"), Some(vec!["demo start".into()]));
        assert_eq!(picks(q, "demo start, demo inbox"), None, "two for one line");
        assert_eq!(picks(q, "recs, rest leave-all"), None, "two for the rest");
        assert_eq!(picks(q, "go"), None);
        assert_eq!(
            picks("Start each?", "demo inbox, rest leave-all"),
            None,
            "not a sheet"
        );
        let both: Vec<String> = vec!["leave-all".into(), "demo inbox".into()];
        assert_eq!(
            quote_picks_all(opts, "", &both, "Demo inbox, rest leave-all"),
            Ok(())
        );
        assert_eq!(
            quote_picks_all(opts, "", &both, "demo inbox")
                .unwrap_err()
                .0,
            1
        );
        assert_eq!(
            quote_picks_all(opts, "", &both, "go off your recs")
                .unwrap_err()
                .0,
            1
        );
        assert_eq!(
            quote_picks_all(opts, "", &both, "sure thing")
                .unwrap_err()
                .0,
            2
        );
    }

    #[test]
    fn the_flags_come_first_and_the_last_given_wins() {
        let args: Vec<String> = ["--by", "human", "--quote", "yes\tdo  it", "id", "go"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let a = parse(&args, "agent");
        assert_eq!(
            (a.by.as_str(), a.quote.as_deref()),
            ("human", Some("yes do it"))
        );
        assert_eq!(a.rest, &args[4..]);
        let bare: Vec<String> = vec!["--by".into()];
        assert_eq!(parse(&bare, "agent").by, "");
    }
}
