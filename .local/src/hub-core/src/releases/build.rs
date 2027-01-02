//! Releases' Queue build: one `mode: job` queue item that runs the `game-build` runner with no
//! model session (agent-queue/docs/jobs.md "Job items"). The runner owns its grammar (`agentctl-game-build`:
//! `cut <version> [<sha>]`, `resend <tag> [<players>...]`), so the patterns and players here are
//! its words, and its workflows own every check (a cut reads the green Tests (all) run of its
//! commit). The item keeps every queue hold: `night`, `at/HHMM`, and `hold/unity`, so a build never
//! starts while urgent game work holds the pool.
//!
//! The form (`form`) is what each hub offers and the `build-queue` action row (`Req`) is what checks
//! it, so a field, its words and its grammar are written here and nowhere else.

use crate::action_table::{arg, Args};
use crate::queue::Add;
use crate::view::{Choice, Entry, Form, Input, Note, Part, Shows};

/// The project whose runner builds: the game's.
const PROJECT: &str = "unity-core-playground";

/// The players a resend may build; none ticked is every player, which uploads.
const PLAYERS: [&str; 4] = ["linux", "windows", "server", "mac"];

/// The hold a build always waits on, so it never starts under urgent game work.
const HOLD: &str = "hold/unity";

/// How many of an app's newest releases the form offers as tags to resend.
pub const TAGS_PER_APP: usize = 6; // mechanism: the form's list length, not an operator choice

/// The dialog's id, its action row's name and the head button's words.
pub const ID: &str = "rel-new";
pub const ACTION: &str = "build-queue";
const NAME: &str = "Queue build";

/// What a queued build waits for: nothing, the night window, or a time of day.
const WHEN: [(&str, &str); 3] = [
    ("now", "As soon as it can"),
    ("night", "In the night window"),
    ("at", "At a time"),
];

/// A build asked for, as the `build-queue` row's params carry it.
#[derive(Debug, Default)]
pub struct Req {
    action: String,
    version: String,
    sha: String,
    tag: String,
    players: String,
    when: String,
    at: String,
}

impl Req {
    pub fn of(a: &Args) -> Req {
        let one = |k: &str| arg(a, k).trim().to_string();
        Req {
            action: one("action"),
            version: one("version"),
            sha: one("sha"),
            tag: one("tag"),
            players: one("players"),
            when: one("when"),
            at: one("at"),
        }
    }

    /// The item to queue, or why the form is not ready.
    pub fn add(&self) -> Result<Add, String> {
        Ok(Add {
            project: PROJECT.into(),
            mode: "job".into(),
            priority: "normal".into(),
            tags: self.tags()?,
            run: self.run()?,
            ..Add::default()
        })
    }

    /// The words the runner starts with. A player outside `PLAYERS` is refused, not dropped.
    fn run(&self) -> Result<String, String> {
        match self.action.as_str() {
            "cut" => {
                if !is_version(&self.version) {
                    return Err("A version is X.Y.Z, or 0.0.0-test.".into());
                }
                if !self.sha.is_empty() && !is_sha(&self.sha) {
                    return Err("A sha is a commit of main, 7 to 40 hex digits.".into());
                }
                Ok(join(["game-build", "cut", &self.version, &self.sha]))
            }
            "resend" => {
                if !is_tag(&self.tag) {
                    return Err("A tag is vX.Y.Z or vX.Y.Z-<game>1.".into());
                }
                let players: Vec<&str> = self.players.split_whitespace().collect();
                if let Some(p) = players.iter().find(|p| !PLAYERS.contains(p)) {
                    return Err(format!("{p} is not a player: {}.", PLAYERS.join(", ")));
                }
                let mut words = vec!["game-build", "resend", &self.tag];
                words.extend(players);
                Ok(join(words))
            }
            _ => Err("Build is cut or resend.".into()),
        }
    }

