//! The two tables of text that is not the human typing: what our own tooling types into a session
//! (`.config/agent-panel/typed-prefixes.conf`) and what the harness submits as a prompt
//! (`harness-prefixes.conf`). The one reader: the transcript readers, `agent-ask settle-session`
//! and the `agent-ask typed` and `harness-prefixes` verbs bash callers use all go through here.
//!
//! The tables are compiled in. `TYPED_PREFIXES` and `HARNESS_PREFIXES` name a file to read in
//! their place, which is how a test stands in a missing or empty table.

use std::sync::OnceLock;

const TYPED_CONF: &str = include_str!("../../../../.config/agent-panel/typed-prefixes.conf");
const HARNESS_CONF: &str = include_str!("../../../../.config/agent-panel/harness-prefixes.conf");

/// A table's trimmed lines, past its comments and blank lines.
pub(crate) fn conf_lines(conf: &str) -> impl Iterator<Item = &str> {
    conf.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

struct Tables {
    /// `<kind> <text>` lines as (kind, text); a line with no text is no entry.
    typed: Vec<(String, String)>,
    harness: Vec<String>,
    typed_src: String,
    harness_src: String,
}

/// `var`'s file when it names one (unreadable reads as empty), else the compiled-in table; with
/// where it came from, for the message that names a table with no entries.
fn source(var: &str, embedded: &str, default_src: &str) -> (String, String) {
    source_at(std::env::var(var).ok(), embedded, default_src)
}

fn source_at(path: Option<String>, embedded: &str, default_src: &str) -> (String, String) {
    match path.filter(|p| !p.is_empty()) {
        Some(path) => (std::fs::read_to_string(&path).unwrap_or_default(), path),
        None => (embedded.to_string(), default_src.to_string()),
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let (typed, typed_src) = source(
            "TYPED_PREFIXES",
            TYPED_CONF,
            ".config/agent-panel/typed-prefixes.conf",
        );
        let (harness, harness_src) = source(
            "HARNESS_PREFIXES",
            HARNESS_CONF,
            ".config/agent-panel/harness-prefixes.conf",
        );
        Tables {
            typed: conf_lines(&typed)
                .filter_map(|l| l.split_once(char::is_whitespace))
                .map(|(kind, text)| (kind.to_string(), text.trim().to_string()))
                .filter(|(_, text)| !text.is_empty())
                .collect(),
            harness: conf_lines(&harness).map(str::to_string).collect(),
            typed_src,
            harness_src,
        }
    })
}

/// The kind (`task` or `resume`) of the first table line a line of `prompt`, leading whitespace
/// aside, starts with, followed by whitespace or the end of the line. A brief opens with the
/// entry skill the human types too ("/one-shot ..."), so any line counts, not just the first.
/// claude-recall's `fleet_typed` is the same rule, held to `tests/fixtures/typed-prompts.tsv`.
pub fn typed_kind(prompt: &str) -> Option<&'static str> {
    let entries = &tables().typed;
    prompt.lines().map(str::trim_start).find_map(|line| {
        entries
            .iter()
            .find(|(_, text)| {
                line.strip_prefix(text.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            })
            .map(|(kind, _)| kind.as_str())
    })
}

/// A line of `prompt` is one our own tooling types (either kind).
pub fn fleet_typed(prompt: &str) -> bool {
    typed_kind(prompt).is_some()
}

/// `s`, leading whitespace aside, starts with a line of the harness table: a notice the harness
/// submits, not the human.
pub fn harness_text(s: &str) -> bool {
    let s = s.trim_start();
    tables().harness.iter().any(|h| s.starts_with(h.as_str()))
}

/// The harness table's lines.
pub fn harness_prefixes() -> &'static [String] {
    &tables().harness
}

/// The harness table as a compact JSON array, for a jq reader; None when it has no entries.
pub fn harness_prefixes_json() -> Option<String> {
    let table = harness_prefixes();
    (!table.is_empty()).then(|| serde_json::json!(table).to_string())
}

fn no_entries(src: &str) -> String {
    format!("typed-prefixes: no entries in {src}")
}

