//! Pending asks (`agent-ask`): which Claude sessions are waiting on the human.
//!
//! An ask is a file `<root>/<project>/<id>.md`
//! carrying a `status: pending` line, and it belongs to the session named on its
//! `claude_session: <id>` line. Only the asking session owns an ask; the tmux
//! session name is not a fallback. A parked ask (`parked_until` still ahead) is not pending,
//! the test of `agent-ask:is_parked` (owners.json, "Whether an ask is pending").
//!
//! [`Ask`] is the one reader of an ask file: `agent-ask`'s native verbs (the fleet crate), the
//! bash libs through its `store` ops and every view here read a file through it, so no reader
//! parses the frontmatter its own way.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// `$AGENT_ASK_ROOT` when set and not empty, else `~/.agent/asks`.
pub fn root() -> PathBuf {
    crate::store::env_dir("AGENT_ASK_ROOT", "asks")
}

/// The `question:` line of ask `id` under `root()`; empty when there is no such ask.
pub fn question(id: &str) -> String {
    find(&root(), id)
        .and_then(|p| Ask::read(&p))
        .map_or_else(String::new, |a| a.get("question").to_string())
}

/// The word that, leading an answer or the note of the option it picks, names other board rows
/// for delivery to reopen in the asker's place (the fleet's ask/named.rs).
pub const REOPEN: &str = "reopen";

/// Whether `text`'s first word is [`REOPEN`] (any case, marks around it aside) and ends no sentence:
/// "reopen ar-1" and "Reopen, ar-1" lead with it, "reopen. ar-1 waits" and "do not reopen ar-1" do
/// not.
pub fn leads_with_reopen(text: &str) -> bool {
    text.split_whitespace().next().is_some_and(|w| {
        !w.ends_with(['.', ';', ':', '!', '?'])
            && w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .eq_ignore_ascii_case(REOPEN)
    })
}

/// One ask file: its flat `key: value` lines in file order. A line is a field when it holds `": "`
/// after a non-empty key (the key is the text before the first one). [`Ask::get`] reads a key's
/// first line, as `load_ask` and `agent-ask list` always did; [`Ask::all`] reads every line of
/// it (a joined ask has one `claude_session:` a session). Any other line (a body line) is none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    fields: Vec<(String, String)>,
}

impl Ask {
    pub fn parse(text: &str) -> Ask {
        let mut fields: Vec<(String, String)> = Vec::new();
        // Not `lines()`: it would also take a `\r` off a value that ends with one.
        for line in text.split('\n') {
            let Some((k, v)) = line.split_once(": ") else {
                continue;
            };
            if !k.is_empty() {
                fields.push((k.to_string(), v.to_string()));
            }
        }
        Ask { fields }
    }

    /// The ask in the file at `path`; None when it cannot be read.
    pub fn read(path: &Path) -> Option<Ask> {
        // Bytes, lossily: an ask with a torn character is still an ask the human owes an answer.
        fs::read(path)
            .ok()
            .map(|b| Ask::parse(&String::from_utf8_lossy(&b)))
    }

