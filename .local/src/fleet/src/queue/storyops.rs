//! The queue reads of an add's story row (story.rs, storyfile.rs) that take a call's flags: who
//! works a row (row_owner) and the story filing with each taken row's owner read (file_with), for
//! the native add, return and backfill-briefs.

use super::admitops::v;
use super::cli::read_shared;
use super::hold;
use super::owners;
use super::story::{self, Notes, Said};
use super::storyfile::{self, Filing};
use fleet_base::call::Call;
use project_map::Registry;
use std::cell::RefCell;
use std::path::Path;

pub(super) fn registry(c: &Call) -> Option<Registry> {
    Registry::from_path(Path::new(v(c, "--map")))
}

/// Why a row's owner could not be read: a lock that stayed busy (the miss is written) is told apart
/// from any other failure, which stops the whole command as `store_rc` stops it.
#[derive(Debug, PartialEq)]
pub(super) enum Unread {
    Busy,
    Stop(String),
}

/// The slug of a live item that works the row `<board>:<id>`, read under the shared queue lock unless the
/// caller holds one.
pub(super) fn row_owner(
    c: &Call,
    dir: &Path,
    own_plan: &str,
    row: &str,
) -> Result<Option<String>, Unread> {
    match read_shared(c, dir, || owners::active_items(dir)) {
        Ok(Ok(items)) => story::row_owner(&items, row, own_plan).map_err(Unread::Stop),
        Ok(Err(_)) => Err(Unread::Busy),
        Err(e) => Err(Unread::Stop(e)),
    }
}

/// File `f`'s story row (storyfile::file_story), its taken rows' owners read from the queue at `dir`. A row
/// this plan add put another phase on (`--rows-filed`) is owned too, though no item works it yet.
/// A taken row whose owner cannot be read is not free: nothing is filed, and a failure that is not
/// a busy lock stops the command (the Err), as live_owner's store_rc did.
pub(super) fn file_with(
    c: &Call,
    dir: &Path,
    reg: &Registry,
    n: &dyn Notes,
    f: &Filing,
) -> Result<Said, String> {
    let stop = RefCell::new(None);
    let owned = |row: &str| {
        let id = row.rsplit(':').next().unwrap_or(row);
        if hold::has_word(v(c, "--rows-filed"), id) {
            return Ok(true);
        }
        match row_owner(c, dir, f.plan, row) {
            Ok(o) => Ok(o.is_some()),
            Err(Unread::Busy) => Err(()),
            Err(Unread::Stop(e)) => {
                *stop.borrow_mut() = Some(e);
                Err(())
            }
        }
    };
    let said = storyfile::file_story(n, reg, &owned, f);
    match stop.into_inner() {
        Some(e) => Err(e),
        None => Ok(said),
    }
}

#[cfg(test)]
mod tests {
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_rows_owner_is_the_live_item_that_works_it() {
        let s = Scratch::new("storyops-owner");
        let d = &s.0;
        crate::queue::fixture::item_file(&d.join("running/1-a.md"), "a", "row: ar:ar-1\n", "x\n");
        let call = fleet_base::call::Call::parse(
            &[
                "row-owner".to_string(),
                "--dir".into(),
                d.display().to_string(),
                "--held".into(),
            ],
            &["--held"],
        )
        .unwrap();
        assert_eq!(
            super::row_owner(&call, d, "", "ar:ar-1"),
            Ok(Some("a".into()))
        );
        assert_eq!(super::row_owner(&call, d, "", "ar:ar-2"), Ok(None));
    }
}
