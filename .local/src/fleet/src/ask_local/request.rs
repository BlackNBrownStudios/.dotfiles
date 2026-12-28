//! One chat completion through agentctl-run's raw harness, which owns the route, the key, the
//! request and the error text (agent-run harnesses/raw.sh). The last message is the input; the
//! ones before it go in as history.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::json::{self, Value};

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

/// How an answer is checked before it prints.
pub enum Check {
    None,
    /// `--json`: a JSON object.
    Object,
    /// `--schema`: any JSON value, `false` included; the gateway holds it to the schema.
    Any,
}

/// Why a call gave no answer.
#[derive(Debug)]
pub enum Failed {
    /// Nothing was asked of the model (the route, the key or the request will not do); the reason
    /// is on stderr. Exit 2.
    Cannot,
    /// The call failed, with the HTTP status the harness wrote ("000" for no answer, empty when it
    /// wrote none); the reason is on stderr.
    Call(String),
}

/// What every call of one run shares.
pub struct Request<'a> {
    pub max_tokens: u64,
    pub timeout: &'a str,
    pub tags: String,
    pub response_format: String,
    pub check: Check,
    /// The route the caller asked for: a failure on it says where to look when the model is down.
    pub user_route: &'a str,
}

/// A file beside this run's others, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    /// A private (0700) dir under the temp dir, so the history it holds is no other user's to read
    /// and no name in it is a guessable path another user could plant a symlink at.
    fn new() -> std::io::Result<Temp> {
        use std::os::unix::fs::DirBuilderExt;
        let mut d = std::fs::DirBuilder::new();
        d.mode(0o700);
        for n in 0.. {
            let dir = std::env::temp_dir().join(format!("ask-local.{}.{n}", std::process::id()));
            match d.create(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                r => return r.map(|()| Temp(dir)),
            }
        }
        unreachable!()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `agentctl-run`, or the one `$AGENTCTL_RUN` names.
pub fn agentctl_run() -> String {
    crate::var_or("AGENTCTL_RUN", "agentctl-run")
}

impl Request<'_> {
    /// Prints the answer (or the whole response with `raw`).
    pub fn ask(
        &self,
        messages: &[Value],
        route: &str,
        class: Option<&str>,
        raw: bool,
    ) -> Result<(), Failed> {
        let out = self.invoke(messages, route, class, raw)?;
        if raw {
            print!("{out}");
            return Ok(());
        }
        println!("{}", self.checked(&out)?);
        Ok(())
    }

    /// The answer, checked, for the caller to print.
    pub fn answer(
        &self,
        messages: &[Value],
        route: &str,
        class: Option<&str>,
    ) -> Result<String, Failed> {
        let out = self.invoke(messages, route, class, false)?;
        self.checked(&out)
    }

    /// The answer with its trailing newlines gone, once it passes the check.
    fn checked(&self, out: &str) -> Result<String, Failed> {
        let content = out.trim_end_matches('\n');
        let ok = match self.check {
            Check::None => true,
            Check::Object => matches!(json::parse(content), Some(Value::Obj(_))),
            Check::Any => json::parse(content).is_some(),
        };
        if !ok {
            eprintln!("ask-local: the model did not return valid JSON:");
            eprintln!("{content}");
            return Err(Failed::Call("200".into()));
        }
        Ok(content.to_string())
    }

    /// The harness's stdout, or why there is none (said on stderr).
    fn invoke(
        &self,
        messages: &[Value],
        route: &str,
        class: Option<&str>,
        raw: bool,
    ) -> Result<String, Failed> {
        let Ok(tmp) = Temp::new() else {
            eprintln!(
                "ask-local: cannot make a temp dir in {}",
                std::env::temp_dir().display()
            );
            return Err(Failed::Cannot);
        };
        let (hist, status) = (tmp.0.join("hist"), tmp.0.join("status"));
        let (input, before) = messages
            .split_last()
            .map_or(("", &[][..]), |(l, b)| (l.str_at("content"), b));
        if std::fs::write(&hist, Value::Arr(before.to_vec()).to_json())
            .and_then(|()| std::fs::write(&status, ""))
            .is_err()
        {
            eprintln!("ask-local: cannot write {}", hist.display());
            return Err(Failed::Cannot);
        }
        let (rc, out, err) = self.harness(input, route, class, raw, &hist, &status);
        let code = std::fs::read_to_string(&status).unwrap_or_default();
        let code = code.trim_end_matches('\n');
        if rc == 69 || rc == 78 || (rc != 0 && err.contains("route sent no key")) {
            eprintln!("ask-local: {}", err.replace('\n', " "));
            return Err(Failed::Cannot);
        }
        if rc == 0 {
            return Ok(out);
        }
        for line in err.lines() {
            eprintln!(
                "{}",
                line.strip_prefix("agentctl-run: raw: ")
                    .map_or(line.to_string(), |l| format!("ask-local: {l}"))
            );
        }
        if err.contains("has no content") {
            eprintln!("ask-local: raise --max-tokens?");
        } else if route == self.user_route && !["", "000", "200", "401", "403"].contains(&code) {
            eprintln!("ask-local: if the route is down, check the workstation: systemctl --user status llama-server");
        }
        Err(Failed::Call(code.to_string()))
    }

    /// One run of `agentctl-run --role observe --route <route> --harness raw -p`: its exit, stdout
    /// and stderr. The temperature is llama-server's own default, which the call sent before it
    /// went through the raw harness.
    fn harness(
        &self,
        input: &str,
        route: &str,
        class: Option<&str>,
        raw: bool,
        hist: &std::path::Path,
        status: &std::path::Path,
    ) -> (i32, String, String) {
        let bin = agentctl_run();
        let mut cmd = Command::new(&bin);
        cmd.args(["--role", "observe", "--route", route]);
        if let Some(c) = class {
            cmd.args(["--data-class", c]);
        }
        cmd.args(["--harness", "raw", "-p"]);
        for k in CALLER_ENV {
            cmd.env_remove(k);
        }
        cmd.env("AGENT_MAX_TOKENS", self.max_tokens.to_string())
            .env("AGENT_TEMPERATURE", "0.8")
            .env("RAW_TIMEOUT_S", self.timeout)
            .env("RAW_TAGS", &self.tags)
            .env("RAW_MESSAGES", hist)
            .env("RAW_RESPONSE_FORMAT", &self.response_format)
            .env("RAW_STATUS_FILE", status)
            .env("RAW_REPLY", if raw { "json" } else { "" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = match crate::spawn(&mut cmd) {
            Ok(c) => c,
            Err(e) => {
                return (
                    127,
                    String::new(),
                    format!("ask-local: cannot run {bin}: {e}"),
                )
            }
        };
        // Written from a thread, so a harness that answers before it reads all of stdin cannot
        // block on a full pipe while this blocks on writing.
        let mut stdin = child.stdin.take();
        let input = input.to_string();
        let writer = std::thread::spawn(move || {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(input.as_bytes());
            }
        });
        let out = child.wait_with_output();
        let _ = writer.join();
        match out {
            Ok(o) => (
                crate::rc_of(o.status),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            ),
            Err(e) => (1, String::new(), format!("ask-local: {bin}: {e}")),
        }
    }
}