    /// The value of `key`, empty when the ask has no such line.
    pub fn get(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    /// The value of every line of `key`, in file order.
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// `options:` as `a|b|c` splits for a reader, as `read -ra` with `IFS='|'` splits it: a final
    /// empty field is not one.
    pub fn options(&self) -> Vec<&str> {
        pipe_fields(self.get("options"))
    }

    /// The options its `answer:` names ([`named_options`]); none for an ask with no options or no answer.
    pub fn answer_names(&self) -> Vec<String> {
        named_options(self.get("options"), self.get("answer"))
    }

    /// `option_notes:`, pipe-aligned with `options:`.
    pub fn notes(&self) -> Vec<&str> {
        pipe_fields(self.get("option_notes"))
    }

    /// `parked_until` (UTC, `agent-ask`'s format) is after `now` (epoch seconds), whatever the
    /// status: callers of the bash `is_parked` asked it of pending asks. A hand-edited value in
    /// another shape reads as not parked.
    pub fn parked(&self, now: u64) -> bool {
        crate::transcript::iso_epoch(self.get("parked_until")).is_some_and(|until| until > now)
    }

    /// Routed to the human's sheet (agent-ask `route_physical`, the bash `is_routed`): cancelled,
    /// with the sheet row it stands for named (`routed_row:`, the id of the ask whose id the row
    /// carries). The row's close answers it (ask::answer in the fleet crate).
    pub fn routed(&self) -> bool {
        self.get("status") == "cancelled" && !self.get("routed_row").is_empty()
    }

    /// The board row a pending ask waits on and the option its close answers (`waits_row:` and
    /// `waits_option:`, set at post when one option's note names one open row): the row's close
    /// answers it (ask::answer in the fleet crate). None for any other ask.
    pub fn row_wait(&self) -> Option<(&str, &str)> {
        let (row, opt) = (self.get("waits_row"), self.get("waits_option"));
        (self.get("status") == "pending" && !row.is_empty() && !opt.is_empty())
            .then_some((row, opt))
    }

    /// Its check will answer this ask, so it asks no person: a question or gate with a check, that
    /// the judge did not send to the human, that is no physical act or credential (a check on one
    /// only observes it), and that the settle does not refuse (`check_left:`, agent-ask check.rs).
    pub fn machine_wait(&self) -> bool {
        matches!(self.get("kind"), "question" | "gate")
            && !self.get("check").is_empty()
            && !self.get("host").is_empty()
            && self.get("audit_of").is_empty()
            && self.get("set").replace('|', "").is_empty()
            && self.get("judge") != "human"
            && self.get("judge_human_only") != "true"
            && !matches!(
                self.get("judge_type"),
                "human_physical_action" | "credential_or_account"
            )
            && self.get("check_left").is_empty()
    }

    /// A machine wait that has outlasted the p99 of the settled ones (`check_late:`, written by the
    /// due pass): its check may never pass, so it is stuck on the board and back with the human.
    pub fn check_late(&self) -> bool {
        self.machine_wait() && self.get("check_late") == "true"
    }

    /// The answer delivery runs: a human's given beside the judge's or a hold's
    /// (`delivery_answer`), else the ask's own `answer:`.
    pub fn delivered_answer(&self) -> &str {
        match self.get("delivery_answer") {
            "" => self.get("answer"),
            beside => beside,
        }
    }

    /// Whether the answer's delivery is still to run: queued, or claimed and running.
    pub fn delivery_open(&self) -> bool {
        matches!(self.get("delivery"), "queued" | "delivering")
    }

    /// Whether the answer delivery runs, or the note of the option it picks, leads with
    /// [`REOPEN`]: delivery may reopen other rows in the asker's place (the fleet's ask/named.rs).
    pub fn answer_reopens(&self) -> bool {
        let said = self.delivered_answer();
        leads_with_reopen(said) || leads_with_reopen(self.picked_note(said))
    }

    /// The ask's `id:`, else the file name's stem.
    pub fn id_or<'a>(&'a self, path: &'a Path) -> &'a str {
        let id = self.get("id");
        if id.is_empty() {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
        } else {
            id
        }
    }

    /// The note of the option an answer `said` picks by its first word (the last option that word
    /// spells, any case, after one trailing `. , ; : !`); empty for none.
    pub fn picked_note(&self, said: &str) -> &str {
        let first = said.split(' ').next().unwrap_or_default();
        let pick = first
            .strip_suffix(['.', ',', ';', ':', '!'])
            .unwrap_or(first);
        let notes = self.notes();
        let mut meaning = "";
        for (i, opt) in self.options().iter().enumerate() {
            if opt.to_lowercase() == pick.to_lowercase() {
                meaning = notes.get(i).copied().unwrap_or("");
            }
        }
        meaning
    }

    /// What the human's answer `said` means as one line for the brief of the item it released:
    /// the question, the answer and the note of the option its first word picks (`picked_note`).
    pub fn decision_line(&self, said: &str) -> String {
        let meaning = self.picked_note(said);
        let tail = if meaning.is_empty() {
            String::new()
        } else {
            format!(" ({meaning})")
        };
        format!("{} Answer: {said}{tail}", self.get("question"))
    }
}

/// The fields of a `|` list, as bash `IFS='|' read -ra` splits it: none for an empty one, a trailing
/// `|` adds no empty field, and an empty field inside stays (an option's note keeps its place).
pub fn pipe_fields(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<&str> = s.split('|').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// Which asks a listing covers.
pub enum Scope<'a> {
    /// Every project's.
    All,
    /// One project's directory under the root.
    Project(&'a str),
}

/// The ask files in `scope` under `root` (`<root>/<project>/<id>.md`, nothing deeper, no
/// `.lock` or temp file), in the order the directory lists them.
pub fn files(root: &Path, scope: Scope) -> Vec<PathBuf> {
    let md = |dir: &Path| -> Vec<PathBuf> {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| crate::paths::has_suffix(p, crate::paths::MD) && p.is_file())
            .collect()
    };
    match scope {
        Scope::Project(p) => md(&root.join(p)),
        Scope::All => fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .flat_map(|d| md(&d))
            .collect(),
    }
}

/// The path of ask `id` under `root`, whichever project holds it; None when there is none. Two
/// projects holding the id resolve as the shell glob `<root>/*/<id>.md` of `ask_file` did: the
/// first project directory by name, dot directories skipped.
pub fn find(root: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| d.join(format!("{id}.md")))
        .find(|p| p.is_file())
}

