//! ask-local: talk to the home-only local model (Qwen3.5-9B on the workstation 4060 Ti). Which
//! gateway, model and key come from the agent-run route gateway-local (private overlay); that route
//! has no fallback, so a down model fails here instead of spilling onto a paid one. Each call is
//! `agentctl-run --harness raw -p` ([`call`]). Guide: docs/operations/local-llm.md.

mod free;
mod request;

use std::io::{BufRead, IsTerminal, Write};

use crate::json::{self, Value};
use request::{Failed, Request};

/// `--help`: the usage the bash tool printed from its header.
const ASK_LOCAL_HELP: &str = include_str!("usage.txt");

/// The route a call goes to when no --route is given, and the one --free falls back from.
const LOCAL_ROUTE: &str = "gateway-local";

/// Exit 2: the tool cannot start, or a call could not be asked of the model at all.
const CANNOT: i32 = 2; // mechanism: the exit code callers read as "cannot run"

/// The parsed command line.
#[derive(Debug, PartialEq)]
struct Opts {
    route: String,
    max_tokens: u64,
    timeout: String,
    system: String,
    chat: bool,
    format: Format,
    raw: bool,
    free: bool,
    prompt: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Format {
    Text,
    Json,
    Schema(String),
}

/// `ask-local: <msg>` on stderr, and the exit for a tool that cannot start.
fn die(msg: &str) -> i32 {
    eprintln!("ask-local: {msg}");
    CANNOT
}

/// The arguments, Err with the message for a bad call; `Ok(None)` for --help.
fn parse(argv: &[String]) -> Result<Option<Opts>, String> {
    let mut o = Opts {
        route: LOCAL_ROUTE.into(),
        max_tokens: 1024,
        timeout: "120".into(),
        system: String::new(),
        chat: false,
        format: Format::Text,
        raw: false,
        free: false,
        prompt: Vec::new(),
    };
    let mut max_tokens = "1024".to_string();
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        let mut value = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        match a.as_str() {
            "-h" | "--help" => return Ok(None),
            "--chat" => o.chat = true,
            "--json" => o.format = Format::Json,
            "--schema" => o.format = Format::Schema(value("a file")?),
            "--system" => o.system = value("text")?,
            "--max-tokens" => max_tokens = value("a number")?,
            "--timeout" => o.timeout = value("seconds")?,
            "--route" => o.route = value("a name")?,
            "--raw" => o.raw = true,
            "--free" => o.free = true,
            "--" => {
                o.prompt.extend(it.by_ref().cloned());
                break;
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s} (see --help)")),
            s => o.prompt.push(s.into()),
        }
    }
    if o.free && o.route != LOCAL_ROUTE {
        return Err(format!(
            "--free falls back from the default local route only, not --route {}",
            o.route
        ));
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(&max_tokens) {
        return Err("--max-tokens must be a whole number".into());
    }
    o.max_tokens = match max_tokens.trim_start_matches('0') {
        "" => 0,
        n => n.parse().map_err(|_| "--max-tokens is too large")?,
    };
    if !digits(&o.timeout) {
        return Err("--timeout must be whole seconds".into());
    }
    Ok(Some(o))
}

/// The response_format the request carries: empty for text, else the JSON object or the schema,
/// held strict.
fn response_format(f: &Format) -> Result<String, String> {
    Ok(match f {
        Format::Text => String::new(),
        Format::Json => r#"{"type":"json_object"}"#.into(),
        Format::Schema(file) => {
            let text =
                std::fs::read_to_string(file).map_err(|_| format!("cannot read schema {file}"))?;
            let schema = json::parse(&text).ok_or(format!("schema {file} is not JSON"))?;
            Value::obj(vec![
                ("type", json::text("json_schema")),
                (
                    "json_schema",
                    Value::obj(vec![
                        ("name", json::text("answer")),
                        ("strict", Value::Bool(true)),
                        ("schema", schema),
                    ]),
                ),
            ])
            .to_json()
        }
    })
}

/// The gateway tags: `ask-local`, and the queue item the caller runs for when it is a plain name.
fn tags(item: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    if !item.is_empty() && item.bytes().all(plain) {
        format!("ask-local,queue:{item}")
    } else {
        "ask-local".into()
    }
}

fn message(role: &str, content: &str) -> Value {
    Value::obj(vec![
        ("role", json::text(role)),
        ("content", json::text(content)),
    ])
}

/// The system message alone, or nothing.
fn opening(system: &str) -> Vec<Value> {
    if system.is_empty() {
        Vec::new()
    } else {
        vec![message("system", system)]
    }
}

/// `ask-local [options] [prompt...]`.
pub fn run(argv: &[String]) -> i32 {
    let o = match parse(argv) {
        Ok(Some(o)) => o,
        Ok(None) => {
            print!("{ASK_LOCAL_HELP}");
            return 0;
        }
        Err(e) => return die(&e),
    };
    let format = match response_format(&o.format) {
        Ok(f) => f,
        Err(e) => return die(&e),
    };
    let call = Request {
        max_tokens: o.max_tokens,
        timeout: &o.timeout,
        tags: tags(&crate::var("AGENT_QUEUE_ITEM")),
        response_format: format,
        check: match o.format {
            Format::Text => request::Check::None,
            Format::Json => request::Check::Object,
            Format::Schema(_) => request::Check::Any,
        },
        user_route: &o.route,
    };
    if o.chat {
        if o.free {
            return die("--free works on one-shot calls, not --chat");
        }
        if !o.prompt.is_empty() {
            return die("--chat takes no prompt; type it at the prompt");
        }
        return chat(&call, &o.system);
    }
    let Some(text) = prompt_text(&o.prompt.join(" ")) else {
        eprint!("{ASK_LOCAL_HELP}");
        return CANNOT;
    };
    let mut messages = opening(&o.system);
    messages.push(message("user", &text));
    let raw = o.raw;
    if !o.free {
        return done(call.ask(&messages, &o.route, None, raw));
    }
    match call.ask(&messages, &o.route, None, raw) {
        Ok(()) => 0,
        Err(Failed::Cannot) => CANNOT,
        Err(Failed::Call(status)) if free::down(&status) => {
            free::fallback(&call, &messages, o.max_tokens, raw)
        }
        Err(Failed::Call(_)) => 1,
    }
}

/// A call's result as the exit: 0 answered, 1 failed, 2 not asked.
fn done(r: Result<(), Failed>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(Failed::Cannot) => CANNOT,
        Err(Failed::Call(_)) => 1,
    }
}

