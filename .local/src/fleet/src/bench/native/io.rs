//! What the native verbs share with each other and with the bash they replace: a run's read cache
//! (core.sh `with_reads`), the clock, `say`, and a call of this binary's own `store` ops (core.sh
//! `bench_store`).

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

/// core.sh `now`: `$BENCH_NOW`, else the clock.
pub fn now() -> i64 {
    std::env::var("BENCH_NOW")
        .ok()
        .filter(|v| !v.is_empty())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        })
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
/// this run's own, removed when it ends (core.sh `with_reads`).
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

    /// core.sh `bench_read`: the command's status and stdout, once a run under this cache. Inside a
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

/// core.sh `bench_store`: this binary's `store <args>`, `input` on its stdin; its status and stdout.
/// Its stderr is this process's. A binary that cannot run itself is status 127.
pub fn store(args: &[String], input: &[u8]) -> (i32, String) {
    run_store(args, input, Stdio::inherit())
}

/// `store` with the op's stderr dropped (`2>/dev/null` in the bash that called it).
pub fn store_quiet(args: &[String], input: &[u8]) -> (i32, String) {
    run_store(args, input, Stdio::null())
}

/// What `argv` printed given `input` on stdin (a temp file, so no pipe can deadlock), None when it
/// could not run or failed.
pub fn pipe(argv: &[&str], input: &[u8]) -> Option<String> {
    let t = Temp::new(input).ok()?;
    let file = fs::File::open(&t.0).ok()?;
    let out = fleet_base::output(
        Command::new(argv.first()?)
            .args(&argv[1..])
            .stdin(Stdio::from(file)),
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_store(args: &[String], input: &[u8], err: Stdio) -> (i32, String) {
    let Ok(exe) = fleet_base::checkout::own_exe() else {
        return (127, String::new());
    };
    let Ok(stdin) = Temp::new(input).and_then(|t| {
        fs::File::open(&t.0)
            .map(|f| (t, f))
            .map_err(|e| e.to_string())
    }) else {
        return (127, String::new());
    };
    let (_keep, file) = stdin;
    match fleet_base::output(
        Command::new(exe)
            .arg("store")
            .args(args)
            .stdin(Stdio::from(file))
            .stderr(err),
    ) {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    }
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

/// The stdout a verb prints, written whole: a closed pipe is no error.
pub fn out(text: &str) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    let _ = o.flush();
}
