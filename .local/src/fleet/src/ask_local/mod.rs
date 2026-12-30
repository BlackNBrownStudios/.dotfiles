//! ask-local: one chat call, or a chat, to the home-only local model (Qwen3.5-9B on the workstation
//! 4060 Ti). Which gateway, model and key come from the agent-run route gateway-local (private
//! overlay); that route has no fallback, so a down model fails here instead of spilling onto a paid
//! one. The call is `agentctl-run --harness raw -p`, which owns the route, the key, the request and
//! the error text (agent-run harnesses/raw.sh). `--free` tries one public call on the free route
//! when the local model is down, paced by the ledger in [`free`].
//! Exit: 0 answered, 1 the call failed (down, refused, empty or bad JSON), 2 cannot start.

mod free;
#[cfg(test)]
mod tests;

use fleet_base::json::{self, Value};
use fleet_base::{spawn, var};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const LOCAL_USAGE_TEXT: &str = include_str!("usage.txt");
const LOCAL_ROUTE: &str = "gateway-local";
/// What a calling agent exported (its name, model, schema) must not reach this call: it would be
/// recorded and budgeted as that agent's, on its model.
const CALLER_ENV: [&str; 6] = [
    "AGENT_PROMPT",
    "AGENT_SCHEMA",
    "AGENTCTL_AGENT",
    "AGENTCTL_NAME",
    "AGENTCTL_MODEL",
    "MODEL",
];
const TEMPERATURE: &str = "0.8"; // llama-server's own default, which the call sent before the raw harness

#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    Text,
    Json,
    Schema,
}

#[derive(Debug)]
struct Opts {
    route: String,
    max_tokens: u64,
    timeout: u64,
    system: String,
    chat: bool,
    format: Format,
    schema: String,
    raw: bool,
    free: bool,
    prompt: Vec<String>,
}

/// Why a run ends early: `Die` is "cannot start" (exit 2), `Usage` a call with nothing to ask
/// (exit 2, after the usage text), `Failed` a call that did not answer (exit 1) with the HTTP
/// status the harness recorded.
#[derive(Debug, PartialEq)]
enum Stop {
    Die(String),
    Usage,
    Failed(String),
}

fn die<T>(msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Die(msg.into()))
}

fn whole(what: &str, v: &str) -> Result<u64, Stop> {
    match v.parse() {
        Ok(n) if v.bytes().all(|b| b.is_ascii_digit()) => Ok(n),
        _ => die(format!("{what} must be a whole number")),
    }
}

/// `None` for `--help`.
fn parse(args: &[String]) -> Result<Option<Opts>, Stop> {
    let mut o = Opts {
        route: LOCAL_ROUTE.into(),
        max_tokens: 1024,
        timeout: 120,
        system: String::new(),
        chat: false,
        format: Format::Text,
        schema: String::new(),
        raw: false,
        free: false,
        prompt: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut value = |needs: &str| {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or(Stop::Die(format!("{a} needs {needs}")))
        };
        match a {
            "-h" | "--help" => return Ok(None),
            "--chat" => o.chat = true,
            "--json" => o.format = Format::Json,
            "--schema" => (o.format, o.schema) = (Format::Schema, value("a file")?),
            "--system" => o.system = value("text")?,
            "--max-tokens" => o.max_tokens = whole("--max-tokens", &value("a number")?)?,
            "--timeout" => o.timeout = whole("--timeout", &value("seconds")?)?,
            "--route" => o.route = value("a name")?,
            "--raw" => o.raw = true,
            "--free" => o.free = true,
            "--" => {
                o.prompt.extend(args[i + 1..].iter().cloned());
                break;
            }
            _ if a.starts_with('-') => return die(format!("unknown option {a} (see --help)")),
            _ => o.prompt.push(a.to_string()),
        }
        i += 1;
    }
    if o.free && o.route != LOCAL_ROUTE {
        return die(format!(
            "--free falls back from the default local route only, not --route {}",
            o.route
        ));
    }
    Ok(Some(o))
}

