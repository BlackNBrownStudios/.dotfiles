//! The budget as text: the totals, one row per bill, and the split.

use fleet_base::json::Value;

/// Whole dollars with thousands separators, `-` for none.
pub(super) fn money(v: Option<f64>) -> String {
    v.map_or_else(
        || "-".into(),
        |v| format!("${}", crate::usage::burn_report::grouped(v, 0)),
    )
}

fn money_at(v: &Value, k: &str) -> String {
    money(v.at(k).as_f64())
}

pub(super) fn text(d: &Value) -> String {
    let t = d.at("total");
    let mut out = format!(
        "fleet budget {}, day {} of {}: about {} cash this month, {} so far, {} in fees and caps\n",
        d.str_at("month"),
        d.at("day").text(),
        d.at("days").text(),
        money_at(t, "projected"),
        money_at(t, "spent"),
        money_at(t, "caps"),
    );
    let partial: Vec<&str> = d
        .at("partial")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if !partial.is_empty() {
        out += &format!("  partial, not counted: {}\n", partial.join(", "));
    }
    let lc = d.at("list_days");
    out += &format!(
        "  {:<12} {:<13} {:>8} {:>8} {:>8}  {:<10}  list-price work, {} of {} days\n",
        "bill",
        "kind",
        "fee/cap",
        "so far",
        "month",
        "renews",
        lc.at("covered").text(),
        lc.at("due").text(),
    );
    for x in d.at("lines").items() {
        out += &row(x);
    }
    for o in d.at("others_pay").items() {
        out += &format!(
            "  {} is paid by {}: shown, not in our total\n",
            o.str_at("name"),
            o.str_at("paid_by")
        );
    }
    out += &split_lines(d);
    out += &format!(
        "  list price is what the work would cost on the API; the subscriptions pay {} of it with their fees\n",
        money_at(t, "list_usd")
    );
    out
}

/// One bill's row: name, kind, cap, spent, projected, renewal day and the note.
fn row(x: &Value) -> String {
    let mut tail = x.str_at("note").to_string();
    if let Some(list) = x.at("list_usd").as_f64() {
        tail = money(Some(list));
        if let Some(cap) = x.at("cap").as_f64().filter(|c| *c != 0.0) {
            tail += &format!(" ({:.0}x the fee)", list / cap);
        }
    }
    let paid_by = x.str_at("paid_by");
    if !paid_by.is_empty() {
        tail = lead(&format!("paid by {paid_by}"), "; ", tail);
    }
    let status = x.str_at("status");
    if status != "ok" {
        tail = lead(status, ": ", tail);
    }
    let unknown = x.str_at("kind") == "subscription"
        && x.at("usd_month").as_f64() != Some(0.0)
        && paid_by.is_empty();
    let renews = match x.str_at("renews_on") {
        "" if unknown => "?",
        r => r,
    };
    format!(
        "  {:<12} {:<13} {:>8} {:>8} {:>8}  {:<10}  {}\n",
        x.str_at("name"),
        x.str_at("kind"),
        money_at(x, "cap"),
        money_at(x, "spent"),
        money_at(x, "projected"),
        renews,
        tail
    )
}

/// `head` alone on an empty tail, else `head<sep>tail`.
fn lead(head: &str, sep: &str, tail: String) -> String {
    if tail.is_empty() {
        head.to_string()
    } else {
        format!("{head}{sep}{tail}")
    }
}

/// The by-project and by-lane lines, the first eight of each.
fn split_lines(d: &Value) -> String {
    let mut out = String::new();
    for (axis, label) in [("by_project", "by project"), ("by_lane", "by lane")] {
        let rows = d.at(axis).items();
        let shown: Vec<String> = rows
            .iter()
            .take(8)
            .map(|r| format!("{} {}", r.str_at("name"), money_at(r, "usd")))
            .collect();
        out += &format!("  {label}: {}", shown.join(", "));
        if rows.len() > 8 {
            out += &format!(", +{} more", rows.len() - 8);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_groups_thousands_and_shows_none_as_a_dash() {
        assert_eq!(money(Some(1234.5)), "$1,234");
        assert_eq!(money(Some(88.33)), "$88");
        assert_eq!(money(None), "-");
    }
}
