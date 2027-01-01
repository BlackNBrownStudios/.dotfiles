//! The queue store: one markdown file per item, its header the lines before the first `---`,
//! under `<dir>/<state>/` while active and `<dir>/done/<yyyy-mm-dd>/` once finished.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The active states, in the order a lookup and a listing read them. An item that waits on the
/// human is queued with an `ask:` hold tag; there is no waiting state.
pub const ACTIVE: [&str; 3] = ["queued", "running", "review"];

/// header's value, empty for no such line or no readable file.
pub fn field(file: &Path, key: &str) -> String {
    header(file, key).unwrap_or_default()
}

/// The first `key:` line of `file`'s header, its value with the leading spaces cut; `None`
/// for no such line or no readable file.
pub fn header(file: &Path, key: &str) -> Option<String> {
    let f = fs::File::open(file).ok()?;
    let want = format!("{key}:");
    for line in BufReader::new(f).split(b'\n') {
        let line = String::from_utf8_lossy(&line.ok()?).into_owned();
        if line == "---" {
            return None;
        }
        if let Some(v) = line.strip_prefix(&want) {
            return Some(v.trim_start_matches(' ').to_string());
        }
    }
    None
}

/// The names in `dir` a shell glob would list (no dot names), sorted; none for no readable dir.
fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// The item files in a state dir, oldest first (their names start with when they were added); a
/// dangling link is none, as the bash glob's `[ -e ]` skipped it.
pub fn items_in(dir: &Path) -> Vec<PathBuf> {
    names(dir)
        .into_iter()
        .filter(|n| n.ends_with(".md"))
        .map(|n| dir.join(n))
        .filter(|p| p.exists())
        .collect()
}

/// The item files in `dirs` whose `slug:` header is exactly `slug`. The file name only narrows the
/// search (`*<slug>*.md`): `x-first` holds `first`, and a second finish on one day ends in `-2`.
pub fn slug_files(slug: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        for n in names(d) {
            let Some(stem) = n.strip_suffix(".md") else {
                continue;
            };
            let f = d.join(&n);
            if stem.contains(slug) && is_slug(&f, slug) {
                out.push(f);
            }
        }
    }
    out
}

/// Whether item file `f`'s `slug:` header is exactly `slug`.
pub fn is_slug(f: &Path, slug: &str) -> bool {
    header(f, "slug").as_deref() == Some(slug)
}

/// Of `files`, the one finished last: by `finished:`, then mtime (`finished` is whole seconds),
/// then path, so a tie inside one second still picks one.
pub fn newest_done(files: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    files
        .into_iter()
        .map(|f| {
            let fin = header(&f, "finished").unwrap_or_default();
            let mtime = fs::metadata(&f).and_then(|m| m.modified()).ok();
            (fin, mtime, f)
        })
        .max()
        .map(|(_, _, f)| f)
}

/// The day dirs under `<dir>/done`.
pub fn done_days(dir: &Path) -> Vec<PathBuf> {
    let done = dir.join("done");
    names(&done)
        .into_iter()
        .map(|n| done.join(n))
        .filter(|p| p.is_dir())
        .collect()
}

/// The mtime of `<dir>/done` and of each day dir under it. Every store write is a rename
/// (files::replace, move_to) and a sync's checkout unlinks and creates, so each changes its dir's
/// mtime, which the kernel makes fine-grained once a stat has read it: two equal stamps mean the
/// done items are as they were. A done read made before the lock is used under it only then (ar-12129).
pub fn done_stamp(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mtime = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    let done = dir.join("done");
    let mut out = vec![(done.clone(), mtime(&done))];
    out.extend(done_days(dir).into_iter().map(|d| {
        let t = mtime(&d);
        (d, t)
    }));
    out
}

/// The most recently finished item with this slug.
pub fn latest_done(dir: &Path, slug: &str) -> Option<PathBuf> {
    newest_done(slug_files(slug, &done_days(dir)))
}

/// Whether item file `f`'s `sessions:` header names `sid` (names_sid).
pub fn names_sid(f: &Path, sid: &str) -> bool {
    header(f, "sessions").is_some_and(|s| s.split_whitespace().any(|x| x == sid))
}

/// The most recently finished item with this slug whose `sessions:` names `sid`.
pub fn latest_done_of(dir: &Path, slug: &str, sid: &str) -> Option<PathBuf> {
    newest_done(
        slug_files(slug, &done_days(dir))
            .into_iter()
            .filter(|f| names_sid(f, sid)),
    )
}

