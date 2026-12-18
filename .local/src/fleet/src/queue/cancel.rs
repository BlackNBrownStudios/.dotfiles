//! What cancel_guard and quote_check read in words, as store ops: whether an ask offers a cancel or
//! drop option (`ask-offers-cancel`), whether an ask file names an item's whole slug (`ask-names`),
//! whether text says cancel (`cancel-word`, misspellings included), says not (`cancel-not`) or is a
//! cancel answer (`cancel-answer`). The patterns are the ones the bash entry held as AQ_CANCEL_WORD,
//! AQ_CANCEL_NOT and AQ_CANCEL_ANSWERS, run through the same POSIX ERE engine `grep -E` is, so a
//! phrase reads as it did. human-work (humanwork.rs) reads the same matchers.
//!
//! Exit: 0 yes; 1 no; 64 a bad call. The text ops read stdin, so a quote that opens with `-` is no flag.

use super::cli::{options_of, EX_NO};
use crate::call::Call;
use crate::ere::Ere;
use std::io::Read;
use std::path::PathBuf;

pub(crate) const OPS: [(&str, &[&str]); 5] = [
    ("ask-offers-cancel", &["--asks"]),
    ("ask-names", &["--file"]),
    ("cancel-word", &[]),
    ("cancel-not", &[]),
    ("cancel-answer", &[]),
];

/// A word of the human's that asks for a cancel, case-blind: cancel or drop, and the misspellings
/// typed in a hurry (cancle, ccancle, cnacle). 2026-12-05: 'yes ccancle it' and 'CANCLE IT NOW' both
/// read as no answer.
const CANCEL_WORD: &str = "(^|[^a-z])(c+a*n+a*c+[a-z]*l[a-z]*|drop(ped|s)?)([^a-z]|$)";
/// Words in a quote that say the human did not ask for the cancel.
const CANCEL_NOT: &str = "(^|[^a-z])(not|don'?t|never|keep)([^a-z]|$)";

/// Whether any line of `text` has a cancel word, as `grep -iE` reads it.
pub(crate) fn cancel_word(text: &str) -> bool {
    let re = Ere::icase(CANCEL_WORD);
    text.split('\n').any(|l| re.is_match(l))
}

/// Whether any line of `text` says not, don't, never or keep.
pub(crate) fn cancel_not(text: &str) -> bool {
    let re = Ere::icase(CANCEL_NOT);
    text.split('\n').any(|l| re.is_match(l))
}

/// The answers that cancel the human's work: an ask's option of this name, answered with it.
pub(crate) fn is_cancel_answer(line: &str) -> bool {
    matches!(line, "cancel" | "drop")
}

/// Whether any line of `text` is exactly a cancel answer.
pub(crate) fn cancel_answer(text: &str) -> bool {
    text.split('\n').any(is_cancel_answer)
}

/// An option's key as the answer is matched on: cut at the first `=` or blank, one trailing sentence
/// mark off, lower case.
pub(crate) fn option_key(opt: &str) -> String {
    let cut = opt
        .find(|c: char| c == '=' || c.is_whitespace())
        .unwrap_or(opt.len());
    let k = &opt[..cut];
    k.strip_suffix(['.', ',', ';', ':', '!'])
        .unwrap_or(k)
        .to_ascii_lowercase()
}

/// Whether the options include a cancel or drop: the only answers that take the human's work off the
/// queue.
pub(crate) fn offers_cancel(options: &[String]) -> bool {
    options.iter().any(|o| is_cancel_answer(&option_key(o)))
}

/// Whether the ask file's text names the item's whole slug: grep -w took fix-ci from an ask about
/// fix-ci-2 (ar-2717). A period ends it only at a sentence end, so mkt-17.2 is not mkt-17.
pub(crate) fn names(text: &str, slug: &str) -> bool {
    let sl = slug.replace('.', "\\.").replace('+', "\\+");
    let re = Ere::new(&format!(
        "(^|[^A-Za-z0-9_.-]){sl}([^A-Za-z0-9_.-]|$|\\.([^A-Za-z0-9_-]|$))"
    ));
    text.split('\n').any(|l| re.is_match(l))
}