/// The prompt words, with stdin appended after a blank line when it is a pipe or a file (an
/// inherited socket or tty would block until EOF); None when both are empty.
fn prompt_text(words: &str) -> Option<String> {
    use std::os::unix::fs::FileTypeExt;
    let piped =
        std::fs::metadata("/dev/stdin").is_ok_and(|m| m.file_type().is_fifo() || m.is_file());
    let input = if piped { crate::stdin() } else { String::new() };
    let input = input.trim_end_matches('\n');
    let text = match (words.is_empty(), input.is_empty()) {
        (_, true) => words.to_string(),
        (true, false) => input.to_string(),
        (false, false) => format!("{words}\n\n{input}"),
    };
    (!text.is_empty()).then_some(text)
}

/// `--chat`: a loop that keeps the conversation; an empty line or EOF quits, `/reset` clears it.
/// The prompt shows only on a terminal, as bash's `read -p` did.
fn chat(call: &Request, system: &str) -> i32 {
    eprintln!(
        "ask-local chat on route {}. Empty line or Ctrl-D quits, /reset clears the history.",
        call.user_route
    );
    let tty = std::io::stdin().is_terminal();
    let mut messages = opening(system);
    let mut lines = std::io::stdin().lock();
    loop {
        if tty {
            eprint!("you> ");
            let _ = std::io::stderr().flush();
        }
        let mut raw = Vec::new();
        // A last line with no newline ends the loop unread, as `read` did. Bytes, not read_line:
        // a line that is not UTF-8 is sent as read, never taken for end of input.
        if lines.read_until(b'\n', &mut raw).unwrap_or(0) == 0 || raw.last() != Some(&b'\n') {
            break;
        }
        let line = String::from_utf8_lossy(&raw);
        let line = line.trim_end_matches('\n');
        if line.is_empty() {
            break;
        }
        if line == "/reset" {
            messages = opening(system);
            eprintln!("(history cleared)");
            continue;
        }
        let mut turn = messages.clone();
        turn.push(message("user", line));
        match call.answer(&turn, call.user_route, None) {
            Ok(answer) => {
                println!("{answer}\n");
                turn.push(message("assistant", &answer));
                messages = turn;
            }
            Err(Failed::Cannot) => return CANNOT,
            Err(Failed::Call(_)) => {}
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_leading_zero_max_tokens_is_decimal_and_a_word_is_refused() {
        let o = parse(&args(&["--max-tokens", "064", "hi"]))
            .unwrap()
            .unwrap();
        assert_eq!((o.max_tokens, o.prompt), (64, args(&["hi"])));
        assert!(parse(&args(&["--max-tokens", "lots"])).is_err());
        assert_eq!(
            parse(&args(&["--max-tokens", "99999999999999999999"])).unwrap_err(),
            "--max-tokens is too large"
        );
        assert!(parse(&args(&["--bogus"]))
            .unwrap_err()
            .starts_with("unknown option --bogus"));
        assert_eq!(
            parse(&args(&["--schema"])).unwrap_err(),
            "--schema needs a file"
        );
    }

    #[test]
    fn free_needs_the_local_route_and_dash_dash_ends_the_options() {
        assert!(parse(&args(&["--free", "--route", "x"])).is_err());
        let o = parse(&args(&["--", "--raw", "x"])).unwrap().unwrap();
        assert_eq!((o.raw, o.prompt), (false, args(&["--raw", "x"])));
    }

    #[test]
    fn only_a_plain_queue_item_rides_along_as_a_tag() {
        assert_eq!(tags("ar-1.x_y"), "ask-local,queue:ar-1.x_y");
        assert_eq!(tags("a b"), "ask-local");
        assert_eq!(tags(""), "ask-local");
    }
}
