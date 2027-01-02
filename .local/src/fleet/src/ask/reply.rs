//! Reading the human's reply to an ask: is it an answer at all, does it agree with a
//! recommendation, which one option does it pick, does a quote pick an option. settle-session,
//! the judge review and the relay proof read every reply through these (the `store` ops
//! `not-an-answer`, `agrees`, `picked` and `quote-picks`).

use agent_core::asks::{named_options, pipe_fields, word_at};
use fleet_store::store::text::oneline;

/// The approval words of a bare yes ([`bare_yes`]). A word of 4+ letters also matches a listed word
/// of 3+ with its first letter and the same letters or one letter more or fewer, so the human's
/// "suer thansk, go off your ruec" counts and "user", "kill" or "wall" do not. Any other word makes
/// it not bare: "yes i have two ryzen 9s" answered a which-box ask about the other box, and "ok
/// added the login, please try" took the option they did not. 2026-11-18 about 40 asks with a
/// recommend were cancelled by replies like these.
const YES_WORDS: &str = "yes y yep yeah yup ya sure ok okay k kk approve approved agree agreed lgtm go do rec recs recommend recommended recommendation";
/// Words a bare yes may hold besides an approval. "continue" and "proceed" alone are nudges, so
/// they are filler.
const YES_FILLER: &str = "it this that thats thanks thank thx ty you please pls plz lets let us we will ill i off with your youre yours the for ahead sounds good great sweet cool nice perfect fine then here all take makes sense s continue proceed ship";
/// Words that may lead an option in a reply that picks it, besides the yes and filler words ("i'd
/// pick rows", "option 2", "i think b", "use rows"; [`picked_option`]).
const PICK_WORDS: &str = "option options opt pick choose chose choice want id prefer rather number one use just think guess definitely probably";
/// A word that keeps a longer reply from agreeing ([`agrees`]), however it ends: a no, a hold, or a
/// word that makes the yes conditional or later ("do it, keep it", "fix the tests, then do it", "go
/// ahead unless CI is red"). `don` is "don't" typed with a curly apostrophe, which splits the word.
/// A whole bare yes is read before the veto, so "ok then" still agrees.
const YES_VETO: &str = "no not dont don nope nah never wait keep hold stop skip cancel later but then first after before until unless instead except only once when if";

/// The openings of a message that asks rather than answers (`.` stands for any one character, so
/// "what's" with either apostrophe counts).
const QUESTION_LEADS: &[&str] = &[
    "why",
    "what",
    "whats",
    "what.s",
    "how many",
    "how much",
    "were you",
    "are you",
    "did you",
    "do you",
    "can you",
    "could you",
    "is it",
    "is there",
];

/// True when a message to the session cannot answer a free-text ask: a slash command (/name, not a
/// path), a message ending in ?, or one opening with a question word. A hedged answer ending in ?
/// is cancelled too: the session asks again, which costs less than a question recorded as an
/// answer. Words alone cannot tell a reply from a new topic.
pub fn not_an_answer(msg: &str) -> bool {
    let m: Vec<char> = msg.to_lowercase().trim_start().chars().collect();
    let ends_word = |i: usize| m.get(i).is_none_or(|c| c.is_whitespace());
    let slash = m.first() == Some(&'/') && m.get(1).is_some_and(char::is_ascii_lowercase) && {
        let name = |c: &char| c.is_ascii_lowercase() || c.is_ascii_digit() || ":_-".contains(*c);
        ends_word(1 + m[1..].iter().take_while(|c| name(c)).count())
    };
    let leads = |lead: &str| {
        let l: Vec<char> = lead.chars().collect();
        m.len() >= l.len()
            && l.iter().zip(&m).all(|(a, b)| *a == '.' || a == b)
            && ends_word(l.len())
    };
    slash || m.last() == Some(&'?') || QUESTION_LEADS.iter().any(|l| leads(l))
}

/// True when a message is a bare approval: no "?", every word an approval or a filler word, and at
/// least one approval.
fn bare_yes(msg: &str) -> bool {
    !msg.contains('?') && words_only(msg, YES_WORDS, YES_FILLER)
}

