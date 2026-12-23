//! The one push to Langfuse's API, through curl. The key goes in on stdin (`-K -`), never argv, where
//! any `ps` would show it.

use crate::ask::sys::{run, Opt};
use fleet_base::json::{self, Value};
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

/// Events per ingestion request.
pub const BATCH: usize = 100; // mechanism: one request's page, well under the endpoint's body limit
/// How much of an answer a failure repeats.
const SAID_CHARS: usize = 300; // mechanism: a log line, never a cut of what is sent
/// What curl's status reads as when it never got one, as its own `%{http_code}` does.
const NO_ANSWER: &str = "000";

/// A push that was not taken whole: the HTTP code of the first refusal, and the events that went.
#[derive(Debug, PartialEq)]
pub struct Failed {
    pub status: String,
    pub sent: usize,
}

/// Where the scores go, and the private directory a request's body and answer pass through.
pub struct Client {
    curl: String,
    url: String,
    login: String,
    work: PathBuf,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

impl Client {
    /// None when no private directory can be made.
    pub fn new(curl: String, url: String, key: &str) -> Option<Client> {
        let random = RandomState::new().build_hasher().finish();
        let work = std::env::temp_dir().join(format!("session-outcomes-lf.{random:016x}"));
        fs::DirBuilder::new().mode(0o700).create(&work).ok()?;
        let login = format!("user = \"{key}\"\n");
        Some(Client {
            curl,
            url,
            login,
            work,
        })
    }

    /// One request: its HTTP code, its answer and what curl said.
    fn ask(&self, args: &[&str], path: &str) -> (String, String, String) {
        let answer = self.work.join("answer");
        let _ = fs::remove_file(&answer);
        let (to, url) = (answer.display().to_string(), format!("{}{path}", self.url));
        let mut words = vec![self.curl.as_str(), "-sS", "-K", "-", "-o", &to];
        words.extend(["-w", "%{http_code}", "--max-time", "30"]);
        words.extend(args);
        words.push(&url);
        let opt = Opt {
            stdin: Some(&self.login),
            capture_err: true,
            ..Opt::default()
        };
        let got = run(&words, &opt);
        let status = match got.ok() {
            true => got.out.trim().to_string(),
            false => NO_ANSWER.to_string(),
        };
        let said = fs::read(&answer).unwrap_or_default();
        let said = String::from_utf8_lossy(&said).into_owned();
        (status, said, got.err)
    }

    /// Post the events in batches of `size`; how many Langfuse took. A batch answered with per-event
    /// errors (a 207) took the rest, so the next still goes: one bad event never stops the others. The
    /// caller's mark still holds, so the rejected event is retried and stays on stderr until its builder
    /// is fixed. A batch Langfuse did not answer stops the push there.
    pub fn ingest(&self, events: &[Value], size: usize) -> Result<usize, Failed> {
        let mut sent = 0;
        let mut refused = None;
        for (i, batch) in events.chunks(size).enumerate() {
            let (n, total) = (i + 1, batch.len());
            let body = Value::obj(vec![("batch", Value::Arr(batch.to_vec()))]);
            let file = self.work.join("body");
            let data = format!("@{}", file.display());
            let kind = "Content-Type: application/json";
            let (status, said, err) = match fs::write(&file, body.to_json()) {
                Ok(()) => self.ask(
                    &["-H", kind, "--data-binary", &data],
                    "/api/public/ingestion",
                ),
                Err(e) => (NO_ANSWER.to_string(), String::new(), e.to_string()),
            };
            // 207 is the normal answer: per-event results, any of which can be an error.
            let answer = json::parse(&said).filter(|a| matches!(a.at("errors"), Value::Arr(_)));
            let answer = answer.filter(|_| status == "200" || status == "207");
            let Some(answer) = answer else {
                eprintln!(
                    "langfuse: batch {n} failed (HTTP {status}): {}",
                    both(&said, &err)
                );
                return Err(Failed { status, sent });
            };
            let errors = answer.at("errors").items();
            sent += total.saturating_sub(errors.len());
            if let Some(first) = errors.first() {
                eprintln!(
                    "langfuse: batch {n}: {} of {total} event(s) rejected (HTTP {status}), first: {}",
                    errors.len(),
                    rejection(first)
                );
                refused.get_or_insert(status);
            }
        }
        match refused {
            None => Ok(sent),
            Some(status) => Err(Failed { status, sent }),
        }
    }

    /// Delete each score; how many were there. Any 2xx is a deletion (Langfuse answers 202, "Score
    /// deletion queued successfully"), 404 is one already gone, and any other code stops the push.
    pub fn delete(&self, ids: &[String]) -> Result<usize, String> {
        let mut deleted = 0;
        for id in ids {
            let (status, said, err) =
                self.ask(&["-X", "DELETE"], &format!("/api/public/scores/{id}"));
            if status.len() == 3 && status.starts_with('2') {
                deleted += 1;
            } else if status != "404" {
                eprintln!(
                    "langfuse: delete {id} failed (HTTP {status}): {}",
                    both(&said, &err)
                );
                return Err(status);
            }
        }
        Ok(deleted)
    }
}

/// What the server answered and what curl said, cut to a log line each.
fn both(said: &str, err: &str) -> String {
    let cut = |s: &str| json::head(s.trim(), SAID_CHARS).to_string();
    format!("{} {}", cut(said), cut(err)).trim().to_string()
}

/// A rejection's id, message and the field its schema check names (`error` is the issue list, sent as a
/// JSON string today).
pub(super) fn rejection(e: &Value) -> String {
    let issues = match e.at("error").as_str() {
        Some(s) => json::parse(s).unwrap_or(Value::Null),
        None => e.at("error").clone(),
    };
    let path = issues.items().first().map(|i| i.at("path").items());
    let field = path.filter(|p| !p.is_empty()).map_or("?".into(), |p| {
        p.iter().map(Value::text).collect::<Vec<_>>().join(".")
    });
    let word = |key: &str| match e.at(key).truthy() {
        true => e.at(key).text(),
        false => String::new(),
    };
    format!(
        "{} {} {}, field {field}",
        e.at("id").text(),
        word("status"),
        word("message")
    )
}