/// Each option of `options` (`a|b|c`) that `text` names, in option order, lower-case compared;
/// none when it names none. The text that is exactly an option names it alone. Else an option
/// counts as a whole word, and one seen only inside a longer named one does not count:
/// approve-with-edits names one option, not approve as well. A one-letter option counts only as a
/// token of its own, followed by punctuation, the end, or a list word ("a", "b: ...", "a (note)",
/// "go with b", "a or b"), never by a word: "a new problem" is the article, which read "in
/// session: New problem found: a ..." as option a. The bash
/// `named_options_into` has the same cases.
pub fn named_options(options: &str, text: &str) -> Vec<String> {
    let t: Vec<char> = text.to_lowercase().trim().chars().collect();
    let opts = pipe_fields(options);
    let want: String = t.iter().collect();
    for opt in &opts {
        if !opt.is_empty() && opt.to_lowercase() == want {
            return vec![opt.to_string()];
        }
    }
    let whole: Vec<char> = text.to_lowercase().chars().collect();
    let mut hits: Vec<&str> = Vec::new();
    for opt in &opts {
        let o: Vec<char> = opt.to_lowercase().chars().collect();
        let named = if o.len() == 1 && o[0].is_alphanumeric() {
            token_named(&t, o[0])
        } else {
            !opt.is_empty() && word_in(&o, &whole)
        };
        if named {
            hits.push(opt);
        }
    }
    hits.iter()
        .filter(|opt| {
            !hits
                .iter()
                .any(|other| other != *opt && other.to_lowercase().contains(&opt.to_lowercase()))
        })
        .map(|s| s.to_string())
        .collect()
}

/// `word` occurs in `hay` as a whole word, as `grep -wF` reads it: at some occurrence the
/// character on each side is not a letter, digit or underscore.
pub fn word_in(word: &[char], hay: &[char]) -> bool {
    word_at(word, hay).is_some()
}

/// The offset in `hay` of the first whole-word occurrence of `word` ([`word_in`]).
pub fn word_at(word: &[char], hay: &[char]) -> Option<usize> {
    if word.is_empty() || hay.len() < word.len() {
        return None;
    }
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    (0..=hay.len() - word.len()).find(|&i| {
        hay[i..i + word.len()] == *word
            && (i == 0 || !word_char(hay[i - 1]))
            && hay.get(i + word.len()).is_none_or(|c| !word_char(*c))
    })
}

const LIST_WORDS: [&str; 4] = ["or", "and", "vs", "nor"];

