//! The guard in front of a scripted line typed into a Claude pane by target: typing itself is
//! `agent-panel send`'s alone, this only decides whether there is exactly one pane to type into.
//! agent-voice reads it; the bash `.local/lib/agent-pane.sh` is the same guard for agent-request.

use fleet_base::json::{self, Value};

/// The one pane among `rows` (the `agent-panel list --json` rows that match one target; `where_`
/// names that target for the human). Err `(why, candidates)` otherwise: none, several (each
/// candidate a `pane<TAB>target<TAB>doing` line), or a session in a dialog, since a line typed
/// there answers the dialog.
pub fn one_pane(where_: &str, rows: &[Value]) -> Result<String, (String, String)> {
    match rows {
        [] => Err((format!("no live Claude session in {where_}"), String::new())),
        [r] if r.str_at("status") == "waiting" => Err((
            format!("the session in {where_} is in a dialog; answer it, then send again"),
            String::new(),
        )),
        [r] => Ok(r.str_at("pane").to_string()),
        _ => Err((
            format!("{} Claude sessions in {where_}; pick one", rows.len()),
            rows.iter()
                .map(|r| {
                    let cell = |k| json::tsv_escape(r.str_at(k));
                    format!("{}\t{}\t{}\n", cell("pane"), cell("target"), cell("doing"))
                })
                .collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pane: &str, status: &str) -> Value {
        json::parse(&format!(
            r#"{{"pane":"{pane}","target":"hub/x:1","status":"{status}"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn exactly_one_session_out_of_a_dialog() {
        assert_eq!(one_pane("t", &[row("hub/%7", "idle")]), Ok("hub/%7".into()));
        assert!(one_pane("t", &[])
            .unwrap_err()
            .0
            .contains("no live Claude session in t"));
        assert!(one_pane("t", &[row("hub/%7", "waiting")])
            .unwrap_err()
            .0
            .contains("dialog"));
        let (why, list) =
            one_pane("t", &[row("hub/%7", "idle"), row("hub/%9", "busy")]).unwrap_err();
        assert!(why.starts_with("2 Claude sessions in t"));
        assert_eq!(list, "hub/%7\thub/x:1\t\nhub/%9\thub/x:1\t\n");
    }
}
