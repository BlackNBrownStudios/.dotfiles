//! A lab project's release feed as one row: the one reader of the `AUTO:START` to `AUTO:END` block
//! lab-sync writes into a project's `summary.md` from git, the forge and the tracker. It is the one
//! per-project surface that is regenerated and not typed, so a "how is this project doing" row comes
//! from it and never from prose.
//!
//! The version a project is working on is no field here: `notes projects` derives it, and a second
//! reading of the sheet's `Version:` line would disagree on every sheet with none.

use std::path::Path;

/// What opens and closes the feed's block.
const START: &str = "AUTO:START";
const END: &str = "AUTO:END";

/// The longest next item and status an overview row has room for, in characters.
const NEXT_MAX: usize = 48; // limit(size): the overview table row
const STATUS_MAX: usize = 64; // limit(size): the overview table row

/// One project's row. The two dates stay apart: the narrative is prose nothing refreshes, and one date
/// for both let a stale sentence sit beside a fresh version with nothing to show it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Feed {
    /// The shipped or frozen version, without a monorepo tag's product prefix.
    pub version: String,
    /// Commits merged and waiting to ship.
    pub ship: u64,
    /// Tracker items in development.
    pub tickets: u64,
    /// Open pull requests.
    pub prs: u64,
    /// The sheet's first open row.
    pub next: String,
    /// The first sentence of the STATUS narrative.
    pub status: String,
    /// When it last shipped.
    pub date: String,
    /// When the narrative was written.
    pub status_date: String,
}

impl Feed {
    /// The row of the project whose `summary.md` or `README.md` is `page`; None when that is no file.
    /// A project with no feed is a normal state: its row has empty fields and zero counts.
    pub fn read(page: &Path) -> Option<Feed> {
        let text = |p: &Path| {
            let bytes = std::fs::read(p).ok()?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        };
        let own = text(page)?;
        // The sheet model keeps the tasks in README.md and the feed in summary.md beside it.
        let summary = text(&page.with_file_name("summary.md"));
        let sheet = text(&page.with_file_name("README.md")).unwrap_or_default();
        let meta = summary.as_deref().unwrap_or(&own);
        let feed = [&own[..], meta].into_iter().find(|t| t.contains(START));
        Some(Feed::parse(feed.unwrap_or_default(), &sheet, meta))
    }

    fn parse(feed: &str, sheet: &str, meta: &str) -> Feed {
        let auto = between(feed, START, END);
        let shipped = auto.iter().find_map(|l| shipped(l));
        let tag = shipped.or_else(|| auto.iter().find_map(|l| frozen(l)));
        let (status_date, status) = narrative(meta);
        Feed {
            version: tag
                .map_or("", |t| t.rsplit('-').next().unwrap_or(t))
                .to_string(),
            ship: count(&auto, "**Shipping next**"),
            tickets: count(&auto, "**In progress**"),
            prs: count(&auto, "**In flight**"),
            next: cut(&one_line(next(sheet)), NEXT_MAX),
            status: cut(&one_line(status), STATUS_MAX),
            date: auto
                .iter()
                .find_map(|l| ship_date(l))
                .unwrap_or("")
                .to_string(),
            status_date: status_date.to_string(),
        }
    }

    /// The row as tab-separated fields, in the order of the struct. No field holds a tab. A bash reader
    /// takes them with `cut -f` or after `tr '\t' '\037'`: `IFS=$'\t' read` drops an empty field.
    pub fn row(&self) -> String {
        let counts = [self.ship, self.tickets, self.prs].map(|n| n.to_string());
        [
            &self.version,
            &counts[0],
            &counts[1],
            &counts[2],
            &self.next,
            &self.status,
            &self.date,
            &self.status_date,
        ]
        .map(String::as_str)
        .join("\t")
    }
}

/// The lines after the one holding `start`, up to the next one holding `end`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> Vec<&'a str> {
    text.lines()
        .skip_while(|l| !l.contains(start))
        .skip(1)
        .take_while(|l| !l.contains(end))
        .collect()
}

/// ``**shipped `<tag>`**`` in a line: the tag and what follows it.
fn shipped_at(line: &str) -> Option<(&str, &str)> {
    let (_, rest) = line.rsplit_once("**shipped `")?;
    let (tag, rest) = rest.split_once('`')?;
    Some((tag, rest.strip_prefix("**")?))
}

fn shipped(line: &str) -> Option<&str> {
    shipped_at(line).map(|(tag, _)| tag)
}

/// The `(2026-07-18)` after a shipped tag.
fn ship_date(line: &str) -> Option<&str> {
    let (_, rest) = shipped_at(line)?;
    let (date, _) = rest.trim_start().strip_prefix('(')?.split_once(')')?;
    (!date.is_empty() && date.bytes().all(date_byte)).then_some(date)
}

fn date_byte(b: u8) -> bool {
    b.is_ascii_digit() || b == b'-'
}

/// The version of a project with frozen versions and no git tag: ``**`name` <mark> v0.0.1**``, the
/// mark one character. Read only the tagged shape and every such project shows a blank version.
fn frozen(line: &str) -> Option<&str> {
    let (_, rest) = line.rsplit_once("**`")?;
    let (_, rest) = rest.split_once('`')?;
    let mut mark = rest.strip_prefix(' ')?.chars();
    mark.next()?;
    let (version, _) = mark.as_str().strip_prefix(' ')?.split_once("**")?;
    let digit = version
        .strip_prefix('v')?
        .starts_with(|c: char| c.is_ascii_digit());
    (digit && !version.contains('*')).then(|| version.trim_end())
}

