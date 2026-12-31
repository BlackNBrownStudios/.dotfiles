//! notes-roll: roll a project to its next version, headless, with everything a roll owes.
//!
//! Wraps `notes projects --release` with the tag guard (a shipping app never freezes an untagged
//! version), the agent changelog appended to the frozen note, and the notes-version-summary
//! refresh (best-effort). With no level, notes numbers the version it cuts from what it holds and
//! opens the patch after it (`stages.md`, "Versions"); a level given bumps the next version
//! instead. `vX.Y.Z` opens that exact version next; `carry` aims the version's open tasks at the
//! next instead of refusing on them. `renumber` (with `vX.Y.Z`) opens a version BELOW the open one,
//! for a sheet whose number ran ahead of the app's tags; the guard accepts it only while the sheet
//! and the new version are both above the newest tag. `--tag vX.Y.Z` is a release tag closing the
//! version (agentctl-wave-roll): the guard checks that tag is in the project's family, and notes
//! names the frozen note from it. Exit: 0 rolled, 1 refused or the roll failed, 2 bad arguments.

use crate::release_state::facts::quiet;
use crate::release_state::{scope, tags, version};
use agent_core::names::basename;
use fleet_base::ere::{glob, Ere};
use fleet_base::text::records;
use project_map::Registry;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const NOTES_ROLL_HELP: &str = "usage: notes-roll [--tag vX.Y.Z] <profile> <project> [auto|patch|minor|major|vX.Y.Z] [carry|renumber|carry,renumber]";

/// The marker notes writes on a tag's note that holds no planned rows (notes-cli
/// projects/release.rs NO_PLANNED_ROWS): such a note carries no window boundary.
const NO_ROWS_MARK: &str = "<!-- no-planned-rows -->";

/// One roll as its arguments ask for it.
struct Roll<'a> {
    profile: &'a str,
    name: &'a str,
    /// `--tag`: the release tag closing the version, empty for a cadence or hand roll.
    tag: &'a str,
    /// The level and mode flags `notes projects --release` takes.
    flags: Vec<String>,
    /// The version a `renumber` roll opens.
    renumber_to: Option<&'a str>,
}

/// The family's release tags the guard found `--tag` in, for notes to freeze each closed row under
/// the first release tag holding its commit (shipped.rs).
struct Family {
    repo: String,
    /// `vX.Y.Z<TAB>tag` a line.
    lines: String,
}

