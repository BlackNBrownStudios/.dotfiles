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

/// Each row's key and figures, in the rows' order. Two rows that share a key are told apart by
/// their place among the rows that share it, so a box never selects two lines.
pub fn picks<R: Row>(rows: &[&R]) -> Picks {
    debug_assert!(
        (R::KEY.iter().chain(R::SUMS.iter().map(|(col, _)| col)))
            .all(|c| R::COLUMNS.contains(c) || R::PIN == *c),
        "KEY {:?} or SUMS {:?} names no column",
        R::KEY,
        R::SUMS
    );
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
                let key = r.pick_key();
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
