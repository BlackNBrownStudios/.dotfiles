//! agentctl-wave-roll: cut each project's version when its owner says it shipped.
//!
//! Who owns the number is [`version::owner`] (stages.md, "Versions"):
//!
//! - tag: one lab note per tag, named from the tag (`notes projects --release --tag`), each tag
//!   since RELEASE_NOTES_SINCE and the newest, lowest first. A tag that has reached the sheet's
//!   `Version:` releases it: open tasks carry to the next version, each closed row freezes under
//!   the first tag containing its commit (notes-roll hands notes the tag family), the next opens
//!   after the tag, and the agent board follows. A tag below the open version (a hotfix nobody
//!   planned) gets a note marked as having no planned rows, and the sheet stays open. The sheet's
//!   `Version:` is the next open version, and only this roll moves it.
//! - sheet: no release tag, so the sheet counter: cut when its stage's cadence has passed since the
//!   last cut and the version has closed rows (`release` in `notes projects --stats --json`), as
//!   the number notes derives from the version's own epics (`cut`), carrying open rows. A project
//!   never cut but with closed rows, or one a cadence and at least a week behind
//!   (`release.backlog`), is backfilled instead: `notes projects --backfill <name> --weekly`
//!   splits its history by week and stamps the cut the cadence then runs from.
//! - parent: a game built from the playground with no `Version:` line of its own: notes reads the
//!   playground's (`version_parent` in the stats), so this never rolls it, and the pass-done line
//!   names each one it skipped.
//! - unread: no tag read because the project's checkout does not exist on this host: this never
//!   rolls it (a cadence roll would skip a tag-owned version's cut, v0.6.0 on ctl-hel1,
//!   2026-12-17); once it is due the pass-done line names it and its path, and the pass reads
//!   STALLED. `fleet-node ready` names the missing checkout of each project release-window cuts.
//!
//! A timer, not a git hook: tags are pushed from CI, other machines and while this box is off, and
//! an event hook sees none of those. Comparing sheet to tags every pass catches them all.
//!
//! Usage: `agentctl-wave-roll [--dry-run] [project]`; a dry run prints what would roll and writes
//! nothing. WAVE_ROLL_BIN is notes-roll, AGENTCTL_INBOX the activity log's directory.

mod steps;
#[cfg(test)]
mod tests;

use crate::release_state::facts::quiet;
use crate::release_state::{scope, tags, version, version::Owner};
use fleet_base::json::{or_alt, Value};
use project_map::Registry;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One pass: its settings and its counts.
pub(crate) struct Pass {
    dry: bool,
    roll_bin: String,
    inbox: PathBuf,
    reg: Registry,
    fetched_repos: HashSet<String>,
    fetched: usize,
    fetch_failed: usize,
    rolled: usize,
    recorded: usize,
    backfilled: usize,
    failed: usize,
    parented: Vec<String>,
    unread: Vec<String>,
}

