//! Account rows exposed by the queue store.

use agent_core::account;

/// `name US dir` a line per account, what `agent-queue accounts` prints for the bash readers
/// (`IFS=$'\037' read -r name dir`): dir empty for the main one.
pub fn accounts_lines(list: &[account::Account]) -> String {
    list.iter()
        .map(|a| format!("{}\x1f{}\n", a.name, a.dir))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn accounts_lines_are_name_us_dir_with_main_empty() {
        let list = account::parse("main -\nalt ~/.claude-alt\n", Path::new("/h"));
        assert_eq!(accounts_lines(&list), "main\x1f\nalt\x1f/h/.claude-alt\n");
        assert_eq!(accounts_lines(&[]), "");
    }
}
