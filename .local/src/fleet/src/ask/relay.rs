//! The `answer` verb's guards and the relay: who is calling (`agent-panel caller`, the one
//! derivation), the human's own words in this session's transcript (`agent-panel human`), the proof
//! an attended session gives to record the human's answer, and `said`, the same check for a command
//! that takes the human's word for something no ask carries (agent-hold set --by human).

use super::answer::{self, session_sets, BAD_BY, BY};
use super::reply::{quote_picks, says_go};
use super::sys::{self, Env};
use super::{floor, session, EX_BAD_CALL, EX_MISSING};
use crate::child::{self, Opt, EX_NO_RUN};
use crate::store::caller::Caller;
use crate::store::text::oneline;
use agent_core::asks::{self, named_options, Ask, Scope};
use agent_core::lines::one_line;
use fleet_base::json;

/// An entry of the human's own in the transcript: what they typed, and what they were shown.
pub struct Hit {
    pub text: String,
    pub shown: String,
}

/// How a relay's `answer_note` marks the session's reading of words that name no option.
const READING: &str = "the session's reading of their words as";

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
    let r = child::run(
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
/// ask at the human floor, marked human-only by the judge, or for one protected change
/// (`consent::asks_for_one`), also needs its id in that entry's words or in what they were shown. The
/// answer names one of the ask's options when it has any, and the words do not contradict it: neither the quote nor the human's whole
/// entry names another option ("don't keep them, drop them" does not pick keep). Words that name no
/// option ("yes, go off your recs") are the human answering in the session, which reads which
/// option they mean (`reading_proof` bounds that). Only a pending ask, or one the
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
        (String::new(), false)
    } else {
        quote_reading(opts, notes, id, said, quote)?
    };
    let hits = human_words(c, quote, &made)?;
    if !opts.is_empty() && entries_pick(opts, notes, &picked, id, &hits)? {
        reading = false;
    }
    // Only an ask that is the human's alone needs its id in what the human was shown or typed: an "okay,
    // do it" given before the session showed it is no yes to a decision the human reserved.
    let text = format!("{} {opts}", ask.get("question"));
    let floor = floor::human_floor(env, &text, Some(&f), Some(said));
    let alone = floor.is_some()
        || ask.get("judge_human_only") == "true"
        || super::consent::asks_for_one(&ask);
    if alone {
        let n = norm(id);
        if !hits
            .iter()
            .any(|h| norm(&h.shown).contains(&n) || norm(&h.text).contains(&n))
        {
            return Err(format!("ask {id} is at the human floor: its id is in neither what the human was shown nor their words, so show it and take their yes"));
        }
    }
    if reading {
        reading_proof(env, c, id, quote, &hits, alone)?;
    }
    Ok(if reading {
        format!("{READING} '{picked}': ")
    } else {
        String::new()
    })
}