pub fn run(args: &[String]) -> i32 {
    let mut a: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut tag = "";
    match a.first() {
        Some(&("-h" | "--help")) => {
            println!("{NOTES_ROLL_HELP}");
            return 0;
        }
        Some(&"--tag") => match a.get(1) {
            Some(t) if !t.is_empty() => {
                tag = t;
                a.drain(..2);
            }
            _ => {
                eprintln!("notes-roll: --tag needs a vX.Y.Z");
                eprintln!("{NOTES_ROLL_HELP}");
                return 2;
            }
        },
        _ => {}
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    let level = match arg(2) {
        "" => "auto",
        l => l,
    };
    match parse(arg(0), arg(1), tag, level, arg(3)) {
        Ok(roll) => roll.run(),
        Err(msg) => {
            eprintln!("{msg}");
            2
        }
    }
}

/// `vX.Y.Z` exactly, the shape a release tag names.
fn release(v: &str) -> bool {
    Ere::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$").is_match(v)
}

/// A renumber freezes a version no tag will ever ship: what can be checked is that the sheet ran
/// ahead of the newest tag, and the version it lands on is still above it. Says why when not.
fn renumber_ok(target: &str, to: &str, shipped: &str) -> bool {
    let ok = above(target, shipped) && above(to, shipped);
    if !ok {
        eprintln!(
            "roll: refusing to renumber {target} to {to} - both must be above the newest tag {shipped}."
        );
    }
    ok
}

/// The family notes freezes rows under: the scope's releases only, as project_release_tags_since
/// reads them, one `vX.Y.Z TAB tag` line each. None when it has none.
fn family(s: scope::Scope, name: &str) -> Option<Family> {
    let lines: String = tags::tags(&s.repo, name, s.scoped, &s.glob)
        .iter()
        .filter_map(|t| {
            let v = format!("v{}", tags::tag_version(t));
            release(&v).then(|| format!("{v}\t{t}\n"))
        })
        .collect();
    (!lines.is_empty()).then_some(Family {
        repo: s.repo,
        lines,
    })
}

/// Why an untagged version is refused, and what to do about it.
fn refuse_untagged(target: &str, sheet: &str, shipped: &str) {
    eprintln!("roll: refusing to freeze {target} - no git tag ships it.");
    if !sheet.is_empty() && target != sheet {
        eprintln!("  a feature closed in {sheet} numbers it {target}; to freeze it as {sheet}, name the level (patch), which needs a tag of {sheet}.");
    }
    eprintln!("  newest shipped tag: {shipped}");
    eprintln!("  push the release tag first, then roll.");
}

/// The roll the arguments ask for, or the message that refuses them.
fn parse<'a>(
    profile: &'a str,
    name: &'a str,
    tag: &'a str,
    level: &'a str,
    mode: &str,
) -> Result<Roll<'a>, String> {
    if profile.is_empty() || name.is_empty() {
        return Err(NOTES_ROLL_HELP.into());
    }
    if !tag.is_empty() && !release(tag) {
        return Err(format!("notes-roll: --tag wants vX.Y.Z, got '{tag}'"));
    }
    let exact = glob("v[0-9]*.[0-9]*.[0-9]*", level);
    let mut flags: Vec<String> = match level {
        "auto" => vec![],
        "patch" | "minor" | "major" => vec![format!("--{level}")],
        _ if exact => vec!["--next".into(), level.into()],
        _ => {
            return Err(format!(
                "notes-roll: unknown level '{level}' (auto|patch|minor|major|vX.Y.Z)"
            ))
        }
    };
    let mut renumber_to = None;
    match mode {
        "" => {}
        "carry" => flags.push("--carry".into()),
        "renumber" | "carry,renumber" | "renumber,carry" => {
            if !exact {
                return Err(format!(
                    "notes-roll: renumber needs an exact vX.Y.Z, got '{level}'"
                ));
            }
            if !tag.is_empty() {
                return Err("notes-roll: --tag and renumber do not go together".into());
            }
            renumber_to = Some(level);
            flags.push("--renumber".into());
            if mode != "renumber" {
                flags.push("--carry".into());
            }
        }
        _ => {
            return Err(format!(
                "notes-roll: unknown mode '{mode}' (carry|renumber|carry,renumber)"
            ))
        }
    }
    Ok(Roll {
        profile,
        name,
        tag,
        flags,
        renumber_to,
    })
}

/// A strictly above B, by the one version compare (`git_version_ge`).
fn above(a: &str, b: &str) -> bool {
    tags::tag_version(a) != tags::tag_version(b) && tags::version_ge(a, b)
}

