//! raw: no agent harness at all, a plain command or one chat call against a route's model.
//!
//! The other harnesses wrap an agent CLI that owns a tool loop; this one owns nothing. Consumers
//! that speak OpenAI-compatible HTTP read the LLM_* names the route sets, and `-p [input]` is one
//! chat call to the route's model: the conf's PROMPT file as the system message, the input as the
//! user message, MODEL (else the route's), MAX_TOKENS and TEMPERATURE from the conf. A named call
//! gets the same calls.jsonl record as a claude one.
//!
//! A caller with no conf (ask-local) shapes one call with environment, all optional:
//!   RAW_MESSAGES         a file holding a JSON array of earlier chat messages; the input is appended
//!   RAW_RESPONSE_FORMAT  the request's response_format, as a JSON object
//!   RAW_TAGS             sent as the x-litellm-tags header
//!   RAW_TIMEOUT_S        the curl --max-time (240)
//!   RAW_STATUS_FILE      the HTTP status of the call is written here (000: no answer at all)
//!   RAW_REPLY=json       print the whole response object instead of the reply text
//!
//! It always supports a role (contract rule 3): it grants no tools at all, so every denial a role
//! could express already holds.

use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;

use super::{made, named, recorded, replace};
use crate::run::{env::CallEnv, Call};
use fleet_base::json::{self, Value};

pub(super) fn exec(call: &Call) -> i32 {
    let args = &call.args;
    let llm = |k: &str| call.env.get(k);
    if args.first().map(String::as_str) == Some("--print-env") {
        // The key is emitted even when empty: a consumer holding a stale one must have it cleared.
        for k in ["LLM_BASE_URL", "LLM_MODEL", "LLM_API_KEY"] {
            println!("export {k}={}", agent_core::conf::shell_quote(&llm(k)));
        }
        return 0;
    }
    if call.explain {
        let or_unset = |k: &str| match llm(k) {
            v if v.is_empty() => "<unset>".to_string(),
            v => v,
        };
        let key = if llm("LLM_API_KEY").is_empty() {
            "<unset>"
        } else {
            "<redacted>"
        };
        println!("harness:     raw (no tools; the route decides the endpoint)");
        println!(
            "env set:     LLM_BASE_URL={} LLM_MODEL={} LLM_API_KEY={key}",
            or_unset("LLM_BASE_URL"),
            or_unset("LLM_MODEL")
        );
        return 0;
    }
    // A leading `--` ends agentctl-run's flags, as bash's exec builtin read it.
    let args = args.strip_prefix(&["--".to_string()]).unwrap_or(args);
    match args.first().map(String::as_str) {
        Some("-p" | "--print") => print(call, args.get(1).map_or("", String::as_str)),
        None => {
            eprintln!("agentctl-run: raw: nothing to run. Pass a command, or --print-env.");
            fleet_base::EX_USAGE
        }
        Some(program) => {
            let mut cmd = call.env.command(program);
            cmd.args(&args[1..]);
            replace(cmd)
        }
    }
}

/// The model of a -p call: the conf's MODEL pins it, as it does for claude, else the route's.
fn model(env: &CallEnv) -> String {
    env.filled("AGENTCTL_MODEL")
        .unwrap_or_else(|| env.get("LLM_MODEL"))
}

/// The -p call. A failed call (no reply, an error object, empty content) exits non-zero, so a
/// caller can fail instead of writing nothing.
fn print(call: &Call, input: &str) -> i32 {
    let model = model(&call.env);
    if named(call) {
        return recorded(made(call, "raw", model.clone()), || {
            chat(call, input, &model)
        });
    }
    let (rc, resp) = chat(call, input, &model);
    if call.env.get("RAW_REPLY") == "json" {
        print!("{resp}");
    } else if let Some(v) = json::parse(&resp) {
        let c = v
            .at("choices")
            .items()
            .first()
            .map(|c| c.dig(&["message", "content"]).clone());
        if let Some(c) = c.filter(Value::truthy) {
            println!("{}", c.text());
        }
    }
    rc
}

/// A dir removed when the call ends.
struct Scratch(PathBuf);

