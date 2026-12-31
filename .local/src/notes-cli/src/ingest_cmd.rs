//! `notes ingest`'s subcommands: record one chain event a shell writer made, import a worker's
//! record, publish the inbox page (`crate::ingest` owns the record itself).

use crate::{config, daily, ingest, stages};
use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum IngestCmd {
    /// Record one step the CLI did not make itself: a line the sweep `left` for the human, one
    /// it `asked` the human about (`--why` is the ask's id), one whose write was `refused`, a row the planner `planned`, or a chain step a shell writer
    /// made (agent-queue's `item-*`, fleet-dispatch's promote, dispatch and settle steps, agent-land's `merged` and `land-failed`,
    /// claude-acct's `parked` and `unparked`). A pair the stage registry does not name is refused (stages::check_write). An empty flag value is no value.
    Record(Box<RecordArgs>),
    /// Append the events of a fleet worker's record (JSONL on stdin) this record lacks,
    /// word for word once, then print the newest instant the input carried (fleet-dispatch's
    /// next read of that worker starts there)
    Import,
    /// Publish the inbox status page from the record and the outbox (the sweep runs it)
    Page,
}

/// `notes ingest record`: one chain event a shell writer made, appended to the record.
fn ingest_record(prof: &config::Profile, r: RecordArgs) -> i32 {
    let RecordArgs {
        action,
        from,
        to,
        stage,
        why,
        id,
        item,
        by,
        pr,
        sha,
        near,
        text,
    } = r;
    if let Err(why) = stages::check_write(&stage, &action) {
        eprintln!("notes ingest record: refused {stage} {action}: {why}");
        return 2;
    }
    let set = |v: Option<String>| ingest::set(v.as_deref());
    let mut ev = ingest::Event::new(&action, &from, to.as_deref().unwrap_or(""), &text.join(" "));
    ev.stage = Some(stage);
    ev.why = set(why);
    ev.id = set(id);
    ev.item = set(item).or(ev.item);
    if let Some(b) = set(by) {
        ev.by = b;
    }
    ev.pr = set(pr);
    ev.sha = set(sha);
    ev.near = set(near);
    ingest::record(prof, &ev);
    0
}

/// `notes ingest <sub>`: the record, import and page commands.
pub(crate) fn run(
    prof: &config::Profile,
    log: &agent_core::cli::Logger,
    sub: IngestCmd,
) -> anyhow::Result<i32> {
    Ok(match sub {
        IngestCmd::Record(r) => ingest_record(prof, *r),
        IngestCmd::Import => ingest_import(prof)?,
        IngestCmd::Page => daily::inbox_page::publish_inbox_page(prof, log)?,
    })
}

/// `notes ingest import`: a worker's record on stdin; prints where its next read starts.
fn ingest_import(prof: &config::Profile) -> anyhow::Result<i32> {
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let (n, next) = ingest::import(prof, &input)?;
    eprintln!("ingest import: {n} line(s) taken");
    println!("{}", next.unwrap_or_default());
    Ok(0)
}

/// `notes ingest record`: boxed, so the enum stays small.
#[derive(clap::Args)]
pub(crate) struct RecordArgs {
    #[arg(long)]
    pub(crate) action: String,
    /// `outbox`, or the project whose inbox holds the line (whose board holds the row)
    #[arg(long)]
    pub(crate) from: String,
    /// Where it went: the item's new state, the project a row moved to
    #[arg(long)]
    pub(crate) to: Option<String>,
    #[arg(long, default_value = "intake")]
    pub(crate) stage: String,
    #[arg(long)]
    pub(crate) why: Option<String>,
    /// The row's id, for `planned` or the item's row
    #[arg(long)]
    pub(crate) id: Option<String>,
    /// The queue item it is about, when not this session's own (`AGENT_QUEUE_ITEM`)
    #[arg(long)]
    pub(crate) item: Option<String>,
    /// The writer, when it is a runner with no queue item or session of its own (fleet-dispatch)
    #[arg(long)]
    pub(crate) by: Option<String>,
    #[arg(long)]
    pub(crate) pr: Option<String>,
    #[arg(long)]
    pub(crate) sha: Option<String>,
    /// For `left`: the projects the lines written beside it were filed to, comma-separated
    #[arg(long)]
    pub(crate) near: Option<String>,
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
}
