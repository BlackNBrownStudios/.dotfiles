//! Our Forgejo, read at its health endpoint (IETF health+json) at a path on each host `fleet-forge
//! hosts` lists, at once so two dead hosts cost one timeout. No -f: Forgejo answers fail with HTTP
//! 424, so the body is read on any status. pass (and the health+json aliases ok, up) is clear, warn
//! is minor, and fail, on any code, is critical. Any other answer is critical only as a 5xx (a proxy
//! in front of a dead Forgejo); otherwise (a redirect, an Access 403, a moved endpoint's 404 or a
//! 429, with or without some other status string) it proves nothing about Forgejo, so it is
//! unreadable, never an outage. A host that does not answer is major when no host answered; while
//! another name answers it is minor (pages normal), since it may be only this machine's path (one
//! name is tailnet-only) but users of that name are cut off too.

use fleet_base::json::{self, Value};
use std::path::Path;

/// What one host said.
#[derive(Debug, PartialEq)]
enum Heard {
    /// curl got no answer.
    Silent,
    Clear,
    /// An answer with no health status that proves nothing.
    Unread,
    /// The status shown and its impact.
    Hit(String, &'static str),
}

/// One host's answer: its HTTP code and body, judged.
fn judge(code: &str, body: &str) -> Heard {
    let st = json::parse(body)
        .and_then(|v| v.get("status").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    match st.as_str() {
        "pass" | "ok" | "up" => Heard::Clear,
        "warn" => Heard::Hit(st, "minor"),
        "fail" => Heard::Hit(st, "critical"),
        _ if code.starts_with('5') => {
            let shown = if st.is_empty() {
                format!("HTTP {code}")
            } else {
                format!("HTTP {code} {st}")
            };
            Heard::Hit(shown, "critical")
        }
        _ => Heard::Unread,
    }
}

fn read(host: &str, path: &str, file: &Path) -> Heard {
    let _ = std::fs::remove_file(file);
    let (rc, code) = fleet_base::code_and_out(std::process::Command::new("curl").args([
        "-s",
        "-m",
        "10", // mechanism: one dead host costs this, the reads run at once
        "--retry",
        "1", // mechanism: one retry rides out a blip without stretching the read
        "--retry-all-errors",
        "--retry-delay",
        "2", // mechanism: our own host, no rate window to wait out
        "-o",
        &file.to_string_lossy(),
        "-w",
        "%{http_code}",
        &format!("https://{host}{path}"),
    ]));
    if rc != 0 {
        return Heard::Silent;
    }
    let body = std::fs::read(file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let heard = judge(&code, &body);
    if heard == Heard::Unread {
        eprintln!("provider-status: Forgejo {host} answered HTTP {code} with no health status");
    }
    heard
}

fn hit(name: String, impact: &str, url: String) -> Value {
    Value::obj(vec![
        ("name", Value::Str(name)),
        ("impact", Value::Str(impact.into())),
        ("components", Value::Arr(Vec::new())),
        ("shortlink", Value::Str(url)),
    ])
}

/// The incidents array across `hosts` (whitespace-separated); Err(1) when none is open and a host
/// was unreadable.
pub fn incidents(path: &str, hosts: &str, tmp: &Path) -> Result<String, i32> {
    let hosts: Vec<&str> = hosts.split_whitespace().collect();
    let heard: Vec<Heard> = std::thread::scope(|s| {
        let reads: Vec<_> = hosts
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let file = tmp.join(format!("forge{}", i + 1));
                s.spawn(move || read(h, path, &file))
            })
            .collect();
        reads
            .into_iter()
            .map(|t| t.join().unwrap_or(Heard::Silent))
            .collect()
    });
    match collect(&hosts, &heard, path) {
        (hits, true) if hits == "[]" => Err(1),
        (hits, _) => Ok(hits),
    }
}

/// The hits as one array, in the order the bash globbed its files (forge1, forge10, forge2 ...),
/// and whether a host was unreadable.
fn collect(hosts: &[&str], heard: &[Heard], path: &str) -> (String, bool) {
    let answered = heard.iter().any(|h| *h != Heard::Silent);
    let (silent, impact) = if answered {
        ("no answer, another name answers", "minor")
    } else {
        ("no answer", "major")
    };
    let mut order: Vec<usize> = (0..hosts.len()).collect();
    order.sort_by_key(|i| (i + 1).to_string());
    let mut hits = Vec::new();
    for i in order {
        let (h, url) = (hosts[i], format!("https://{}{path}", hosts[i]));
        match &heard[i] {
            Heard::Silent => hits.push(hit(format!("{h} health: {silent}"), impact, url)),
            Heard::Hit(st, imp) => hits.push(hit(format!("{h} health: {st}"), imp, url)),
            Heard::Clear | Heard::Unread => {}
        }
    }
    let unread = heard.contains(&Heard::Unread);
    (Value::Arr(hits).to_json(), unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_health_answer_is_judged_by_its_status_then_its_code() {
        assert_eq!(judge("200", r#"{"status":"ok"}"#), Heard::Clear);
        assert_eq!(
            judge("200", r#"{"status":"warn"}"#),
            Heard::Hit("warn".into(), "minor")
        );
        assert_eq!(
            judge("424", r#"{"status":"fail"}"#),
            Heard::Hit("fail".into(), "critical")
        );
        assert_eq!(
            judge("502", "<html>Bad Gateway</html>"),
            Heard::Hit("HTTP 502".into(), "critical")
        );
        assert_eq!(
            judge("503", r#"{"status":"down"}"#),
            Heard::Hit("HTTP 503 down".into(), "critical")
        );
        for code in ["200", "302", "403", "404", "429"] {
            assert_eq!(judge(code, "<html>Sign in</html>"), Heard::Unread);
        }
        assert_eq!(judge("404", r#"{"status":"error"}"#), Heard::Unread);
    }

    #[test]
    fn a_silent_host_is_major_alone_and_minor_beside_one_that_answers() {
        let (hits, unread) = collect(&["a.test", "b.test"], &[Heard::Silent, Heard::Clear], "/h");
        assert_eq!(
            hits,
            r#"[{"name":"a.test health: no answer, another name answers","impact":"minor","components":[],"shortlink":"https://a.test/h"}]"#
        );
        assert!(!unread);
        let (hits, _) = collect(&["a.test", "b.test"], &[Heard::Silent, Heard::Silent], "/h");
        assert!(hits.contains("a.test health: no answer\",\"impact\":\"major"));
        assert!(hits.contains("b.test health: no answer\",\"impact\":\"major"));
        let (hits, unread) = collect(&["a.test"], &[Heard::Unread], "/h");
        assert_eq!((hits.as_str(), unread), ("[]", true));
    }
}
