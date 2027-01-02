//! `sessions manual-mode`: manual ("default") permission mode means investigate-only: answer the
//! question, change nothing. The human uses manual mode for nothing else, so the mode itself is the
//! switch; plan, acceptEdits and bypass are untouched. Shift+Tab changes the mode mid-session, so this
//! reads the live `permission_mode` of each payload instead of deciding once at SessionStart.
//!
//! PreToolUse on Edit, Write, MultiEdit, NotebookEdit and EnterPlanMode (its settings.json matcher):
//! deny on every call, the posture in the reason. The settings allowlist has Edit(**), so manual mode
//! would otherwise edit without a prompt. No prompt-time inject: it went into 420 prompts for 5 denies
//! (2026-11-21), and the deny reason reaches the session at the one moment the posture matters.
//! Every path exits 0; the deny is the JSON on stdout, recorded once in the guards' denial record.

use fleet_base::json::{self, Value};
use fleet_store::queue::planstandard::{hook_out, record};

pub(crate) const REASON: &str = "manual-mode-investigate: Manual mode is investigate-only: answer the question with evidence (file:line, command output) and change nothing: no edits, plan, commit, PR or board row. This overrides the global plan-first and land-changes rules while the mode lasts; end on the answer, not an offer. The human switches mode (Shift+Tab) to allow edits or a plan.";

/// Whether the payload is a tool call in manual mode.
pub(crate) fn denies(p: &Value) -> bool {
    p.str_at("permission_mode") == "default" && p.str_at("hook_event_name") == "PreToolUse"
}

pub fn main() -> i32 {
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    if !denies(&json::parse(&input).unwrap_or(Value::Null)) {
        return 0;
    }
    // gate: hook-manual-mode-investigate
    println!(
        "{}",
        hook_out(
            "PreToolUse",
            &[
                ("permissionDecision", "deny"),
                ("permissionDecisionReason", REASON)
            ]
        )
    );
    record(&fleet_base::var("HOME"), REASON, &input);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_tool_call_in_manual_mode_is_denied() {
        let p = |m: &str, ev: &str| {
            json::parse(&format!(
                r#"{{"hook_event_name":"{ev}","permission_mode":"{m}"}}"#
            ))
            .unwrap()
        };
        assert!(denies(&p("default", "PreToolUse")));
        for m in ["plan", "acceptEdits", "bypassPermissions", ""] {
            assert!(!denies(&p(m, "PreToolUse")), "{m}");
        }
        assert!(!denies(&p("default", "UserPromptSubmit")));
        assert!(!denies(&Value::Null));
    }
}