impl Roll<'_> {
    /// The roll, then everything after it: the agent changelog and the summary. No prompt: the
    /// level arrives as flags.
    fn run(&self) -> i32 {
        let reg = scope::registry();
        let Ok(family) = self.guard(&reg) else {
            return 1;
        };
        let (args, merges_file) = self.release_args(family.as_ref());
        let input = family.as_ref().map_or("", |f| f.lines.as_str());
        let (ok, out) = merged("notes", &args, input);
        if let Some(p) = merges_file {
            let _ = std::fs::remove_file(p);
        }
        println!("{out}");
        if !ok {
            println!("roll failed");
            return 1;
        }
        let Some(frozen) = froze(&out) else {
            return 0;
        };
        if fleet_base::which("agent-usage").is_some() {
            self.changelog(&reg, &frozen);
        }
        if fleet_base::which("notes-version-summary").is_some() {
            self.summarize(&frozen);
        }
        0
    }

    /// The `notes projects --release` argv, and the merges file it names (the caller removes it).
    fn release_args(&self, family: Option<&Family>) -> (Vec<String>, Option<PathBuf>) {
        let mut args: Vec<String> = [
            "--profile",
            self.profile,
            "projects",
            "--release",
            self.name,
        ]
        .map(String::from)
        .to_vec();
        args.extend(self.flags.iter().cloned());
        if !self.tag.is_empty() {
            args.extend(["--tag".into(), self.tag.into()]);
        }
        let mut merges_file = None;
        if let Some(f) = family {
            args.extend(
                ["--checkout", f.repo.as_str(), "--family", "/dev/stdin"].map(String::from),
            );
            match merges(&f.repo).and_then(|m| keep(&m)) {
                Some(path) => {
                    args.extend(["--merges".into(), path.display().to_string()]);
                    merges_file = Some(path);
                }
                None => eprintln!(
                    "roll: no PR store answer for {}: rows with no commit: freeze with the tag",
                    self.name
                ),
            }
        }
        (args, merges_file)
    }

    /// The summary block, best-effort: a model outage never fails the roll. Spawned by name, as the
    /// bash did, so a test's PATH decides which summarizer runs.
    fn summarize(&self, frozen: &str) {
        let base = basename(frozen);
        println!("summarizing {base} ...");
        let _ = std::io::stdout().flush();
        let summarized = fleet_base::status(Command::new("notes-version-summary").args([
            self.profile,
            self.name,
            frozen,
        ]))
        .is_ok_and(|s| s.success());
        if !summarized {
            println!("(summary skipped - see calls.jsonl, agent version-summary)");
        }
    }

    /// The tag guard: Ok with the family to hand notes (a `--tag` roll whose tag was found), Ok(None)
    /// to roll with none, Err once it refused, saying why on stderr. On a SHIPPING app the version
    /// being frozen must already be a git tag: the app owns the version and the sheet only tracks it.
    /// It VERIFIES and never tags (creating one would let an agent ship). A project that shipped
    /// nothing is NOTES-ONLY: the sheet counter is its only counter, so the guard skips it.
    fn guard(&self, reg: &Registry) -> Result<Option<Family>, ()> {
        let name = self.name;
        let shipped = version::shipped(reg, name);
        if shipped.is_empty() {
            return Ok(None);
        }
        let (target, sheet) = self.target()?;
        if target.is_empty() {
            return Ok(None);
        }
        // A renumber freezes a version no tag will ever ship: what can be checked is that the sheet
        // ran ahead of the newest tag, and the version it lands on is still above it.
        if let Some(to) = self.renumber_to {
            return renumber_ok(&target, to, &shipped).then_some(None).ok_or(());
        }
        // The family `shipped` was read from, so the guard and the version agree on the tags.
        let Some(s) = scope::tag_scope(reg, name) else {
            eprintln!("roll: refusing - no repo path for {name}, cannot verify {target}.");
            return Err(());
        };
        if !tags::tag_for_version(&s.repo, name, &target, &s.glob).is_empty() {
            if self.tag.is_empty() {
                return Ok(None);
            }
            return Ok(family(s, name));
        }
        if !self.tag.is_empty() {
            eprintln!(
                "roll: refusing - no tag in the {name} family ships {}.",
                self.tag
            );
            return Err(());
        }
        // A newer release already shipped past the sheet: the open version will never get a tag of
        // its own, and refusing would pin the sheet behind the app forever.
        if above(&shipped, &target) {
            return Ok(None);
        }
        refuse_untagged(&target, &sheet, &shipped);
        Err(())
    }

    /// `(the version the roll freezes, the sheet's)`. With `--tag` it is the tag's, whatever the
    /// sheet holds. With no level either, notes cuts the open version under the number its own
    /// epics give it, so that number is the one a tag must ship. Fails CLOSED when notes cannot
    /// say what it cuts (one older than `--cut`).
    fn target(&self) -> Result<(String, String), ()> {
        let of = [
            "--profile",
            self.profile,
            "projects",
            "--version-of",
            self.name,
        ];
        let sheet = quiet("notes", &of).1;
        let mut target = if self.tag.is_empty() {
            sheet.clone()
        } else {
            self.tag.to_string()
        };
        let levelled = self
            .flags
            .iter()
            .any(|f| matches!(f.as_str(), "--patch" | "--minor" | "--major" | "--next"));
        if self.tag.is_empty() && !levelled {
            let (rc, cut) = quiet("notes", &[&of[..], &["--cut"][..]].concat());
            if rc != 0 {
                eprintln!(
                    "roll: refusing - notes cannot say what number it cuts {} as.",
                    self.name
                );
                return Err(());
            }
            target = cut;
        }
        if target.is_empty() {
            target = sheet.clone();
        }
        Ok((target, sheet))
    }

    /// The AGENT CHANGELOG: what the agents did for the version just frozen, appended to the note
    /// so it ships with the release. The window runs from the PREVIOUS version's `rolled:` stamp:
    /// the note before the frozen one that holds planned rows.
    fn changelog(&self, reg: &Registry, frozen: &str) {
        let canon = self.name.to_ascii_lowercase();
        let since = prev_note(frozen).map_or_else(|| "0".to_string(), |p| rolled_at(&p));
        // Its sessions are filed under the project, and under the repo it belongs to when it is part
        // of one (`trackers.<project>.repo`: notes-cockpit -> dotfiles). An app of a monorepo
        // (`trackers.<project>.path`) has sessions of its own, and its repo's are every other app's.
        let repo = reg.repo_name(&canon).to_string();
        let has_path = reg
            .tracker(&canon)
            .and_then(|t| t.get("path"))
            .is_some_and(|p| !p.is_null() && p.as_bool() != Some(false));
        let mut names = vec![canon.clone()];
        if repo != canon && !has_path {
            names.push(repo);
        }
        let block: String = names
            .iter()
            .map(|cn| {
                let (_, out) = fleet_base::code_and_out(
                    Command::new("agent-usage")
                        .args(["changelog", cn, "--since", &since])
                        .stdin(Stdio::null())
                        .stderr(Stdio::null()),
                );
                out
            })
            .collect();
        let block = block.trim_end_matches('\n');
        if block.is_empty() {
            println!(
                "(no agent sessions recorded for this version - skipping the agent changelog)"
            );
            return;
        }
        let wrote = std::fs::OpenOptions::new()
            .append(true)
            .open(frozen)
            .and_then(|mut f| write!(f, "\n{block}\n"));
        match wrote {
            Ok(()) => println!("wrote the agent changelog into {}", basename(frozen)),
            Err(e) => eprintln!("notes-roll: cannot append the agent changelog to {frozen}: {e}"),
        }
    }
}

