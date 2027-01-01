//! What a selection needs of a table's rows: a stable name for each, so a selected row is still
//! the same row after a sort, a page or a refresh, and the figures a subtotal adds. The browser
//! holds the selection (static/select.js); it never derives a key or parses a figure from a cell.

use std::borrow::Cow;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Row, Val};

/// What a summed column's number is, so its subtotal reads the way its cells do.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Sum {
    Usd,
    Count,
    Tokens,
    Ms,
    Secs,
    Mins,
    Bytes,
}

/// A column a subtotal adds.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SumCol {
    pub key: Cow<'static, str>,
    pub unit: Sum,
}

/// One row: its key, and its figure in each of `sums`, none where it has no reading.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Pick {
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub n: Vec<Option<f64>>,
}

/// Row i of the rows sent beside it, as [`super::links`] is.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Picks {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sums: Vec<SumCol>,
    pub rows: Vec<Pick>,
}

impl Picks {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// The most of a key a row sends, enough for a record's id or a name.
// limit(size): a longer key goes as its digest, no row is refused.
const KEY_MAX: usize = 12;

/// `key` as it is sent: one longer than [`KEY_MAX`] as its digest, since the browser only compares
/// keys and a long one is text the row already sends in its cells.
fn short(key: String) -> String {
    if key.len() <= KEY_MAX {
        return key;
    }
    let mut digest = agent_core::sha256::hex(key.as_bytes());
    digest.truncate(KEY_MAX);
    digest
}

/// Each row's key and figures, in the rows' order, and nothing for no rows: an empty [`Picks`] is
/// left out of the JSON, so it has to read back as the default. Two rows that share a key are told apart by
/// their place among the rows that share it, so a box never selects two lines.
pub fn picks<R: Row>(rows: &[&R]) -> Picks {
    debug_assert!(
        (R::KEY.iter().chain(R::SUMS.iter().map(|(col, _)| col)))
            .all(|c| R::COLUMNS.contains(c) || R::PIN == *c),
        "KEY {:?} or SUMS {:?} names no column",
        R::KEY,
        R::SUMS
    );
    if rows.is_empty() {
        return Picks::default();
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    Picks {
        sums: R::SUMS
            .iter()
            .map(|(key, unit)| SumCol {
                key: Cow::Borrowed(*key),
                unit: *unit,
            })
            .collect(),
        rows: rows
            .iter()
            .map(|r| {
                let key = short(r.pick_key());
                let nth = seen.entry(key.clone()).or_default();
                *nth += 1;
                Pick {
                    key: match *nth {
                        1 => key,
                        n => format!("{key}\n#{n}"),
                    },
                    n: R::SUMS
                        .iter()
                        .map(|(col, _)| match r.val(col) {
                            Val::Num(n) if n.is_finite() => Some(n),
                            _ => None,
                        })
                        .collect(),
                }
            })
            .collect(),
    }
}
