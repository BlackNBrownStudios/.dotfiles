//! `agent-core forge <verb>`: the forge reads and credentialed git of [`crate::forge_pr`], for bash.
//! Each verb prints what [`crate::forge_pr::call`] answers and exits with its code; `creds` runs its
//! command attached to this terminal, so a clone's progress and a prompt-free failure show live.

use crate::forge_pr::{call, creds_env, Sys};
use std::io::Write;

pub fn run(args: &[String]) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let sys = Sys::over(fleet_store::map_path());
    if let ["creds", cmd @ ..] = words.as_slice() {
        if let Some((prog, rest)) = cmd.split_first() {
            let mut c = std::process::Command::new(prog);
            c.args(rest).envs(creds_env(&sys));
            return match fleet_base::spawn(&mut c).and_then(|mut ch| ch.wait()) {
                Ok(st) => st.code().unwrap_or(1),
                Err(e) => {
                    eprintln!("agent-core: forge creds: {prog}: {e}");
                    127
                }
            };
        }
    }
    let r = call(&words, &sys);
    let _ = std::io::stdout().write_all(r.out.as_bytes());
    let _ = std::io::stderr().write_all(r.err.as_bytes());
    let _ = std::io::stdout().flush();
    r.code
}
