//! What a pane's screen says: a turn running in its footer, or Claude's input box empty and idle.

/// The footer, the lines below the screen's last rule, says a turn runs ("esc to interrupt", its
/// head, as a narrow pane cuts it). Only the footer: the conversation above can quote the words
/// (3e7d9635 sat closable 11h on one). A screen with no rule is read whole.
pub fn working_footer(screen: &str) -> bool {
    let lines: Vec<&str> = screen.split('\n').collect();
    let from = lines
        .iter()
        .rposition(|l| l.starts_with('─'))
        .map_or(0, |i| i + 1);
    lines[from..].iter().any(|l| l.contains("esc to inter"))
}

/// Claude's input box (the lines between the screen's last two rules, the top one may carry the
/// session's name) holds nothing but the prompt glyph, and no turn runs. A draft, a ghost
/// suggestion, a dialog or a screen it cannot read all fail. "Resend your message to try again",
/// the one text Claude Code itself puts in the box after an API Error, is a hint, not a draft: the
/// box holding only it is idle (ar-8599). A draft that merely contains the words is still a draft.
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
    if inside == "Resend your message to try again" {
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
}
