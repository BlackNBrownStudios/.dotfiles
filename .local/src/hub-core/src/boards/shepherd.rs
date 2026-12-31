//! What `fleet-shepherd` keeps: its rundowns and its ledger of due lines.

use std::path::Path;

use serde::Serialize;

use crate::display::Shown;

/// One rundown or chat answer the shepherd kept (`fleet-shepherd log --rundown`).
#[derive(Serialize, Debug, PartialEq)]
pub struct Rundown {
    /// The file name, `<YYYY-MM-DD>T<HHMM>Z[-N].md`.
    pub file: String,
    pub title: Shown,
    /// `YYYY-MM-DD HH:MM UTC`, as written.
    pub stamp: String,
    /// Markdown the card renders whole, so not one role's line.
    #[serde(rename = "body")]
    pub body_md: String,
}

/// Newest-first sort key for a rundown file: its minute, then the `-N` a second record in the
/// same minute gets (the first has none, so it counts as 1).
fn rundown_key(file: &str) -> (String, u32) {
    let stem = agent_core::paths::stem(file, agent_core::paths::MD);
    match stem.rsplit_once('-') {
        Some((base, n)) if base.ends_with('Z') => (base.to_string(), n.parse().unwrap_or(1)),
        _ => (stem.to_string(), 1),
    }
}

/// The file as `log_rundown` writes it: `# <title>`, a blank line, the stamp, a blank line, the
/// body. A file in any other shape keeps its whole text as the body.
pub fn parse_rundown(file: &str, text: &str) -> Rundown {
    let mut parts = text.splitn(3, "\n\n");
    let (head, stamp, body) = (parts.next(), parts.next(), parts.next());
    match (head.and_then(|h| h.strip_prefix("# ")), stamp, body) {
        (Some(title), Some(stamp), Some(body))
            if !title.contains('\n') && stamp.ends_with("UTC") =>
        {
            Rundown {
                file: file.into(),
                title: Shown::name(title),
                stamp: stamp.into(),
                body_md: body.trim_end().into(),
            }
        }
        _ => Rundown {
            file: file.into(),
            title: Shown::name(file),
            stamp: String::new(),
            body_md: text.trim_end().into(),
        },
    }
}

/// Every rundown file name in `dir`, newest first.
pub fn rundown_files(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".md") && !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|f| std::cmp::Reverse(rundown_key(f)));
    files
}

/// The newest `limit` rundowns in `dir`, newest first.
pub fn rundowns(dir: &Path, limit: usize) -> Vec<Rundown> {
    rundown_files(dir)
        .into_iter()
        .take(limit)
        .filter_map(|f| {
            let text = std::fs::read_to_string(dir.join(&f)).ok()?;
            Some(parse_rundown(&f, &text))
        })
        .collect()
}

/// One due line the last `fleet-shepherd check` handed to a pass (its `.due`, one TSV row each:
/// key, role, first-seen epoch, line).
#[derive(Serialize, Debug, PartialEq)]
pub struct DueLine {
    pub key: String,
    /// The role skill the line routes to (the fleet crate's `shepherd::routes::Table::role`); empty on a row an older
    /// check wrote, until the next check rewrites it.
    pub role: String,
    /// When a check first printed this line; 0 when the row does not say.
    pub first_seen: u64,
    /// The line, without its `unhandled: ` prefix, as the ledger holds it: `shepherd-skip` names
    /// the line it skips by these words.
    #[serde(rename = "line")]
    pub ledger_line: String,
    /// The previous pass was given this line and neither moved nor skipped it.
    pub unhandled: bool,
}

/// What Binks owes, from `fleet-shepherd`'s ledger. What a pass chose to skip is in its
/// `log.md`, read by `crate::actions`.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Due {
    pub due: Vec<DueLine>,
    /// Who holds the pass lease (`.lease`: holder, epoch): `runner`, or `interactive` for a
    /// loop the human drives.
    pub lease_holder: Option<String>,
    /// When the last pass took the lease.
    pub lease_at: Option<u64>,
}

fn tsv_rows(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('\t').map(String::from).collect())
        .collect()
}

/// The ledger in `dir`. A missing file reads as empty.
pub fn due(dir: &Path) -> Due {
    let due = tsv_rows(&dir.join(".due"))
        .into_iter()
        .map(|f| {
            let key = f[0].clone();
            let line = f.get(3).cloned().unwrap_or_else(|| key.clone());
            let (unhandled, line) = match line.strip_prefix("unhandled: ") {
                Some(l) => (true, l.to_string()),
                None => (false, line),
            };
            DueLine {
                key,
                role: f.get(1).cloned().unwrap_or_default(),
                first_seen: f.get(2).and_then(|s| s.parse().ok()).unwrap_or(0),
                ledger_line: line,
                unhandled,
            }
        })
        .collect();
    let lease = std::fs::read_to_string(dir.join(".lease")).unwrap_or_default();
    let mut lease = lease.split_whitespace();
    Due {
        due,
        lease_holder: lease.next().map(String::from),
        lease_at: lease.next().and_then(|s| s.parse().ok()),
    }
}
