//! `fleet-bench board [--json] [--vs FILE] [--oldest N] | --tree`: the board-cleanup report (that
//! skill's steps 2 and 8): per board, its open agent-lane rows by category, the fleet lines room and
//! chain own (read from them, never counted here), and the oldest rows left; `--vs` reads an earlier
//! `--json` and prints before against after; `--tree` lists every open row of both lanes as epic
//! trees. The counts and the renders are `bench::board`; this gathers what they read.

use super::io::{self, Cache, Temp};
use super::{chain_run, conf, room};
use crate::bench::board::{self, Reads};
use crate::json::{self, Value};
use std::path::Path;

const USAGE: &str = "usage: fleet-bench board [--json] [--vs FILE] [--oldest N] | --tree";

/// What the flags ask for.
struct Opts {
    json: bool,
    tree: bool,
    vs: Option<String>,
    oldest: String,
    oldest_set: bool,
}

/// The flags, or the exit code of the usage refusal.
fn parse(args: &[String]) -> Result<Opts, i32> {
    let mut o = Opts {
        json: false,
        tree: false,
        vs: None,
        oldest: conf::get("BOARD_OLDEST"),
        oldest_set: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => o.json = true,
            "--tree" => o.tree = true,
            "--vs" => match it.next().filter(|v| !v.is_empty()) {
                Some(f) => o.vs = Some(f.clone()),
                None => {
                    io::say(USAGE);
                    return Err(2);
                }
            },
            "--oldest" => {
                o.oldest = it.next().cloned().unwrap_or_default();
                o.oldest_set = true;
            }
            _ => {
                io::say(USAGE);
                return Err(2);
            }
        }
    }
    Ok(o)
}

/// The refusals of flags that do not go together, as the bash entry made them.
fn refuse(o: &Opts) -> Result<usize, i32> {
    let no = |m: &str| {
        io::say(m);
        Err(2)
    };
    let Some(oldest) = Some(o.oldest.as_str())
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<usize>().ok())
    else {
        return no("board: --oldest is a whole number of rows");
    };
    if o.vs.is_some() && o.json {
        return no("board: --vs prints the table; save a --json read without it");
    }
    if let Some(f) = &o.vs {
        let ok = board::first(Path::new(f))
            .map(|v| matches!(v.at("boards"), Value::Arr(_)))
            .unwrap_or(false);
        if !ok {
            return no(&format!("board: {f} is not a fleet-bench board --json"));
        }
    }
    if o.tree && (o.json || o.vs.is_some() || o.oldest_set) {
        return no("board: --tree prints its own table, without --json, --vs or --oldest");
    }
    Ok(oldest)
}

/// The board feed's first value, none when it cannot be read.
fn feed(cache: &Cache) -> Option<(String, Value)> {
    let text = chain_run::feed_text(cache)?;
    let first = json::values(&text).into_iter().next()?;
    Some((text, first))
}

/// The queue's active items as one array, none when the read failed.
fn items(cache: &Cache) -> Option<Value> {
    let (rc, out) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return None;
    }
    Some(Value::Arr(json::slurp(&out, "the queue").ok()?))
}

/// The key of a doctor line, `<profile>/<project>` when it opens `<profile>/<project>: `.
fn doctor_key(line: &str) -> Option<&str> {
    let (profile, rest) = line.split_once('/')?;
    if profile.is_empty() || profile.contains([':', ' ']) {
        return None;
    }
    let end = rest.find([':', ' ']).filter(|&e| e > 0)?;
    rest[end..]
        .starts_with(": ")
        .then(|| &line[..profile.len() + 1 + end])
}

/// Findings per board: `{"<profile>/<project>": n}` in key order, `{}` for a clean run.
fn doctor_counts(doc: &str) -> Value {
    let mut keys: Vec<&str> = doc.lines().filter_map(doctor_key).collect();
    keys.sort_unstable();
    let mut out: Vec<(String, Value)> = Vec::new();
    for k in keys {
        match out.last_mut() {
            Some((last, n)) if last == k => *n = Value::Num(n.f() + 1.0),
            _ => out.push((k.to_string(), Value::Num(1.0))),
        }
    }
    Value::Obj(out)
}

/// The room reading and line: `{board_open, board_days, line}`, a number null when it reads `?`.
fn room_value(cache: &Cache) -> Value {
    let text = room::lines(cache);
    let mut lines = text.lines();
    let mut head = lines.next().unwrap_or("").split(' ');
    let (open, days) = (head.next().unwrap_or(""), head.next().unwrap_or(""));
    let num = |s: &str| json::tonumber(s).unwrap_or(Value::Null);
    Value::obj(vec![
        ("board_open", num(open)),
        ("board_days", num(days)),
        ("line", Value::Str(lines.next().unwrap_or("").to_string())),
    ])
}

