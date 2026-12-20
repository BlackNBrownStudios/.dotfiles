//! `notes outbox`'s subcommands, the verbs over `<vault>/outbox.md` (`crate::outbox`).

use clap::{Args, Subcommand};

/// The line a line verb (`show`, `edit`, `drop`, `restore`) names: the first whose words hold
/// QUERY, or with `--exact` the line that is QUERY byte for byte or word for word.
#[derive(Args)]
pub(crate) struct LineQuery {
    /// QUERY is the whole line (a raw line, `- [ ] ...`, after `--`) or its whole words
    #[arg(long)]
    pub exact: bool,
    #[arg(required = true, num_args = 1..)]
    pub query: Vec<String>,
}

/// `edit`'s arguments in every line store: the line and its new words.
#[derive(Args)]
pub(crate) struct EditLine {
    /// The line's new words
    #[arg(long, value_name = "WORDS")]
    pub to: String,
    #[command(flatten)]
    pub line: LineQuery,
}

/// `drop`'s arguments in every line store: the line and why it goes.
#[derive(Args)]
pub(crate) struct DropLine {
    /// Why it goes: `vague`, `dup <id>`, `done`, `stale`, `not-work`, `split`, or any words;
    /// kept on the stamp and its `dropped` event
    #[arg(long, value_name = "REASON")]
    pub why: String,
    #[command(flatten)]
    pub line: LineQuery,
}

impl LineQuery {
    pub(crate) fn pick(&self) -> anyhow::Result<crate::project_tasks::Pick> {
        crate::project_tasks::Pick::line(&self.query.join(" "), self.exact)
    }
}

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
    /// The items as agent-web's Daily outbox edits them (`--json`: `{path, hash, text, waiting, tags}`);
    /// with a QUERY, the first matching line and its detail lines
    Show {
        #[arg(long, conflicts_with = "query")]
        json: bool,
        /// QUERY is the whole line or its whole words
        #[arg(long, requires = "query")]
        exact: bool,
        query: Vec<String>,
    },
    /// Replace the first matching line's words; its bullet, checkbox, marker and detail lines stay
    Edit(EditLine),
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
    /// Move the first matching line to the outbox's `## Dropped`, stamped with the why, the day
    /// and who, filing nothing: the person said it needs no row (the sweep's write path for a
    /// "drop" answer), or the triager skipped a session's follow-up
    Drop(DropLine),
    /// Put the first matching `## Dropped` line back in `## Outbox` where it was
    Restore(LineQuery),
    /// List `## Dropped`, oldest first (TSV `day<TAB>by<TAB>why<TAB>text`)
    Dropped {
        /// One JSON array of `{line, text, why, day, by, details}` instead
        #[arg(long)]
        json: bool,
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
