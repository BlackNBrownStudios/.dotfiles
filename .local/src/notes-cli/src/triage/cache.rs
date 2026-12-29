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
        self.env
            .state_dir
            .join(NAME)
            .join(format!("link-{p}.jsonl"))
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
        if let Some(d) = cache.parent() {
            std::fs::create_dir_all(d)?;
        }
        let live: HashSet<String> = rows
            .iter()
            .filter(|r| field(r, "project") == p)
            .map(|r| key(field(r, "owner"), field(r, "raw")))
            .collect();
        let text = match std::fs::read_to_string(cache) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let kept: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| live.contains(&key(field(v, "owner"), field(v, "raw"))))
            .collect();
        if self.dry {
            let body: String = kept.iter().map(|v| format!("{v}\n")).collect();
            std::fs::write(cache, body)?;
        }
        Ok(kept)
    }

    /// An apply after a dry run writes only the answers that run kept, so the `total` rows new
    /// or changed since are left for the next dry run, not asked afresh with no one to review
    /// them. True when it left any.
    pub(super) fn answers_left(&self, cache: &Path, p: &str, lane: &str, total: usize) -> bool {
        let kept = std::fs::metadata(cache).is_ok_and(|m| m.len() > 0);
        if self.dry || total == 0 || !kept {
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
        let r = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(cache)
            .and_then(|mut f| writeln!(f, "{v}"));
        if r.is_err() {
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
}
