//! What `systemctl` prints, read one way: `show`'s blocks of `Prop=value` lines and the rows of
//! `list-timers -o json`. Each caller runs its own command (its own guard, its own stub); the text
//! it gets back is read here.

use std::collections::HashMap;

/// One unit's block of `systemctl show`: its `Prop=value` lines in order. A property can repeat
/// (`TimersCalendar`, one per trigger).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Props(pub Vec<(String, String)>);

impl Props {
    /// The first value of `key`, empty when the block has none.
    pub fn get(&self, key: &str) -> &str {
        self.all(key).next().unwrap_or("")
    }

    /// Every value of `key`, in order.
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.0
            .iter()
            .filter(move |(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Every property, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// `key` as epoch seconds (`unix`).
    pub fn epoch(&self, key: &str) -> Option<i64> {
        unix(self.get(key))
    }
}

/// `systemctl show` output, one block per unit: blocks end at a blank line, a line with no `=`
/// is no property, and a block with none is dropped.
pub fn show(text: &str) -> Vec<Props> {
    let mut out = vec![];
    let mut block = vec![];
    for l in text.lines().chain([""]) {
        if l.is_empty() {
            if !block.is_empty() {
                out.push(Props(std::mem::take(&mut block)));
            }
        } else if let Some((k, v)) = l.split_once('=') {
            block.push((k.to_string(), v.to_string()));
        }
    }
    out
}

/// `show` keyed by each block's `Id`; a block with no `Id` is dropped.
pub fn show_by_id(text: &str) -> HashMap<String, Props> {
    show(text)
        .into_iter()
        .filter(|p| !p.get("Id").is_empty())
        .map(|p| (p.get("Id").to_string(), p))
        .collect()
}

/// A `--timestamp=unix` value (`@1767100000`) as epoch seconds; None for `n/a` or empty.
pub fn unix(v: &str) -> Option<i64> {
    v.trim_start_matches('@').parse().ok()
}

/// One row of `systemctl list-timers -o json`, its times in epoch seconds: systemd gives
/// microseconds, 0 or null for none.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Timer {
    pub unit: String,
    pub activates: String,
    pub next: Option<i64>,
    pub last: Option<i64>,
}

/// The rows of `systemctl list-timers -o json`; an error for text that is not a JSON array.
pub fn timers(json: &str) -> Result<Vec<Timer>, String> {
    let v = crate::json::parse(json).ok_or("list-timers: not JSON")?;
    if !matches!(v, crate::json::Value::Arr(_)) {
        return Err("list-timers: not a JSON array".into());
    }
    let secs = |t: &crate::json::Value, k: &str| {
        t.get(k)
            .and_then(crate::json::Value::as_f64)
            .filter(|&us| us > 0.0)
            .map(|us| (us / 1e6) as i64)
    };
    Ok(v.items()
        .iter()
        .map(|t| Timer {
            unit: t.str_at("unit").to_string(),
            activates: t.str_at("activates").to_string(),
            next: secs(t, "next"),
            last: secs(t, "last"),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_reads_each_block_and_drops_empty_ones() {
        let b = show("Id=a.service\nX=1=2\nT=x\nT=y\n\n\n\nId=b.service\nnoise\n\n");
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].get("X"), "1=2");
        assert_eq!(b[0].all("T").collect::<Vec<_>>(), ["x", "y"]);
        assert_eq!(b[0].get("missing"), "");
        assert_eq!(b[1].get("Id"), "b.service");
        assert!(show("").is_empty());
    }

    #[test]
    fn show_by_id_drops_a_block_with_no_id() {
        let m = show_by_id("Id=a\nK=1\n\nK=2\n");
        assert_eq!(m.len(), 1);
        assert_eq!(m["a"].get("K"), "1");
    }

    #[test]
    fn unix_reads_systemds_epoch_and_nothing_else() {
        assert_eq!(unix("@1767100000"), Some(1767100000));
        assert_eq!(unix("n/a"), None);
        assert_eq!(unix(""), None);
    }

    #[test]
    fn timers_reads_seconds_and_none_for_zero_or_null() {
        let t = timers(r#"[{"unit":"x.timer","activates":"x.service","next":1793726160000000,"last":0},{"unit":"y.timer","activates":"y.service","next":null}]"#).unwrap();
        assert_eq!(t[0].next, Some(1793726160));
        assert_eq!(t[0].last, None);
        assert_eq!(t[1].activates, "y.service");
        assert_eq!(t[1].next, None);
        assert!(timers("{}").is_err());
        assert!(timers("nope").is_err());
    }
}
