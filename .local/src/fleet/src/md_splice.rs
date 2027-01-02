//! Regenerate the marked block of a markdown file and keep every hand-written line around it: the one
//! splicer, which the anchor writer and `agent-core lab splice` (the lab feed, the project index and
//! the status note) share.
//!
//! An unchanged result is never written. Two of the files are watched by the unit that regenerates
//! them, and all are in git, so a write that changes nothing is a loop or a commit.

use std::path::Path;

/// `text` with its one line holding `start` through the next line holding `end` (or the end of the
/// file) replaced by `block`; every other line kept byte for byte. None when no line holds `start`:
/// the caller says what that means. A second block is an error: the file being overwritten is the
/// only copy, so a guess is never made.
pub(crate) fn splice(
    text: &str,
    start: &str,
    end: &str,
    block: &str,
) -> Result<Option<String>, String> {
    let (mut out, mut skip, mut blocks) = (String::new(), false, 0);
    let mut push = |s: &str| {
        out.push_str(s);
        if !s.ends_with('\n') {
            out.push('\n');
        }
    };
    for line in text.split_inclusive('\n') {
        if line.contains(start) {
            blocks += 1;
            push(block);
            skip = true;
        } else if skip && line.contains(end) {
            skip = false;
        } else if !skip {
            push(line);
        }
    }
    match blocks {
        0 => Ok(None),
        1 => Ok(Some(out)),
        _ => Err(format!("a second {start} marker; refusing to splice")),
    }
}

/// Put `text` at `file` durably, keeping the file's mode; a link is followed, so it stays a link.
pub(crate) fn save(file: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let target = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let mode = std::fs::metadata(&target).map_or(0o644, |m| m.permissions().mode() & 0o7777);
    agent_core::files::replace_durable(&target, text.as_bytes(), mode)
        .map_err(|e| format!("could not write {}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(text: &str) -> Result<Option<String>, String> {
        splice(text, "S:START", "S:END", "NEW\n")
    }

    #[test]
    fn only_the_block_changes() {
        let text = "a\r\n\n<!-- S:START x -->\nold\n<!-- S:END -->\n  b \n";
        assert_eq!(new(text).unwrap().unwrap(), "a\r\n\nNEW\n  b \n");
        assert_eq!(
            new("a\nS:END\nS:START\nS:END").unwrap().unwrap(),
            "a\nS:END\nNEW\n"
        );
        assert_eq!(new("S:START\nS:END\nb").unwrap().unwrap(), "NEW\nb\n");
    }

    #[test]
    fn no_marker_is_none_and_a_second_block_is_refused() {
        assert_eq!(new("a\nb\n"), Ok(None));
        let two = "S:START\nS:END\nS:START\nS:END\n";
        assert!(new(two).unwrap_err().contains("second S:START"));
    }
}
