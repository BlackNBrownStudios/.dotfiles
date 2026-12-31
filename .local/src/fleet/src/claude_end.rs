//! How a Claude transcript says its session ended: claude_end, the twin of lib/claude-end.sh's,
//! which fleet-worker-panel still reads (change both together). Its own module, on json and ere
//! alone, so fleet-dispatch's item-end and the sessions row probes (sessions::stops) share it
//! without one front's module closure taking in the other's. Its tests are in sessions::stops,
//! beside the transcript fixtures they share.

use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};

/// How a transcript says its session ended: `provider` (an `API Error:` line with a leading HTTP
/// code, a parenthesised status or errno, or the NETWORK wording) or `limit` (the plan's usage
/// limit), the code (the leading number, else the `(429)` or `(EAI_AGAIN)` it names, else empty) and
/// the minute it said so.
#[derive(Debug, PartialEq)]
pub struct End {
    pub reason: &'static str,
    pub code: String,
    pub at: String,
}

/// The CLI's wording for a network fault with no code: such a line ends the turn as a provider stop,
/// where any other code-less `API Error:` (an output token limit, a safeguard) is neither end.
const NETWORK: &str = "API Error: (Can.t reach|Connection |The response stopped arriving)";

/// Whether a transcript record is the CLI's own error line. The session outcomes' `api_error` counts
/// the same records.
pub fn is_api_error(r: &Value) -> bool {
    r.at("type").as_str() == Some("assistant")
        && matches!(r.at("isApiErrorMessage"), Value::Bool(true))
}

/// claude_end: the end of transcript text `tx` when its last user or assistant record, among its
/// last 100 lines, is the CLI's own error line (an assistant record with isApiErrorMessage), else
/// None: a later message, a nudge or the human's, means the error is not how the session ended.
/// A line that is no JSON (a first line cut by the tail) is skipped. Structure and the CLI's own
/// wording only, never a model's prose.
pub fn claude_end(tx: &str) -> Option<End> {
    let lines: Vec<&str> = tx.lines().collect();
    let last = lines[lines.len().saturating_sub(100)..]
        .iter()
        .rev()
        .filter_map(|l| json::parse(l))
        .find(|v| {
            matches!(v, Value::Obj(_))
                && matches!(v.at("type").as_str(), Some("assistant" | "user"))
        })?;
    if !is_api_error(&last) {
        return None;
    }
    let text = last
        .at("message")
        .at("content")
        .items()
        .iter()
        .filter(|c| c.at("type").as_str() == Some("text"))
        .map(|c| c.at("text").as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ");
    let code = Ere::new("API Error: ([0-9]+)").group(&text, 1);
    let (reason, code) = if !code.is_empty() {
        ("provider", code)
    } else if Ere::icase("weekly limit|usage limit|hit your .*limit").is_match(&text) {
        ("limit", code)
    } else {
        let code = Ere::new(r"API Error: [^(]*\(([0-9]{3}|E[A-Z_]+)\)").group(&text, 1);
        if code.is_empty() && !Ere::new(NETWORK).is_match(&text) {
            return None;
        }
        ("provider", code)
    };
    let stamp = last.at("timestamp");
    let stamp = if stamp.truthy() {
        stamp.text()
    } else {
        "-".into()
    };
    Some(End {
        reason,
        code,
        at: stamp.chars().take(16).collect(),
    })
}
