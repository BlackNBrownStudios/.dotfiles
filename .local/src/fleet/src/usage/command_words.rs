//! Shell-style command words shared by the usage readers' transport overrides.

#[derive(Debug, PartialEq)]
pub(super) enum SplitError {
    TrailingEscape { quoted: bool },
    UnclosedQuote,
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TrailingEscape { .. } => "No escaped character",
            Self::UnclosedQuote => "No closing quotation",
        })
    }
}

/// Python shlex.split's quoting rules, without variable, glob or command expansion.
pub(super) fn split(text: &str) -> Result<Vec<String>, SplitError> {
    let (mut out, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => word.push(c),
            (_, '\\') => {
                let next = chars.next().ok_or(SplitError::TrailingEscape {
                    quoted: quote.is_some(),
                })?;
                if quote == Some('"') && !matches!(next, '\\' | '"') {
                    word.push('\\');
                }
                word.push(next);
                started = true;
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, ' ' | '\t' | '\r' | '\n') => {
                if started {
                    out.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(SplitError::UnclosedQuote);
    }
    if started {
        out.push(word);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_are_split_without_expansion() {
        for (text, expected) in [
            (
                "sh -c 'echo null' langfuse",
                vec!["sh", "-c", "echo null", "langfuse"],
            ),
            (r#"a\ b "c d" 'e f'"#, vec!["a b", "c d", "e f"]),
            (
                r#"echo "$HOME" $(date) *.json #literal"#,
                vec!["echo", "$HOME", "$(date)", "*.json", "#literal"],
            ),
            (
                r#"'' "" a''b 'x\y' "a\qb" "a\"b""#,
                vec!["", "", "ab", r"x\y", r"a\qb", "a\"b"],
            ),
            (r#""a\$b" "a\\b""#, vec![r"a\$b", r"a\b"]),
        ] {
            assert_eq!(split(text).unwrap(), expected, "{text}");
        }
        assert!(split("  \t\r\n").unwrap().is_empty());
    }

    #[test]
    fn malformed_command_quotes_are_errors() {
        for text in ["'unfinished", "\"unfinished", "trailing\\", "\"trailing\\"] {
            assert!(split(text).is_err(), "{text}");
        }
    }
}