/// `fleet_typed`, but Err(why) when the typed table has no entries, so a caller can fail closed
/// instead of reading the text as the human.
pub fn fleet_typed_checked(text: &str) -> Result<bool, String> {
    let t = tables();
    if t.typed.is_empty() {
        return Err(no_entries(&t.typed_src));
    }
    Ok(fleet_typed(text))
}

/// `harness_text`, but Err(why) when the harness table has no entries.
pub fn harness_text_checked(text: &str) -> Result<bool, String> {
    let t = tables();
    if t.harness.is_empty() {
        return Err(no_entries(&t.harness_src));
    }
    Ok(harness_text(text))
}

/// Whether the tables say a prompt is not the human typing (`harness_text`, then `fleet_typed`):
/// Ok(true) one says so, Ok(false) neither does, Err(why) a table has no entries.
pub fn typed_by_fleet(text: &str) -> Result<bool, String> {
    if harness_text_checked(text)? {
        return Ok(true);
    }
    fleet_typed_checked(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_hold_entries_of_a_known_kind() {
        assert!(harness_prefixes().len() >= 10);
        let json = harness_prefixes_json().unwrap();
        assert!(json.starts_with("[\"") && !json.contains('\n'), "{json}");
        for line in conf_lines(TYPED_CONF) {
            let (kind, text) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            assert!(
                matches!(kind, "task" | "resume") && !text.trim().is_empty(),
                "typed-prefixes.conf: {line:?} is not `task|resume <text>`"
            );
        }
    }

    #[test]
    fn fleet_typed_follows_the_shared_golden() {
        let golden = include_str!("../../../../tests/fixtures/typed-prompts.tsv");
        let mut n = 0;
        for l in golden
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let (want, text) = l.split_once('\t').expect("fleet|human<TAB>prompt");
            let text = text.replace("\\n", "\n");
            assert_eq!(fleet_typed(&text), want == "fleet", "{text:?}");
            n += 1;
        }
        assert!(n >= 10, "{n} cases");
    }

    #[test]
    fn harness_text_knows_every_notice_and_not_the_human() {
        // Each opened a prompt that settle-session took as the human.
        for p in [
            "[Cross-session idle notice] \"dotfiles-0b\", which you asked to be notified about, is idle now",
            "[Cross-session delivery notice] Your message to another session was held",
            "<agent-message from=\"acc2396b552cd67b1\"> Heads-up from the fixer",
            "<task-notification> <task-id>x</task-id>",
            "  [SYSTEM NOTIFICATION - NOT USER INPUT] This is an automated background-task event",
        ] {
            assert!(harness_text(p), "not harness text: {p}");
            assert_eq!(typed_by_fleet(p), Ok(true), "{p}");
        }
        // Negative control: replies the human types, one that names the notice mid-sentence included.
        for p in [
            "a",
            "yes, arm it",
            "why did the [Cross-session idle notice] cancel it?",
            "Caveat: only if CI is green",
        ] {
            assert!(!harness_text(p), "{p}");
            assert_eq!(typed_by_fleet(p), Ok(false), "{p}");
        }
    }

    #[test]
    fn a_table_with_no_entries_is_an_error_not_the_human() {
        // The tables are read once per process, so the override files are read through `source_at`.
        let dir = std::env::temp_dir().join(format!("prefixes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let none = dir.join("none.conf");
        let named = || Some(none.to_str().unwrap().to_string());
        let (text, src) = source_at(named(), "task kept\n", "default");
        assert_eq!((text.as_str(), src.as_str()), ("", none.to_str().unwrap()));
        std::fs::write(&none, "# only a comment\n\n").unwrap();
        assert_eq!(conf_lines(&source_at(named(), "", "").0).count(), 0);
        for unset in [None, Some(String::new())] {
            let (text, src) = source_at(unset, "task kept\n", "default");
            assert_eq!((text.as_str(), src.as_str()), ("task kept\n", "default"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_table_answers_for_itself() {
        // A fleet-typed text is not harness text, and a notice is not fleet-typed.
        assert_eq!(fleet_typed_checked("/wind-down"), Ok(true));
        assert_eq!(harness_text_checked("/wind-down"), Ok(false));
        let notice = "<task-notification> <task-id>x</task-id>";
        assert_eq!(harness_text_checked(notice), Ok(true));
        assert_eq!(fleet_typed_checked(notice), Ok(false));
    }
}
