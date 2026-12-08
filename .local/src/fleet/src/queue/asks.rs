//! What an `ask:<id>[=<option>[+<option>]]` hold waits on: the ask's own file under the asks root
//! (`<root>/<project>/<id>.md`, `status:`, `answer:` and `options:` lines), read as the bash
//! `ask_pending` read it. The decision is a pure function of the file's text and of `answer-names`
//! (agent-ask's own reading of which option an answer names), so it is tested with neither.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Strip one trailing sentence mark, as `${s%[.,;:!]}` does.
fn bare(s: &str) -> &str {
    s.strip_suffix(['.', ',', ';', ':', '!']).unwrap_or(s)
}

/// An id as an ask has one: letters, digits, `_` and `-`.
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The first `<root>/*/<id>.md` a shell glob lists (dot dirs skipped, sorted), if any.
pub fn find(root: &Path, id: &str) -> Option<PathBuf> {
    if !is_id(id) {
        return None;
    }
    let mut dirs: Vec<String> = fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| root.join(d).join(format!("{id}.md")))
        .find(|p| p.is_file())
}

/// The ask `id`'s answer vocabulary: none for an id with no ask.
pub fn options_for(root: &Path, id: &str) -> Vec<String> {
    read(root, id).map(|t| options(&t)).unwrap_or_default()
}

/// The first line of `text` that starts with `prefix`, past it: `sed -n '/^k: /{s///p;q;}'`.
fn line_after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(prefix))
}

/// The ask's answer vocabulary: the `options:` line split on `|`, one entry each; none when the
/// ask has no such line or no file.
pub fn options(text: &str) -> Vec<String> {
    match line_after(text, "options:") {
        Some(v) => v
            .trim_start_matches(' ')
            .split('|')
            .map(String::from)
            .collect(),
        None => Vec::new(),
    }
}

/// The options as `$(...)` hands them on: joined by newlines, trailing newlines gone, so an ask
/// with no usable options is the empty string.
pub fn options_text(opts: &[String]) -> String {
    opts.join("\n").trim_end_matches('\n').to_string()
}

/// An option's first word without a trailing sentence mark: the word an answer is matched on.
pub fn option_word(opt: &str) -> &str {
    let w = opt.split(' ').next().unwrap_or("");
    bare(w)
}

/// The text of the ask `id` (no `=option`) under `root`, or None.
pub fn read(root: &Path, id: &str) -> Option<String> {
    let p = find(root, id)?;
    Some(String::from_utf8_lossy(&fs::read(p).ok()?).into_owned())
}

/// agent-ask's answer-names could not be read.
#[derive(Debug)]
pub struct Unreadable;

/// What `agent-ask answer-names <id>` says (its stdout, trailing newlines gone); `Err` when it
/// cannot be read, so a failed read is no answer naming another option.
pub type Names<'a> = &'a dyn Fn(&str) -> Result<String, Unreadable>;

/// Run `<ask_bin> answer-names <id>` with the asks root in `AGENT_ASK_ROOT`.
pub fn answer_names(ask_bin: &str, root: &Path, id: &str) -> Result<String, Unreadable> {
    let out = Command::new(ask_bin)
        .args(["answer-names", id])
        .env("AGENT_ASK_ROOT", root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| Unreadable)?;
    if !out.status.success() {
        return Err(Unreadable);
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string())
}

/// Why the ask `spec` (`<id>[=<option>[+<option>]]`) still holds an item: empty once it is
/// answered, with one of those options when named. `root` is None for an asks root that is no
/// directory (a host whose asks are not synced: never "no such ask", which reads dead).
pub fn pending(root: Option<&Path>, spec: &str, names: Names) -> String {
    let (id, want) = match spec.split_once('=') {
        Some((i, w)) => (i, w),
        None => (spec, ""),
    };
    if !is_id(id) {
        return "not an ask id".into();
    }
    let Some(root) = root.filter(|r| r.is_dir()) else {
        return "asks unreadable".into();
    };
    let Some(text) = read(root, id) else {
        return "no such ask".into();
    };
    let st = line_after(&text, "status: ").unwrap_or("");
    if st != "answered" {
        return if st.is_empty() { "unreadable" } else { st }.into();
    }
    // Any answer releases: the human's, the judge's or an agent's. Who may answer is agent-ask's
    // call, so the gate does not ask again.
    if want.is_empty() {
        return String::new();
    }
    named_want(&text, id, want, names)
}

