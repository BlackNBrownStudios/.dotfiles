//! The plans still being worked that name an open epic: what an `epic: new` shortlist reads beside
//! the board, so a plan for work an open epic already owns is shown before a twin epic is filed
//! (2026-11-24: ar-5349 copied ar-4724, whose plan was live). Whether a plan is live and which epic
//! it names is the fleet crate's (`plans::open`, `plans::epic_id`), the one reader the queue and
//! fleet-sessions use through the `agent-queue store` plan ops: this module only picks the files to ask it about.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// A plan that is live work and names an open epic on its `epic: <id>` line.
pub(crate) struct LivePlan {
    /// Its directory under the plans root and its file name, `_live/x.md`.
    pub file: String,
    /// Its `# ` title.
    pub title: String,
    /// The id on its `epic:` line.
    pub epic: String,
}

/// The `plans` store, under `$HOME` (or `$AGENT_STORE_DIR`) so a test's sandbox redirects it.
pub(crate) fn root() -> PathBuf {
    agent_core::store::path("plans")
}

/// The plan directories a board's plans are in: `_live` (every session's), the board's own, and
/// each project the project map files on this board (`owner` or `board`), as `project_board` in
/// `project-name.sh` resolves one.
fn dirs(board: &str) -> Vec<String> {
    let mut v = vec!["_live".to_string(), board.to_string()];
    if let Some(reg) = project_map::cached() {
        for (name, t) in reg.trackers() {
            let on = ["owner", "board"]
                .iter()
                .any(|k| t.get(*k).and_then(|v| v.as_str()) == Some(board));
            if on && !v.iter().any(|d| d == name) {
                v.push(name.to_string());
            }
        }
    }
    v
}

/// Every plan under `root` for `board` ([`dirs`]) that the fleet reader finds live and whose epic is one of
/// `epics`. A plan in two directories (a session's copy and its project's cache) is the first one
/// found, by file name, whatever it says: a finished `_live` copy hides a stale cache. Only a first
/// copy with an `epic:` line naming one of `epics` ([`names_one`], a superset of the reader's) is
/// asked about, so thousands of plans cost a few reads.
pub(crate) fn read(root: &Path, board: &str, epics: &HashSet<String>) -> Vec<LivePlan> {
    if epics.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut asked: Vec<(String, PathBuf, String)> = Vec::new();
    for d in dirs(board) {
        let Ok(entries) = fs::read_dir(root.join(&d)) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
            .collect();
        files.sort();
        for f in files {
            let Some(name) = f.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            if names_one(&text, epics) {
                asked.push((format!("{d}/{name}"), f, title(&text)));
            }
        }
    }
    let home = agent_core::session::home().to_string_lossy().into_owned();
    asked
        .into_iter()
        .filter_map(|(file, path, title)| {
            let name = path.to_string_lossy();
            if !fleet_store::plans::open(&name, &home) {
                return None;
            }
            let epic = fleet_store::plans::epic_id(&fs::read_to_string(&path).ok()?)?;
            epics
                .contains(&epic)
                .then_some(LivePlan { file, title, epic })
        })
        .collect()
}

/// Does a line `epic: <id>` name one of `epics`, the id followed by no digit: every plan the
/// reader's `_epic_line` would give one of them, and some it would not (a fenced example), which
/// the reader then settles.
fn names_one(text: &str, epics: &HashSet<String>) -> bool {
    text.lines().any(|l| {
        let Some(rest) = l.strip_prefix("epic:") else {
            return false;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        epics.iter().any(|e| {
            rest.strip_prefix(e.as_str())
                .is_some_and(|t| !t.starts_with(|c: char| c.is_ascii_digit()))
        })
    })
}

/// The first `# ` title outside a code fence, or nothing.
fn title(text: &str) -> String {
    let mut fenced = false;
    text.lines()
        .find_map(|l| {
            if l.starts_with("```") {
                fenced = !fenced;
                return None;
            }
            l.strip_prefix("# ").filter(|_| !fenced)
        })
        .map_or(String::new(), |t| t.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_one_takes_an_open_epic_id_and_not_a_longer_one() {
        let e: HashSet<String> = ["ar-12".to_string()].into();
        assert!(names_one("x\nepic: ar-12\n", &e));
        assert!(names_one("epic:\tar-12 (the dispatch epic)\n", &e));
        assert!(names_one("epic: ar-12abc\n", &e));
        assert!(!names_one("epic: ar-123\n", &e));
        assert!(!names_one("epic: new epic(ui): a lobby\n", &e));
        assert!(!names_one("Epic: ar-12\n", &e));
    }

    #[test]
    fn read_asks_the_fleet_reader_about_first_copies_naming_an_open_epic() {
        let root = std::env::temp_dir().join(format!("live-plans-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["_live", "brd", "other"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let w = |f: &str, s: &str| fs::write(root.join(f), s).unwrap();
        w(
            "_live/a.md",
            "# Lobby work\n\nepic: br-1\n\n## Phases\n- [ ] P1\n",
        );
        // finished here, so its stale cache under brd/ is not read
        w(
            "_live/b.md",
            "# Done\n\nepic: br-2\n\n## Phases\n- [x] P1\n",
        );
        w(
            "brd/b.md",
            "# Done, stale cache\n\nepic: br-2\n\n## Phases\n- [ ] P1\n",
        );
        w("_live/c.md", "# No epic\n\n## Phases\n- [ ] P1\n");
        // a fenced example ahead of the real line: the reader takes the real one
        w(
            "_live/f.md",
            "# Fenced\n\n```\nepic: br-1\n```\n\nepic: br-3\n\n## Phases\n- [ ] P1\n",
        );
        w(
            "brd/a.md",
            "# Lobby work, cached\n\nepic: br-1\n\n## Phases\n- [ ] P1\n",
        );
        w("brd/d.md", "# Board plan\n\nepic: br-3\n");
        w(
            "brd/s.md",
            "# Gone\n\nSuperseded by br-1.\n\nepic: br-1\n\n## Phases\n- [ ] P1\n",
        );
        w("brd/z.md", "# Closed epic\n\nepic: br-9\n");
        w("other/e.md", "# Elsewhere\n\nepic: br-1\n");
        let epics: HashSet<String> = ["br-1", "br-2", "br-3"].map(String::from).into();
        let got: Vec<(String, String, String)> = read(&root, "brd", &epics)
            .into_iter()
            .map(|p| (p.file, p.title, p.epic))
            .collect();
        assert_eq!(
            got,
            [
                ("_live/a.md".into(), "Lobby work".into(), "br-1".into()),
                ("_live/f.md".into(), "Fenced".into(), "br-3".into()),
                ("brd/d.md".into(), "Board plan".into(), "br-3".into()),
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }
}