/// The bullets under `heading`, up to the first empty line. A capped list ends in `- ...(+N more)`,
/// a bullet itself: it adds N and never one, and only to its own section.
fn count(auto: &[&str], heading: &str) -> u64 {
    auto.iter()
        .skip_while(|l| !l.contains(heading))
        .skip(1)
        .take_while(|l| !l.is_empty())
        .filter(|l| l.starts_with("- "))
        .map(|l| more(l).unwrap_or(1))
        .sum()
}

fn more(line: &str) -> Option<u64> {
    let mut ends = line.match_indices(" more)").map(|(i, _)| &line[..i]);
    ends.find_map(|l| l.rsplit_once("(+")?.1.parse().ok())
}

/// The sheet's first open row without its trailing tags, which route it in the sheet and are noise
/// on an overview row. An empty checkbox is a placeholder somebody left, not a task.
fn next(sheet: &str) -> &str {
    let mut row = sheet
        .lines()
        .filter_map(|l| l.strip_prefix("- [ ]"))
        .find(|l| l.starts_with([' ', '\t']) && !l.trim().is_empty())
        .map_or("", str::trim);
    while let Some((head, last)) = row.rsplit_once([' ', '\t']) {
        let tag = last.strip_prefix('#').unwrap_or_default();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if tag.is_empty() || !tag.chars().all(word) {
            break;
        }
        row = head.trim_end();
    }
    row
}

/// The STATUS narrative's date and first sentence, its full stop dropped: `_2026-07-28_ - the text.`
fn narrative(meta: &str) -> (&str, &str) {
    let note = between(meta, "STATUS:START", "STATUS:END");
    let line = note.into_iter().find(|l| !l.trim().is_empty());
    let line = line.filter(|l| !l.contains("no status yet")).unwrap_or("");
    let dated = line.strip_prefix('_').and_then(|l| l.split_once('_'));
    let dated = dated
        .filter(|(d, _)| d.starts_with(|c: char| c.is_ascii_digit()) && d.bytes().all(date_byte));
    let (date, text) = match dated {
        // the mark between the two is dropped by class: older notes hold a dash that is not ASCII
        Some((d, t)) => (
            d,
            t.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '('),
        ),
        None => ("", line),
    };
    let first = text.split_once(". ").map_or(text, |(s, _)| s);
    (date, first.strip_suffix('.').unwrap_or(first))
}

/// `t` with every run of blanks and tabs one blank.
fn one_line(t: &str) -> String {
    let words = t.split([' ', '\t']).filter(|w| !w.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

/// `t` cut to `max` characters at a word when it has one, and marked `...`. A cut may not end in a
/// separator: `FairEmail /...` reads as a broken string.
fn cut(t: &str, max: usize) -> String {
    let Some((at, _)) = t.char_indices().nth(max) else {
        return t.to_string();
    };
    let head = t[..at].rsplit_once(' ').map_or(&t[..at], |(h, _)| h);
    let head = head.trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')');
    format!("{head}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = "# p\n<!-- AUTO:START -->\n**shipped `app-v1.10.0`** (2026-07-18)\n\n\
        **Shipping next** (8)\n- a\n- b\n- ...(+6 more)\n\n**In progress**\n- t (+2 more) x\n\n\
        **In flight**\n\n- not counted\n<!-- AUTO:END -->\n**In flight**\n- outside\n";

    #[test]
    fn a_full_feed_fills_every_field() {
        let meta = "<!-- STATUS:START -->\n\n_2026-06-30_ \u{2014} v0.0.2 open. More text.\n<!-- STATUS:END -->\n";
        let sheet = "- [x] done\n- [ ] \n- [ ] Do  the\tthing #high #a_b\n- [ ] later\n";
        let row = Feed::parse(FEED, sheet, meta).row();
        assert_eq!(
            row,
            "v1.10.0\t8\t2\t0\tDo the thing\tv0.0.2 open\t2026-07-18\t2026-06-30"
        );
    }

    #[test]
    fn nothing_known_is_empty_text_and_zero_counts() {
        let meta = "STATUS:START\n_(no status yet)_\nSTATUS:END\n";
        assert_eq!(Feed::parse("", "", meta).row(), "\t0\t0\t0\t\t\t\t");
    }

    #[test]
    fn a_version_with_no_tag_is_read_from_its_own_shape() {
        assert_eq!(
            frozen("x **`game` \u{b7} v0.0.1 ** - _(none)_"),
            Some("v0.0.1")
        );
        assert_eq!(frozen("**`game` \u{b7} soon**"), None);
        assert_eq!(ship_date("**shipped `v1`** (soon)"), None);
    }

    #[test]
    fn a_cut_ends_on_a_word_and_one_long_word_is_cut_hard() {
        assert_eq!(cut("short", 5), "short");
        assert_eq!(cut("FairEmail / Thunderbird", 13), "FairEmail...");
        assert_eq!(cut("abcdefgh", 4), "abcd...");
    }
}
