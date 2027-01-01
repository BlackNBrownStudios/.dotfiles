//! rbw-put <folder> <name>: create one rbw entry from stdin, with no tty needed.
//!
//! stdin: the secret on line 1, then optionally a blank line and the notes. rbw keeps line 1 as the
//! password, so a multi-line key file does not fit: store it as notes some other way.
//! rbw add opens $EDITOR and keeps what it leaves; piped into rbw add from an agent shell it hung
//! (2026-12-15 UTC), so this tool runs rbw add under util-linux script(1) and acts as its own editor.
//! Refuses an entry that already exists, and reads the password back after the sync.
//! Callers by name: the private vendor-accounts and store-console skills.

use agent_core::conf::shell_quote;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fail(msg: &str) -> i32 {
    eprintln!("rbw-put: {msg}");
    1
}

fn usage() -> i32 {
    eprintln!("usage: rbw-put <folder> <name> < entry");
    2
}

/// The editor rbw add calls, with the one file it edits: it writes the entry read from stdin there.
fn edit(src: &str, args: &[String]) -> i32 {
    match args {
        [file] if Path::new(file).is_file() => match std::fs::copy(src, file) {
            Ok(_) => 0,
            Err(e) => fail(&format!("copy {src} to {file}: {e}")),
        },
        _ => {
            eprintln!("rbw-put: RBW_PUT_SRC is set outside rbw add");
            2
        }
    }
}

/// A file only this user can read, removed when dropped.
struct Private(PathBuf);

impl Private {
    fn new(body: &[u8]) -> std::io::Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!("rbw-put.{}.{nanos}", std::process::id()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)?;
        let me = Private(p);
        f.write_all(body)?;
        Ok(me)
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `$(cmd)`: its stdout with the trailing newlines cut when it exits 0, stderr passed through.
fn read_out(cmd: &mut Command) -> Option<String> {
    let o = fleet_base::output(cmd.stdin(Stdio::null()).stderr(Stdio::inherit())).ok()?;
    o.status.success().then(|| {
        String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

pub fn main(args: &[String]) -> i32 {
    if let Some(src) = crate::env_set("RBW_PUT_SRC") {
        return edit(&src, args);
    }
    let [folder, name] = args else {
        return usage();
    };
    if std::io::stdin().is_terminal() {
        return usage();
    }
    let mut body = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut body) {
        return fail(&format!("read stdin: {e}"));
    }
    let first = body.split(|b| *b == b'\n').next().unwrap_or(&[]);
    let secret = String::from_utf8_lossy(first).into_owned();
    if secret.is_empty() {
        return fail("line 1 (the secret) is empty");
    }

    let Some(listing) = read_out(Command::new("rbw").args(["list", "--fields", "folder,name"]))
    else {
        return fail("rbw list failed; is the vault unlocked?");
    };
    let entry = format!("{folder}\t{name}");
    if listing.lines().any(|l| l == entry) {
        return fail(&format!(
            "{folder}/{name} already exists; rbw edit it instead"
        ));
    }

    let src = match Private::new(&body) {
        Ok(s) => s,
        Err(e) => return fail(&format!("temp file: {e}")),
    };
    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return fail(&format!("cannot find this binary: {e}")),
    };
    let add = format!(
        "rbw add --folder {} {}",
        shell_quote(folder),
        shell_quote(name)
    );
    let (rc, out) = crate::joined(
        Command::new("script")
            .args(["-qec", &add, "/dev/null"])
            .env("RBW_PUT_SRC", &src.0)
            .env("EDITOR", &me)
            .env("VISUAL", &me),
    );
    if rc != 0 {
        return fail(&format!("rbw add failed: {out}"));
    }
    if fleet_base::status(Command::new("rbw").arg("sync").stdin(Stdio::null()))
        .map_or(true, |s| !s.success())
    {
        return fail(&format!(
            "{folder}/{name} added but rbw sync failed; run rbw sync"
        ));
    }
    let back = read_out(Command::new("rbw").args(["get", "--folder", folder, name]));
    if back.as_deref() != Some(secret.trim_end_matches('\n')) {
        return fail(&format!(
            "read-back of {folder}/{name} differs from stdin line 1"
        ));
    }
    println!("rbw-put: saved {folder}/{name}");
    0
}