pub fn cli(args: &[String]) -> i32 {
    let (dry, rest) = match args.first().map(String::as_str) {
        Some("--dry-run") => (true, &args[1..]),
        _ => (false, args),
    };
    let one = rest.first().map(String::as_str).unwrap_or("");
    let home = fleet_base::var("HOME");
    let inbox = agent_core::paths::home_state_dir("AGENTCTL_INBOX", "agentctl/wave-roll");
    let _ = std::fs::create_dir_all(&inbox);
    let reg = match scope::registry_required() {
        Ok(r) => r,
        Err(why) => {
            eprintln!("wave-roll: {why}");
            if !dry {
                let env = fleet_store::proof::Env::from_env();
                fleet_store::proof::outcome(&env, "wave-roll", "STALLED", &why, &[]);
            }
            return 1;
        }
    };
    let mut p = Pass {
        dry,
        roll_bin: fleet_base::var_or("WAVE_ROLL_BIN", &format!("{home}/.local/bin/notes-roll")),
        inbox,
        reg,
        fetched_repos: HashSet::new(),
        fetched: 0,
        fetch_failed: 0,
        rolled: 0,
        recorded: 0,
        backfilled: 0,
        failed: 0,
        parented: Vec::new(),
        unread: Vec::new(),
    };
    // Every project's cadence facts and `automation`, read once per pass. A failed read rolls
    // nothing and fails each project: read as {} it lost `automation = false` and the parent, and a
    // full /tmp passed as NOOP (2026-12-22, ar-11373).
    let stats = match quiet("notes", &["projects", "--stats", "--json"]) {
        (0, out) => fleet_base::json::parse(&out).filter(|v| matches!(v, Value::Arr(_))),
        _ => None,
    };
    let cuts = scope::cut_rows();
    for profile in lines(&quiet("notes", &["config", "--profiles"]).1) {
        for row in lines(&quiet("notes", &["--profile", profile, "projects"]).1) {
            let name = row.split('\t').next().unwrap_or_default();
            if name.is_empty() || (!one.is_empty() && name != one) {
                continue;
            }
            p.project(profile, row, stats.as_ref(), &cuts);
        }
    }
    if dry {
        return 0;
    }
    p.finish()
}

impl Pass {
    /// One row of `notes --profile P projects`: name, index link, status, version.
    fn project(&mut self, profile: &str, row: &str, stats: Option<&Value>, cuts: &Value) {
        let name = row.split('\t').next().unwrap_or_default();
        let ver = row.rsplit('\t').next().unwrap_or_default();
        let sheet = row.split('\t').nth(1).unwrap_or(row);
        let Some(stats) = stats else {
            self.failed += 1;
            self.log(&format!(
                "FAILED {name}: cannot read its stats, so it is not rolled"
            ));
            return;
        };
        let st = stats_of(stats, profile, name);
        // A profile with `automation = false` (client work tracked elsewhere) is no loop's to write.
        if matches!(st.at("automation"), Value::Bool(false)) {
            return;
        }
        self.fetch_tags(name);
        let shipped = version::shipped(&self.reg, name);
        let parent = or_alt(st.at("version_parent"), "");
        let owner = version::owner(&self.reg, cuts, name, &shipped, !parent.is_empty());
        if owner == Owner::Parent {
            self.parented.push(name.to_string());
            if self.dry {
                println!("skip {name}: its version is {parent}'s");
            }
            return;
        }
        let dir = if sheet.is_empty() {
            String::new()
        } else {
            crate::deploy::dirname(sheet)
        };
        if !tags::release(ver) || !has_sheet(&dir) {
            if owner == Owner::Tag {
                self.log(&format!(
                    "skip {name}: no versioned sheet (shipped {shipped})"
                ));
            }
            return;
        }
        let mut ver = ver.to_string();
        if owner == Owner::Tag {
            // A tag that is not vX.Y.Z (`v0.0.1-dev-baseline`) names no version to roll to. Said on
            // a dry run only: a real pass would log it every 30 minutes.
            if !tags::release(&shipped) {
                if self.dry {
                    println!("skip {name}: tag {shipped} is not vX.Y.Z");
                }
                return;
            }
            return self.by_tag(profile, name, &shipped, &dir, &mut ver);
        }
        self.by_sheet(profile, name, st.at("release"), owner, &ver);
    }

