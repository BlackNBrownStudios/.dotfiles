//! `notes find <query>` - ranked free-text and tag lookup over the vault's prose.
//!
//! Read-only and on-demand, like `notes tags`: every call reads `Profile::search_dirs`, so
//! there is no index file to go stale and no timer to run. The scan is split across threads.
//!
//! Query syntax: bare words are OR-ed and ranked, `#tag` is a hard filter (frontmatter or
//! inline tag), `"a phrase"` earns a bonus when it appears verbatim, `-word` drops any note
//! containing the word. A query of only `#tag`s lists every note carrying them.
//!
//! Ranking is BM25 over weighted fields (title, tags, path, summary, headings, body), times
//! coverage squared (share of query words a note matches), so a note with every word beats
//! one with some, yet partial matches still show. A knowledge page over `SECTION_MIN_WORDS`
//! words is scored per `## ` section (each carrying the page's title, tags, path and summary)
//! and listed once, at its best section, so a merged page is not diluted by its own length;
//! document frequency counts pages, not sections. A word missing from the vocabulary falls
//! back to vocabulary words it prefixes (for a half-typed last word), else to its nearest
//! word by edit distance (for a typo). Synonym groups are data, in
//! `<vault>/.search/aliases.toml`, never in this file.

use crate::config::Profile;
use anyhow::Result;
use std::path::PathBuf;

mod docs;
mod eval;
mod query;
mod rank;
#[cfg(test)]
mod tests;

pub(crate) use docs::{files, front_matter};
use docs::{load, Roots};
pub use eval::{eval, eval_path, read_floor, run_eval};
pub(crate) use query::content_words;
use query::parse_query;
pub use query::tokenize;
pub use rank::Hit;
use rank::{aliases_path, load_aliases, rank};

/// Search the profile's `search_dirs` for `query`; at most `limit` hits.
pub fn search(p: &Profile, query: &str, limit: usize) -> Result<Vec<Hit>> {
    search_in(p, &p.search_dirs, query, limit)
}

/// [`search`] over `dirs` alone, by the same ranking and aliases.
pub(crate) fn search_in(
    p: &Profile,
    dirs: &[PathBuf],
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>> {
    let docs = load(dirs, &Roots::of(p));
    let aliases = load_aliases(&aliases_path(p))?;
    let hits = rank(&docs, &parse_query(query), &aliases, limit);
    // The process exits right after printing: freeing millions of term strings one by one
    // only spends CPU the OS reclaims anyway.
    std::mem::forget(docs);
    Ok(hits)
}

/// `notes find <query>`: `path<TAB>line<TAB>score<TAB>title<TAB>snippet`, or JSON.
pub fn run(p: &Profile, query: &str, limit: usize, json: bool) -> Result<()> {
    let hits = search(p, query, limit)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&hits)?);
        return Ok(());
    }
    for h in &hits {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            h.path.display(),
            h.line,
            h.score,
            h.title.replace('\t', " "),
            h.snippet
        );
    }
    Ok(())
}
