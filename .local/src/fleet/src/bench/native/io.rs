//! What the native verbs share: a run's read cache, the clock, `say`, and a store op run in this process.

use crate::bench::stream::{self, Errs};
use crate::bench::{board, items, sources_read};
use fleet_base::clock;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A file's text, empty when it does not read.
pub fn text(p: &Path) -> String {
    crate::outcomes::read(p).unwrap_or_default()
}

/// One JSON line a value.
pub fn json_lines(vs: &[fleet_base::json::Value]) -> String {
    vs.iter().map(|v| v.to_json() + "\n").collect()
}

/// `$BENCH_NOW`, else the clock.
pub fn now() -> i64 {
    std::env::var("BENCH_NOW")
        .ok()
        .filter(|v| !v.is_empty())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(fleet_base::clock::now)
}

pub(super) use crate::bench::routes::say;

/// A count of seconds as it is, else what the clock reads.
pub fn epoch(s: &str) -> Option<i64> {
    match s.parse() {
        Ok(n) if s.bytes().all(|b| b.is_ascii_digit()) => Some(n),
        _ => clock::epoch_of(s),
    }
}

/// A `--since`, `--from` or `--to` time: a count of seconds as it is, else what the clock reads.
pub fn time_arg(s: &str) -> Option<i64> {
    let epoch = epoch(s);
    if epoch.is_none() {
        say(&format!("cannot read the time {s}"));
    }
    epoch
}

fn unique(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let tmp = std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    tmp.join(format!(
        "fleet-bench-{tag}.{}.{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

/// One run's read cache: `$BENCH_READ_CACHE` when a caller holds one open, else a directory of
/// this run's own, removed when it ends.
pub struct Cache {
    pub dir: PathBuf,
    own: bool,
    /// The day a chain count's one queue listing starts at: a `queue_view` read is cut from it.
    share: Option<String>,
}

impl Cache {
    pub fn open() -> Result<Cache, String> {
        if let Some(d) = std::env::var_os("BENCH_READ_CACHE").filter(|v| !v.is_empty()) {
            return Ok(Cache {
                dir: PathBuf::from(d),
                own: false,
                share: None,
            });
        }
        let dir = unique("reads");
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        Ok(Cache {
            dir,
            own: true,
            share: None,
        })
    }

    /// The cache a caller opened and passed by `--read-cache DIR`, inside a chain count with its
    /// shared day (`--share`, empty for none).
    pub fn at(dir: &str, share: &str) -> Cache {
        Cache {
            dir: PathBuf::from(dir),
            own: false,
            share: Some(share.to_string()).filter(|s| !s.is_empty()),
        }
    }

    /// The shared listing day, empty for none.
    pub fn share(&self) -> &str {
        self.share.as_deref().unwrap_or("")
    }

    /// The command's status and stdout, once a run under this cache. Inside a
    /// chain count a `queue_view` read is cut from the count's one listing; an item that fails the
    /// cut fails the read.
    pub fn read(&self, argv: &[String]) -> (i32, String) {
        let cut = self
            .share
            .as_deref()
            .and_then(|s| items::shared_cut(argv, s));
        let Some((listing, states, since)) = cut else {
            return sources_read::read_cached(Some(&self.dir), argv);
        };
        let line = items::listing_line(&listing);
        let (rc, text) = sources_read::read_keyed(&self.dir, &line, &listing);
        if rc != 0 {
            return (rc, text);
        }
        let cut = board::values_in(&text, "the queue")
            .map(|rows| items::queue_view(&rows, states, &since));
        match cut {
            Ok((kept, None)) => (0, kept.iter().map(|v| v.to_json() + "\n").collect()),
            Ok((_, Some(e))) | Err(e) => {
                say(&e);
                (1, String::new())
            }
        }
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        if self.own {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// A scratch file holding `bytes`, removed when it drops: the `<(...)` a store op's `--items FILE` took.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(bytes: &[u8]) -> Result<Temp, String> {
        let p = unique("in");
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        // exclusive and private: a path another user planted is refused, never followed
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)
            .and_then(|mut f| f.write_all(bytes))
            .map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Temp(p))
    }

    pub fn arg(&self) -> String {
        self.0.display().to_string()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The store op `args` names, run here with `input` on its stdin: its status and stdout. Its stderr is the
/// caller's.
pub fn store(args: &[String], input: &[u8]) -> (i32, String) {
    run_store(args, input, Errs::Shown)
}

/// `store` with the op's stderr dropped.
pub fn store_quiet(args: &[String], input: &[u8]) -> (i32, String) {
    run_store(args, input, Errs::Dropped)
}

fn run_store(args: &[String], input: &[u8], errs: Errs) -> (i32, String) {
    let r = stream::run(input, errs, || crate::bench::cli::run(args));
    (r.rc, String::from_utf8_lossy(&r.out).into_owned())
}

/// A command's stdout when it exits 0, its stdin and stderr closed.
pub fn command_ok(argv: &[&str]) -> Option<String> {
    let (prog, args) = argv.split_first()?;
    let out = fleet_base::output(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A command's stdout whatever its status, its stdin and stderr closed (bash `cmd 2>/dev/null </dev/null`).
pub fn command_any(argv: &[&str]) -> String {
    let Some((prog, args)) = argv.split_first() else {
        return String::new();
    };
    fleet_base::output(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default()
}

/// `s` as the argv words bash's unquoted `$VAR` gave.
pub fn words(s: &str) -> Vec<String> {
    sources_read::words(s)
}

/// A flag's text for a store op.
pub fn s(x: impl ToString) -> String {
    x.to_string()
}

pub(crate) use crate::bench::stream::out_text as out;
