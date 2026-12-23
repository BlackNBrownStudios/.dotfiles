use fleet_base::json::{self, Value};
use std::process::{Command, Stdio};

pub(super) fn run_json(
    env_key: &str,
    default_cmd: &str,
    extra_args: &[String],
    timeout: u64,
) -> Result<Value, String> {
    let raw = std::env::var(env_key).unwrap_or_else(|_| default_cmd.to_owned());
    let mut argv =
        super::super::command_words::split(&raw).map_err(|why| format!("{env_key}: {why}"))?;
    if argv.is_empty() {
        return Err(format!("{env_key}: empty command"));
    }
    argv.extend_from_slice(extra_args);
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout.to_string())
        .args(&argv)
        .stdin(Stdio::null());
    let output = fleet_base::output(&mut cmd).map_err(|why| format!("{}: {why}", argv[0]))?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
