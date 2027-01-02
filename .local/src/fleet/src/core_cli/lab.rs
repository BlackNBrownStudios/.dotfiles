//! `agent-core lab <verb>`: what the lab-status and project-index writers read and write of a lab
//! project's pages, over [`crate::lab_feed`] and [`crate::md_splice`].
//!
//! - `fields PAGE`: the project's release feed as 8 tab-separated fields (version, commits to ship,
//!   tickets, pull requests, next item, status, ship date, status date), PAGE its `summary.md` or
//!   `README.md`; nothing for a page that is not there
//! - `front-page DIR`: the page the project declares itself on, as `notes` says; exit 1 when it says none
//! - `head-tag PAGE WORD...`: the first hashtag of the vocabulary above PAGE's first `## `, or nothing
//! - `splice FILE START END`: stdin in place of FILE's block from the line holding START through the
//!   one holding END; prints `changed`, `same` or `no-marker`, and writes only on `changed`

use super::usage;
use crate::lab_feed::Feed;
use crate::md_splice;
use std::path::Path;

fn head_tag(page: &str, vocab: &[&str]) -> String {
    let text = std::fs::read(page).unwrap_or_default();
    let tag = crate::text::head_tag(&String::from_utf8_lossy(&text), vocab);
    tag.map(|t| format!("{t}\n")).unwrap_or_default()
}

/// An empty block is refused: it is an emitter that failed, and would erase the one that stands.
fn splice(file: &str, start: &str, end: &str) -> Result<String, String> {
    let block = std::io::read_to_string(std::io::stdin()).map_err(|e| format!("stdin: {e}"))?;
    splice_block(Path::new(file), start, end, &block).map(|s| format!("{s}\n"))
}

fn splice_block(file: &Path, start: &str, end: &str, block: &str) -> Result<&'static str, String> {
    let at = |why: String| format!("{}: {why}", file.display());
    if !block.contains(start) || !block.contains(end) {
        return Err(at(format!("the new block lacks {start} or {end}")));
    }
    let old = std::fs::read_to_string(file).map_err(|e| at(e.to_string()))?;
    let Some(new) = md_splice::splice(&old, start, end, block).map_err(at)? else {
        return Ok("no-marker");
    };
    if new == old {
        return Ok("same");
    }
    md_splice::save(file, &new)?;
    Ok("changed")
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let said = match a.as_slice() {
        ["fields", page] => {
            let feed = Feed::read(Path::new(page));
            Ok(feed.map(|f| f.row() + "\n").unwrap_or_default())
        }
        // front_page says its own why
        ["front-page", dir] => match crate::stage_check::front_page(dir) {
            Ok(page) => Ok(format!("{page}\n")),
            Err(_) => return 1,
        },
        ["head-tag", page, vocab @ ..] if !vocab.is_empty() => Ok(head_tag(page, vocab)),
        ["splice", file, start, end] if !start.is_empty() && !end.is_empty() => {
            splice(file, start, end)
        }
        [verb, ..] => return usage(&format!("lab: bad verb or arguments: {verb}")),
        [] => return usage("lab: no verb"),
    };
    match said {
        Ok(text) => {
            print!("{text}");
            0
        }
        Err(why) => {
            eprintln!("lab: {why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_splice_writes_only_a_whole_block_that_differs() {
        use std::os::unix::fs::MetadataExt;
        let dir = fleet_base::test_util::Scratch::new("lab-splice");
        let file = dir.join("s.md");
        std::fs::write(&file, "top\n<A>\nold\n</A>\nend\n").unwrap();
        let go = |block: &str| splice_block(&file, "<A>", "</A>", block);
        assert_eq!(go("<A>\nnew\n</A>\n"), Ok("changed"));
        // a write renames a new file into place, so an unwritten one keeps its inode
        let inode = || file.metadata().unwrap().ino();
        let before = inode();
        assert_eq!(go("<A>\nnew\n</A>"), Ok("same"));
        assert_eq!(inode(), before);
        for cut in ["", "<A>\nnew\n"] {
            assert!(go(cut).unwrap_err().contains("lacks"));
        }
        let now = std::fs::read_to_string(&file).unwrap();
        assert_eq!(now, "top\n<A>\nnew\n</A>\nend\n");
        assert_eq!(
            splice_block(&file, "<B>", "</B>", "<B></B>"),
            Ok("no-marker")
        );
    }

    /// ar-2940: the write is a sibling renamed over the file, whose mode and link must survive it.
    #[test]
    fn a_splice_keeps_the_mode_and_the_link_and_leaves_no_temp() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = fleet_base::test_util::Scratch::new("lab-splice-link");
        let (file, link) = (dir.join("s.md"), dir.join("link.md"));
        std::fs::write(&file, "<A>\nold\n</A>\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&file, &link).unwrap();
        let go = |f: &Path| splice_block(f, "<A>", "</A>", "<A>\nnew\n</A>\n");
        assert_eq!(go(&link), Ok("changed"));
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert!(go(&dir.join("gone.md")).is_err());
    }
}
