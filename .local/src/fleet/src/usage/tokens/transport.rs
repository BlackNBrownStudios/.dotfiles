use crate::json::{self, Value};
use std::process::{Command, Stdio};

pub(super) fn run_json(
    env_key: &str,
    default_cmd: &str,
    extra_args: &[String],
    timeout: u64,
) -> Result<Value, String> {
    let raw = std::env::var(env_key).unwrap_or_else(|_| default_cmd.to_owned());
    let mut argv = split_command(&raw).map_err(|why| format!("{env_key}: {why}"))?;
    if argv.is_empty() {
        return Err(format!("{env_key}: empty command"));
    }
    argv.extend_from_slice(extra_args);
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout.to_string())
        .args(&argv)
        .stdin(Stdio::null());
    let output = crate::output(&mut cmd).map_err(|why| format!("{}: {why}", argv[0]))?;
    let code = output.status.code().unwrap_or(1);
    if code == 124 {
        return Err(format!("{}: timed out after {timeout} seconds", argv[0]));
    }
    decode_output(&argv, code, &output.stdout, &output.stderr)
}

fn decode_output(
    argv: &[String],
    code: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<Value, String> {
    let text = String::from_utf8_lossy(stdout);
    if let Some(value) = json::parse(&text) {
        return Ok(value);
    }
    let reason = String::from_utf8_lossy(if stderr.is_empty() { stdout } else { stderr });
    let tail: String = reason
        .trim()
        .chars()
        .rev()
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Err(format!(
        "{}: exit {code}, {tail}",
        argv.iter().take(3).cloned().collect::<Vec<_>>().join(" ")
    ))
}

/// Python shlex.split's quoting rules, without variable, glob or command expansion.
fn split_command(text: &str) -> Result<Vec<String>, String> {
    let (mut out, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => word.push(c),
            (_, '\\') => {
                let next = chars.next().ok_or("No escaped character")?;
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
        return Err("No closing quotation".into());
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
            assert_eq!(split_command(text).unwrap(), expected, "{text}");
        }
        assert!(split_command("  \t\r\n").unwrap().is_empty());
    }

    #[test]
    fn malformed_command_quotes_are_errors() {
        for text in ["'unfinished", "\"unfinished", "trailing\\", "\"trailing\\"] {
            assert!(split_command(text).is_err(), "{text}");
        }
    }

    #[test]
    fn valid_json_survives_nonzero_exit_and_errors_use_stderr_tail() {
        let argv = vec!["reader".into(), "--json".into()];
        assert_eq!(
            decode_output(&argv, 7, b"null\n", b"warning"),
            Ok(Value::Null)
        );
        assert_eq!(
            decode_output(&argv, 2, b"bad output", b"  cause\n"),
            Err("reader --json: exit 2, cause".into())
        );
        assert_eq!(
            decode_output(&argv, 1, b"stdout failure\n", b""),
            Err("reader --json: exit 1, stdout failure".into())
        );
        let reason = format!("prefix{}", "x".repeat(200));
        assert_eq!(
            decode_output(&argv, 1, b"", reason.as_bytes()),
            Err(format!("reader --json: exit 1, {}", "x".repeat(200)))
        );
    }
}
