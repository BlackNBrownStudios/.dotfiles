mod causes;
mod closest;
mod edits;
mod file_steps;
mod folds;
mod human_drops;
mod overlaps;
mod owners;
mod triage_off;
mod twins_children;
mod unfile;
mod waiters;
mod writer;

use super::*;
use agent_core::scratch::Scratch;

/// [`super::near_twin`] for a line from no session (no `#from/` item to have siblings of).
fn near_twin<'a>(content: &'a str, text: &str) -> Option<&'a str> {
    super::near_twin(content, text, None)
}

pub(crate) struct Vault {
    pub(crate) root: Scratch,
    pub(crate) p: Profile,
    pub(crate) log: Logger,
}

impl Vault {
    pub(crate) fn sheet(&self) -> PathBuf {
        self.root.join("projects/scratch/README.md")
    }
    pub(crate) fn read(&self) -> String {
        fs::read_to_string(self.sheet()).unwrap()
    }
    /// The human's edit of the `scratch` row `pick` names.
    pub(crate) fn row<'a>(&'a self, pick: &'a Pick) -> RowEdit<'a> {
        RowEdit::new(&self.p, &self.log, "scratch", pick, Lane::Human)
    }
}

/// A vault with one project, `scratch`, whose sheet holds `inbox` and `tasks`.
pub(crate) fn vault(tag: &str, inbox: &str, tasks: &str) -> Vault {
    let root = Scratch::new(&format!("notes-inbox-{tag}"));
    let dir = root.join("projects/scratch");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("summary.md"), "# scratch\n").unwrap();
    fs::write(
        dir.join("README.md"),
        format!("# scratch\nVersion: v0.1.0\n\n## Inbox\n{inbox}\n## Tasks\n{tasks}"),
    )
    .unwrap();
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    p.projects = Some(root.join("projects"));
    let log = Logger::new(root.join(".state/log"), false);
    Vault { root, p, log }
}

/// An add of `text` to the scratch board as `writer` types it, with no details, version or want.
pub(crate) fn scratch_add<'a>(text: &'a str, lane: Lane, writer: &'a Writer) -> intake::Intake<'a> {
    intake::Intake {
        name: "scratch",
        text,
        details: &[],
        to: None,
        want: None,
        lane,
        writer,
    }
}

/// A brief, so an agent row these tests file passes its ready check (ready.rs).
pub(crate) fn brief() -> Vec<String> {
    vec![
        "goal: the row is filed".into(),
        "check: the test reads it".into(),
    ]
}

/// [`rows`] with [`brief`] under each, for a filing of agent rows.
fn briefed_rows(texts: &[&str]) -> Filing {
    let mut f = rows(texts);
    if let How::Rows { details, .. } = &mut f.how {
        *details = brief();
    }
    f
}

fn rows(texts: &[&str]) -> Filing {
    Filing {
        project: None,
        lane: Lane::Human,
        want: None,
        why: None,
        how: How::Rows {
            texts: texts.iter().map(|t| t.to_string()).collect(),
            to: None,
            details: Vec::new(),
        },
        gated: false,
    }
}

/// The 2026-11-25 02:23 pair: two focus passes one session split its plan
/// phase into. Their titles differ only in the group word, and `CI` is under 3 letters, so the
/// CI title's words are all the notes title's (7 of 8, 87%).
const SIBLINGS: &str = "## Tasks\n\
- [ ] fix(notes): focus pass over the 32 notes rows, reds first #high #why/runtime-fault <!-- id:ar-5776 -->\n\
\x20 was: #agent #from/ar-5604 fix(notes): focus pass, notes: 32 rows, reds first #high\n\
- [ ] fix(views): focus pass over the 43 views rows, reds first #normal <!-- id:ar-5813 -->\n\
\x20 was: #agent #from/ar-5604 fix(rest): focus pass, views, skills and the rest: 43 rows, reds first #normal\n";

/// A board where six ordinary rows outrank an open epic on [`similar`], with a standing epic,
/// a closed one, and an agent-owned row; and the live plans that read it.
fn crowded() -> (String, Vec<crate::live_plans::LivePlan>) {
    let mut human = String::from("## Tasks\n");
    for (n, w) in ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"]
        .iter()
        .enumerate()
    {
        human.push_str(&format!(
            "- [ ] feat(ui): a lobby the player can open with friends {w} #low <!-- id:lb-{} -->\n",
            n + 1
        ));
    }
    human.push_str("- [ ] epic(ui): friends gather in one lobby <!-- id:lb-9 -->\n");
    human.push_str("- [ ] epic(ui): lobby player to standard <!-- id:lb-10 -->\n");
    human.push_str("- [x] epic(ui): the player lobby with friends <!-- id:lb-11 -->\n");
    human.push_str(
        "- [ ] fix(ui): the lobby player list is empty #low #owner/agent <!-- id:lb-20 -->\n",
    );
    let plan = |file: &str, title: &str, epic: &str| crate::live_plans::LivePlan {
        file: file.into(),
        title: title.into(),
        epic: epic.into(),
    };
    let plans = vec![
        plan(
            "_live/a.md",
            "Lobby screens the player opens with friends",
            "lb-9",
        ),
        plan("_live/b.md", "The player lobby with friends, done", "lb-11"),
        plan(
            "_live/c.md",
            "Lobby the player can open with friends",
            "lb-1",
        ),
        plan("lb/d.md", "Lobby the player can open with friends", "zz-4"),
    ];
    (human, plans)
}

fn kinds(hits: &[Hit]) -> Vec<(String, Kind)> {
    hits.iter()
        .map(|h| (h.id.clone().unwrap_or_default(), h.kind))
        .collect()
}

/// The row carrying `id` on the sheet `v` reads, or in the agent
/// versions note the sweep rolls a dropped row into.
pub(crate) fn row_of(v: &Vault, id: &str) -> String {
    let note = v.root.join("projects/scratch/agent/versions/v0.1.0.md");
    let text = v.read() + &fs::read_to_string(note).unwrap_or_default();
    text.lines()
        .find(|l| md::row_id(l).as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no {id} in {text}"))
        .to_string()
}

const TREE: &str = "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
         - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
         - [ ] fix(ui): menu flicker on pause #high #of/sc-2 <!-- id:sc-3 -->\n\
         - [ ] feat(ui): the menu again #high <!-- id:sc-4 -->\n";
