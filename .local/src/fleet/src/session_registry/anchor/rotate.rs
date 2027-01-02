//! `--rotate`: age the decisions log's tail into `<project>.decisions.md` beside the anchor and leave
//! a link. The preflight caps what it injects, which protects the reader but not the file: the log is
//! append-only and newest first, so it grows without bound. Opt-in, never automatic: this rewrites a
//! hand-kept section, so the Stop hook and `--all` never pass it.

use std::path::Path;

/// Entries kept in the anchor; `ANCHOR_ROTATE_KEEP` sets another.
const KEEP: i64 = 8; // mechanism: about a screen of decisions in the anchor

const LINK: &str = "_(older entries rotated to";

/// Rotate `anchor`'s log when it holds more than the kept entries; the line to print.
pub(super) fn run(anchor: &Path, project: &str) -> Result<String, String> {
    let keep = usize::try_from(crate::env_i64("ANCHOR_ROTATE_KEEP", KEEP)).unwrap_or(0);
    let sidecar = anchor.with_file_name(format!("{project}.decisions.md"));
    let text = std::fs::read_to_string(anchor).map_err(|e| format!("{}: {e}", anchor.display()))?;
    // Shown ~-relative: the anchor is read on more than one machine.
    let link = agent_core::paths::tilde(&sidecar);
    let Some((kept, aged)) = split(&text, keep, &link) else {
        return Ok(String::new());
    };
    let old = agent_core::files::read_or_empty(&sidecar)
        .map_err(|e| format!("{}: {e}", sidecar.display()))?;
    // Newest first, as the log is: the entries aged now are newer than everything already there.
    let rest = match old.split_once('\n') {
        Some((first, rest)) if first.starts_with("# ") => rest,
        _ if old.starts_with("# ") => "",
        _ => old.as_str(),
    };
    let side = format!("# {project} - decisions log (rotated out of the anchor)\n\n{aged}{rest}");
    // Sidecar first: a crash between the two leaves entries in both files, never in neither.
    crate::md_splice::save(&sidecar, &side)?;
    crate::md_splice::save(anchor, &kept)?;
    let n = aged.lines().filter(|l| l.starts_with("- **")).count();
    Ok(format!("rotated {n} decisions to: {}\n", sidecar.display()))
}

/// The anchor with its log cut to `keep` entries plus one link line, and the aged lines; None when
/// the log holds no more than `keep`. Entries are the top-level dated bullets (`- **`) inside the
/// `## Decisions log` section only: an anchor can carry dated bullets elsewhere, and counting those
/// would rotate a log that has not grown. A link an earlier rotation left is dropped, so links do
/// not stack.
pub(super) fn split(text: &str, keep: usize, link: &str) -> Option<(String, String)> {
    let (mut kept, mut aged) = (String::new(), String::new());
    let (mut inlog, mut n) = (false, 0usize);
    let emit = |out: &mut String| out.push_str(&format!("\n{LINK} `{link}`)_\n\n"));
    for line in text.lines() {
        if line.starts_with("## Decisions log") {
            inlog = true;
            n = 0;
        } else if inlog && line.starts_with("## ") {
            if n > keep {
                emit(&mut kept);
            }
            inlog = false;
        } else if inlog && line.starts_with(LINK) {
            continue;
        } else if inlog {
            if line.starts_with("- **") {
                n += 1;
            }
            if n > keep {
                aged.push_str(line);
                aged.push('\n');
                continue;
            }
        }
        kept.push_str(line);
        kept.push('\n');
    }
    if inlog && n > keep {
        emit(&mut kept);
    }
    (!aged.is_empty()).then_some((kept, aged))
}
