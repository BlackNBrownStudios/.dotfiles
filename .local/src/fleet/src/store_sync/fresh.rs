//! `store-sync fresh`: sync first when origin moved what a caller is about to read, so it does not decide on a
//! stale copy. With a slug (agent-queue, before a transition), only when origin changed that queue item; with none
//! (fleet-dispatch fill and reap), exit 0 once this clone holds origin as of now.

use super::engine::{die, last_line, Run, R};

/// A caller's wait behind one running sync.
const FRESH_LOCK_WAIT_S: u64 = 60; // mechanism: a bound on a caller's wait behind one running sync, not an operator choice
/// The whole-store fresh's wait, under its caller's timeout.
const FRESH_STORE_LOCK_WAIT_S: u64 = 30; // mechanism: a bound under the caller's timeout, not an operator choice

/// The `slug:` values of an item's header, the lines before its first `---`.
fn header_slug(text: &str) -> String {
    let slugs: Vec<&str> = text
        .lines()
        .take_while(|l| *l != "---")
        .filter_map(|l| l.strip_prefix("slug: "))
        .collect();
    slugs.join("\n")
}

impl Run {
    /// This run's own fetch ref, so two freshes never race on one.
    fn own_ref() -> String {
        format!("refs/store-sync/fresh-{}", std::process::id())
    }

    /// Fetch origin's master into `own`; Err with why on failure.
    fn fresh_fetch(&self, own: &str) -> Result<(), String> {
        let spec = format!("+refs/heads/master:{own}");
        let (ok, out) = self.net("origin", &["fetch", "-q", "--refmap=", "origin", &spec]);
        if ok {
            return Ok(());
        }
        self.ok(&["update-ref", "-d", own]);
        Err(last_line(&out))
    }

    pub fn cmd_fresh(&mut self, args: &[String]) -> R<i32> {
        if args.is_empty() {
            return Ok(self.fresh_store());
        }
        let slug = match args {
            [s] if !s.is_empty() => s.as_str(),
            _ => {
                return Err(die(
                    "fresh takes one item slug, or none for the whole store",
                ))
            }
        };
        if self.ctx.name != "agent" {
            return Err(die(
                "fresh <slug> reads queue items, so only the agent store has them",
            ));
        }
        if !self.ctx.store.join(".git").is_dir()
            || !self.peer_file().is_file()
            || !self.has_remote("origin")
        {
            return Ok(0);
        }
        let own = Self::own_ref();
        if let Err(e) = self.fresh_fetch(&own) {
            self.ctx.log(
                false,
                &format!(
                    "fresh: fetching origin failed ({e}); {slug} is decided on this clone's copy"
                ),
            );
            return Ok(0);
        }
        let rf = self.rev(&own);
        self.ok(&["update-ref", "-d", &own]);
        if rf.is_empty() || self.ancestor(&rf, "HEAD") {
            return Ok(0);
        }
        let base = self.out(&["merge-base", "HEAD", &rf]).unwrap_or_default();
        if !base.is_empty() && !self.item_changed(&base, &rf, slug) {
            return Ok(0);
        }
        self.lock_wait = FRESH_LOCK_WAIT_S;
        // The coordination paths only: it is a read, and committing every dirty path here made 2,400 commits on
        // 2026-12-31 (ar-13273).
        self.cmd_sync(&["--fresh".into()])
    }

    /// 0 once this clone holds origin as of now, merging (backup left out, quietly) when it does not.
    fn fresh_store(&mut self) -> i32 {
        if !self.ctx.store.join(".git").is_dir() {
            return 1;
        }
        if self.needs_join && !self.peer_file().is_file() {
            let s = self.store();
            self.ctx.log(
                false,
                &format!("fresh: {s} is not a peer clone yet, so it is not read as current"),
            );
            return 1;
        }
        if !self.has_remote("origin") {
            return 1;
        }
        let own = Self::own_ref();
        if let Err(e) = self.fresh_fetch(&own) {
            self.ctx.log(
                false,
                &format!("fresh: fetching origin failed ({e}); this clone is not read as current"),
            );
            return 1;
        }
        let rf = self.rev(&own);
        if rf.is_empty() {
            return 1;
        }
        if !self.ancestor(&rf, "HEAD") {
            self.lock_wait = FRESH_STORE_LOCK_WAIT_S;
            super::set_quiet(true);
            let _ = self.cmd_sync(&["--fresh".into(), "--no-backup".into()]);
            self.sync_lock = None;
            self.write_unlock();
        }
        let rc = if self.ancestor(&rf, "HEAD") { 0 } else { 1 };
        self.ok(&["update-ref", "-d", &own]);
        rc
    }

    /// Origin changed the queue item `slug` between `base` and `rf`.
    fn item_changed(&self, base: &str, rf: &str, slug: &str) -> bool {
        let paths = self
            .out(&[
                "diff",
                "--no-renames",
                "--name-only",
                base,
                rf,
                "--",
                "queue",
            ])
            .unwrap_or_default();
        paths.lines().any(|p| {
            let name = p.rsplit('/').next().unwrap_or(p);
            if !name.strip_suffix(".md").is_some_and(|n| n.contains(slug)) {
                return false;
            }
            let v = self
                .out(&["show", &format!("{rf}:{p}")])
                .or_else(|| self.out(&["show", &format!("{base}:{p}")]));
            v.is_some_and(|v| header_slug(&v) == slug)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_slug_is_read_only_above_the_first_rule() {
        assert_eq!(header_slug("slug: a\nhost: x\n---\nslug: b\n"), "a");
        assert_eq!(header_slug("host: x\n---\n"), "");
    }
}