/// The note `(froze <path>)` names in a release's output.
fn froze(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let at = l.rfind("(froze ")?;
        l[at + 7..]
            .strip_suffix(')')
            .filter(|p| !p.is_empty())
            .map(String::from)
    })
}

/// The newest other note beside `frozen` by version order that holds planned rows: the version
/// before it. A note with no planned rows (a hotfix tag the sheet never planned) is passed over.
fn prev_note(frozen: &str) -> Option<String> {
    let dir = Path::new(frozen).parent()?;
    let mut notes: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path().display().to_string())
        .filter(|p| p.ends_with(".md") && p != frozen)
        .collect();
    notes.sort_by(|a, b| tags::sort_v(b, a));
    notes.into_iter().find(|p| {
        !std::fs::read_to_string(p)
            .unwrap_or_default()
            .contains(NO_ROWS_MARK)
    })
}

/// The first `<!-- rolled: N -->` stamp of a note, else its mtime in seconds, else 0.
fn rolled_at(note: &str) -> String {
    let text = std::fs::read_to_string(note).unwrap_or_default();
    let stamp = records(&text).find_map(|l| {
        let rest = &l[l.rfind("<!--")? + 4..];
        let rest = rest.trim_start_matches(' ').strip_prefix("rolled:")?;
        let digits: String = rest
            .trim_start_matches(' ')
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        (!digits.is_empty()).then_some(digits)
    });
    stamp.unwrap_or_else(|| {
        std::fs::metadata(note)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or_else(|| "0".to_string(), |d| d.as_secs().to_string())
    })
}

/// One `<PR number><TAB><merge SHA>` line per merged PR of the checkout's repo in the PR store, so
/// notes places a closed row with no `commit:` by its PRs' merges (shipped.rs). None when the store
/// cannot answer: the roll goes on without it, and those rows freeze with the tag.
fn merges(repo: &str) -> Option<String> {
    use agent_core::forge::remote::{name_url, store_name, url_host, url_repo};
    let url = name_url(repo)?;
    let store = store_name(&url_host(&url), &url_repo(&url));
    let (rc, out) = quiet(
        &crate::schedules::program(),
        &["prs", &store, "--state", "merged"],
    );
    if rc != 0 {
        return None;
    }
    let rows = fleet_base::json::parse(&out)?;
    Some(
        rows.items()
            .iter()
            .filter(|r| r.at("merge_sha").truthy())
            .map(|r| format!("{}\t{}\n", r.at("number").text(), r.at("merge_sha").text()))
            .collect(),
    )
}

