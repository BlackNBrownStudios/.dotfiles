//! The store verbs past add and list (`~/.local/src/docs/stores.md`): show, edit, drop, restore
//! and dropped. A drop is the report's `dropped: <why> <day> by <who>` frontmatter line.

use super::*;
use chrono::NaiveDate;

#[derive(clap::Subcommand)]
pub enum StoreCmd {
    /// Print a report's file by its id (`<date>-<slug>`), dropped or not
    Show { id: String },
    /// Rewrite a report's summary, the lines the inbox page shows (`add --slug` revises the body)
    Edit {
        id: String,
        /// The new summary, 1-5 lines
        #[arg(long, value_name = "WORDS")]
        to: String,
    },
    /// Take a report off the inbox page and the Reports tab, stamped with why, the day and who
    Drop {
        id: String,
        /// Why it goes: `done`, `stale`, `dup <id>`, or any words
        #[arg(long, value_name = "REASON")]
        why: String,
    },
    /// Put a dropped report back
    Restore { id: String },
    /// The dropped reports, newest drop first: day, who, why, id, title
    Dropped {
        /// One JSON object per line
        #[arg(long)]
        json: bool,
    },
}

pub fn run(p: &Profile, log: &Logger, cmd: StoreCmd, now: DateTime<FixedOffset>) -> Result<i32> {
    match cmd {
        StoreCmd::Show { id } => {
            print!("{}", show(p, &id)?);
            Ok(0)
        }
        StoreCmd::Edit { id, to } => {
            let e = edit(p, log, &id, &to, now)?;
            println!("{}", e.path.display());
            refresh_inbox(p, log);
            Ok(0)
        }
        StoreCmd::Drop { id, why } => {
            let by = agent_core::caller::stamp();
            let e = drop(p, log, &id, &why, &by, now)?;
            println!("dropped {id}: {}", e.dropped);
            refresh_inbox(p, log);
            Ok(0)
        }
        StoreCmd::Restore { id } => {
            restore(p, log, &id)?;
            println!("restored {id}");
            refresh_inbox(p, log);
            Ok(0)
        }
        StoreCmd::Dropped { json } => {
            for e in dropped(p) {
                if json {
                    println!("{}", e.dropped_json());
                } else {
                    println!("{}", e.dropped_tsv());
                }
            }
            Ok(0)
        }
    }
}

impl Entry {
    /// The why, day and who of the drop's stamp.
    fn drop_parts(&self) -> (String, Option<NaiveDate>, String) {
        let words: Vec<String> = self
            .dropped
            .split_whitespace()
            .map(str::to_string)
            .collect();
        crate::line_store::stamp_parts(&words)
    }

    /// `dropped`'s row: `day TAB who TAB why TAB id TAB title`, the line stores' shape with the
    /// id before the title, `-` for an undated stamp.
    pub(super) fn dropped_tsv(&self) -> String {
        let (why, on, by) = self.drop_parts();
        let on = on.map_or_else(|| "-".into(), |d| d.format("%Y-%m-%d").to_string());
        format!("{on}\t{by}\t{why}\t{}\t{}", self.id(), self.title)
    }

    pub(super) fn dropped_json(&self) -> Value {
        let (why, on, by) = self.drop_parts();
        json!({
            "id": self.id(),
            "title": self.title,
            "why": why,
            "day": on.map(|d| d.format("%Y-%m-%d").to_string()),
            "by": by,
            "path": self.path.display().to_string(),
        })
    }
}

/// The report `id`'s file as written.
pub fn show(p: &Profile, id: &str) -> Result<String> {
    let e = find(p, id)?;
    fs::read_to_string(&e.path).with_context(|| format!("reading {}", e.path.display()))
}

/// Rewrite the report `id` under the lock with `change` applied to its fields, the body kept.
fn rewrite(p: &Profile, id: &str, change: impl FnOnce(&mut Entry) -> Result<()>) -> Result<Entry> {
    let _lock = p.lock(LOCK)?;
    let mut e = find(p, id)?;
    let content =
        fs::read_to_string(&e.path).with_context(|| format!("reading {}", e.path.display()))?;
    let body = clean_body(&content)?;
    change(&mut e)?;
    md::write_atomic(&e.path, &render(&e, &body))?;
    Ok(e)
}

/// Replace the report `id`'s summary with `to` (1 to [`MAX_SUMMARY_LINES`] ASCII lines).
pub fn edit(
    p: &Profile,
    log: &Logger,
    id: &str,
    to: &str,
    now: DateTime<FixedOffset>,
) -> Result<Entry> {
    ascii("--to", to)?;
    let summary = summary_lines(to)?.join("\n");
    let e = rewrite(p, id, |e| {
        e.summary = summary;
        e.updated = stamp(now);
        Ok(())
    })?;
    log.info("report", &format!("edited {id}"));
    Ok(e)
}

/// Drop the report `id`: stamp `dropped: <why> <day> by <by>`, so `list` and the inbox page
/// leave it out. A report already dropped is refused, its first stamp kept.
pub fn drop(
    p: &Profile,
    log: &Logger,
    id: &str,
    why: &str,
    by: &str,
    now: DateTime<FixedOffset>,
) -> Result<Entry> {
    let why = crate::line_store::reason(why)?;
    ascii("--why", &why)?;
    let words = crate::line_store::Stamp {
        why: &why,
        on: now.date_naive(),
        by,
    }
    .words();
    let e = rewrite(p, id, |e| {
        if !e.dropped.is_empty() {
            bail!("{id} is already dropped: {}", e.dropped);
        }
        e.dropped = words;
        Ok(())
    })?;
    log.info("report", &format!("dropped {id}: {}", e.dropped));
    Ok(e)
}

/// Clear the report `id`'s drop, putting it back in `list` and on the inbox page.
pub fn restore(p: &Profile, log: &Logger, id: &str) -> Result<Entry> {
    let e = rewrite(p, id, |e| {
        if e.dropped.is_empty() {
            bail!("{id} is not dropped; only a dropped report is restored");
        }
        e.dropped.clear();
        Ok(())
    })?;
    log.info("report", &format!("restored {id}"));
    Ok(e)
}

/// Every dropped report across the inbox days, newest drop first, then newest day first.
pub fn dropped(p: &Profile) -> Vec<Entry> {
    let mut out: Vec<Entry> = days_in(&p.inbox(), 1)
        .into_iter()
        .flat_map(|(d, dir)| dir_entries(d, &dir))
        .filter(|e| e.kind == Kind::Report && !e.dropped.is_empty())
        .collect();
    out.sort_by_cached_key(|e| {
        (
            std::cmp::Reverse(e.drop_parts().1),
            std::cmp::Reverse(e.day),
        )
    });
    out
}
