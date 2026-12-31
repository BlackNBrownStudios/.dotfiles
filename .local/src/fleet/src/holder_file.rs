//! One state file as the fleet lease holder has it, read over the one ssh path (`fleet-host-run`).
//! Only the holder's dispatch passes write the dispatch state (`candidates.jsonl`, `hosts.json`,
//! `row-state.json`); another machine keeps whatever it wrote when it last held the lease, or none.
//! hub-core's `dispatch_snapshot` and notes' board count both read the holder's copy through this.

use std::path::Path;

/// How long the hop to the holder may take before the read fails. measured: 0.13 to 0.22 s over
/// six reads of a 154 KB candidates.jsonl from razer-laptop (2026-12-30), so 10 s is far past p99
/// and only bounds a holder that answers the connect and then hangs.
const HOP_SECS: &str = "10";

/// The holder's shell: the file as a path under its own home (or absolute), its mtime in epoch
/// seconds on the first line (GNU stat, else BSD), then the body. Exit 2: no file there.
const HOLDER_SH: &str = r#"case $1 in /*) f=$1 ;; *) f=$HOME/$1 ;; esac; [ -r "$f" ] || exit 2; stat -c %Y "$f" 2>/dev/null || stat -f %m "$f" || exit 1; cat "$f""#;

/// The read of `local`, this machine's path to the file, on `holder`.
pub struct Hop {
    /// The command that prints the holder's mtime and then its body.
    pub argv: Vec<String>,
    /// The file as the human finds it: `<holder>:~/...`.
    pub source: String,
}

/// What the holder answered.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The file's mtime in epoch seconds, when it parsed, and its body.
    Body(Option<u64>, String),
    /// The holder has no such file.
    Missing,
    /// The read failed, in these words (they name the source).
    Failed(String),
}

/// The hop for `local`: a path under this machine's home goes as the same path under the holder's.
pub fn hop(holder: &str, local: &Path) -> Hop {
    let home = format!("{}/", agent_core::session::home().display());
    let full = local.to_string_lossy();
    let rel = full.strip_prefix(&home).unwrap_or(&full);
    let shown = if rel.starts_with('/') {
        rel.to_string()
    } else {
        format!("~/{rel}")
    };
    let deadline = format!("FLEET_SSH_DEADLINE={HOP_SECS}");
    let argv: [&str; 9] = [
        "env",
        &deadline,
        "fleet-host-run",
        holder,
        "sh",
        "-c",
        HOLDER_SH,
        "holder-file",
        rel,
    ];
    Hop {
        argv: argv.iter().map(|w| w.to_string()).collect(),
        source: format!("{holder}:{shown}"),
    }
}

/// The hop's exit `code` and stdout `out`, read.
pub fn answer(h: &Hop, code: i32, out: &str) -> Answer {
    match code {
        0 => {
            let (stamp, text) = out.split_once('\n').unwrap_or((out, ""));
            Answer::Body(stamp.trim().parse().ok(), text.to_string())
        }
        2 => Answer::Missing,
        c => Answer::Failed(format!(
            "{}: the read on the lease holder exited {c}",
            h.source
        )),
    }
}

/// Run the hop here and read its answer; a hop that cannot start is [`Answer::Failed`].
pub fn read(holder: &str, local: &Path) -> (Hop, Answer) {
    let h = hop(holder, local);
    let out = fleet_base::output(
        std::process::Command::new(&h.argv[0])
            .args(&h.argv[1..])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let a = match out {
        Ok(o) => answer(
            &h,
            o.status.code().unwrap_or(-1),
            &String::from_utf8_lossy(&o.stdout),
        ),
        Err(e) => Answer::Failed(format!("{}: {e}", h.source)),
    };
    (h, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_under_home_goes_as_a_path_under_the_holders_home_and_its_answer_is_read() {
        let local =
            agent_core::session::home().join(".local/state/agentctl/dispatch/row-state.json");
        let h = hop("razer-laptop", &local);
        assert_eq!(
            h.source,
            "razer-laptop:~/.local/state/agentctl/dispatch/row-state.json"
        );
        assert_eq!(&h.argv[2..4], ["fleet-host-run", "razer-laptop"]);
        assert_eq!(
            h.argv.last().unwrap(),
            ".local/state/agentctl/dispatch/row-state.json"
        );
        assert_eq!(
            answer(&h, 0, "1798656966\n{}\n"),
            Answer::Body(Some(1_798_656_966), "{}\n".into())
        );
        assert_eq!(answer(&h, 2, ""), Answer::Missing);
        let Answer::Failed(e) = answer(&h, 255, "") else {
            panic!("255 is a failed read")
        };
        assert!(
            e.starts_with("razer-laptop:~/") && e.contains("exited 255"),
            "{e}"
        );
    }
}
