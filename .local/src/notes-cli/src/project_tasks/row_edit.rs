//! the one argument every verb that edits a picked row takes

use super::*;

/// The open row a verb edits and who it edits it for: project `name`'s first row `pick` names, on
/// `p`'s sheets, recorded in `log` and, as `lane`'s, in the ingest record. Copied from verb to
/// helper whole, so a verb adds only what is its own.
#[derive(Clone, Copy)]
pub(crate) struct RowEdit<'a> {
    pub(crate) p: &'a Profile,
    pub(crate) log: &'a Logger,
    pub(crate) name: &'a str,
    pub(crate) pick: &'a Pick,
    pub(crate) lane: Lane,
}

impl<'a> RowEdit<'a> {
    pub(crate) fn new(
        p: &'a Profile,
        log: &'a Logger,
        name: &'a str,
        pick: &'a Pick,
        lane: Lane,
    ) -> Self {
        RowEdit {
            p,
            log,
            name,
            pick,
            lane,
        }
    }
}