/// The words that turn the rest of their clause from a go into an instruction or a question: "only show me
/// what I have to answer", "dont do it". After the go they turn nothing: "do what you can, only ask me the rest".
const GO_ENDS: &str =
    "no not dont don nope nah never wait hold stop cancel only show need needs what whats";

/// Whether a message says go: some clause has an approval word, or "answer" ("answer these and show me what
/// is left"), with no [`GO_ENDS`] word before it. One that does not and names no option ("only show me the
/// ones that need me") is no yes to a pile of asks, so the relay proof reads it for one at most.
pub fn says_go(msg: &str) -> bool {
    let go = |w: &str| {
        let mut yes = YES_WORDS.split_whitespace().chain(["answer"]);
        yes.any(|g| near(w, g))
    };
    let ends = |w: &str| GO_ENDS.split_whitespace().any(|e| e == w);
    msg.split(['.', ',', ';', ':', '!', '?', '\n'])
        .any(|clause| {
            let ws = words(clause);
            let first = ws.iter().position(|w| ends(w) || go(w));
            // "do not go": a do right before such a word belongs to it.
            let undone = |i: usize| ws[i] == "do" && ws.get(i + 1).is_some_and(|w| ends(w));
            first.is_some_and(|i| !ends(&ws[i]) && !undone(i))
        })
}

/// The words of a text: lower case, apostrophes dropped, split at every other character that is
/// not a letter or digit.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('\'', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// True when every word of `text` is one of `must` or `may` (space-separated lists), and, when
/// `must` is not empty, one is of `must` ([`near`] matches a word to a list word). An empty text
/// with an empty `must` is true.
fn words_only(text: &str, must: &str, may: &str) -> bool {
    let in_list = |w: &str, list: &str| list.split_whitespace().any(|l| near(w, l));
    let mut hit = must.is_empty();
    for w in words(text) {
        if in_list(&w, must) {
            hit = true;
        } else if !in_list(&w, may) {
            return false;
        }
    }
    hit
}

/// `t` stands for the listed word `w`: the same word, or, for a `t` of 4+ letters and a `w` of 3+
/// with the same first letter, the same letters in any order with at most one added or left out.
fn near(t: &str, w: &str) -> bool {
    if t == w {
        return true;
    }
    let (n, m) = (t.chars().count(), w.chars().count());
    if n < 4 || m < 3 || n.abs_diff(m) > 1 || t.chars().next() != w.chars().next() {
        return false;
    }
    let (mut a, mut b): (Vec<char>, Vec<char>) = (t.chars().collect(), w.chars().collect());
    a.sort_unstable();
    b.sort_unstable();
    // `long` is `short`, both sorted, with one letter more.
    let one_more = |long: &[char], short: &[char]| {
        long.len() == short.len() + 1
            && (0..long.len()).any(|i| long[..i] == short[..i] && long[i + 1..] == short[i..])
    };
    a == b || one_more(&a, &b) || one_more(&b, &a)
}

/// True when a reply agrees with a recommendation: the whole message is a bare yes, or it ends in
/// a yes phrase: from some clause on to the end, two or more words that are a bare yes ("why ask
/// me, do it", "already landed. go ahead, thanks"). A clause starts after . , ; : ! or a line
/// break. A reply holding a "?" or a veto word ([`YES_VETO`]) never agrees: a question may be a
/// real one ("what does the drain delete? go ahead"), and "do it, but only after the PR merges" is
/// not a yes. One word alone is not a phrase, so "ok, added the login" and "yes, i have two ryzen
/// 9s" agree with nothing. The veto reads the whole reply, so "no problem, go ahead" records
/// nothing. 2026-11-30: "why ask me, do it" missed the bare yes, its ask closed unanswered, and the
/// session asked the same drop again (ar-7267).
pub fn agrees(msg: &str) -> bool {
    if bare_yes(msg) {
        return true;
    }
    if msg.contains('?') {
        return false;
    }
    let m = msg.to_lowercase().replace('\'', "");
    let veto: Vec<&str> = YES_VETO.split_whitespace().collect();
    if words(&m).iter().any(|w| veto.contains(&w.as_str())) {
        return false;
    }
    let mut rest = m.as_str();
    while let Some(i) = rest.find(['.', ',', ';', ':', '!', '\n']) {
        rest = &rest[i + 1..];
        if words(rest).len() >= 2 && bare_yes(rest) {
            return true;
        }
    }
    false
}

