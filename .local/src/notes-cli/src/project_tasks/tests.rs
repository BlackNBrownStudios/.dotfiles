mod rows;
mod twins_moves;

use super::*;

/// [`super::near_twin`] for a line from no session (no `#from/` item to have siblings of).
fn near_twin<'a>(content: &'a str, text: &str) -> Option<&'a str> {
    super::near_twin(content, text, None)
}

/// A words pick, as `ptask <verb> <query>` builds one.
fn w(q: &str) -> Pick {
    Pick::new(q, false).unwrap()
}

const SHEET: &str = "\
# demo
Version: v0.1.0

## Tasks
- [ ] first task
- [x] done task
- [/] doing this
- [ ] second task

## Backlog
- [ ] later
";

// A sheet with a roadmap: the open version plus rows aimed at two later ones.
const ROADMAP: &str = "\
# demo
Version: v1.13.0

## Tasks
- [ ] live one
- [ ] planned one #ai #v1.14.0
- [ ] much later #v1.16.0
";
const ROADMAP_CUR: Option<V> = Some((1, 13, 0));

// A catch-all sheet and one of the per-project sheets it is being split into.
const SRC: &str = "\
# unity-playground
Version: v0.4.0

## Tasks
- [ ] playground thing #high
- [ ] dodgeball spawn bug #v0.4.0 #urgent #game <!-- since:2026-10-01 carried:2 -->
- [ ] dodgeball menu polish #low
- [ ] dodgeball netcode #v0.5.0 #high
";

const DEST: &str = "\
# dodginballs
Version: v1.2.0

## Tasks
- [ ] existing row #high
- [ ] later row #v1.3.0 #high
";

const SRC_CUR: Option<V> = Some((0, 4, 0));

fn lift(pick: &Pick, to: Option<V>) -> Result<Option<Lifted>> {
    lift_into(SRC, DEST, pick, to, Some((1, 2, 0)), &HashSet::new())
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ptask-xproj-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

const BOARD: &str = "\
# demo - agent board
Version: v0.0.1

## Tasks
- [ ] open row #high
- [x] shipped row #high <!-- pr:12 -->
  - with a note under it
- [ ] open parent
  - [x] a done subtask stays with its parent
- [x] second shipped row
";

/// A project dir with a human sheet at `version` and an agent board; `root` is wiped first.
fn board_project(tag: &str, version: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("ptask-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    fs::write(
        dir.join("README.md"),
        format!("# demo\nVersion: {version} #beta\n\n## Tasks\n- [ ] human row\n"),
    )
    .unwrap();
    (root, dir)
}

const OLD_DONE_BOARD: &str = "# demo - agent board\n\n## Tasks\n- [ ] open row\n- [x] shipped long ago <!-- id:d-1 done:2020-01-01 pr:x/y#1 -->\n";