/// Why the words QUOTE, which name no option of ask ID, may still be read as an answer to it. Words that
/// say go ("go off your recs") or name the ask may, for as many asks as they cover. Any others are read for
/// one ask, and for none that is the human's ALONE. Why: on 2027-01-02 a session recorded "only show me the
/// ones that need me" as the human's yes to about 100 asks, merges and deletions among them (ar-13537).
fn reading_proof(
    env: &Env,
    c: &Caller,
    id: &str,
    quote: &str,
    hits: &[Hit],
    alone: bool,
) -> Result<(), String> {
    let n = norm(id);
    // The whole entry too: a session picks its quote, and "go" is in "only show me what I go through".
    let goes = says_go(quote) && hits.iter().any(|h| says_go(&h.text));
    if goes || hits.iter().any(|h| norm(&h.text).contains(&n)) {
        return Ok(());
    }
    const SHOW: &str =
        "show them each ask as an '<id> <option>' line and take their yes (or quote the words that say go)";
    if alone {
        return Err(format!(
            "the words '{quote}' name no option and say no yes, and ask {id} is the human's alone: {SHOW}"
        ));
    }
    let before = asks::files(&env.root, Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .find(|a| a.get("id") != id && a.get("relayed_by") == c.session && read_from(a, hits));
    match before {
        Some(a) => Err(format!(
            "the words '{quote}' name no option and say no yes, and this session already read that message as the answer to ask {}: {SHOW}",
            a.get("id")
        )),
        None => Ok(()),
    }
}

/// Whether the answer of ask A is a session's reading of words in one of HITS.
fn read_from(a: &Ask, hits: &[Hit]) -> bool {
    let words = a
        .get("answer_note")
        .split_once(READING)
        .and_then(|(_, rest)| rest.split_once("': "))
        .map(|(_, words)| norm(words));
    words.is_some_and(|w| !w.is_empty() && hits.iter().any(|h| norm(&h.text).contains(&w)))
}

/// The option the answer `said` names and whether the session reads them (true when the quote
/// names no option and misses its note), or why the quote refuses them.
fn quote_reading(
    opts: &str,
    notes: &str,
    id: &str,
    said: &str,
    quote: &str,
) -> Result<(String, bool), String> {
    let picked = answer_pick(opts, said).ok_or(format!(
        "the answer '{said}' names none (or more than one) of ask {id}'s options: {opts}"
    ))?;
    match quote_picks(opts, notes, &picked, quote) {
        Ok(()) => Ok((picked, false)),
        Err((2, _)) => Ok((picked, true)),
        Err((_, why)) => Err(format!(
            "the quote '{quote}' does not pick '{picked}': {why}"
        )),
    }
}

/// The one option of `opts` an answer `said` names, or None when it names none or several.
fn answer_pick(opts: &str, said: &str) -> Option<String> {
    let mut names = named_options(opts, said).into_iter();
    names.next().filter(|_| names.next().is_none())
}

/// Whether one of the human's entries picks the option `picked` in its own words, or why one names another
/// option. Lines naming the id that name no option ("<id>:" then "keep" below it) are read as the
/// whole entry.
fn entries_pick(
    opts: &str,
    notes: &str,
    picked: &str,
    id: &str,
    hits: &[Hit],
) -> Result<bool, String> {
    let mut picks = false;
    for h in hits {
        let (mine, whole) = id_lines(&h.text, id);
        let mut r = quote_picks(opts, notes, picked, &mine);
        if matches!(r, Err((2, _))) && mine != whole {
            r = quote_picks(opts, notes, picked, &whole);
        }
        match r {
            Ok(()) => picks = true,
            Err((1, why)) => {
                return Err(format!(
                    "the human's whole message does not pick '{picked}': {why}"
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
    // Held to the end, so relays run at once each see the readings before them (`reading_proof`).
    let _one = match agent_core::files::flock(&env.root.join(".relay.lock")) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("agent-ask: no lock to relay an answer under, so none was recorded: {e}");
            return EX_NO_RUN;
        }
    };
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
    let pick = answer_pick(ask.get("options"), &said);
    if let Some(line) = pick.and_then(|o| session_sets(&ask, &o)) {
        eprintln!("{line}");
        return EX_MISSING;
    }
    let rc = answer::answer(env, "human", id, words, false);
    if rc != 0 {
        return rc;
    }
    let sid = c.session.as_str();
    let note = format!(
        "relayed in session {sid}: {note}{}",
        crate::store::text::cut(&oneline(quote), 300)
    );
    if !sys::fm_set(&f, &[("relayed_by", sid), ("answer_note", &note)]) {
        eprintln!(
            "agent-ask: {id} is answered, but the note of who relayed it could not be written"
        );
        return EX_NO_RUN;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_reading_is_matched_to_the_message_it_read() {
        let hits = [Hit {
            text: "Only show me the ones\nthat need me".into(),
            shown: String::new(),
        }];
        let note = |n: &str| Ask::parse(&format!("id: a\nanswer_note: {n}\n"));
        let read = |words: &str| format!("relayed in session s: {READING} 'yes': {words}");
        assert!(read_from(
            &note(&read("show me the ones that need me")),
            &hits
        ));
        // NEGATIVE CONTROL: another message's words, and a relay that was no reading
        assert!(!read_from(&note(&read("merge them")), &hits));
        assert!(!read_from(&note("relayed in session s: need me"), &hits));
    }

    /// ar-13537: on 2027-01-02 one message that said no yes was recorded as the answer to about 100 asks.
    #[test]
    fn words_that_say_no_go_are_read_for_one_ask_and_none_the_human_alone_answers() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("ask-relay-reading");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let c = Caller::parse(r#"{"kind":"human","session":"sid-r","claude":true}"#);
        assert_eq!(c.session, "sid-r");
        let hits = [Hit {
            text: "only show me the sonse tha ned me".into(),
            shown: "Asks aaaaaa and bbbbbb wait on you".into(),
        }];
        let read = |id: &str, quote: &str, hits: &[Hit], alone: bool| {
            reading_proof(&env, &c, id, quote, hits, alone)
        };
        let said = "only show me the sonse tha ned me";
        assert!(read("aaaaaa", said, &hits, false).is_ok());
        let alone = read("aaaaaa", said, &hits, true).unwrap_err();
        assert!(alone.contains("is the human's alone"), "{alone}");

        let relayed = |sid: &str| {
            let note = format!("relayed in session {sid}: {READING} 'park': {said}");
            let ask =
                format!("id: aaaaaa\nstatus: answered\nrelayed_by: {sid}\nanswer_note: {note}\n");
            write(&s.0.join("asks/demo/aaaaaa.md"), &ask);
        };
        relayed("sid-r");
        // another fragment of the same message is the same message
        let twice = read("bbbbbb", "show me the sonse", &hits, false).unwrap_err();
        assert!(twice.contains("as the answer to ask aaaaaa"), "{twice}");
        // The same ask again is no second one.
        assert!(read("aaaaaa", said, &hits, false).is_ok());

        // NEGATIVE CONTROL: a go answers every ask it covers (ar-7270), words naming the ask answer it, and
        // another session's reading is no reading of this message.
        let go = [Hit {
            text: "lets go off yorue rec for these".into(),
            shown: String::new(),
        }];
        assert!(read("bbbbbb", "go off yorue rec", &go, true).is_ok());
        let named = [Hit {
            text: format!("{said}\nbbbbbb first one"),
            shown: String::new(),
        }];
        assert!(read("bbbbbb", said, &named, true).is_ok());
        // A go word the session cut out of an instruction is none.
        let cut = [Hit {
            text: "only show me the ones i need to go through".into(),
            shown: String::new(),
        }];
        assert!(read("bbbbbb", "go", &cut, true).is_err());
        relayed("sid-other");
        assert!(read("bbbbbb", said, &hits, false).is_ok());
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
    fn an_answer_names_one_option_and_a_row_word_beside_it_is_none() {
        let opts = "recs|start-all|sheet-all";
        assert_eq!(
            answer_pick(opts, "gm-4 drop, rest recs"),
            Some("recs".into())
        );
        assert_eq!(answer_pick(opts, "recs, rest sheet-all"), None);
        assert_eq!(answer_pick(opts, "go"), None);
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

    #[test]
    fn outside_a_session_only_the_human_answers_as_the_human() {
        let s = fleet_base::test_util::Scratch::new("cli-as");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let go = |kind: &str, by: &str| {
            let c = Caller::parse(&format!(
                r#"{{"kind":"{kind}","session":"","claude":false}}"#
            ));
            let w = ["--by", by, "gone", "yes"].map(String::from);
            cli_as(&env, &c, &w)
        };
        // EX_MISSING: the caller was let through, and there is no such ask.
        assert_eq!(go("human", "human"), EX_MISSING);
        assert_eq!(go("machine", "agent"), EX_MISSING);
        assert_eq!(go("machine", "human"), EX_BAD_CALL);
    }
}