    /// A sheet counter's pass: due, read, then backfilled or rolled on its cadence.
    fn by_sheet(&mut self, profile: &str, name: &str, rel: &Value, owner: Owner, ver: &str) {
        if !matches!(rel.at("due"), Value::Bool(true)) {
            return;
        }
        // Due, but with no checkout here no tag could be read, so the sheet may not own it: a roll
        // now could skip a tag-owned version's cut. Counted only when due, so a quiet pass stays quiet.
        if owner == Owner::Unread {
            let at = scope::repo_path(&self.reg, name);
            self.unread.push(format!("{name} at {at}"));
            if self.dry {
                println!("skip {name}: due, but no checkout at {at} here, so its tags are unread");
            }
            return;
        }
        if matches!(rel.at("backlog"), Value::Bool(true)) {
            self.backfill(profile, name, rel, ver);
            return;
        }
        let bump = or_alt(rel.at("bump"), "patch");
        // A version a feature closed in is cut as the minor above the last frozen one.
        let cut_as = Some(or_alt(rel.at("cut"), "")).filter(|c| !c.is_empty() && *c != ver);
        let next = patch_after(cut_as.as_deref().unwrap_or(ver));
        let as_cut = cut_as.map_or(String::new(), |c| format!(", cut as {c}"));
        let why = format!("cadence {}d, {bump}{as_cut}", rel.at("cadence_days").text());
        self.roll(profile, name, "auto", &next, &why, "", ver);
    }

    /// A tag owner's pass. Each tag since RELEASE_NOTES_SINCE plus the newest, lowest first, so a
    /// version's rows freeze under the first tag that reached it. A failed roll ends the project's
    /// pass: later tags wait for the next one.
    fn by_tag(&mut self, profile: &str, name: &str, shipped: &str, dir: &str, ver: &mut String) {
        let since: HashSet<String> = version::tags_since(&self.reg, name).into_iter().collect();
        let mut all: Vec<&str> = since.iter().map(String::as_str).chain([shipped]).collect();
        all.sort_by(|a, b| tags::sort_v(a, b));
        all.dedup();
        let mut rolled_on = String::new();
        for tag in all {
            // After a roll, the open version it left, read back so this tag compares against it.
            if !rolled_on.is_empty() {
                *ver = quiet(
                    "notes",
                    &["--profile", profile, "projects", "--version-of", name],
                )
                .1;
                if !tags::release(ver) {
                    self.failed += 1;
                    self.log(&format!("FAILED {name}: rolled on {rolled_on} but cannot read its open version back ('{ver}'); {tag} and later wait"));
                    return;
                }
                rolled_on.clear();
            }
            if tags::version_ge(tag, ver) {
                let next = self.next_after(profile, name, tag);
                if !self.roll(profile, name, &next, &next, &format!("tag {tag}"), tag, ver) {
                    return;
                }
                if self.dry {
                    *ver = next;
                } else {
                    rolled_on = tag.to_string();
                }
            } else if since.contains(tag)
                && !Path::new(dir).join(format!("versions/{tag}.md")).exists()
                && !self.record(profile, name, tag, ver)
            {
                return;
            }
        }
    }

    /// The version to open next: the first PLANNED version above the shipped tag, so a roadmap the
    /// human already laid out is what becomes current; else the patch after the tag. A planned
    /// version too far above the tag to be the next release is skipped, and said so.
    fn next_after(&self, profile: &str, name: &str, shipped: &str) -> String {
        let roadmap = quiet(
            "notes",
            &["--profile", profile, "projects", "--roadmap", name],
        )
        .1;
        for row in lines(&roadmap) {
            let mut f = row.split('\t');
            let (v, state) = (f.next().unwrap_or_default(), f.next().unwrap_or_default());
            if state != "planned" || !tags::release(v) || tags::version_ge(shipped, v) {
                continue;
            }
            if tags::version_next_ok(shipped, v) {
                return v.to_string();
            }
            let msg = format!("skip planned version {v} on {name}: too far above tag {shipped} to be its next release");
            self.log_to(&msg, true);
        }
        patch_after(shipped)
    }