/// A one-letter option `o` named in the trimmed lower-case `t`: as a token after a non-alphanumeric
/// (or the start) that is followed by the end, a punctuation mark, or white space and then
/// the end, a punctuation mark or a list word; or after a list word and white space.
fn token_named(t: &[char], o: char) -> bool {
    let before_ok = |i: usize| i == 0 || !t[i - 1].is_alphanumeric();
    let punct = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
    // The length of the list word at `i`, when one stands there as a word of its own.
    let list_word = |i: usize| -> Option<usize> {
        LIST_WORDS.iter().find_map(|w| {
            let n = w.chars().count();
            let hit = t.len() >= i + n && t[i..i + n].iter().copied().eq(w.chars());
            (hit && t.get(i + n).is_none_or(|c| !c.is_alphanumeric())).then_some(n)
        })
    };
    let tail_ok = |from: usize| match t.get(from) {
        None => true,
        Some(&c) if punct(c) => true,
        Some(c) if c.is_whitespace() => {
            let at = from + t[from..].iter().take_while(|c| c.is_whitespace()).count();
            t.get(at).is_none_or(|&c| punct(c)) || list_word(at).is_some()
        }
        Some(_) => false,
    };
    let after_list_word = |i: usize| match list_word(i) {
        Some(n) => {
            let ws = t[i + n..].iter().take_while(|c| c.is_whitespace()).count();
            ws > 0
                && t.get(i + n + ws) == Some(&o)
                && t.get(i + n + ws + 1).is_none_or(|c| !c.is_alphanumeric())
        }
        None => false,
    };
    (0..t.len()).any(|i| before_ok(i) && ((t[i] == o && tail_ok(i + 1)) || after_list_word(i)))
}

/// One pending ask: its id (the `id:` line, else the file name), the Claude sessions it names (every
/// non-empty `claude_session:` line; a blocker ask names every session it stops), and its
/// `parked_until` while that is ahead ([`Ask::parked`]), else empty.
pub struct Pending {
    pub id: String,
    pub sessions: Vec<String>,
    pub parked_until: String,
    /// The queue item it was filed for (`agent-ask post --task`), empty for none.
    pub task: String,
    /// The PR its question is about (`<owner>/<repo>#<N>`), empty for none.
    pub about_pr: String,
}

/// Every pending ask under `root`, parked or not, by path.
pub fn pending_all(root: &Path, now: u64) -> Vec<Pending> {
    let mut paths = files(root, Scope::All);
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let ask = Ask::read(&path)?;
            if ask.get("status") != "pending" {
                return None;
            }
            let sessions = ask
                .all("claude_session")
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            let until = if ask.parked(now) {
                ask.get("parked_until")
            } else {
                ""
            };
            Some(Pending {
                id: ask.id_or(&path).to_string(),
                sessions,
                parked_until: until.to_string(),
                task: ask.get("task").to_string(),
                about_pr: ask.get("about_pr").to_string(),
            })
        })
        .collect()
}

/// Every pending, unparked ask under `root` as (its id, the Claude sessions it names).
fn pending(root: &Path) -> Vec<(String, Vec<String>)> {
    pending_all(root, crate::now_secs())
        .into_iter()
        .filter(|p| p.parked_until.is_empty())
        .map(|p| (p.id, p.sessions))
        .collect()
}

/// Claude session id -> the id of a pending ask it owns under `root`. A session with several
/// keeps the first one read.
pub fn pending_sessions(root: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (id, sessions) in pending(root) {
        for sid in sessions {
            out.entry(sid).or_insert_with(|| id.clone());
        }
    }
    out
}

/// How many pending asks under `root` name none of the `live` Claude sessions: a session that
/// ended, or no session at all (a headless job's). Prefix y is their only home.
pub fn without_live_owner(root: &Path, live: &HashSet<&str>) -> usize {
    pending(root)
        .iter()
        .filter(|(_, sessions)| !sessions.iter().any(|s| live.contains(s.as_str())))
        .count()
}