/// The indices of the feed rows an item owns (`store row-owners --form owned-indices`), null when
/// the queue or the op could not be read.
fn owned(feed_text: &str, items: &Value) -> Option<Value> {
    let rows: String = json::values(feed_text)
        .iter()
        .flat_map(|f| crate::links_rules::gated_rows(f, conf::BOARD_GATED_RE))
        .map(|v| v.to_json() + "\n")
        .collect();
    let gated = Value::Arr(json::values(&rows)).to_json();
    let (i, g) = (
        Temp::new(items.to_json().as_bytes()).ok()?,
        Temp::new(gated.as_bytes()).ok()?,
    );
    let args: Vec<String> = [
        "row-owners",
        "--items",
        &i.arg(),
        "--gated",
        &g.arg(),
        "--form",
        "owned-indices",
    ]
    .map(String::from)
    .into();
    let (rc, out) = io::store(&args, feed_text.as_bytes());
    (rc == 0).then(|| json::parse(&out)).flatten()
}

/// The report's reads, none when the board feed cannot be read. Every other source that fails reads
/// null, never a clean zero, and says so on stderr.
fn reads(cache: &Cache) -> Option<Reads> {
    let Some((text, feed)) = feed(cache) else {
        io::say("board: the board feed cannot be read");
        return None;
    };
    let items = items(cache);
    let owned = match items.as_ref().map(|i| owned(&text, i)) {
        Some(Some(o)) => o,
        _ => {
            io::say("board: the owned rows cannot be read, so stale doing reads ?");
            Value::Null
        }
    };
    let (rc, doc) = cache.read(&io::words(&conf::get("BENCH_DOCTOR_PROJECTS_CMD")));
    let doctor = if rc == 0 {
        doctor_counts(&doc)
    } else {
        io::say("board: notes doctor --projects failed, so its findings read ?");
        Value::Null
    };
    Some(Reads {
        feed,
        items: items.unwrap_or(Value::Null),
        owned,
        doctor,
        room: room_value(cache),
    })
}

/// `--tree`: every open or started row of both lanes as markdown.
fn tree(cache: &Cache) -> i32 {
    let Some((_, feed)) = feed(cache) else {
        io::say("board: the board feed cannot be read");
        return 1;
    };
    let items = items(cache).unwrap_or_else(|| {
        io::say("board: the queue cannot be read, so no row names its item");
        Value::Arr(vec![])
    });
    io::out(&board::tree(&feed, &items, io::now()));
    0
}

pub(super) fn verb(args: &[String]) -> i32 {
    let o = match parse(args) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    let oldest = match refuse(&o) {
        Ok(n) => n,
        Err(rc) => return rc,
    };
    let cache = match super::verbs::cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    if o.tree {
        return tree(&cache);
    }
    let Some(r) = reads(&cache) else { return 1 };
    let report = match board::report(&r, io::now(), oldest) {
        Ok(v) => v,
        Err(e) => {
            io::say(&format!("board: the count failed: {e}"));
            return 1;
        }
    };
    let text = report.to_pretty();
    if o.json {
        io::out(&(text + "\n"));
        return 0;
    }
    let Some(now) = json::parse(&text) else {
        io::say("board: the count failed");
        return 1;
    };
    match o.vs {
        Some(f) => match board::first(Path::new(&f)) {
            Ok(before) => io::out(&board::vs(&before, &now)),
            Err(e) => {
                io::say(&format!("board: {e}"));
                return 1;
            }
        },
        None => io::out(&board::table(&now, oldest)),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_doctor_line_names_its_board_and_the_counts_follow_key_order() {
        assert_eq!(doctor_key("personal/game: a"), Some("personal/game"));
        assert_eq!(doctor_key("nope: a"), None);
        assert_eq!(doctor_key("a/b c: x"), None);
        assert_eq!(doctor_key("a/b:x"), None);
        let v = doctor_counts("personal/game: a\npersonal/game: b\nbnb/other: c\n");
        assert_eq!(v.to_json(), r#"{"bnb/other":1,"personal/game":2}"#);
        assert_eq!(doctor_counts("").to_json(), "{}");
    }

    #[test]
    fn flags_that_do_not_go_together_are_refused() {
        let o = |a: &[&str]| parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(o(&["--bogus"]).err(), Some(2));
        assert_eq!(o(&["--vs"]).err(), Some(2));
        let both = o(&["--tree", "--json"]).ok().unwrap();
        assert_eq!(refuse(&both).err(), Some(2));
        let bad = o(&["--oldest", "x"]).ok().unwrap();
        assert_eq!(refuse(&bad).err(), Some(2));
        let ok = o(&["--oldest", "3"]).ok().unwrap();
        assert_eq!(refuse(&ok).ok(), Some(3));
    }
}
