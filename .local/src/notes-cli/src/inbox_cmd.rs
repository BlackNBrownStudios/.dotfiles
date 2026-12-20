//! `notes inbox`'s subcommands, the verbs over the dated captures (`crate::inbox`).

use crate::outbox_cmd::{DropLine, EditLine, LineQuery};
use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum InboxCmd {
    /// List pending captures, oldest-first (the triage view); this is the default
    List,
    /// Quick-capture: append a timestamped line to today's `captures/<date>.md`
    Add {
        /// Capture text (free-form)
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Drain triaged captures into `captures/_archive/` (pick one selector)
    Archive {
        /// A specific capture filename (or path) to archive
        target: Option<String>,
        /// Archive everything stale (age >= 14d)
        #[arg(long)]
        stale: bool,
        /// Archive every dated capture before YYYY-MM-DD
        #[arg(long)]
        before: Option<String>,
    },
    /// The first matching capture line (above its file's first `## `), oldest file first, and
    /// its detail lines
    Show(LineQuery),
    /// Replace the first matching capture line's words; its bullet, marker and detail lines stay
    Edit(EditLine),
    /// Move the first matching capture line to its file's `## Dropped`, stamped with the why,
    /// the day and who
    Drop(DropLine),
    /// Put the first matching `## Dropped` entry back where it was in its capture file
    Restore(LineQuery),
    /// Every capture file's `## Dropped` (TSV `day<TAB>by<TAB>why<TAB>text`)
    Dropped {
        /// One JSON array of `{file, line, text, why, day, by, details}` instead
        #[arg(long)]
        json: bool,
    },
}