    /// The pass-done line, the verdict, and the exit: 1 when any roll failed. Every fetch failing is
    /// a stall in its own right: the pass ran blind to tags pushed from CI or another machine, so
    /// "nothing to roll" would be a guess.
    fn finish(&self) -> i32 {
        let parented = match self.parented.join(" ") {
            p if p.is_empty() => p,
            p => format!("; versioned by their parent, not rolled: {p}"),
        };
        let unread = self.unread.join(",");
        let unread_line = match unread.as_str() {
            "" => String::new(),
            u => format!("; due, but no checkout here, so their tags are unread and they were not rolled: {u}"),
        };
        self.log(&format!(
            "pass done: {} rolled, {} backfilled, {} tag notes recorded, {} failed, {} of {} tag fetches failed{parented}{unread_line}",
            self.rolled, self.backfilled, self.recorded, self.failed, self.fetch_failed, self.fetched
        ));
        let env = fleet_store::proof::Env::from_env();
        let stalled =
            |words: &str| fleet_store::proof::outcome(&env, "wave-roll", "STALLED", words, &[]);
        let worked = self.rolled + self.backfilled + self.recorded;
        if self.failed > 0 {
            stalled(&format!("{} roll(s) failed", self.failed));
        } else if !unread.is_empty() {
            stalled(&format!("due, but no checkout here for {unread}: their tags are unread, so they were not rolled until it is cloned"));
        } else if self.fetched > 0 && self.fetch_failed == self.fetched {
            stalled(&format!(
                "tag fetch failed for all {} repos: blind to remote tags",
                self.fetched
            ));
        } else if worked > 0 {
            let detail = format!(
                "{} rolled, {} backfilled, {} tag notes recorded",
                self.rolled, self.backfilled, self.recorded
            );
            fleet_store::proof::report(&env, "wave-roll", "WORKED", &detail, &[]);
        } else {
            let mut detail = "nothing to roll".to_string();
            if self.fetch_failed > 0 {
                detail += &format!(
                    " ({} of {} tag fetches failed)",
                    self.fetch_failed, self.fetched
                );
            }
            fleet_store::proof::report(&env, "wave-roll", "NOOP", &detail, &[]);
        }
        i32::from(self.failed > 0)
    }

    /// A line on stdout, and in the activity log unless this is a dry run.
    fn log(&self, msg: &str) {
        self.log_to(msg, false);
    }

    /// [`Pass::log`], printed on stderr when `err`.
    fn log_to(&self, msg: &str, err: bool) {
        if !self.dry {
            use std::io::Write;
            let line = format!(
                "[{}] wave-roll: {msg}\n",
                fleet_base::clock::local_is(fleet_base::clock::now())
            );
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.inbox.join("activity.log"))
                .and_then(|mut f| f.write_all(line.as_bytes()));
        }
        if err {
            eprintln!("{msg}");
        } else {
            println!("{msg}");
        }
    }
}

/// The lines of a program's output, none for an empty one.
/// The `projects --stats --json` row of PROFILE/NAME, null when it has none.
fn stats_of<'a>(stats: &'a Value, profile: &str, name: &str) -> &'a Value {
    let hit = |s: &&Value| {
        s.at("profile").as_str() == Some(profile) && s.at("name").as_str() == Some(name)
    };
    stats.items().iter().find(hit).unwrap_or(&Value::Null)
}

fn lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\n').collect()
}

/// DIR keeps a versioned working sheet, the rule `notes` uses for one (projects/versions.rs
/// sheet_path: a README.md with a Version: line, else a tasks.md). The list's second column is the
/// index lane's link, which is summary.md for a whole profile (bnb), so it cannot say whether a
/// sheet exists.
fn has_sheet(dir: &str) -> bool {
    if dir.is_empty() {
        return false;
    }
    let d = Path::new(dir);
    let re = fleet_base::ere::Ere::new(r"^[[:space:]]*Version:[[:space:]]*v[0-9]+\.[0-9]+\.[0-9]+");
    let readme = std::fs::read_to_string(d.join("README.md")).unwrap_or_default();
    readme.lines().any(|l| re.is_match(l)) || d.join("tasks.md").is_file()
}

/// The patch after vX.Y.Z.
fn patch_after(v: &str) -> String {
    let v = v.strip_prefix('v').unwrap_or(v);
    let major = v.split('.').next().unwrap_or_default();
    let minor = v.split('.').nth(1).unwrap_or(v);
    let patch = v
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .parse::<u64>()
        .unwrap_or(0);
    format!("v{major}.{minor}.{}", patch + 1)
}