/// The one option a message to the session picks; None when it picks none. A pick is a reply, not
/// a mention. A message holding a "?" or reading as a question or a slash command
/// ([`not_an_answer`]) picks nothing. Inside a clause (split at a ( or ), at . , ; : ! before a
/// space, or at a line break, so an option such as 0.5.3 stays whole) an option picks only when it
/// leads the clause: every word before it is an approval, filler or pick word ([`words_only`],
/// [`PICK_WORDS`]), so "ok b", "i think b" and "no, wait for the row" pick, and "still many rows"
/// only names rows. When the message names no option, a clause that is a card number with only
/// such words around it ("2", "option 2") picks that option, 1 the first. Clauses that pick two
/// different options pick none. 2026-12-06: "ok waht happenenig? still many rows.. seesm liike
/// queu eis low?" was recorded as option `rows` of the decision sheet ZxtnXD (ar-7791).
pub fn picked_option(options: &str, msg: &str) -> Option<String> {
    let m = msg.to_lowercase();
    if m.contains('?') || not_an_answer(&m) {
        return None;
    }
    let opts = pipe_fields(options);
    let whole = m.trim().trim_end_matches(['.', '!']);
    if let Some(o) = opts
        .iter()
        .find(|o| !o.is_empty() && o.to_lowercase() == whole)
    {
        return Some(o.to_string());
    }
    let any = named_options(options, &m).len();
    let lead = format!("{YES_WORDS} {YES_FILLER} {PICK_WORDS}");
    let mut text = m.replace(['(', ')'], "\n").replace('\t', " ");
    for sep in [". ", ", ", "; ", ": ", "! "] {
        text = text.replace(sep, "\n");
    }
    let mut picks: Vec<String> = Vec::new();
    for clause in text.split('\n') {
        let named = named_options(options, clause);
        if let [one] = named.as_slice() {
            let c: Vec<char> = clause.chars().collect();
            let w: Vec<char> = one.to_lowercase().chars().collect();
            if let Some(at) = word_at(&w, &c) {
                if words_only(&c[..at].iter().collect::<String>(), "", &lead) {
                    picks.push(one.clone());
                }
            }
        } else if any == 0 && named.is_empty() {
            if let Some((n, around)) = card_number(clause) {
                if (1..=opts.len()).contains(&n) && words_only(&around, "", &lead) {
                    picks.push(opts[n - 1].to_string());
                }
            }
        }
    }
    let first = picks.first()?;
    (!first.is_empty() && picks.iter().all(|p| p == first)).then(|| first.clone())
}

/// The first card number in a clause: one or two digits with neither a letter nor a digit before
/// them, and after them the end or a character that is neither a letter, a digit nor a `.` (so a
/// version such as 0.5 is no card number). Returns the number and the clause with it cut out (a
/// space in its place).
fn card_number(clause: &str) -> Option<(usize, String)> {
    let c: Vec<char> = clause.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    (0..c.len()).find_map(|d| {
        if !digit(d) || (d > 0 && c[d - 1].is_alphanumeric()) {
            return None;
        }
        let len = (d..c.len()).take_while(|&i| digit(i)).count();
        let after_ok = c
            .get(d + len)
            .is_none_or(|x| !x.is_alphanumeric() && *x != '.');
        if len > 2 || !after_ok {
            return None;
        }
        let n = c[d..d + len].iter().collect::<String>().parse().ok()?;
        let cut = |r: &[char]| r.iter().collect::<String>();
        Some((n, format!("{} {}", cut(&c[..d]), cut(&c[d + len..]))))
    })
}

