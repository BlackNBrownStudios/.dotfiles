//! numbering a release: the open version cut under the number its own epics derive

use super::*;

/// What a release cuts and opens, worked out before its gate: the sheet and epic index under
/// the number the version is cut as, the version it opens, and the renumber to write once the
/// gate passes (none when the sheet already names the cut).
pub(super) struct Numbered {
    pub(super) content: String,
    pub(super) cur: V,
    pub(super) next: V,
    pub(super) ix: crate::epics::Index,
    pub(super) renumbered: Option<Renumber>,
}

/// Number a release of the open version `cur`. A level, `--next`, `--renumber` or a tag (`how`)
/// names the numbers; with none, the version's own epics number it ([`cut_version`]) and the
/// next opens as its patch. A renumber is checked and built in memory here, written by the
/// caller only once its gate passes.
pub(super) fn numbered(
    dir: &Path,
    name: &str,
    content: String,
    cur: V,
    how: (Option<Bump>, Option<&str>, bool, Option<V>),
) -> Result<Numbered> {
    let (level, next_at, renumber, tag) = how;
    let ix = crate::epics::Index::of(dir, Some(cur));
    let named = level.is_some() || next_at.is_some() || renumber || tag.is_some();
    let (cut, feature) = if named {
        (cur, None)
    } else {
        cut_version(dir, &ix, cur)
    };
    let next = next_version_of(cut, level, next_at, renumber)?;
    check_next_above_tag(tag, next, cut)?;
    if let Some(f) = feature {
        println!("bump: minor, a feature closed in {}: {f}", fmt_version(cut));
    }
    if cut == cur {
        return Ok(Numbered {
            content,
            cur,
            next,
            ix,
            renumbered: None,
        });
    }
    let r = plan_renumber(dir, name, &content, cur, cut)?;
    let ix = crate::epics::Index::of(dir, Some(cut));
    Ok(Numbered {
        content: r.content.clone(),
        cur: cut,
        next,
        ix,
        renumbered: Some(r),
    })
}

/// The open version `from` renumbered as `to` before its cut ([`plan_renumber`]): the sheet
/// with its `Version:` line and a `Target:` promised for `from` moved, and the files keyed by
/// the number (its window in `sprints/`, its agent note) to move.
pub(super) struct Renumber {
    pub(super) content: String,
    moves: Vec<(PathBuf, PathBuf)>,
    from: V,
    to: V,
    name: String,
}

/// Check and build a [`Renumber`] of `from` as `to`, writing nothing. It refuses when a file is
/// already at `to` (a frozen note, a window, an agent note), and when the renumber would fold
/// work aimed past `from` into this version ([`folded`]).
pub(super) fn plan_renumber(
    dir: &Path,
    name: &str,
    content: &str,
    from: V,
    to: V,
) -> Result<Renumber> {
    let (from_s, to_s) = (fmt_version(from), fmt_version(to));
    let frozen = dir.join("versions").join(format!("{to_s}.md"));
    let moves: Vec<(PathBuf, PathBuf)> = [
        (
            crate::window::sprint_path(dir, from),
            crate::window::sprint_path(dir, to),
        ),
        (agent_note_path(dir, &from_s), agent_note_path(dir, &to_s)),
    ]
    .into_iter()
    .filter(|(src, _)| src.exists())
    .collect();
    let taken = std::iter::once(&frozen).chain(moves.iter().map(|(_, dest)| dest));
    let why = match taken.into_iter().find(|p| p.exists()) {
        Some(dest) => Some(format!("{} already exists", dest.display())),
        None => folded(dir, content, from, to),
    };
    if let Some(why) = why {
        bail!(
            "cannot renumber {name} {from_s} as {to_s}, the minor a feature closed in it makes \
             it: {why}; aim it elsewhere, or name the level (--patch, --minor, --next)"
        );
    }
    let mut renumbered = set_version(content, to);
    if let Some((_, on)) = target_of(content).filter(|t| t.0 == from) {
        renumbered = set_target_line(&renumbered, Some((to, on)))?;
    }
    let name = name.to_string();
    Ok(Renumber {
        content: renumbered,
        moves,
        from,
        to,
        name,
    })
}

/// Why renumbering `from` as `to` would fold other work into it: a row on the sheet
/// (`content`) or the agent board, or a window in `sprints/`, aimed at a version above `from`
/// and at or below `to`. None when nothing is.
fn folded(dir: &Path, content: &str, from: V, to: V) -> Option<String> {
    let between = |v: V| from < v && v <= to;
    let board = fs::read_to_string(crate::agent_sheet::sheet_path(dir)).unwrap_or_default();
    let aimed = content
        .lines()
        .chain(board.lines())
        .find(|l| l.trim_start().starts_with("- [") && sheet::target(l).is_some_and(between));
    if let Some(row) = aimed {
        return Some(format!("a row is aimed between them: {}", row.trim()));
    }
    let window = crate::window::sprint_path(dir, from);
    let windows = window.parent().map(version_notes).unwrap_or_default();
    let (v, _) = windows.iter().find(|(v, _)| between(*v))?;
    Some(format!("a window is queued for {}", fmt_version(*v)))
}

impl Renumber {
    /// Write it: each file copied to its new number with the number in its title changed,
    /// then the sheet, then the old files removed, so a failure part way loses nothing. A
    /// failure before the sheet is written removes the copies made, so a re-run is not refused
    /// for a number its own failed run took.
    pub(super) fn apply(&self, sheet: &Path) -> Result<()> {
        let mut copied = Vec::new();
        if let Err(e) = self.copy_then_sheet(sheet, &mut copied) {
            copied.iter().for_each(|d| _ = fs::remove_file(d));
            return Err(e);
        }
        for (src, _) in &self.moves {
            fs::remove_file(src)?;
        }
        let (from_s, to_s) = (fmt_version(self.from), fmt_version(self.to));
        println!("renumbered {}: {from_s} -> {to_s}", self.name);
        Ok(())
    }

    /// The copies and the sheet of [`Renumber::apply`], each copy pushed on `copied` once written.
    fn copy_then_sheet<'a>(&'a self, sheet: &Path, copied: &mut Vec<&'a Path>) -> Result<()> {
        let (from_s, to_s) = (fmt_version(self.from), fmt_version(self.to));
        for (src, dest) in &self.moves {
            let body = fs::read_to_string(src)?;
            let (title, rest) = body.split_once('\n').unwrap_or((&body, ""));
            let title: Vec<&str> = title
                .split(' ')
                .map(|w| if w == from_s { to_s.as_str() } else { w })
                .collect();
            md::write_atomic(dest, &format!("{}\n{rest}", title.join(" ")))?;
            copied.push(dest);
        }
        md::write_atomic(sheet, &self.content)
    }
}