/// Whether the item in file `f` is a review of a PR: its tags name `validate`.
pub fn is_review(f: &Path) -> bool {
    field(f, "tags").split_whitespace().any(|t| t == "validate")
}

/// The PR the validate item in file `f` reviews (its `review_pr:`); empty for any other item, and for a
/// review filed with no PR recorded. Its close says the review ended, never that the PR merged.
pub fn reviewed_pr(f: &Path) -> String {
    if is_review(f) {
        field(f, "review_pr")
    } else {
        String::new()
    }
}

/// The `status:` of the most recently finished item with this slug.
pub fn done_status(dir: &Path, slug: &str) -> Option<String> {
    header(&latest_done(dir, slug)?, "status")
}

/// Every active file of this slug. More than one is one item written twice: no caller may read
/// either copy as the item.
pub fn active_copies(dir: &Path, slug: &str) -> Vec<PathBuf> {
    let dirs: Vec<_> = ACTIVE.iter().map(|s| dir.join(s)).collect();
    slug_files(slug, &dirs)
}

/// An item file's state, read from its path: `done` under `<dir>/done/`, else its folder's name.
pub fn state_of(dir: &Path, file: &str) -> String {
    let done = format!("{}/done/", dir.display());
    if file.starts_with(&done) {
        return "done".into();
    }
    let d = file.rsplit_once('/').map_or(file, |(d, _)| d);
    d.rsplit_once('/').map_or(d, |(_, n)| n).to_string()
}

/// Writes `text` whole to the store's record `file`, making its directory.
pub(super) fn write_record(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    agent_core::files::replace(file, text)
}

/// Move `file` to `state` (`done` files under `done/<day>`) and return its new path. A name
/// already there (the same slug finished twice in a day) gets `-2`, `-3`...; the done index
/// reads the slug back from that name. The caller holds the queue lock.
#[allow(
    clippy::disallowed_methods,
    reason = "moves an item file to its new state dir"
)]
pub fn move_to(dir: &Path, file: &Path, state: &str, day: &str) -> std::io::Result<PathBuf> {
    let to = if state == "done" {
        dir.join("done").join(day)
    } else {
        dir.join(state)
    };
    fs::create_dir_all(&to)?;
    let base = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = base.strip_suffix(".md").unwrap_or(&base);
    let mut dest = to.join(format!("{name}.md"));
    let mut n = 2;
    while dest.symlink_metadata().is_ok() {
        dest = to.join(format!("{name}-{n}.md"));
        n += 1;
    }
    fs::rename(file, &dest)?;
    Ok(dest)
}