    /// The queue holds the item waits on.
    fn tags(&self) -> Result<String, String> {
        match self.when.as_str() {
            "" | "now" => Ok(HOLD.into()),
            "night" => Ok(format!("night {HOLD}")),
            "at" if is_time(&self.at) => Ok(format!("at/{} {HOLD}", self.at.replace(':', ""))),
            "at" => Err("Pick the time.".into()),
            _ => Err("When is now, night or at.".into()),
        }
    }
}

/// The non-empty words, a space apart.
fn join<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

fn is_numbers(s: &str, parts: usize) -> bool {
    let n: Vec<&str> = s.split('.').collect();
    n.len() == parts
        && n.iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `X.Y.Z`, or the test version.
fn is_version(s: &str) -> bool {
    s == "0.0.0-test" || is_numbers(s, 3)
}

fn is_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `vX.Y.Z`, with a game's suffix (`-<game>1`) when it has one.
fn is_tag(s: &str) -> bool {
    let Some(v) = s.strip_prefix('v') else {
        return false;
    };
    let (num, suffix) = v.split_once('-').map_or((v, None), |(n, x)| (n, Some(x)));
    is_numbers(num, 3)
        && suffix.is_none_or(|x| {
            !x.is_empty()
                && x.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// `HH:MM`.
fn is_time(s: &str) -> bool {
    s.split_once(':').is_some_and(|(h, m)| {
        let two = |x: &str, max: u8| x.len() == 2 && x.parse::<u8>().is_ok_and(|n| n <= max);
        two(h, 23) && two(m, 59)
    })
}

type Opts = [(&'static str, &'static str)];

fn text(
    key: &'static str,
    label: &'static str,
    ph: &'static str,
    shows: Option<Shows>,
    focus: bool,
    list: Vec<String>,
) -> Input {
    Input {
        key,
        label,
        entry: Entry::Text { ph, list },
        shows,
        focus,
    }
}

fn pick(key: &'static str, label: &'static str, opts: &Opts) -> Input {
    Input {
        key,
        label,
        entry: Entry::Pick {
            opts: opts.iter().map(|&(v, n)| Choice::new(v, n)).collect(),
        },
        shows: None,
        focus: false,
    }
}

/// The time and the players: the two fields that show only on one choice.
fn shown(key: &'static str, label: &'static str, entry: Entry, shows: Shows) -> Input {
    Input {
        key,
        label,
        entry,
        shows: Some(shows),
        focus: false,
    }
}

/// The fields, a row to a line of the dialog; `tags` are the build tags the page has seen, offered to resend.
fn rows(tags: Vec<String>) -> Vec<Vec<Input>> {
    let (cut, resend) = (Shows::new("action", "cut"), Shows::new("action", "resend"));
    let players = Entry::Checks {
        opts: PLAYERS.to_vec(),
    };
    vec![
        vec![
            pick(
                "action",
                "Build",
                &[("cut", "Cut a version"), ("resend", "Resend a tag")],
            ),
            pick("when", "When", &WHEN),
            shown("at", "Time", Entry::Time, Shows::new("when", "at")),
        ],
        vec![
            text("version", "Version", "0.5.6", Some(cut), true, vec![]),
            text(
                "sha",
                "Commit",
                "newest green main",
                Some(cut),
                false,
                vec![],
            ),
        ],
        vec![text("tag", "Tag", "v0.5.5", Some(resend), true, tags)],
        vec![shown("players", "Players", players, resend)],
    ]
}

fn notes() -> Vec<Note> {
    vec![
        Note::when(
            Shows::new("action", "cut"),
            "A cut tags the newest green Tests (all) commit of main (or the commit), then builds every player and uploads.",
        ),
        Note::when(
            Shows::new("action", "resend"),
            "Resend builds an existing tag again. Tick none for every player, which uploads; some players build only, with no upload.",
        ),
        Note::always(
            "Held while urgent game work holds the pool. Queued builds are the Queue tab's job items (search mode:job).",
        ),
    ]
}

/// The form: what a cut or a resend asks for, where it waits, and the way to the queued jobs.
pub fn form(tags: Vec<String>) -> Part {
    Part::Form(Box::new(Form {
        id: ID,
        name: NAME,
        submit: "Queue",
        done: "Queued",
        action: ACTION,
        rows: rows(tags),
        notes: notes(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn req(kv: &[(&str, &str)]) -> Req {
        Req::of(
            &kv.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    fn built(kv: &[(&str, &str)]) -> Result<(String, String), String> {
        req(kv).add().map(|a| (a.run, a.tags))
    }

    #[test]
    fn a_cut_runs_its_version_and_commit_under_the_unity_hold() {
        let ok = |s: &str, t: &str| Ok((s.to_string(), t.to_string()));
        assert_eq!(
            built(&[("action", "cut"), ("version", "0.5.6")]),
            ok("game-build cut 0.5.6", "hold/unity")
        );
        assert_eq!(
            built(&[
                ("action", "cut"),
                ("version", "0.0.0-test"),
                ("sha", "abc1234"),
                ("when", "night")
            ]),
            ok("game-build cut 0.0.0-test abc1234", "night hold/unity")
        );
        assert_eq!(
            built(&[
                ("action", "cut"),
                ("version", "1.2.3"),
                ("when", "at"),
                ("at", "03:30")
            ]),
            ok("game-build cut 1.2.3", "at/0330 hold/unity")
        );
        let add = req(&[("action", "cut"), ("version", "1.2.3")])
            .add()
            .unwrap();
        assert_eq!((add.project.as_str(), add.mode.as_str()), (PROJECT, "job"));
    }

    #[test]
    fn a_resend_with_no_player_ticked_runs_the_tag_alone() {
        let run = |p: &str| {
            built(&[
                ("action", "resend"),
                ("tag", "v0.5.5-game1"),
                ("players", p),
            ])
            .map(|r| r.0)
        };
        assert_eq!(run(""), Ok("game-build resend v0.5.5-game1".into()));
        assert_eq!(
            run("linux mac"),
            Ok("game-build resend v0.5.5-game1 linux mac".into())
        );
    }

    #[test]
    fn a_form_not_ready_says_why() {
        let err = |kv: &[(&str, &str)]| built(kv).unwrap_err();
        assert!(err(&[("action", "cut"), ("version", "1.2")]).contains("X.Y.Z"));
        assert!(err(&[("action", "cut"), ("version", "1.2.3"), ("sha", "xyz")]).contains("hex"));
        assert!(err(&[("action", "resend"), ("tag", "0.5.5")]).contains("vX.Y.Z"));
        assert!(
            err(&[("action", "resend"), ("tag", "v1.2.3-"), ("players", "")]).contains("vX.Y.Z")
        );
        assert!(
            err(&[("action", "resend"), ("tag", "v1.2.3"), ("players", "ps5")]).contains("ps5")
        );
        assert!(err(&[("action", "cut"), ("version", "1.2.3"), ("when", "at")]).contains("time"));
        assert!(err(&[
            ("action", "cut"),
            ("version", "1.2.3"),
            ("when", "at"),
            ("at", "25:00")
        ])
        .contains("time"));
        assert!(err(&[("action", "burn")]).contains("cut or resend"));
        assert!(
            err(&[("action", "cut"), ("version", "1.2.3"), ("when", "soon")]).contains("night")
        );
    }

    /// The form posts only what the row checks, and offers every field the row reads.
    #[test]
    fn the_forms_fields_are_the_rows_params() {
        let Part::Form(f) = form(vec![]) else {
            unreachable!()
        };
        let row = crate::action_table::find(f.action).expect("the form's action is a row");
        let fields: BTreeSet<&str> = f.rows.iter().flatten().map(|i| i.key).collect();
        let params: BTreeSet<&str> = row.params.iter().map(|p| p.name).collect();
        assert_eq!(fields, params);
        for i in f.rows.iter().flatten() {
            if let Some(s) = &i.shows {
                assert!(
                    fields.contains(s.key),
                    "{} shows on a field the form lacks",
                    i.key
                );
            }
        }
    }
}