/// `merges` in a file of this run's own for `--merges`, None when it cannot be written. Written
/// owner-only through a new temp renamed into place, so a link planted at the name is replaced,
/// never followed.
fn keep(merges: &str) -> Option<PathBuf> {
    let path = std::env::temp_dir().join(format!("notes-roll-merges-{}", std::process::id()));
    agent_core::files::replace_private(&path, merges.as_bytes())
        .ok()
        .map(|()| path)
}

/// `$(prog args 2>&1 <<<input)`: whether it exited 0 and its stdout and stderr as one stream in the
/// order written, trailing newlines dropped; stdin closed when `input` is empty.
fn merged(prog: &str, args: &[String], input: &str) -> (bool, String) {
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return (false, format!("{prog}: cannot open a pipe"));
    };
    let Ok(err) = writer.try_clone() else {
        return (false, format!("{prog}: cannot open a pipe"));
    };
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .stdout(writer)
        .stderr(err)
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        });
    let child = fleet_base::spawn(&mut cmd);
    // The command holds the pipe's write ends until dropped: the read below sees EOF only then.
    drop(cmd);
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return (false, format!("{prog}: {e}")),
    };
    let feed = child.stdin.take().map(|mut w| {
        let input = input.to_string();
        std::thread::spawn(move || {
            let _ = w.write_all(input.as_bytes());
        })
    });
    let mut out = Vec::new();
    let _ = reader.read_to_end(&mut out);
    if let Some(t) = feed {
        let _ = t.join();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    let text = String::from_utf8_lossy(&out);
    (ok, text.trim_end_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roll(level: &str, mode: &str, tag: &str) -> Result<Vec<String>, String> {
        parse("personal", "demoapp", tag, level, mode).map(|r| r.flags)
    }

    #[test]
    fn the_level_and_mode_become_notes_flags_and_anything_else_is_refused() {
        assert_eq!(roll("auto", "", ""), Ok(vec![]));
        assert_eq!(
            roll("minor", "carry", ""),
            Ok(vec!["--minor".into(), "--carry".into()])
        );
        assert_eq!(
            roll("v1.1.0", "carry,renumber", ""),
            Ok(["--next", "v1.1.0", "--renumber", "--carry"]
                .map(String::from)
                .to_vec())
        );
        assert_eq!(
            roll("v1.1.0", "renumber", ""),
            Ok(["--next", "v1.1.0", "--renumber"]
                .map(String::from)
                .to_vec())
        );
        // NEGATIVE CONTROL: a typo is never read as a level or a mode
        assert!(roll("sideways", "", "").is_err());
        assert!(roll("patch", "carryy", "").is_err());
        assert!(roll("minor", "renumber", "").is_err());
        assert!(roll("v1.1.0", "renumber", "v1.2.0").is_err());
        assert!(roll("auto", "", "1.2").is_err());
        assert!(parse("personal", "", "", "auto", "").is_err());
    }

    #[test]
    fn the_frozen_note_is_the_path_in_the_froze_tail() {
        let out = "released demoapp: v1.0.0 -> v1.0.1 (froze /n/versions/v1.0.0.md)\nwindow x";
        assert_eq!(froze(out).as_deref(), Some("/n/versions/v1.0.0.md"));
        assert_eq!(froze("released demoapp: v1.0.0 -> v1.0.1"), None);
    }

    #[test]
    fn the_window_starts_at_the_rolled_stamp_else_the_file_time() {
        let s = fleet_base::test_util::Scratch::new("rolled-at");
        let note = s.0.join("v1.0.0.md");
        std::fs::write(
            &note,
            "# v1.0.0\n<!--  rolled: 100 -->\n<!-- rolled: 200 -->\n",
        )
        .unwrap();
        assert_eq!(rolled_at(note.to_str().unwrap()), "100");
        std::fs::write(&note, "# v1.0.0\n").unwrap();
        assert_ne!(rolled_at(note.to_str().unwrap()), "0");
        assert_eq!(rolled_at(s.0.join("none.md").to_str().unwrap()), "0");
    }
}