/// An item's headline as fleet-dispatch item_headline reads it: its title, else the first
/// non-blank line of its task (`agent-queue add "<task>"` stores no title).
pub fn headline(i: &fleet_base::json::Value) -> String {
    let title = i.at("title").as_str().unwrap_or("");
    if !title.trim().is_empty() {
        return title.to_owned();
    }
    i.at("task")
        .as_str()
        .unwrap_or("")
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim_start()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::item_file;
    use fleet_base::test_util::{write, Scratch};

    /// Its body names a `slug:` too, which no header read may take.
    fn item(dir: &Path, rel: &str, slug: &str, extra: &str) -> PathBuf {
        item_file(
            &dir.join(rel),
            slug,
            extra,
            "the task\nslug: not-a-header\n",
        )
    }

    #[test]
    fn header_reads_the_first_key_before_the_rule() {
        let s = Scratch::new("hdr");
        let f = s.0.join("a.md");
        write(
            &f,
            "slug:   x\nstatus: ok\nstatus: late\nslugs: no\n---\nbody: y\n",
        );
        for (key, want) in [
            ("slug", Some("x")),
            ("status", Some("ok")),
            ("body", None),
            ("slu", None),
        ] {
            assert_eq!(header(&f, key).as_deref(), want, "{key}");
        }
        assert_eq!(header(&s.0.join("missing.md"), "slug"), None);
    }

    #[test]
    fn slug_files_match_the_header_exactly() {
        let s = Scratch::new("slugs");
        let q = s.0.join("queued");
        let first = item(&q, "20261207-first.md", "first", "");
        item(&q, "20261207-x-first.md", "x-first", "");
        item(&q, ".20261207-first.md", "first", "");
        write(&q.join("first.txt"), "slug: first\n");
        assert_eq!(slug_files("first", std::slice::from_ref(&q)), [first]);
        assert!(slug_files("firs", &[q]).is_empty());
    }

    #[test]
    fn latest_done_is_the_last_finished_then_the_newest_file() {
        let s = Scratch::new("done");
        let d = &s.0;
        item(
            d,
            "done/2026-12-05/a.md",
            "a",
            "finished: 2026-12-05T10:00:00Z\nstatus: ok\n",
        );
        let late = item(
            d,
            "done/2026-12-06/a.md",
            "a",
            "finished: 2026-12-06T10:00:00Z\nstatus: failed\n",
        );
        item(
            d,
            "done/2026-12-04/a.md",
            "a",
            "finished: 2026-12-04T10:00:00Z\nstatus: ok\n",
        );
        assert_eq!(latest_done(d, "a"), Some(late));
        assert_eq!(done_status(d, "a").as_deref(), Some("failed"));
        assert_eq!(latest_done(d, "b"), None);
        assert_eq!(done_status(d, "b"), None);
    }

    #[test]
    fn done_stamp_changes_when_a_done_item_or_day_comes_or_is_rewritten() {
        let s = Scratch::new("stamp");
        let d = &s.0;
        // Each dir set back to one old time before a stamp, so a change reads as one on a kernel
        // whose timestamps are coarse: two writes in one tick would otherwise share an mtime.
        let old = |d: &Path| {
            for (p, _) in done_stamp(d) {
                let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000);
                fs::File::open(&p).unwrap().set_modified(t).unwrap();
            }
            done_stamp(d)
        };
        let a = item(d, "done/2026-12-05/a.md", "a", "status: ok\n");
        let seen = old(d);
        assert_eq!(seen.len(), 2);
        assert_eq!(done_stamp(d), seen);
        agent_core::files::replace(&a, "slug: a\nstatus: failed\n---\n").unwrap();
        assert_ne!(done_stamp(d), seen);
        let rewritten = old(d);
        item(d, "done/2026-12-06/b.md", "b", "");
        assert_ne!(done_stamp(d), rewritten);
        // NEGATIVE CONTROL: an active item's write is no change to the done items
        let again = old(d);
        item(d, "queued/c.md", "c", "");
        assert_eq!(done_stamp(d), again);
    }

    #[test]
    fn latest_done_of_is_the_last_finished_copy_naming_the_session() {
        let s = Scratch::new("done-of");
        let d = &s.0;
        let mine = item(
            d,
            "done/2026-12-05/a.md",
            "a",
            "finished: 2026-12-05T10:00:00Z\nsessions: old sid-1\n",
        );
        item(
            d,
            "done/2026-12-06/a.md",
            "a",
            "finished: 2026-12-06T10:00:00Z\nsessions: sid-10\n",
        );
        assert_eq!(latest_done_of(d, "a", "sid-1"), Some(mine.clone()));
        assert!(names_sid(&mine, "old") && !names_sid(&mine, "sid"));
        assert_eq!(latest_done_of(d, "a", "sid-2"), None);
        assert_eq!(latest_done_of(d, "b", "sid-1"), None);
    }

    #[test]
    fn state_of_reads_the_path() {
        let d = Path::new("/q");
        for (file, want) in [
            ("/q/done/2026-12-07/a.md", "done"),
            ("/q/running/a.md", "running"),
            ("/elsewhere/queued/a.md", "queued"),
            ("a.md", "a.md"),
        ] {
            assert_eq!(state_of(d, file), want, "{file}");
        }
    }

    #[test]
    fn move_to_suffixes_a_name_already_there() {
        let s = Scratch::new("move");
        let d = &s.0;
        let a = item(d, "running/a.md", "a", "");
        let got = move_to(d, &a, "done", "2026-12-07").unwrap();
        assert_eq!(got, d.join("done/2026-12-07/a.md"));
        for want in ["a-2.md", "a-3.md"] {
            let again = item(d, "running/a.md", "a", "");
            assert_eq!(
                move_to(d, &again, "done", "2026-12-07").unwrap(),
                d.join("done/2026-12-07").join(want)
            );
        }
        let b = item(d, "queued/b.md", "b", "");
        assert_eq!(
            move_to(d, &b, "running", "x").unwrap(),
            d.join("running/b.md")
        );
        assert!(!b.exists());
        std::os::unix::fs::symlink(d.join("gone.md"), d.join("done/2026-12-07/b.md")).unwrap();
        assert_eq!(items_in(&d.join("done/2026-12-07")).len(), 3);
    }
}
