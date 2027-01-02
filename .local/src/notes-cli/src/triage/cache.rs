//! A `--link --dry-run`'s kept answers: one `{owner, raw, system, of, epic}` JSON object a line in
//! `<state>/inbox-triage/link-<project>.jsonl`. The next run reuses each whose row is still byte
//! for byte the same, so the apply writes what the dry run printed and a dry run stopped at its
//! budget resumes; only rows changed since go to the model. The apply removes the file after.

use super::{field, Pass, NAME};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A row's identity in the cache: its lane and raw line.
pub(super) fn key(owner: &str, raw: &str) -> String {
    format!("{owner}\0{raw}")
}

impl Pass {
    pub(super) fn link_cache(&self, p: &str) -> PathBuf {
        self.env.state_dir.join(format!("{NAME}/link-{p}.jsonl"))
    }

    /// The cached answers whose row is still among `rows` (those of project `p` count), one
    /// object each. A line cut short (a run killed mid-write) is dropped alone, never the whole
    /// cache. A dry run rewrites the cache to those and appends its new answers after.
    pub(super) fn answers_kept(
        &self,
        cache: &Path,
        p: &str,
        rows: &[Value],
    ) -> std::io::Result<Vec<Value>> {
        std::fs::create_dir_all(cache.parent().unwrap_or(Path::new(".")))?;
        let live: HashSet<String> = rows
            .iter()
            .filter(|r| field(r, "project") == p)
            .map(|r| key(field(r, "owner"), field(r, "raw")))
            .collect();
        let text = agent_core::files::read_or_empty(cache)?;
        let kept: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| live.contains(&key(field(v, "owner"), field(v, "raw"))))
            .collect();
        if self.dry {
            std::fs::write(
                cache,
                kept.iter().map(|v| format!("{v}\n")).collect::<String>(),
            )?;
        }
        Ok(kept)
    }

    /// An apply after a dry run writes only the answers that run kept, so the `total` rows new
    /// or changed since are left for the next dry run, not asked afresh with no one to review
    /// them. True when it left any.
    pub(super) fn answers_left(&self, cache: &Path, p: &str, lane: &str, total: usize) -> bool {
        if self.dry || total == 0 || !std::fs::metadata(cache).is_ok_and(|m| m.len() > 0) {
            return false;
        }
        self.say(&format!("{p} ({lane}): {total} rows new or changed since the dry run left as they are; a dry run asks about them"));
        true
    }

    /// A dry run names its cache; an apply removes it, unless a write was refused since, so the
    /// retry writes the same verdicts rather than new ones.
    pub(super) fn answers_done(&self, p: &str, cache: &Path, failed_before: u32) {
        if self.dry {
            self.say(&format!(
                "{p}: answers kept in {}; the apply writes them, and deleting the file asks afresh",
                cache.display()
            ));
        } else if self.failed == failed_before {
            let _ = std::fs::remove_file(cache);
        }
    }

    /// Append one answer to the cache (a dry run's).
    pub(super) fn answer_put(&mut self, cache: &Path, v: &Value) {
        use std::io::Write;
        let open = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(cache);
        if open.and_then(|mut f| writeln!(f, "{v}")).is_err() {
            self.read_failed(&format!("the cache {}", cache.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pass(dry: bool) -> Pass {
        let mut p = Pass::with_max(&super::super::Args::default(), 10).unwrap();
        p.dry = dry;
        p
    }

    #[test]
    fn a_dry_run_keeps_the_answers_whose_row_is_unchanged_and_drops_a_cut_line() {
        let dir = std::env::temp_dir().join(format!("triage-cache-{}", std::process::id()));
        let cache = dir.join("link-s.jsonl");
        std::fs::create_dir_all(&dir).unwrap();
        let a = json!({"owner": "agent", "raw": "- [ ] a", "system": "x", "of": "", "epic": ""});
        let gone =
            json!({"owner": "agent", "raw": "- [ ] old", "system": "x", "of": "", "epic": ""});
        std::fs::write(&cache, format!("{a}\n{gone}\n{{\"owner\": \"ag")).unwrap();
        let rows = [
            json!({"project": "s", "owner": "agent", "raw": "- [ ] a"}),
            json!({"project": "t", "owner": "agent", "raw": "- [ ] old"}),
        ];
        let p = pass(true);
        assert_eq!(p.answers_kept(&cache, "s", &rows).unwrap(), vec![a.clone()]);
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), format!("{a}\n"));
        // an apply reads the same and leaves the file until its writes pass
        let p = pass(false);
        assert_eq!(p.answers_kept(&cache, "s", &rows).unwrap(), vec![a]);
        assert!(p.answers_left(&cache, "s", "agent", 2));
        assert!(!p.answers_left(&cache, "s", "agent", 0));
        p.answers_done("s", &cache, 0);
        assert!(!cache.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A fresh directory for one test, and a cache path in it.
    fn cache_in(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("triage-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("link-s.jsonl");
        (dir, cache)
    }

    #[test]
    fn rows_are_left_only_by_an_apply_whose_dry_run_kept_answers() {
        let (dir, cache) = cache_in("left");
        let left = |dry| pass(dry).answers_left(&cache, "s", "agent", 2);
        assert!(!left(false)); // no dry run before it
        std::fs::write(&cache, "").unwrap();
        assert!(!left(false));
        std::fs::write(&cache, "{}\n").unwrap();
        assert!(left(false));
        assert!(!left(true)); // a dry run asks about them itself
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cache_outlives_a_dry_run_and_an_apply_with_a_refused_write() {
        let (dir, cache) = cache_in("done");
        std::fs::write(&cache, "{}\n").unwrap();
        pass(true).answers_done("s", &cache, 0);
        assert!(cache.exists());
        let mut p = pass(false);
        p.failed = 1;
        p.answers_done("s", &cache, 0);
        assert!(cache.exists());
        p.answers_done("s", &cache, 1); // the failure came before this apply
        assert!(!cache.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_is_added_after_the_kept_ones_and_a_lost_one_fails_the_run() {
        let (dir, cache) = cache_in("put");
        let mut p = pass(true);
        p.answer_put(&cache, &json!({"a": 1}));
        p.answer_put(&cache, &json!({"a": 2}));
        let text = std::fs::read_to_string(&cache).unwrap();
        assert_eq!((text.as_str(), p.failed), ("{\"a\":1}\n{\"a\":2}\n", 0));
        p.answer_put(&dir.join("gone/x.jsonl"), &json!({}));
        assert_eq!((p.failed, p.whys.len()), (1, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