fn stdin() -> String {
    let mut s = String::new();
    // An unreadable stdin reads as empty: nothing said, nothing cancelled.
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

fn exit(yes: bool) -> Result<i32, String> {
    Ok(if yes { 0 } else { EX_NO })
}

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "ask-offers-cancel" => {
            let root = PathBuf::from(c.need("--asks")?);
            let id = c.word(0, "an ask id")?;
            // An id with `=option` on it is the ask's own id, as `options_of` reads it.
            let id = id.split('=').next().unwrap_or(id);
            exit(offers_cancel(&options_of(&root, id)))
        }
        "ask-names" => {
            let slug = c.word(0, "a slug")?;
            let text = std::fs::read(c.need("--file")?)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            exit(names(&text, slug))
        }
        "cancel-word" => exit(cancel_word(&stdin())),
        "cancel-not" => exit(cancel_not(&stdin())),
        "cancel-answer" => exit(cancel_answer(&stdin())),
        _ => unreachable!("OPS lists only the ops above"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_word_is_cancel_or_drop_misspelled_or_not() {
        for yes in [
            "cancel it",
            "yes ccancle it",
            "CANCLE IT NOW",
            "cnacle that",
            "cancelled already",
            "please drop it",
            "dropped",
            "drops",
            "ok, drop.",
            "cancelation",
        ] {
            assert!(cancel_word(yes), "{yes}");
        }
        for no in [
            "dropping it",
            "backdrop",
            "keep it",
            "scancel",
            "candle",
            "",
            "the ca ncel",
        ] {
            assert!(!cancel_word(no), "{no}");
        }
        assert!(cancel_word("keep\ncancel"), "any line counts");
    }

    #[test]
    fn a_not_word_is_not_dont_never_or_keep() {
        for yes in [
            "do not cancel",
            "Don't drop it",
            "dont drop",
            "never drop",
            "KEEP it",
        ] {
            assert!(cancel_not(yes), "{yes}");
        }
        for no in ["cancel it", "knot", "nothing", "keeper", "notice"] {
            assert!(!cancel_not(no), "{no}");
        }
    }

    #[test]
    fn an_answer_is_cancel_or_drop_whole() {
        assert!(cancel_answer("keep\ndrop"));
        assert!(cancel_answer("cancel"));
        assert!(!cancel_answer("cancel it"));
        assert!(!cancel_answer("Drop"));
        assert!(!cancel_answer(""));
    }

    #[test]
    fn an_option_key_is_its_first_word_bare_and_lowered() {
        assert_eq!(option_key("Drop."), "drop");
        assert_eq!(option_key("cancel=stop it"), "cancel");
        assert_eq!(option_key("keep\tthe row"), "keep");
        assert_eq!(option_key("drop it"), "drop");
        assert_eq!(option_key(""), "");
        let o = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(offers_cancel(&o(&["keep", "Drop!"])));
        assert!(!offers_cancel(&o(&["keep", "park"])));
        assert!(!offers_cancel(&[]));
    }

    #[test]
    fn an_ask_names_the_whole_slug() {
        assert!(names("fix-ci is done\n", "fix-ci"));
        assert!(names("about (fix-ci).", "fix-ci"));
        assert!(names("drop fix-ci.", "fix-ci"));
        assert!(names("fix-ci", "fix-ci"));
        assert!(!names("about fix-ci-2", "fix-ci"));
        assert!(!names("mkt-17.2 here", "mkt-17"));
        assert!(!names("prefix-fix-ci", "fix-ci"));
        assert!(!names("Fix-CI", "fix-ci"), "case counts");
        assert!(names("see mkt-17.2 now", "mkt-17.2"));
        assert!(names("see a+b now", "a+b"));
        assert!(!names("see aab now", "a+b"));
        assert!(names("x\nfix-ci\ny", "fix-ci"));
    }
}
