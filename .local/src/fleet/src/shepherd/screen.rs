//! What a pane's screen says: a turn or background shells running in its footer, or Claude's input
//! box empty and idle.

/// The footer, the lines below the screen's last rule, says a turn runs ("esc to interrupt", its
/// head, as a narrow pane cuts it). Only the footer: the conversation above can quote the words
/// (3e7d9635 sat closable 11h on one). A screen with no rule is read whole.
pub fn working_footer(screen: &str) -> bool {
    footer(screen).any(|l| l.contains("esc to inter"))
}

/// The footer says a turn runs, or background shells do: Claude Code counts them as a `N shell`
/// or `N shells` cell between its middots (lab/home-config-agent-2 %1087, 2026-12-31:
/// "bypass permissions on · 1 shell · ↓ to manage"), drawn below the box with an idle prompt.
pub fn busy_footer(screen: &str) -> bool {
    working_footer(screen)
        || footer(screen).any(|l| {
            l.split('·').any(|cell| {
            let mut w = cell.split_whitespace();
            matches!(
                (w.next(), w.next(), w.next()),
                (Some(n), Some("shell" | "shells"), None) if n.bytes().all(|b| b.is_ascii_digit())
            )
        })
        })
}

/// The lines below the screen's last rule, or the whole screen when it has none.
fn footer(screen: &str) -> impl Iterator<Item = &str> {
    let lines: Vec<&str> = screen.split('\n').collect();
    let from = lines
        .iter()
        .rposition(|l| l.starts_with('─'))
        .map_or(0, |i| i + 1);
    lines.into_iter().skip(from)
}

/// The placeholders Claude Code itself puts in an empty input box after an error, drawn dim with the
/// cursor on their first letter, which a plain capture cannot tell from typed text: after an API
/// Error (ar-8599), and after "Autocompact is thrashing" (ar-10309: hp-victus lab %181, a canary,
/// read busy on every pass, so its nudge was never marked and takeover_sample never closed it).
const BOX_HINTS: [&str; 2] = [
    "Resend your message to try again",
    "Once fixed, send a message",
];

/// Claude's input box (the lines between the screen's last two rules, the top one may carry the
/// session's name) holds nothing but the prompt glyph, and no turn runs. A draft, a ghost
/// suggestion, a dialog or a screen it cannot read all fail. The box holding only one of
/// `BOX_HINTS` is idle; a draft that merely contains a hint's words is still a draft.
pub fn idle_prompt(screen: &str) -> bool {
    if working_footer(screen) {
        return false;
    }
    let lines: Vec<&str> = screen.split('\n').collect();
    let rules: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("───") && l.trim_end_matches(' ').ends_with('─'))
        .map(|(i, _)| i)
        .collect();
    let [.., r2, r1] = rules[..] else {
        return false;
    };
    if r1 - r2 < 2 {
        return false;
    }
    let boxed: String = lines[r2 + 1..r1]
        .iter()
        .map(|l| l.replace('❯', "").replace('\u{a0}', " "))
        .collect();
    let mut inside = boxed.trim_matches([' ', '\t']);
    if BOX_HINTS.contains(&inside) {
        inside = "";
    }
    inside.chars().all(|c| c == ' ' || c == '\t')
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "────────────────";

    fn screen(boxed: &str, footer: &str) -> String {
        format!("some talk\n──── dotfiles ─────\n{boxed}\n{RULE}\n{footer}")
    }

    #[test]
    fn an_empty_box_is_idle_and_a_draft_is_not() {
        assert!(idle_prompt(&screen("❯\u{a0}", "  ? for shortcuts")));
        assert!(idle_prompt(&screen("❯ ", "")));
        assert!(!idle_prompt(&screen("❯ fix the thing", "")));
        assert!(idle_prompt(&screen(
            "❯ Resend your message to try again",
            ""
        )));
        assert!(!idle_prompt(&screen(
            "❯ Resend your message to try again now",
            ""
        )));
        assert!(idle_prompt(&screen(
            "❯\u{a0}Once fixed, send a message",
            "  ⏵⏵ bypass permissions on (shift+tab to cycle)   auto-compact next"
        )));
        assert!(!idle_prompt(&screen(
            "❯ Once fixed, send a message to me",
            ""
        )));
    }

    #[test]
    fn a_running_turn_or_a_screen_with_no_box_is_not_idle() {
        assert!(!idle_prompt(&screen("❯ ", "  esc to interrupt")));
        assert!(!idle_prompt("plain text, no rules"));
        // Two rules with nothing between them is no box.
        assert!(!idle_prompt(&format!("{RULE}\n{RULE}\n")));
    }

    #[test]
    fn only_the_footer_says_a_turn_runs() {
        assert!(working_footer(&format!("x\n{RULE}\n esc to interr")));
        assert!(!working_footer(&format!(
            "quoted: esc to interrupt\n{RULE}\n ? for shortcuts"
        )));
        assert!(working_footer("no rule, esc to interrupt anywhere"));
    }

    #[test]
    fn background_shells_in_the_footer_are_busy() {
        let shells =
            "  ⏵⏵ bypass permissions on · 1 shell · ↓ to manage      10% until auto-compact";
        assert!(busy_footer(&screen("❯ ", shells)));
        assert!(idle_prompt(&screen("❯ ", shells)), "the box is still empty");
        assert!(busy_footer(&screen(
            "❯ ",
            "  ⏵⏵ bypass permissions on · 3 shells"
        )));
        assert!(busy_footer(&screen("❯ ", "  esc to interrupt")));
        assert!(!busy_footer(&screen(
            "❯ ",
            "  ⏵⏵ bypass permissions on (shift+tab to cycle)"
        )));
        assert!(
            !busy_footer(&format!("ran · 2 shells · above\n{RULE}\n ? for shortcuts")),
            "only the footer counts"
        );
        assert!(!busy_footer(&screen("❯ ", "  · the shell · ")));
    }

    #[test]
    fn two_rules_with_no_line_between_are_no_input_box() {
        assert!(!idle_prompt(&format!("talk\n{RULE}\n{RULE}\n")));
    }
}
