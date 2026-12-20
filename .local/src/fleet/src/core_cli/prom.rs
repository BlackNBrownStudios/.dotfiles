//! `agent-core prom <verb>`: the Prometheus reads `.local/lib/prom.sh`'s functions wrap, over
//! [`agent_core::prom`]. Endpoints come from `CC_PROM_URL` and `CC_VM_URL` (the lib passes its own),
//! else `~/.config/command-center/env`.
//!
//! - `q QUERY [EPOCH]`: an instant query's JSON from Prometheus
//! - `vm QUERY [EPOCH]`: the same from VictoriaMetrics
//! - `range QUERY START END STEP`: a range query's JSON
//! - `dur SECONDS`: 45s, 36m, 2h28m, 3d4h; `-` for anything that is not a number (no newline)
//! - `label-re JSON`: a JSON list of label values as one `=~` alternation; nothing for bad JSON
//!
//! A query prints its JSON with no newline and exits 0, or prints nothing and exits 1 when the
//! endpoint is unset or did not answer success, as `_prom_get` did.

use std::io::Write;

use super::usage;
use agent_core::prom;

fn out(text: &str) -> i32 {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    0
}

fn answer(r: Result<String, prom::Unread>) -> i32 {
    r.map_or(1, |body| out(&body))
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["q", query] => answer(prom::q(query, None)),
        ["q", query, at] => answer(prom::q(query, Some(at))),
        ["vm", query] => answer(prom::vm(query, None)),
        ["vm", query, at] => answer(prom::vm(query, Some(at))),
        ["range", query, start, end, step] => answer(prom::range(query, start, end, step)),
        ["dur", secs] => out(&agent_core::fmt::dur_text(secs)),
        ["label-re", json] => prom::label_re(json).map_or(0, |re| out(&format!("{re}\n"))),
        [verb, ..] => usage(&format!("prom: unknown verb or wrong arguments '{verb}'")),
        [] => usage("prom: no verb"),
    }
}