/// Why an answered ask still holds an item that waits on option(s) `want`: empty when the answer
/// picks one of them, by its first word, by the option agent-ask says it names, or as free text
/// for a want the ask offers.
fn named_want(text: &str, id: &str, want: &str, names: Names) -> String {
    let ans = line_after(text, "answer: ").unwrap_or("");
    let ans = bare(ans.split(' ').next().unwrap_or("")).to_string();
    let said = || if ans.is_empty() { "nothing" } else { &ans };
    let want_l = want.to_lowercase();
    let wrapped = format!("+{want_l}+");
    let opts = options(text);
    // A decision sheet's line or project gate is no option, so no answer picks it: answered, it
    // reads dead and fleet-dispatch settles it. Only on an ask whose options leave the word out.
    if want_l == "line" || want_l == "project" {
        let words: Vec<String> = opts
            .iter()
            .map(|o| bare(&o.split(' ').next().unwrap_or("").to_lowercase()).to_string())
            .collect();
        if words.iter().any(|w| !w.is_empty()) && !words.contains(&want_l) {
            return format!("answered {}, not {want}", said());
        }
    }
    if wrapped.contains(&format!("+{}+", ans.to_lowercase())) {
        return String::new();
    }
    if !ans.is_empty() && !options_text(&opts).is_empty() {
        let Ok(named) = names(id) else {
            return format!("answered {ans}, its option unreadable");
        };
        // Free text releases only a want the ask offers.
        if named.is_empty() {
            for o in &opts {
                let w = option_word(o.trim()).to_lowercase();
                if wrapped.contains(&format!("+{w}+")) {
                    return String::new();
                }
            }
        }
        if !named.contains('\n') && wrapped.contains(&format!("+{}+", named.to_lowercase())) {
            return String::new();
        }
    }
    format!("answered {}, not {want}", said())
}

