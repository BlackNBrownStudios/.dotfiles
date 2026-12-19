//! PR -> items -> board rows: the index of the items that name each PR, and the rows a PR works
//! through them, which the release history and the "has no board row" check both read.

use std::collections::HashMap;

use super::{pr_ref, repo_key, Bare, Graph};
use crate::queue::Item;

impl Graph<'_> {
    /// Index the items by the PRs they name: on their record (`pr:`), else by a PR body's
    /// `Item:` line.
    pub(super) fn index_items(&mut self) {
        let items = self.i.items;
        for (n, it) in items.iter().enumerate() {
            for word in it.pr_refs() {
                let Some((repo, num)) = pr_ref(word) else {
                    continue;
                };
                let repo = match repo {
                    Some(r) => r,
                    None => {
                        // One repo mirrored on two forges is still one repo.
                        let mut repos: Vec<String> = self
                            .i
                            .registry
                            .map_or(vec![], |r| r.repos(&it.project))
                            .iter()
                            .map(|r| repo_key(r))
                            .collect();
                        repos.dedup();
                        if let [one] = &repos[..] {
                            one.clone()
                        } else {
                            self.bare.push(Bare {
                                slug: it.slug.clone(),
                                project: it.project.clone(),
                                repos: repos.len(),
                            });
                            continue;
                        }
                    }
                };
                // A PR two items name is the one that landed it: the item that says merged.
                let key = (repo.clone(), num);
                let keep = self
                    .item_of
                    .get(&key)
                    .is_some_and(|&o| items[o].merged.is_some() && it.merged.is_none());
                if !keep {
                    self.item_of.insert(key.clone(), n);
                }
                self.items_of.entry(key).or_default().push(n);
                self.item_refs.push((n, repo, num));
            }
        }
        // A PR merged outside `agent-land --item` (a train, a hand merge) is on no item's record,
        // but its body's `Item:` line still names the item it served.
        let slug_at: HashMap<&str, usize> = items
            .iter()
            .enumerate()
            .map(|(n, it)| (it.slug.as_str(), n))
            .collect();
        for p in self.i.prs {
            let key = (repo_key(&p.repo), p.number);
            let named: Vec<usize> = p
                .item_ids
                .iter()
                .filter_map(|s| slug_at.get(s.as_str()).copied())
                .collect();
            if let Some(&n) = named.first() {
                self.item_of.entry(key.clone()).or_insert(n);
            }
            self.items_of.entry(key).or_default().extend(named);
        }
    }

    /// The board rows PR `n` of `repo` works: every row of every item that names it; with none,
    /// the rows of a train's members when every member has one (an `auto:train` item carries no
    /// row of its own), one level deep.
    pub(crate) fn pr_rows(&self, repo: &str, n: u64) -> Vec<(&str, &str)> {
        let own = self.own_rows(repo, n);
        if !own.is_empty() {
            return own;
        }
        let mut out = vec![];
        for members in self.naming(repo, n).filter_map(train_members) {
            let rows: Vec<Vec<(&str, &str)>> =
                members.iter().map(|&m| self.own_rows(repo, m)).collect();
            if rows.iter().all(|r| !r.is_empty()) {
                push_new(&mut out, rows.into_iter().flatten());
            }
        }
        out
    }

    /// The rows of the items that name PR `n` of `repo` themselves.
    fn own_rows(&self, repo: &str, n: u64) -> Vec<(&str, &str)> {
        let mut out = vec![];
        for it in self.naming(repo, n) {
            push_new(&mut out, item_rows(it));
        }
        out
    }

    /// The items that name PR `n` of `repo`.
    fn naming(&self, repo: &str, n: u64) -> impl Iterator<Item = &Item> {
        let at = self.items_of.get(&(repo_key(repo), n));
        at.into_iter().flatten().map(|&i| &self.i.items[i])
    }
}

/// Every row an item works: its board row (`row:`, else `from: board:`), then each row it
/// `takes:` (a land item filed for a PR carries its row there and no `row:`).
fn item_rows(it: &Item) -> impl Iterator<Item = (&str, &str)> {
    let takes = it.takes_list().filter_map(|r| {
        r.split_once(':')
            .filter(|(p, id)| !p.is_empty() && !id.is_empty())
    });
    it.board_row().into_iter().chain(takes)
}

/// Append each row of `rows` that `out` does not hold yet.
fn push_new<'r>(out: &mut Vec<(&'r str, &'r str)>, rows: impl Iterator<Item = (&'r str, &'r str)>) {
    for r in rows {
        if !out.contains(&r) {
            out.push(r);
        }
    }
}

/// The member PRs of a train item (`from: auto:train`), in its train PR's repo, read from its
/// body's first line, `land train #N: #a #b ...`. None for any other item, or a list with a word
/// that is not `#<number>` (a trailing `,` aside): a train read short would map on part of it.
pub(super) fn train_members(it: &Item) -> Option<Vec<u64>> {
    if it.from.as_deref() != Some("auto:train") {
        return None;
    }
    let first = it.item_text.trim_start().lines().next()?;
    let (_, list) = first.strip_prefix("land train #")?.split_once(':')?;
    let members: Option<Vec<u64>> = list
        .split_whitespace()
        .map(|w| w.trim_end_matches(',').strip_prefix('#')?.parse().ok())
        .collect();
    members.filter(|m| !m.is_empty())
}