/// One chat message: role and content.
type Msg = (&'static str, String);

fn messages_json(msgs: &[Msg]) -> String {
    let each = |(role, content): &Msg| {
        Value::obj(vec![
            ("role", json::text(role)),
            ("content", json::text(content)),
        ])
        .to_json()
    };
    format!("[{}]", msgs.iter().map(each).collect::<Vec<_>>().join(","))
}

/// The request's response_format, or empty for plain text.
fn response_format(o: &Opts) -> Result<String, Stop> {
    match o.format {
        Format::Text => Ok(String::new()),
        Format::Json => Ok(r#"{"type":"json_object"}"#.into()),
        Format::Schema => {
            let Ok(text) = std::fs::read_to_string(&o.schema) else {
                return die(format!("cannot read schema {}", o.schema));
            };
            let Some(schema) = json::parse(&text) else {
                return die(format!("schema {} is not JSON", o.schema));
            };
            let inner = Value::obj(vec![
                ("name", json::text("answer")),
                ("strict", Value::Bool(true)),
                ("schema", schema),
            ]);
            Ok(Value::obj(vec![
                ("type", json::text("json_schema")),
                ("json_schema", inner),
            ])
            .to_json())
        }
    }
}

/// The gateway tags: the queue item rides along when its name is plain.
fn tags(item: &str) -> String {
    let plain = !item.is_empty()
        && item
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if plain {
        format!("ask-local,queue:{item}")
    } else {
        "ask-local".into()
    }
}

/// The scratch directory one run keeps the history and the status in, removed at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, Stop> {
        let dir = std::env::temp_dir().join(format!("ask-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => Ok(Scratch(dir)),
            Err(e) => die(format!("cannot make {}: {e}", dir.display())),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Session<'a> {
    o: &'a Opts,
    tags: String,
    format: String,
    scratch: Scratch,
}

fn agentctl_run() -> String {
    let set = var("AGENTCTL_RUN");
    if set.is_empty() {
        "agentctl-run".into()
    } else {
        set
    }
}

/// Words one line, for a message that gives the harness's lines as one.
fn one_line(s: &str) -> String {
    s.split('\n')
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end()
        .to_string()
}

impl Session<'_> {
    /// One chat completion through agentctl-run's raw harness. The last message is the input; the
    /// ones before it go in as history. Prints the whole response with `raw`, else returns the
    /// answer; or says why on stderr and fails.
    fn call(
        &self,
        msgs: &[Msg],
        route: &str,
        class: Option<&str>,
        raw: bool,
    ) -> Result<String, Stop> {
        let (hist, status_file) = (self.scratch.0.join("hist"), self.scratch.0.join("status"));
        let (last, before) = msgs.split_last().expect("a call carries a message");
        let wrote = std::fs::write(&hist, messages_json(before))
            .and_then(|()| std::fs::write(&status_file, ""));
        if let Err(e) = wrote {
            return die(format!("cannot write {}: {e}", self.scratch.0.display()));
        }
        let mut cmd = self.command(route, class, raw, &hist, &status_file);
        let mut child = match spawn(&mut cmd) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ask-local: cannot run {}: {e}", agentctl_run());
                return Err(Stop::Failed(String::new()));
            }
        };
        // Written from its own thread: the harness may fill its stderr pipe before it has read all of a large input.
        let feeder = child.stdin.take().map(|mut stdin| {
            let input = last.1.clone();
            std::thread::spawn(move || stdin.write_all(input.as_bytes()))
        });
        let ran = child
            .wait_with_output()
            .map_err(|e| Stop::Die(format!("cannot wait for agentctl-run: {e}")))?;
        feeder.map(|f| f.join());
        self.reply(&ran, route, raw, &status_file)
    }

    /// The command: agentctl-run's raw harness shaped by the environment it reads.
    fn command(
        &self,
        route: &str,
        class: Option<&str>,
        raw: bool,
        hist: &std::path::Path,
        status_file: &std::path::Path,
    ) -> Command {
        let mut cmd = Command::new(agentctl_run());
        cmd.args(["--role", "observe", "--route", route]);
        cmd.args(class.iter().flat_map(|c| ["--data-class", *c]));
        cmd.args(["--harness", "raw", "-p"]);
        CALLER_ENV.iter().for_each(|k| {
            cmd.env_remove(k);
        });
        cmd.env("AGENT_MAX_TOKENS", self.o.max_tokens.to_string())
            .env("AGENT_TEMPERATURE", TEMPERATURE)
            .env("RAW_TIMEOUT_S", self.o.timeout.to_string())
            .env("RAW_TAGS", &self.tags)
            .env("RAW_MESSAGES", hist)
            .env("RAW_RESPONSE_FORMAT", &self.format)
            .env("RAW_STATUS_FILE", status_file)
            .env("RAW_REPLY", if raw { "json" } else { "" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    /// What the harness answered: its text, or why the call failed.
    fn reply(
        &self,
        ran: &std::process::Output,
        route: &str,
        raw: bool,
        status_file: &std::path::Path,
    ) -> Result<String, Stop> {
        let code = ran.status.code().unwrap_or(1);
        let err = String::from_utf8_lossy(&ran.stderr).into_owned();
        let status = std::fs::read_to_string(status_file)
            .unwrap_or_default()
            .trim_end()
            .to_string();
        // Nothing was asked of the model: the route, the key or the request will not do (78, 69),
        // or the gateway turned away a call that carried no key.
        if matches!(code, 69 | 78) || (code != 0 && err.contains("route sent no key")) {
            return die(one_line(&err));
        }
        if code != 0 {
            for line in err.lines() {
                eprintln!(
                    "{}",
                    line.strip_prefix("agentctl-run: raw: ")
                        .map_or(line.to_string(), |r| format!("ask-local: {r}"))
                );
            }
            if err.contains("has no content") {
                eprintln!("ask-local: raise --max-tokens?");
            } else if route == self.o.route
                && !matches!(status.as_str(), "" | "000" | "200" | "401" | "403")
            {
                eprintln!("ask-local: if the route is down, check the workstation: systemctl --user status llama-server");
            }
            return Err(Stop::Failed(status));
        }
        let out = String::from_utf8_lossy(&ran.stdout).into_owned();
        if raw {
            say(&out);
            return Ok(String::new());
        }
        let content = out.trim_end_matches('\n').to_string();
        let valid = match self.o.format {
            Format::Text | Format::Schema => {
                self.o.format == Format::Text || json::parse(&content).is_some()
            }
            Format::Json => matches!(json::parse(&content), Some(Value::Obj(_))),
        };
        if !valid {
            eprintln!("ask-local: the model did not return valid JSON:\n{content}");
            return Err(Stop::Failed(status));
        }
        Ok(content)
    }

    /// The free route's call, when the local one did not answer: the route is resolved first (no
    /// tokens), so a missing overlay or key books nothing.
    fn fall_back(&self, msgs: &[Msg], status: &str) -> Result<String, Stop> {
        // Down or busy: no answer at all, a 429 or a 5xx. A refusal (401, 403), a bad request or an
        // empty answer would fail the same way on the free route, so those stay failures.
        if !(matches!(status, "000" | "429") || (status.len() == 3 && status.starts_with('5'))) {
            return Err(Stop::Failed(status.into()));
        }
        let mut probe = Command::new(agentctl_run());
        probe.args([
            "--explain",
            "--role",
            "observe",
            "--route",
            free::ROUTE,
            "--data-class",
            "public",
            "--harness",
            "raw",
            "-p",
        ]);
        probe
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let ran = spawn(&mut probe).and_then(|c| c.wait_with_output());
        match ran {
            Ok(r) if r.status.success() => {}
            Ok(r) => return die(one_line(&String::from_utf8_lossy(&r.stderr))),
            Err(e) => return die(format!("cannot run {}: {e}", agentctl_run())),
        }
        // Prose runs three or four bytes to a token, dense JSON or code about two, so bytes/2 plus
        // the reply cap over-estimates prose and holds for most input; the gateway route still
        // refuses a real overrun.
        let need = messages_json(msgs).len() as u64 / 2 + self.o.max_tokens;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if let Err(why) = free::admit(&free::ledger_path(), now, need) {
            eprintln!("ask-local: --free skipped, {why}");
            return Err(Stop::Failed(String::new()));
        }
        eprintln!(
            "ask-local: the local model did not answer, trying {} (--free: the input is public)",
            free::ROUTE
        );
        self.call(msgs, free::ROUTE, Some("public"), self.o.raw)
    }

    /// A REPL that keeps the conversation; `/reset` clears it. Only a failed start ends it.
    fn chat(&self, mut msgs: Vec<Msg>) -> Result<(), Stop> {
        let base = msgs.clone();
        eprintln!(
            "ask-local chat on route {}. Empty line or Ctrl-D quits, /reset clears the history.",
            self.o.route
        );
        let stdin = std::io::stdin();
        let tty = stdin.is_terminal();
        let mut input = stdin.lock();
        loop {
            if tty {
                eprint!("you> ");
            }
            let mut raw_line = Vec::new();
            if !matches!(input.read_until(b'\n', &mut raw_line), Ok(n) if n > 0) {
                break;
            }
            // A byte that is not UTF-8 reads as a replacement character, as `stdin()` does.
            let line = String::from_utf8_lossy(&raw_line)
                .trim_end_matches('\n')
                .to_string();
            if line.is_empty() {
                break;
            }
            if line == "/reset" {
                msgs = base.clone();
                eprintln!("(history cleared)");
                continue;
            }
            let mut turn = msgs.clone();
            turn.push(("user", line));
            match self.call(&turn, &self.o.route, None, false) {
                Ok(answer) => {
                    say(&format!("{answer}\n\n"));
                    turn.push(("assistant", answer));
                    msgs = turn;
                }
                Err(Stop::Failed(_)) => {}
                Err(stop) => return Err(stop),
            }
        }
        Ok(())
    }
}

/// `text` on stdout; a reader that closed early (`| head -1`) ends the write quietly, as SIGPIPE ended the bash.
fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Piped or file stdin, read whole with its trailing newlines dropped: an inherited socket or tty
/// would block until EOF.
fn piped_stdin() -> String {
    let Ok(fd) = std::os::fd::AsFd::as_fd(&std::io::stdin()).try_clone_to_owned() else {
        return String::new();
    };
    let file = std::fs::File::from(fd);
    let Ok(meta) = file.metadata() else {
        return String::new();
    };
    if !(meta.file_type().is_fifo() || meta.is_file()) {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = (&file).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes)
        .trim_end_matches('\n')
        .to_string()
}

fn run_with(args: &[String]) -> Result<(), Stop> {
    let Some(o) = parse(args)? else {
        print!("{LOCAL_USAGE_TEXT}");
        return Ok(());
    };
    let session = Session {
        format: response_format(&o)?,
        tags: tags(&var("AGENT_QUEUE_ITEM")),
        scratch: Scratch::new()?,
        o: &o,
    };
    let mut msgs: Vec<Msg> = Vec::new();
    if !o.system.is_empty() {
        msgs.push(("system", o.system.clone()));
    }
    if o.chat {
        if o.free {
            return die("--free works on one-shot calls, not --chat");
        }
        if !o.prompt.is_empty() {
            return die("--chat takes no prompt; type it at the prompt");
        }
        return session.chat(msgs);
    }
    let mut text = o.prompt.join(" ");
    let input = piped_stdin();
    if !input.is_empty() {
        text = if text.is_empty() {
            input
        } else {
            format!("{text}\n\n{input}")
        };
    }
    if text.is_empty() {
        return Err(Stop::Usage);
    }
    msgs.push(("user", text));
    let answer = match session.call(&msgs, &o.route, None, o.raw) {
        Err(Stop::Failed(status)) if o.free => session.fall_back(&msgs, &status)?,
        other => other?,
    };
    if !o.raw {
        say(&format!("{answer}\n"));
    }
    Ok(())
}

/// `ask-local [options] [prompt]`: the exit code.
pub fn cli(args: &[String]) -> i32 {
    match run_with(args) {
        Ok(()) => 0,
        Err(Stop::Die(msg)) => {
            eprintln!("ask-local: {msg}");
            2
        }
        Err(Stop::Usage) => {
            eprint!("{LOCAL_USAGE_TEXT}");
            2
        }
        Err(Stop::Failed(_)) => 1,
    }
}
