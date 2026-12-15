//! `notes outbox`'s subcommands, the verbs over `<vault>/outbox.md` (`crate::outbox`).

use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum OutboxCmd {
    /// Turn each list waiting in the outbox into one line per ask. A triage sweep's first step
    Split,
    /// The lines waiting, oldest first (TSV `line<TAB>text`)
    List {
        /// One JSON array of `{line, raw, text, details, project, look, question}` instead
        #[arg(long)]
        json: bool,
    },
    /// The items as agent-web's Daily outbox edits them (`--json`: `{path, hash, text, waiting, tags}`)
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Replace the items with stdin when the file's hash is still BASE; exit 3 and write
    /// nothing when it changed since
    Put {
        #[arg(long, value_name = "BASE")]
        base: String,
    },
    /// Append a line and wake the inbox sweep
    Add {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Move the line that is RAW byte for byte into PROJECT's `## Inbox` (the sweep's write path)
    Move {
        #[arg(long, value_name = "PROJECT")]
        project: String,
        /// How the project was picked, kept on the `moved` event (`notes log` shows it)
        #[arg(long, value_name = "WHY")]
        why: Option<String>,
        #[arg(required = true, num_args = 1..)]
        raw: Vec<String>,
    },
    /// Take the `#ask` or `#investigate` line that is RAW byte for byte out of the outbox and write
    /// it, with the answer on stdin, to today's `captures/<date>.md` (the sweep's write path for a look)
    Answer {
        #[arg(required = true, num_args = 1..)]
        raw: Vec<String>,
    },
    /// Take the line that is RAW byte for byte out of the outbox, filing nothing, because the
    /// person said it needs no row (the sweep's write path for a "drop" answer), or the triager
    /// skipped a session's follow-up
    Drop {
        /// Why it was dropped, kept on its `dropped` event
        #[arg(long, value_name = "WHY")]
        why: Option<String>,
        #[arg(required = true, num_args = 1..)]
        raw: Vec<String>,
    },
    /// Move the person's own line that is RAW byte for byte into PROJECT's `ideas.md` (triage's
    /// write path for an `idea`: a note to self that names no task); an agent's line exits 2
    Idea {
        #[arg(long, value_name = "PROJECT")]
        project: String,
        #[arg(required = true, num_args = 1..)]
        raw: Vec<String>,
    },
    /// While inbox-triage is off, file each automated line waiting (`#p:` plus `#from/` or
    /// `#agent`, a typed row) on its board through `ptask add`'s path, dropping each line once its
    /// row is on the board or joined a twin; a line the gate, the pause or the add refuses stays,
    /// and so do the human's own words
    File {
        /// Print each line it would file, writing nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// The intake tags a line may carry and what each does (TSV `tag<TAB>does`, `--json`:
    /// `[{tag, does}]`), the table the outbox header and agent-web's legend print
    Tags {
        #[arg(long)]
        json: bool,
    },
}
