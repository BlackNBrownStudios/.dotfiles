//! `agent-core prom <verb>`: the Prometheus reads `.local/lib/prom.sh`'s functions wrap, over
//! [`agent_core::prom`]. Endpoints come from `CC_PROM_URL` and `CC_VM_URL` (the lib passes its own),
//! else `~/.config/command-center/env`.
//!
//! - `q QUERY [EPOCH]`: an instant query's JSON from Prometheus
//! - `publish NAME`: the gauges on stdin, one JSON object a line, `{name, help, series}` with a
//!   `[labels, value]` pair a series, as the textfile NAME of this machine's node_exporter; exit 1,
//!   said, when it has no collector or a line is no gauge, and the last good file stays
//! - `dur SECONDS`: 45s, 36m, 2h28m, 3d4h; `-` for anything that is not a number (no newline)
//!
//! A query prints its JSON with no newline and exits 0, or prints nothing and exits 1 when the
//! endpoint is unset or did not answer success, as `_prom_get` did.

use std::io::Write;

use super::usage;
use agent_core::prom;
use fleet_base::promtext;

fn out(text: &str) -> i32 {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    0
}

fn answer(r: Result<String, prom::Unread>) -> i32 {
    r.map_or(1, |body| out(&body))
}

/// stdin's gauges published as `name`. A machine with no collector is an answer the caller reports,
/// never a silent success.
fn publish(name: &str) -> Result<(), String> {
    let text = std::io::read_to_string(std::io::stdin()).map_err(|e| format!("stdin: {e}"))?;
    let lines = promtext::from_json(&text)?;
    let dir = promtext::textfile_dir().ok_or("no textfile directory on this machine")?;
    let file = std::path::Path::new(&dir).join(name);
    agent_core::files::replace_mode(&file, lines.as_bytes(), 0o644)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// A bare file name the collector reads: a path would publish somewhere else.
fn textfile_name(name: &str) -> bool {
    name.len() > 5 && name.ends_with(".prom") && !name.starts_with('.') && !name.contains('/')
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["q", query] => answer(prom::q(query, None)),
        ["q", query, at] => answer(prom::q(query, Some(at))),
        ["publish", name] if textfile_name(name) => match publish(name) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("prom publish {name}: {why}");
                1
            }
        },
        ["dur", secs] => out(&agent_core::fmt::dur_text(secs)),
        [verb, ..] => usage(&format!("prom: unknown verb or wrong arguments '{verb}'")),
        [] => usage("prom: no verb"),
    }
}