impl Scratch {
    /// A fresh 0700 dir holding `body` at 0600, as mktemp -d made it: the prompt is no one else's to read.
    fn with_body(body: &str) -> std::io::Result<Scratch> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let dir = Scratch(std::env::temp_dir().join(format!(
            "agentctl-raw.{}.{}",
            std::process::id(),
            fleet_base::clock::nanos()
        )));
        std::fs::DirBuilder::new().mode(0o700).create(&dir.0)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.0.join("body"))?
            .write_all(body.as_bytes())?;
        Ok(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The request body, or None when RAW_MESSAGES or RAW_RESPONSE_FORMAT is not JSON.
fn body(env: &CallEnv, input: &str, system: &str, model: &str) -> Option<String> {
    let num = |k: &str, d: &str| json::tonumber(&env.filled(k).unwrap_or_else(|| d.into()));
    let mut b = Value::obj(vec![
        ("model", Value::Str(model.into())),
        ("temperature", num("AGENT_TEMPERATURE", "0")?),
        ("max_tokens", num("AGENT_MAX_TOKENS", "1024")?),
        ("stream", Value::Bool(false)),
    ]);
    if let Some(rf) = env.filled("RAW_RESPONSE_FORMAT") {
        let rf = json::parse(&rf)?;
        if rf.truthy() {
            b.put("response_format", rf);
        }
    }
    let mut messages = Vec::new();
    if !system.is_empty() {
        messages.push(Value::obj(vec![
            ("role", Value::Str("system".into())),
            ("content", Value::Str(system.into())),
        ]));
    }
    if let Some(f) = env.filled("RAW_MESSAGES") {
        let text = std::fs::read_to_string(f).ok()?;
        if !text.trim().is_empty() {
            messages.extend(json::parse(&text)?.items().iter().cloned());
        }
    }
    messages.push(Value::obj(vec![
        ("role", Value::Str("user".into())),
        ("content", Value::Str(input.into())),
    ]));
    b.put("messages", Value::Arr(messages));
    Some(b.to_json())
}

/// One chat call: the exit and the response JSON (what stdout would carry).
fn chat(call: &Call, input: &str, model: &str) -> (i32, String) {
    let env = &call.env;
    let (base, key, body) = match request(call, input, model) {
        Ok(r) => r,
        Err(rc) => return (rc, String::new()),
    };
    let Ok(dir) = Scratch::with_body(&body) else {
        return (1, String::new());
    };
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let (rc, code, err) = post(env, &url, &key, &dir.0);
    let code = if code.is_empty() {
        "000".to_string()
    } else {
        code
    };
    if let Some(f) = env.filled("RAW_STATUS_FILE") {
        let f = std::path::Path::new(&f);
        agent_core::files::report_write(f, std::fs::write(f, format!("{code}\n")));
    }
    if code == "000" {
        eprintln!(
            "agentctl-run: raw: no answer from {url}: {}",
            err.replace('\n', " ")
        );
        return (rc.max(1), String::new());
    }
    let resp = std::fs::read_to_string(dir.0.join("out")).unwrap_or_default();
    let whole = env.get("RAW_REPLY") == "json";
    reply(&code, resp.trim_end_matches('\n'), &key, model, whole)
}

/// The refusal for route `route` setting no base URL.
fn refusal_no_base_url(route: &str) -> String {
    format!("agentctl-run: raw: route '{route}' set no LLM_BASE_URL")
}

/// The route's base URL, its key and the request body, or the exit a refusal takes.
fn request(call: &Call, input: &str, model: &str) -> Result<(String, String, String), i32> {
    let env = &call.env;
    let base = env.get("LLM_BASE_URL");
    if base.is_empty() {
        eprintln!("{}", refusal_no_base_url(&call.route.name));
        return Err(69);
    }
    let key = env.get("LLM_API_KEY");
    // In a curl config line a quote or backslash would be parsed, and a newline would end the line.
    if key.contains(['"', '\\', '\n']) {
        eprintln!("agentctl-run: raw: the key has a quote, backslash or newline");
        return Err(78);
    }
    let messages = env.get("RAW_MESSAGES");
    if !messages.is_empty() && std::fs::File::open(&messages).is_err() {
        eprintln!("agentctl-run: raw: cannot read RAW_MESSAGES {messages}");
        return Err(78);
    }
    // The PROMPT file is the system message, unless its caller rendered it into the input.
    let mut system = String::new();
    let prompt = env.get("AGENT_PROMPT");
    if !prompt.is_empty() && env.get("AGENT_PROMPT_RENDERED").is_empty() {
        let b = crate::run::agent::expanded(&prompt).map_err(|e| {
            eprintln!("agentctl-run: {e}");
            78
        })?;
        system = String::from_utf8_lossy(&b).into_owned();
    }
    let Some(body) = body(env, input, &system, model) else {
        eprintln!("agentctl-run: raw: RAW_MESSAGES or RAW_RESPONSE_FORMAT is not JSON");
        return Err(78);
    };
    Ok((base, key, body))
}

/// curl the body in `dir` to `url`, the reply into `dir`/out: the exit, the HTTP code and stderr.
/// The input goes through a file, never argv (a changelog outgrew ARG_MAX once, #264), and the key
/// goes to curl as a config line on stdin, never argv, where any `ps` would show it.
fn post(env: &CallEnv, url: &str, key: &str, dir: &std::path::Path) -> (i32, String, String) {
    let mut cmd = env.command("curl");
    if !key.is_empty() {
        cmd.args(["-K", "-"]);
    }
    cmd.args([
        "-sS",
        "--max-time",
        &env.filled("RAW_TIMEOUT_S").unwrap_or_else(|| "240".into()),
        "-o",
    ])
    .arg(dir.join("out"))
    .args(["-w", "%{http_code}", "-H", "Content-Type: application/json"]);
    if let Some(tags) = env.filled("RAW_TAGS") {
        cmd.args(["-H", &format!("x-litellm-tags: {tags}")]);
    }
    cmd.arg("--data-binary")
        .arg(format!("@{}", dir.join("body").display()))
        .arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match fleet_base::spawn(&mut cmd) {
        Ok(c) => c,
        Err(e) => return (127, String::new(), e.to_string()),
    };
    if let Some(mut i) = child.stdin.take() {
        if !key.is_empty() {
            let _ = writeln!(i, "header = \"Authorization: Bearer {key}\"");
        }
    }
    match child.wait_with_output() {
        Ok(o) => (
            crate::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (1, String::new(), e.to_string()),
    }
}

/// An answered call's exit and printed response: a refused or failed call, or one with no content,
/// exits 1 and says why, naming `model`. `whole` takes an empty answer as it is (RAW_REPLY=json
/// hands the whole response over).
fn reply(code: &str, resp: &str, key: &str, model: &str, whole: bool) -> (i32, String) {
    let printed = format!("{resp}\n");
    let v = json::parse(resp);
    let error = v.as_ref().is_some_and(|v| v.at("error").truthy());
    if code != "200" || error {
        let msg = v
            .as_ref()
            .and_then(|v| {
                [v.dig(&["error", "message"]), v.at("detail"), v.at("error")]
                    .into_iter()
                    .find(|m| m.truthy())
                    .map(|m| m.as_str().map_or_else(|| m.to_json(), str::to_string))
            })
            .map(|m| m.chars().take(600).collect::<String>())
            .unwrap_or_else(|| {
                String::from_utf8_lossy(&resp.as_bytes()[..resp.len().min(300)]).into_owned()
            });
        if matches!(code, "401" | "403") {
            let what = if key.is_empty() {
                "call, and the route sent no key"
            } else {
                "key"
            };
            eprintln!("agentctl-run: raw: the gateway refused the {what} ({code}): {msg}");
        } else {
            let model = if model.is_empty() { "the model" } else { model };
            eprintln!("agentctl-run: raw: {model} failed ({code}): {msg}");
        }
        return (1, printed);
    }
    if whole {
        return (0, printed);
    }
    let choice = v
        .as_ref()
        .and_then(|v| v.at("choices").items().first().cloned())
        .unwrap_or(Value::Null);
    let content = choice.dig(&["message", "content"]);
    if !content.truthy() || content.as_str() == Some("") {
        let finish = choice
            .at("finish_reason")
            .as_str()
            .unwrap_or("none")
            .to_string();
        eprintln!("agentctl-run: raw: the reply has no content ({model}, finish_reason {finish})");
        return (1, printed);
    }
    (0, printed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_scratch_dir_and_body_are_owner_only() {
        let dir = Scratch::with_body("secret").unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.0), 0o700);
        assert_eq!(mode(&dir.0.join("body")), 0o600);
        assert_eq!(
            std::fs::read_to_string(dir.0.join("body")).unwrap(),
            "secret"
        );
    }

    #[test]
    fn the_no_base_url_refusal_names_the_route() {
        let m = refusal_no_base_url("no-url-route");
        assert!(m.contains("route 'no-url-route'"), "{m}");
    }

    #[test]
    fn the_body_has_the_system_message_then_the_user_turn() {
        let env = CallEnv::default();
        let b = json::parse(&body(&env, "hi", "sys", "m-1").unwrap()).unwrap();
        let m = b.at("messages").items();
        assert_eq!(b.str_at("model"), "m-1");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].str_at("role"), "system");
        assert_eq!(m[1].str_at("content"), "hi");
        assert_eq!(b.at("max_tokens").as_f64(), Some(1024.0));
        let b = json::parse(&body(&env, "hi", "", "m-1").unwrap()).unwrap();
        assert_eq!(b.at("messages").items().len(), 1);
    }

    #[test]
    fn the_conf_s_model_and_limits_win_over_the_route_s() {
        let mut env = CallEnv::default();
        env.set("LLM_MODEL", "route-model");
        env.set("AGENTCTL_MODEL", "");
        assert_eq!(model(&env), "route-model");
        env.set("AGENTCTL_MODEL", "conf-model");
        assert_eq!(model(&env), "conf-model");
        env.set("AGENT_MAX_TOKENS", "64");
        let b = json::parse(&body(&env, "hi", "", "m").unwrap()).unwrap();
        assert_eq!(b.at("max_tokens").as_f64(), Some(64.0));
    }
}