/// Whether the `asks` a session row counts all wait on something other than the session: the human parked
/// them, or a session outside its item filed them (`outside`). The hub and the shepherd both ask this.
pub fn none_its_own(asks: i64, parked: i64, outside: i64) -> bool {
    parked + outside > 0 && parked + outside >= asks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_wait_is_a_machines_except_for_a_persons_act_or_decision() {
        let base = "kind: gate\ncheck: gh pr view 42\nhost: worker\n";
        assert!(Ask::parse(base).machine_wait());
        assert!(Ask::parse(&base.replace("gate", "question")).machine_wait());
        for extra in [
            "judge_type: human_physical_action\njudge_rule: knowledge\n",
            "judge_type: credential_or_account\n",
            "judge_human_only: true\n",
            "audit_of: older\n",
            "set: capacity=4\n",
            "judge: human\njudge_rule: gate\n",
            "judge: human\njudge_rule: ci-capacity\n",
            "judge: human\njudge_rule: unclear-ask\n",
            "check_left: its answer releases no item\n",
        ] {
            assert!(
                !Ask::parse(&format!("{base}{extra}")).machine_wait(),
                "{extra}"
            );
        }
        for text in [
            "kind: gate\n",
            "kind: approval\ncheck: true\nhost: worker\n",
            "kind: gate\ncheck: true\n",
        ] {
            assert!(!Ask::parse(text).machine_wait(), "{text}");
        }
    }

    fn ask(root: &Path, project: &str, id: &str, status: &str, session: &str) {
        let dir = root.join(project);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{id}.md")),
            format!("id: {id}\nproject: {project}\nstatus: {status}\nclaude_session: {session}\nquestion: ok?\n"),
        )
        .unwrap();
    }

    #[test]
    fn only_pending_asks_mark_their_own_session() {
        let root = std::env::temp_dir().join(format!("agent-panel-asks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        ask(&root, "dotfiles", "a1", "pending", "sid-pending");
        // Negative controls: the same rule must leave these sessions unmarked.
        ask(&root, "dotfiles", "a2", "answered", "sid-answered");
        ask(&root, "other", "a3", "cancelled", "sid-cancelled");
        ask(&root, "other", "a4", "stale", "sid-stale");
        // A `pending` word anywhere but the status line is not pending.
        fs::write(
            root.join("other").join("a5.md"),
            "status: answered\nclaude_session: sid-mention\nanswer: pending review\n",
        )
        .unwrap();
        // Not an ask file.
        fs::write(
            root.join("other").join("a6.txt"),
            "status: pending\nclaude_session: sid-txt\n",
        )
        .unwrap();
        // A headless job's ask names no session: it marks none, but it is still pending.
        ask(&root, "other", "a7", "pending", "");
        // A parked ask (date ahead) is not pending; one whose date has passed is again.
        let parked = |id: &str, session: &str, until: &str| {
            ask(&root, "other", id, "pending", session);
            let p = root.join("other").join(format!("{id}.md"));
            let t = fs::read_to_string(&p).unwrap();
            fs::write(&p, format!("{t}parked_until: {until}\n")).unwrap();
        };
        parked("a8", "sid-parked", "2999-01-01T00:00:00Z");
        parked("a9", "sid-lapsed", "2000-01-01T00:00:00Z");

        let got = pending_sessions(&root);
        let none_live = without_live_owner(&root, &HashSet::new());
        let a1_live = without_live_owner(&root, &HashSet::from(["sid-pending"]));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            got,
            HashMap::from([
                ("sid-pending".to_string(), "a1".to_string()),
                ("sid-lapsed".to_string(), "a9".to_string()),
            ])
        );
        // a1, a7 and a9 are the pending ones; a1 drops out once its session is live.
        assert_eq!((none_live, a1_live), (3, 2));
    }

    fn named(options: &str, text: &str) -> Vec<String> {
        named_options(options, text)
    }

    #[test]
    fn an_exact_option_alone_whole_words_and_a_longer_option_hides_the_one_inside_it() {
        assert_eq!(
            named(
                "approve|approve-with-edits|reject",
                "approve-with-edits, fix the title"
            ),
            ["approve-with-edits"]
        );
        assert_eq!(named("yes|no", "YES"), ["yes"]);
        assert_eq!(named("go|stop", "ago we said stop"), ["stop"]);
        assert_eq!(named("go|stop", "go, then stop"), ["go", "stop"]);
        // An option that is a glob is read literally.
        assert_eq!(named("*|keep", "*"), ["*"]);
        assert!(named("a|b", "").is_empty());
        assert!(named("", "yes").is_empty());
    }

    #[test]
    fn a_one_letter_option_counts_only_as_a_token_of_its_own() {
        // The article is not option a.
        assert!(named("a|b|c", "a new problem found").is_empty());
        for t in [
            "b",
            "b: the second",
            "go with b",
            "b (keeps the cache)",
            "b, please",
        ] {
            assert_eq!(named("a|b|c", t), ["b"], "{t}");
        }
        assert_eq!(named("a|b|c", "a or b"), ["a", "b"]);
        assert_eq!(named("a|b|c", "a and  c."), ["a", "c"]);
        assert_eq!(named("a|b|c", "  A \n"), ["a"]);
        assert!(named("a|b|c", "ab").is_empty());
        assert!(
            named("a|b|c", "the b-side").len() == 1,
            "punctuation after a token names it"
        );
        assert!(named("a|b|c", "forb").is_empty());
    }

    #[test]
    fn word_in_reads_a_whole_word_anywhere() {
        let w = |w: &str, h: &str| {
            word_in(
                &w.chars().collect::<Vec<_>>(),
                &h.chars().collect::<Vec<_>>(),
            )
        };
        assert!(w("go", "go"));
        assert!(w("go", "let's go."));
        assert!(w("go", "ago, then go"));
        assert!(w("go-on", "x go-on y"));
        assert!(!w("go", "ago"));
        assert!(!w("go", "go_on"));
        assert!(!w("go", "goal 2go"));
        assert!(!w("", "anything"));
        let at = |w: &str, h: &str| {
            word_at(
                &w.chars().collect::<Vec<_>>(),
                &h.chars().collect::<Vec<_>>(),
            )
        };
        assert_eq!(at("go", "ago, then go"), Some(10));
        assert_eq!(at("go", "ago"), None);
    }

    #[test]
    fn an_ask_reads_the_first_line_of_a_key_whole_past_its_first_separator() {
        let a = Ask::parse(
            "id: A2\nquestion: pick one: a or b\noptions: a|b|\noptions: later\na body line\n: no key\nlast: no newline",
        );
        assert_eq!(a.get("id"), "A2");
        assert_eq!(a.get("question"), "pick one: a or b");
        assert_eq!(a.get("options"), "a|b|");
        assert_eq!(a.options(), ["a", "b"]);
        assert_eq!(a.get("last"), "no newline");
        assert_eq!(a.get("absent"), "");
        assert_eq!(a.all("options"), ["a|b|", "later"]);
        assert!(Ask::parse("options: |a||").options() == ["", "a", ""]);
    }

    #[test]
    fn parked_is_a_date_ahead_in_the_exact_form_and_nothing_else() {
        let now = 1_800_000_000;
        let at = |v: &str| Ask::parse(&format!("parked_until: {v}")).parked(now);
        assert!(at("2999-01-01T00:00:00Z"));
        assert!(!at("2000-01-01T00:00:00Z"));
        assert!(!at("tomorrow"));
        assert!(!Ask::parse("id: x").parked(now));
    }

    #[test]
    fn the_decision_line_names_what_the_picked_option_means() {
        let a = Ask::parse(
            "question: Ship it?\noptions: yes|no|Hold\noption_notes: go ahead|stop|wait",
        );
        assert_eq!(
            a.decision_line("yes, today"),
            "Ship it? Answer: yes, today (go ahead)"
        );
        assert_eq!(a.decision_line("HOLD."), "Ship it? Answer: HOLD. (wait)");
        assert_eq!(a.decision_line("maybe"), "Ship it? Answer: maybe");
        assert_eq!(a.decision_line(""), "Ship it? Answer: ");
        assert_eq!(a.picked_note("no."), "stop");
        assert_eq!(a.picked_note("maybe"), "");
    }

    #[test]
    fn an_answer_reopens_when_it_or_its_picked_note_leads_with_reopen() {
        assert!(leads_with_reopen("reopen ar-1"));
        assert!(leads_with_reopen("Reopen, ar-1 and ar-2"));
        assert!(!leads_with_reopen("reopen. ar-1 waits"));
        assert!(!leads_with_reopen("do not reopen ar-1"));
        assert!(!leads_with_reopen("reopened"));
        assert!(!leads_with_reopen(""));
        let a =
            Ask::parse("options: back|skip\noption_notes: reopen ar-1 first|go on\nanswer: back");
        assert!(
            a.answer_reopens(),
            "the picked option's note leads with reopen"
        );
        let a =
            Ask::parse("options: back|skip\noption_notes: reopen ar-1 first|go on\nanswer: skip");
        assert!(!a.answer_reopens());
        // A human's answer beside the judge's is the one delivery runs.
        let a = Ask::parse("answer: skip\ndelivery_answer: reopen ar-1\ndelivery: queued");
        assert_eq!(a.delivered_answer(), "reopen ar-1");
        assert!(a.answer_reopens() && a.delivery_open());
        assert!(!Ask::parse("delivery: done").delivery_open());
        assert!(!Ask::parse("delivery: failed").delivery_open());
    }

    #[test]
    fn files_and_find_see_ask_files_only_one_level_down() {
        let root =
            std::env::temp_dir().join(format!("agent-core-ask-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        ask(&root, "demo", "P1", "pending", "s");
        ask(&root, "other", "O1", "answered", "s");
        fs::write(root.join("other").join("O1.md.tmp"), "").unwrap();
        fs::write(root.join("demo").join(".lock"), "").unwrap();
        fs::create_dir_all(root.join("demo").join("deeper")).unwrap();
        fs::write(root.join("demo").join("deeper").join("D1.md"), "").unwrap();
        let mut all = files(&root, Scope::All);
        all.sort();
        let one = files(&root, Scope::Project("demo"));
        let got = (
            find(&root, "O1"),
            find(&root, "nope"),
            find(&root, "../x"),
            find(&root, ""),
        );
        let _ = fs::remove_dir_all(&root);
        assert_eq!(all, [root.join("demo/P1.md"), root.join("other/O1.md")]);
        assert_eq!(one, [root.join("demo/P1.md")]);
        assert_eq!(got, (Some(root.join("other/O1.md")), None, None, None));
    }

    #[test]
    fn find_takes_the_first_project_by_name_and_skips_dot_dirs() {
        let root = std::env::temp_dir().join(format!("agent-core-ask-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["b", "a", ".hidden"] {
            fs::create_dir_all(root.join(d)).unwrap();
            fs::write(root.join(d).join("X1.md"), d).unwrap();
        }
        fs::write(root.join(".hidden").join("H1.md"), "h").unwrap();
        let got = (find(&root, "X1"), find(&root, "H1"));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got, (Some(root.join("a/X1.md")), None));
    }

    #[test]
    fn missing_root_is_empty() {
        assert!(pending_sessions(Path::new("/nonexistent/agent-panel-asks")).is_empty());
        assert_eq!(
            without_live_owner(Path::new("/nonexistent/agent-panel-asks"), &HashSet::new()),
            0
        );
    }

    #[test]
    fn a_joined_ask_marks_every_session_and_a_torn_file_still_reads() {
        let root = std::env::temp_dir().join(format!("agent-asks-join-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("p")).unwrap();
        fs::write(
            root.join("p").join("j1.md"),
            "id: j1\nstatus: pending\nclaude_session: s1\nclaude_session: s2\n",
        )
        .unwrap();
        // A question cut mid-character: still an ask, with the bytes replaced.
        fs::write(
            root.join("p").join("t1.md"),
            b"id: t1\nstatus: pending\nquestion: caf\xc3\n",
        )
        .unwrap();
        let got = pending_sessions(&root);
        let torn = Ask::read(&root.join("p").join("t1.md")).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got.get("s1").map(String::as_str), Some("j1"));
        assert_eq!(got.get("s2").map(String::as_str), Some("j1"));
        assert_eq!(torn.get("status"), "pending");
    }
}