/// Whether `why` (an answer of `pending`) can never change: an ask goes pending -> answered |
/// cancelled and stays there, so a cancelled ask, one answered with another option or with
/// nothing, and an id no ask has hold an item for good.
pub fn dead(why: &str) -> bool {
    why.starts_with("cancelled")
        || why == "no such ask"
        || why == "not an ask id"
        || (why.starts_with("answered ") && why.contains(", not "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn ask(status: &str, answer: Option<&str>, options: Option<&str>) -> String {
        let mut t = format!("---\nid: X1\nstatus: {status}\n");
        if let Some(o) = options {
            t += &format!("options: {o}\n");
        }
        if let Some(a) = answer {
            t += &format!("answer: {a}\n");
        }
        t + "---\nbody\n"
    }

    fn root_with(name: &str, text: &str) -> Scratch {
        let s = Scratch::new(name);
        write(&s.0.join("proj/X1.md"), text);
        s
    }

    fn no_names(_: &str) -> Result<String, Unreadable> {
        Ok(String::new())
    }

    fn why(s: &Scratch, spec: &str) -> String {
        pending(Some(&s.0), spec, &no_names)
    }

    #[test]
    fn a_pending_or_cancelled_ask_holds_and_says_its_status() {
        let s = root_with("ask-st", &ask("pending", None, None));
        assert_eq!(why(&s, "X1"), "pending");
        let s = root_with("ask-st2", &ask("cancelled", None, None));
        assert_eq!(why(&s, "X1"), "cancelled");
        assert!(dead(&why(&s, "X1")));
    }

    #[test]
    fn a_status_less_ask_is_unreadable_and_not_dead() {
        let s = root_with("ask-unread", "---\nid: X1\n---\n");
        assert_eq!(why(&s, "X1"), "unreadable");
        assert!(!dead("unreadable"));
    }

    #[test]
    fn any_answer_releases_an_ask_that_names_no_option() {
        let s = root_with(
            "ask-any",
            &ask("answered", Some("stop it"), Some("go|stop")),
        );
        assert_eq!(why(&s, "X1"), "");
    }

    #[test]
    fn a_named_option_releases_only_on_its_answer() {
        let s = root_with(
            "ask-opt",
            &ask("answered", Some("go. later"), Some("go|stop")),
        );
        assert_eq!(why(&s, "X1=go"), "");
        assert_eq!(why(&s, "X1=GO+stop"), "");
        // agent-ask names the option an answer picks: "go", so "stop" is not it.
        let go = |_: &str| Ok("go".to_string());
        let said = pending(Some(&s.0), "X1=stop", &go);
        assert_eq!(said, "answered go, not stop");
        assert!(dead(&said));
    }

    #[test]
    fn an_empty_answer_names_nothing() {
        let s = root_with("ask-none", &ask("answered", Some(""), Some("go|stop")));
        assert_eq!(why(&s, "X1=go"), "answered nothing, not go");
    }

    #[test]
    fn free_text_releases_a_want_the_ask_offers_through_its_option_words() {
        let s = root_with(
            "ask-free",
            &ask("answered", Some("hmm"), Some("go now|stop")),
        );
        assert_eq!(why(&s, "X1=go"), "");
        assert_eq!(why(&s, "X1=wait"), "answered hmm, not wait");
    }

    #[test]
    fn answer_names_decides_a_free_text_answer_and_its_failure_holds() {
        let s = root_with("ask-names", &ask("answered", Some("sure"), Some("go|stop")));
        let one = |_: &str| Ok("stop".to_string());
        assert_eq!(pending(Some(&s.0), "X1=stop", &one), "");
        let many = |_: &str| Ok("go\nstop".to_string());
        assert_eq!(
            pending(Some(&s.0), "X1=stop", &many),
            "answered sure, not stop"
        );
        let fail = |_: &str| Err(Unreadable);
        assert_eq!(
            pending(Some(&s.0), "X1=stop", &fail),
            "answered sure, its option unreadable"
        );
        assert!(!dead("answered sure, its option unreadable"));
    }

    #[test]
    fn a_sheets_line_or_project_gate_is_no_option_unless_the_ask_offers_it() {
        let s = root_with("ask-sheet", &ask("answered", Some("go"), Some("go|stop")));
        assert_eq!(why(&s, "X1=line"), "answered go, not line");
        let s = root_with("ask-sheet2", &ask("answered", Some("go"), Some("go|line")));
        assert_eq!(why(&s, "X1=line+go"), "");
        let s = root_with("ask-sheet3", &ask("answered", Some("go"), None));
        assert_eq!(why(&s, "X1=line"), "answered go, not line");
    }

    #[test]
    fn an_unknown_id_a_bad_id_and_a_missing_root_are_told_apart() {
        let s = root_with("ask-miss", &ask("pending", None, None));
        assert_eq!(why(&s, "Zzz"), "no such ask");
        assert!(dead("no such ask"));
        assert_eq!(why(&s, "bad id"), "not an ask id");
        assert!(dead("not an ask id"));
        assert_eq!(
            pending(Some(&s.0.join("nowhere")), "X1", &no_names),
            "asks unreadable"
        );
        assert_eq!(pending(None, "X1", &no_names), "asks unreadable");
        assert!(!dead("asks unreadable"));
    }

    #[test]
    fn options_split_on_the_bar_and_an_empty_line_is_no_option() {
        assert_eq!(options("options:  a one|b\n"), ["a one", "b"]);
        assert_eq!(options("none\n"), Vec::<String>::new());
        assert_eq!(options_text(&options("options: \n")), "");
        assert_eq!(option_word("Go. now"), "Go");
        assert_eq!(option_word("go:"), "go");
    }

    #[test]
    fn the_first_project_dir_wins_and_dot_dirs_are_skipped() {
        let s = Scratch::new("ask-find");
        write(&s.0.join("b/X1.md"), "b");
        write(&s.0.join("a/X1.md"), "a");
        write(&s.0.join(".hidden/X1.md"), "h");
        assert_eq!(find(&s.0, "X1"), Some(s.0.join("a/X1.md")));
        assert_eq!(find(&s.0, "../X1"), None);
    }
}