/// Ok when the human's words `quote` pick `opt` of `options`: they name it, or they and its note
/// in `notes` (`option_notes`, in the options' order) hold one another (either may be the longer,
/// a fragment of 8+ characters), and they name no other option. Else why, with code 1 when they
/// name another option and 2 when they name none and leave the pick to the session's reading.
pub fn quote_picks(
    options: &str,
    notes: &str,
    opt: &str,
    quote: &str,
) -> Result<(), (i32, String)> {
    let names = named_options(options, quote);
    if names == [opt] {
        return Ok(());
    }
    if !names.is_empty() {
        // The bash joined on "," and then turned every "," into " and ", an option's own included.
        let they = names.join(",").replace(',', " and ");
        return Err((1, format!("they name {they}, not {opt}")));
    }
    let q = oneline(&quote.to_lowercase());
    let notes = pipe_fields(notes);
    let hit = pipe_fields(options).iter().enumerate().any(|(i, o)| {
        *o == opt && {
            let note = oneline(notes.get(i).copied().unwrap_or("")).to_lowercase();
            !note.is_empty() && (q.contains(&note) || (q.chars().count() >= 8 && note.contains(&q)))
        }
    });
    if hit {
        Ok(())
    } else {
        Err((
            2,
            format!("they name no option and do not match {opt}'s note"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_go_is_an_approval_or_answer_word_typos_included() {
        for m in [
            "go off your recs",
            "lets go off yorue rec for these",
            "all reast can yog off you redc",
            "answer thes eand show me whats left",
            "ok do what can be done only ask me the human specific ones",
            "no more questions, go ahead",
            "yes",
        ] {
            assert!(says_go(m), "{m}");
        }
        // What one session read as a yes to about 100 asks on 2027-01-02 (ar-13537).
        for m in [
            "only show me the sonse tha ned me",
            "i told YOu TOD ONLY SHOW ME THEONES IYOU END ME FOR",
            "GET IT TO ONLY HAT NEEDS ME",
            "only show me what I have to answer",
            "show me the ones I need to go through",
            "don't do it",
            "no, do not go",
            "do not merge those",
            "",
        ] {
            assert!(!says_go(m), "{m}");
        }
    }

    #[test]
    fn not_an_answer_is_a_slash_command_a_question_or_a_question_lead() {
        for m in [
            "/wind-down",
            "  /fix-red now",
            "/a",
            "is that done?",
            "Why not",
            "what's up",
            "what\u{2019}s up",
            "How many are left",
            "could you check",
            "is there more",
        ] {
            assert!(not_an_answer(m), "{m}");
        }
        for m in [
            "/home/me/x",
            "/1",
            "go ahead",
            "whatever works",
            "is it",
            "it is done",
            "",
            "why? no",
        ] {
            assert_eq!(not_an_answer(m), m == "is it", "{m}");
        }
    }

    #[test]
    fn a_bare_yes_is_approvals_and_filler_with_one_approval() {
        for m in [
            "yes",
            "Sure, thanks!",
            "suer thansk, go off your ruec",
            "ok then",
            "let's go",
            "go ahead please",
        ] {
            assert!(bare_yes(m), "{m}");
        }
        for m in [
            "thanks",
            "yes?",
            "yes i have two ryzen 9s",
            "user",
            "kill",
            "wall",
            "ok added the login, please try",
            "",
        ] {
            assert!(!bare_yes(m), "{m}");
        }
    }

    #[test]
    fn words_only_with_no_must_list_needs_only_listed_words() {
        assert!(words_only("", "", "a b"));
        assert!(words_only("i think", "", "i think"));
        assert!(!words_only("i really think", "", "i think"));
        assert!(!words_only("", "yes", ""));
    }

    #[test]
    fn near_takes_one_letter_more_or_fewer_or_a_swap_of_a_long_word() {
        assert!(near("thansk", "thanks"));
        assert!(near("thnks", "thanks"), "one letter fewer");
        assert!(near("thankss", "thanks"), "one letter more");
        assert!(!near("user", "sure"), "another first letter");
        assert!(!near("oky", "okay"), "under 4 letters");
        assert!(!near("thnk", "thanks"), "two letters fewer");
    }

    #[test]
    fn agrees_takes_a_trailing_yes_phrase_and_no_veto() {
        for m in [
            "yes",
            "why ask me, do it",
            "already landed. go ahead, thanks",
            "ok then",
            "looked at it\ngo ahead",
        ] {
            assert!(agrees(m), "{m}");
        }
        for m in [
            "what does the drain delete? go ahead",
            "do it, but only after the PR merges",
            "no problem, go ahead",
            "ok, added the login",
            "yes, i have two ryzen 9s",
            "fix the tests, then do it",
            "don\u{2019}t, go ahead",
            "already landed",
        ] {
            assert!(!agrees(m), "{m}");
        }
    }

    #[test]
    fn picked_option_reads_a_leading_option_or_a_card_number() {
        let p = |o: &str, m: &str| picked_option(o, m);
        assert_eq!(p("a|b|c", "ok b").as_deref(), Some("b"));
        assert_eq!(p("a|b|c", "i think b").as_deref(), Some("b"));
        assert_eq!(p("approve|hold", "Approve.").as_deref(), Some("approve"));
        assert_eq!(
            p("go|rows", "still many rows"),
            None,
            "a mention, not a pick"
        );
        assert_eq!(
            p(
                "go|rows",
                "ok waht happenenig? still many rows.. seesm liike queu eis low?"
            ),
            None
        );
        assert_eq!(p("a|b", "b?"), None);
        assert_eq!(p("a|b", "/pick b"), None);
        assert_eq!(p("keep|drop|later", "2").as_deref(), Some("drop"));
        assert_eq!(p("keep|drop|later", "option 3").as_deref(), Some("later"));
        assert_eq!(p("keep|drop", "option 3"), None, "past the last card");
        assert_eq!(p("keep|drop", "0"), None);
        assert_eq!(
            p("keep|drop|later", "1.5"),
            None,
            "a version is no card number"
        );
        assert_eq!(
            p("keep|drop", "about 2 things"),
            None,
            "other words around it"
        );
        assert_eq!(p("a|b", "ok a. b"), None, "two different picks");
        assert_eq!(p("a|b", "ok a. a!").as_deref(), Some("a"));
        assert_eq!(p("0.5.3|0.6", "0.5.3, go").as_deref(), Some("0.5.3"));
        assert_eq!(p("x|y", "yes (y)").as_deref(), Some("y"));
        assert_eq!(p("", "1"), None, "no options");
    }

    #[test]
    fn card_number_cuts_the_first_lone_number() {
        assert_eq!(card_number("option 2"), Some((2, "option  ".into())));
        assert_eq!(card_number("2.5"), Some((5, "2. ".into())));
        assert_eq!(card_number("07"), Some((7, " ".into())));
        assert_eq!(card_number("123"), None);
        assert_eq!(card_number("a2"), None);
        assert_eq!(card_number("2x"), None);
    }

    #[test]
    fn quote_picks_names_the_option_or_matches_its_note() {
        let (o, n) = ("keep|drop", "leave them as they are|delete the old rows");
        assert_eq!(quote_picks(o, n, "drop", "drop them"), Ok(()));
        assert_eq!(
            quote_picks(o, n, "drop", "don't keep them, drop them"),
            Err((1, "they name keep and drop, not drop".into()))
        );
        assert_eq!(
            quote_picks(o, n, "drop", "yes, Delete the old\nrows now"),
            Ok(())
        );
        assert_eq!(
            quote_picks(o, n, "drop", "old rows"),
            Ok(()),
            "a fragment of 8+"
        );
        assert_eq!(
            quote_picks(o, n, "drop", "rows"),
            Err((2, "they name no option and do not match drop's note".into())),
            "under 8 characters"
        );
        assert_eq!(
            quote_picks(o, "", "drop", "go off your recs")
                .unwrap_err()
                .0,
            2
        );
    }
}
