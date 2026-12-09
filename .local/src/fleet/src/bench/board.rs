//! fleet-bench board (lib/board.sh): the board-cleanup report over the files cmd_board's readers
//! gather into the read cache. `report` counts the open agent rows per board, `table` and `vs`
//! render that report, `tree` lists every open row of both lanes as epic trees. Each prints what
//! the jq it replaced printed, byte for byte.

use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

/// Every JSON value in `f` (jq's `--slurpfile`); a file jq could not read fails it.
pub fn values(f: &Path) -> Result<Vec<Value>, String> {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    json::stream(&text)
        .map(|r| {
            r.map(|(v, _)| v)
                .map_err(|_| format!("{}: not JSON", f.display()))
        })
        .collect()
}

/// `$f[0]` of `--slurpfile f`: the file's first value, null when it holds none.
pub fn first(f: &Path) -> Result<Value, String> {
    Ok(values(f)?.into_iter().next().unwrap_or(Value::Null))
}

/// A string as jq's `tostring` and `"\(.)"` show it: raw, anything else as compact JSON.
fn show(v: &Value) -> String {
    v.text()
}

/// The report's `d`: `?` for null, else tostring.
fn d(v: &Value) -> String {
    match v {
        Value::Null => "?".into(),
        v => show(v),
    }
}

/// `.[:n]` on a string: its first `n` codepoints.
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `gsub(" #[^ ]+"; "")`: a row title without its tags.
pub fn untag(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == ' ' && c.get(i + 1) == Some(&'#') && c.get(i + 2).is_some_and(|&x| x != ' ') {
            i += 2;
            while i < c.len() && c[i] != ' ' {
                i += 1;
            }
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// `gsub(" *<!--.*$"; "")`: a title without its trailing HTML comment and the spaces before it.
/// `.` stops at a newline and `$` is the end or a final newline, as Oniguruma's Perl syntax reads.
pub fn uncomment(s: &str) -> String {
    let mut from = 0;
    while let Some(off) = s[from..].find("<!--") {
        let p = from + off;
        let rest = &s[p..];
        if rest.find('\n').is_none_or(|n| n + 1 == rest.len()) {
            let start = s[..p].trim_end_matches(' ').len();
            let nl = if rest.ends_with('\n') { "\n" } else { "" };
            return format!("{}{nl}", &s[..start]);
        }
        from = p + 1;
    }
    s.to_string()
}

/// A text value of a key: the string, else the empty string (`.text // ""`).
fn str_at<'a>(row: &'a Value, key: &str) -> &'a str {
    row.at(key).as_str().unwrap_or("")
}

/// `.profile + "/" + .project`: the board a row sits on.
fn board_of(row: &Value) -> String {
    format!("{}/{}", str_at(row, "profile"), str_at(row, "project"))
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` (strptime's `%Y-%m-%d`, then timegm, which carries a
/// day past its month into the next).
fn day_num(s: &str) -> Option<i64> {
    let shape = s.len() == 10
        && s.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if !shape {
        return None;
    }
    let (y, m, dd): (i64, i64, i64) = (
        s[0..4].parse().ok()?,
        s[5..7].parse().ok()?,
        s[8..10].parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&dd) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// A row's age in whole calendar days, from its `since` to `today`; none without a dated since.
fn age_days(row: &Value, today: i64) -> Result<Option<i64>, String> {
    // jq's `$` also matches before a final newline, and strptime reads past it
    let since = row
        .at("since")
        .as_str()
        .map(|s| s.strip_suffix('\n').unwrap_or(s));
    match since {
        // a since of another shape is undated; one of this shape strptime refuses fails the read
        Some(s)
            if s.len() == 10
                && s.as_bytes()[4] == b'-'
                && s.as_bytes()[7] == b'-'
                && s.bytes().filter(u8::is_ascii_digit).count() == 8 =>
        {
            day_num(s)
                .map(|d| Some(today - d))
                .ok_or_else(|| format!("since {s} is no date"))
        }
        _ => Ok(None),
    }
}

/// The report's facts besides the feed: the queue items, the indices of the feed rows an item
/// owns (row_owned, plan-phases.sh), doctor findings per board, and the room and chain readings.
/// `items` and `owned` are null when the queue could not be read, `doctor` when doctor failed.
pub struct Reads {
    pub feed: Value,
    pub items: Value,
    pub owned: Value,
    pub doctor: Value,
    pub room: Value,
    pub chain: Value,
}

impl Reads {
    /// The files board_reads writes: board.{feed,items,owned,doctor,room,chain} in `dir`.
    pub fn load(dir: &Path) -> Result<Reads, String> {
        let f = |n: &str| first(&dir.join(format!("board.{n}")));
        Ok(Reads {
            feed: f("feed")?,
            items: f("items")?,
            owned: f("owned")?,
            doctor: f("doctor")?,
            room: f("room")?,
            chain: f("chain")?,
        })
    }
}

fn n(x: usize) -> Value {
    Value::Num(x as f64)
}

/// The counts of a set of rows (board_json's `counts`); `stale` is how many are doing with no
/// item that owns them, none when the queue was unread.
fn counts(
    rows: &[(usize, &Value)],
    stale: Option<usize>,
    today: i64,
) -> Result<Vec<(String, Value)>, String> {
    let count = |f: &dyn Fn(&Value) -> bool| n(rows.iter().filter(|(_, r)| f(r)).count());
    let is = |k: &'static str, want: &'static str| move |r: &Value| r.at(k).as_str() == Some(want);
    let lines = |r: &Value| -> Vec<String> {
        r.or("details", &Value::Arr(vec![]))
            .items()
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    };
    let brief = |r: &Value| {
        let l = lines(r);
        l.iter().any(|x| x.starts_with("goal:")) && l.iter().any(|x| x.starts_with("check:"))
    };
    let mut ages = Vec::with_capacity(rows.len());
    for (_, r) in rows {
        ages.push(age_days(r, today)?.unwrap_or(0));
    }
    let over = |days: i64| n(ages.iter().filter(|&&a| a > days).count());
    Ok(vec![
        ("rows".into(), n(rows.len())),
        ("doing".into(), count(&is("state", "doing"))),
        ("doing_stale".into(), stale.map_or(Value::Null, n)),
        ("urgent".into(), count(&is("priority", "urgent"))),
        ("high".into(), count(&is("priority", "high"))),
        ("normal".into(), count(&is("priority", "normal"))),
        ("low".into(), count(&is("priority", "low"))),
        (
            "untriaged".into(),
            count(&|r| r.at("untriaged") == &Value::Bool(true)),
        ),
        (
            "no_detail".into(),
            count(&|r| r.or("details", &Value::Arr(vec![])).len() == 0.0),
        ),
        ("no_brief".into(), count(&|r| !brief(r))),
        (
            "no_points".into(),
            count(&|r| r.at("points") == &Value::Null),
        ),
        (
            "no_epic".into(),
            count(&|r| {
                matches!(r.or("parent", &Value::Null), Value::Null)
                    || r.at("parent").as_str() == Some("")
            }),
        ),
        ("over_14d".into(), over(14)),
        ("over_30d".into(), over(30)),
    ])
}

/// board_json: `{date, room, chain, queue_active, doctor, total, boards}`, each board its counts,
/// doctor findings and `oldest` oldest rows, biggest board first. A row's age is whole calendar
/// days from its since to `t`'s local date, so it reads the same in every TZ.
pub fn report(r: &Reads, t: i64, oldest: usize) -> Result<Value, String> {
    let date = clock::local_day(t);
    let today = day_num(&date).ok_or("the local date is no date")?;
    let rows: Vec<(usize, &Value)> = r
        .feed
        .at("rows")
        .items()
        .iter()
        .enumerate()
        .filter(|(_, x)| {
            x.at("lane").as_str() == Some("agent")
                && matches!(x.at("state").as_str(), Some("open" | "doing"))
                && x.at("automation") != &Value::Bool(false)
        })
        .collect();
    let owned = owned_set(&r.owned);
    let stale = |set: &[(usize, &Value)]| {
        owned.as_ref().map(|o| {
            set.iter()
                .filter(|(i, x)| x.at("state").as_str() == Some("doing") && !o.contains(i))
                .count()
        })
    };
    let mut groups: BTreeMap<String, Vec<(usize, &Value)>> = BTreeMap::new();
    for &(i, x) in &rows {
        groups.entry(board_of(x)).or_default().push((i, x));
    }
    let mut boards = Vec::new();
    for (b, set) in biggest_first(groups) {
        let mut kv = vec![("board".to_string(), Value::Str(b.clone()))];
        kv.extend(counts(&set, stale(&set), today)?);
        let doctor = match &r.doctor {
            Value::Null => Value::Null,
            d => Some(d.at(&b))
                .filter(|v| v.truthy())
                .cloned()
                .unwrap_or(Value::Num(0.0)),
        };
        kv.push(("doctor".into(), doctor));
        kv.push(("oldest".into(), oldest_rows(&set, today, oldest)?));
        boards.push(Value::Obj(kv));
    }
    let queue_active = match &r.items {
        Value::Null => Value::Null,
        v => Value::Num(v.len()),
    };
    Ok(Value::Obj(vec![
        ("date".into(), Value::Str(date)),
        ("room".into(), r.room.clone()),
        ("chain".into(), r.chain.clone()),
        ("queue_active".into(), queue_active),
        ("doctor".into(), doctor_total(&r.doctor)),
        (
            "total".into(),
            Value::Obj(counts(&rows, stale(&rows), today)?),
        ),
        ("boards".into(), Value::Arr(boards)),
    ]))
}

/// The feed indices of the doing rows an item owns (board.owned); none when the queue was unread.
fn owned_set(owned: &Value) -> Option<HashSet<usize>> {
    match owned {
        Value::Null => None,
        v => Some(
            v.items()
                .iter()
                .filter_map(|i| match i {
                    Value::Num(x) => Some(*x as usize),
                    _ => None,
                })
                .collect(),
        ),
    }
}

/// Groups by board name, the most rows first, then by name.
fn biggest_first<T>(groups: BTreeMap<String, Vec<T>>) -> Vec<(String, Vec<T>)> {
    let mut g: Vec<(String, Vec<T>)> = groups.into_iter().collect();
    g.sort_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then_with(|| a.0.as_bytes().cmp(b.0.as_bytes()))
    });
    g
}

/// A board's `oldest` dated rows, oldest since first: `{id, age_d, text}`.
fn oldest_rows(set: &[(usize, &Value)], today: i64, oldest: usize) -> Result<Value, String> {
    let mut dated = Vec::new();
    for &(_, x) in set {
        if let Some(a) = age_days(x, today)? {
            dated.push((x, a));
        }
    }
    dated.sort_by(|(a, _), (b, _)| {
        json::cmp(a.at("since"), b.at("since")).then_with(|| json::cmp(a.at("id"), b.at("id")))
    });
    let old = dated
        .into_iter()
        .take(oldest)
        .map(|(x, a)| {
            Value::Obj(vec![
                ("id".into(), x.at("id").clone()),
                ("age_d".into(), Value::Num(a as f64)),
                (
                    "text".into(),
                    Value::Str(cut(&untag(str_at(x, "text")), 90)),
                ),
            ])
        })
        .collect();
    Ok(Value::Arr(old))
}

/// The doctor's finding lines over every board; unknown when the doctor failed.
fn doctor_total(doc: &Value) -> Value {
    match doc {
        Value::Null => Value::Null,
        Value::Obj(kv) => Value::Num(
            kv.iter()
                .map(|(_, v)| match v {
                    Value::Num(x) => *x,
                    _ => 0.0,
                })
                .sum(),
        ),
        _ => Value::Num(0.0),
    }
}

/// A counts object's keys in table order.
const COUNT_KEYS: [&str; 14] = [
    "rows",
    "doing",
    "doing_stale",
    "urgent",
    "high",
    "normal",
    "low",
    "untriaged",
    "no_detail",
    "no_brief",
    "no_points",
    "no_epic",
    "over_14d",
    "over_30d",
];

/// The cells of a counts object in table order.
fn cells(c: &Value) -> String {
    COUNT_KEYS
        .iter()
        .map(|k| {
            if *k == "doing_stale" {
                d(c.at(k))
            } else {
                show(c.at(k))
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// board_table: the report as text: the fleet lines, one table row per board and the total, then
/// the `oldest` oldest rows per board.
pub fn table(r: &Value, oldest: usize) -> String {
    let mut o = String::new();
    let chain = |k: &str, f: &str| d(r.at("chain").at(k).at(f));
    let _ = writeln!(
        o,
        "board {}: {} open agent rows on {} boards",
        show(r.at("date")),
        show(r.at("total").at("rows")),
        json::num(r.at("boards").len())
    );
    let _ = writeln!(o, "{}", show(r.at("room").at("line")));
    let _ = writeln!(
        o,
        "chain: urgent_per_board {} (max {}), stale_urgent_d {} (max {})",
        chain("urgent_per_board", "value"),
        chain("urgent_per_board", "max"),
        chain("stale_urgent_d", "value"),
        chain("stale_urgent_d", "max")
    );
    let _ = writeln!(
        o,
        "queue: {} active items; doctor: {} finding lines (notes doctor --projects; one line can cover many rows)",
        d(r.at("queue_active")),
        d(r.at("doctor"))
    );
    o.push_str("\n| board | rows | doing | stale doing | urgent | high | normal | low | untriaged | no detail | no brief | no points | no epic | >14d | >30d | doctor lines |\n");
    o.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    let boards = r.at("boards").items();
    for b in boards {
        let _ = writeln!(
            o,
            "| {} | {} | {} |",
            show(b.at("board")),
            cells(b),
            d(b.at("doctor"))
        );
    }
    let _ = writeln!(
        o,
        "| total | {} | {} |",
        cells(r.at("total")),
        d(r.at("doctor"))
    );
    if oldest > 0 {
        let _ = writeln!(o, "\nLeft, the {oldest} oldest rows per board:");
        for b in boards.iter().filter(|b| b.at("oldest").len() > 0.0) {
            let _ = writeln!(o, "{}", show(b.at("board")));
            for x in b.at("oldest").items() {
                let _ = writeln!(
                    o,
                    "  {}  {}d  {}",
                    show(x.at("id")),
                    show(x.at("age_d")),
                    show(x.at("text"))
                );
            }
        }
    }
    o
}

/// board_vs: `| metric | before | after |` over the fleet lines and the totals, then the rows per
/// board; a board on one side only reads 0 on the other.
pub fn vs(before: &Value, after: &Value) -> String {
    let mut o = String::new();
    let _ = writeln!(
        o,
        "board: {} against {}",
        show(before.at("date")),
        show(after.at("date"))
    );
    o.push_str("| metric | before | after |\n|---|---|---|\n");
    let fleet = [
        "board_open",
        "board_days",
        "urgent_per_board",
        "stale_urgent_d",
        "doctor",
    ];
    for k in fleet.iter().chain(&COUNT_KEYS) {
        let _ = writeln!(
            o,
            "| {k} | {} | {} |",
            d(&metric(before, k)),
            d(&metric(after, k))
        );
    }
    o.push_str("\n| board | rows before | rows after |\n|---|---|---|\n");
    let mut names: Vec<&Value> = before
        .at("boards")
        .items()
        .iter()
        .chain(after.at("boards").items())
        .map(|b| b.at("board"))
        .collect();
    names.sort_by(|a, b| json::cmp(a, b));
    names.dedup_by(|a, b| json::cmp(a, b) == Ordering::Equal);
    for x in names {
        let _ = writeln!(
            o,
            "| {} | {} | {} |",
            show(x),
            board_rows(before, x),
            board_rows(after, x)
        );
    }
    o
}

/// One `--vs` metric of a report: a room or chain fleet line, the doctor, else a total count.
fn metric(r: &Value, k: &str) -> Value {
    match k {
        "board_open" | "board_days" => r.at("room").at(k).clone(),
        "urgent_per_board" | "stale_urgent_d" => r.at("chain").at(k).at("value").clone(),
        "doctor" => r.at("doctor").clone(),
        _ => r.at("total").at(k).clone(),
    }
}

/// A board's rows in a report, 0 when the board is not in it.
fn board_rows(r: &Value, board: &Value) -> String {
    r.at("boards")
        .items()
        .iter()
        .find(|b| b.at("board") == board)
        .map(|b| b.at("rows"))
        .filter(|v| v.truthy())
        .map_or("0".to_string(), show)
}

/// A row's place in its list: priority, then its id's prefix, then the id's trailing number.
fn order(row: &Value) -> (u8, String, f64) {
    let prank = match row.or("priority", &Value::Str(String::new())).as_str() {
        Some("urgent") => 0,
        Some("high") => 1,
        Some("normal") => 2,
        Some("low") => 3,
        _ => 4,
    };
    let id = show(row.at("id"));
    let p = id.trim_end_matches(|c: char| c.is_ascii_digit());
    let num = id[p.len()..].parse::<f64>().unwrap_or(0.0);
    (prank, p.to_string(), num)
}

fn by_order(a: &&Value, b: &&Value) -> Ordering {
    let (x, y) = (order(a), order(b));
    x.0.cmp(&y.0)
        .then_with(|| x.1.as_bytes().cmp(y.1.as_bytes()))
        .then_with(|| x.2.partial_cmp(&y.2).unwrap_or(Ordering::Equal))
}

/// A table cell: tostring, `|` as `/` and a line break as a space.
fn cell(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '|' => '/',
            '\r' | '\n' => ' ',
            c => c,
        })
        .collect()
}

/// The key of a row's first `capability: <key>` detail line: the text up to its first `;`,
/// leading spaces and trailing whitespace dropped (`^capability: *(?<k>[^;]*[^;\s])`).
fn capability(row: &Value) -> Option<String> {
    row.or("details", &Value::Arr(vec![]))
        .items()
        .iter()
        .filter_map(Value::as_str)
        .find_map(|l| {
            let rest = l.strip_prefix("capability:")?.trim_start_matches(' ');
            let k = rest.split(';').next().unwrap_or("").trim_end();
            (!k.is_empty()).then(|| k.to_string())
        })
}

/// The epic trees: rows by id, each open parent's open children in order.
struct Tree<'a> {
    kids: HashMap<String, Vec<&'a Value>>,
    item: HashMap<String, Value>,
}

impl<'a> Tree<'a> {
    /// Each open parent's open children in order, and the live item that works each row.
    fn new(rows: &[&'a Value], items: &Value, has_parent: &dyn Fn(&Value) -> bool) -> Tree<'a> {
        let mut kids: HashMap<String, Vec<&Value>> = HashMap::new();
        for &x in rows.iter().filter(|x| has_parent(x)) {
            kids.entry(show(x.at("parent"))).or_default().push(x);
        }
        for v in kids.values_mut() {
            v.sort_by(by_order);
        }
        let mut item = HashMap::new();
        for i in items.items() {
            if let Some(k) = rowkey(i) {
                item.insert(k, i.at("slug").clone());
            }
        }
        Tree { kids, item }
    }

    /// One board's roots: its epics with their rows, then the rows with no open epic.
    fn board(&self, set: &[&Value], b: &str, out: &mut Vec<String>) {
        let is_epic = |x: &&Value| x.at("type").as_str() == Some("epic");
        let mut epics: Vec<&Value> = set.iter().copied().filter(is_epic).collect();
        epics.sort_by(by_order);
        for e in epics {
            self.walk(e, 0, b, out);
        }
        let mut loose: Vec<&Value> = set.iter().copied().filter(|x| !is_epic(x)).collect();
        loose.sort_by(by_order);
        if !loose.is_empty() {
            out.push("| - | (no open epic) | | | | |".into());
            for x in loose {
                self.walk(x, 1, b, out);
            }
        }
    }
    fn kids(&self, row: &Value) -> &[&Value] {
        self.kids
            .get(&show(row.at("id")))
            .map_or(&[], Vec::as_slice)
    }

    fn holders(&self, row: &Value, depth: usize) -> Vec<String> {
        if depth > 8 {
            return Vec::new();
        }
        self.kids(row)
            .iter()
            .flat_map(|k| {
                if k.at("type").as_str() == Some("epic") {
                    self.holders(k, depth + 1)
                } else {
                    vec![show(k.at("lane"))]
                }
            })
            .collect()
    }

    fn who(&self, row: &Value) -> String {
        if row.at("type").as_str() == Some("epic") {
            let mut h = self.holders(row, 0);
            h.sort();
            h.dedup();
            if h.is_empty() {
                return "-".into();
            }
            return h
                .iter()
                .map(|l| if l == "human" { "you" } else { l.as_str() })
                .collect::<Vec<_>>()
                .join(", ");
        }
        if row.at("lane").as_str() == Some("human") {
            return match capability(row) {
                Some(k) => format!("you: {k}"),
                None => "you".into(),
            };
        }
        let key = format!("{}:{}", str_at(row, "project"), str_at(row, "id"));
        match self.item.get(&key).filter(|v| v.truthy()) {
            Some(slug) => format!("agent: {}", show(slug)),
            None => "agent".into(),
        }
    }

    fn line(&self, row: &Value, depth: usize, board: &str) -> String {
        let mut title = "+ ".repeat(depth) + &cut(&uncomment(&untag(str_at(row, "text"))), 100);
        let own = board_of(row);
        if own != board {
            let _ = write!(title, " [{own}]");
        }
        let prio = match row.at("priority") {
            v if v.truthy() => show(v),
            _ => "-".into(),
        };
        format!(
            "| {} | {} | {} | {prio} | {} | {} |",
            show(row.at("id")),
            cell(&title),
            show(row.at("state")),
            cell(&self.who(row)),
            cell(&why(row))
        )
    }

    fn walk(&self, row: &Value, depth: usize, board: &str, out: &mut Vec<String>) {
        out.push(self.line(row, depth, board));
        if depth < 8 {
            for k in self.kids(row) {
                self.walk(k, depth + 1, board, out);
            }
        }
    }

    fn reach(&self, row: &Value, depth: usize, out: &mut HashSet<String>) {
        out.insert(show(row.at("id")));
        if depth < 8 {
            for k in self.kids(row) {
                self.reach(k, depth + 1, out);
            }
        }
    }
}

/// A row's why: its `#why/` reason, then `requested`; `-` with neither.
fn why(row: &Value) -> String {
    let mut w = Vec::new();
    if row.at("prio_why").truthy() {
        w.push(show(row.at("prio_why")));
    }
    if row.at("requested") == &Value::Bool(true) && row.at("prio_why").as_str() != Some("requested")
    {
        w.push("requested".into());
    }
    if w.is_empty() {
        "-".into()
    } else {
        w.join(", ")
    }
}

/// The item a queue line works (jq's `rowkey`): its `row`, else a `from` of `board:<key>`.
fn rowkey(item: &Value) -> Option<String> {
    match item.at("row") {
        v if v.truthy() => Some(show(v)),
        _ => item
            .or("from", &Value::Str(String::new()))
            .as_str()?
            .strip_prefix("board:")
            .map(str::to_owned),
    }
}

/// board_tree: every open or started row of both lanes as markdown: per board, biggest first,
/// each epic followed by its open rows, depth marked by `+ ` in the title, then the rows with no
/// open epic, then any row no root reaches (a parent loop, or deeper than 8).
pub fn tree(feed: &Value, items: &Value, t: i64) -> String {
    let rows: Vec<&Value> = feed
        .at("rows")
        .items()
        .iter()
        .filter(|x| {
            matches!(x.at("lane").as_str(), Some("agent" | "human"))
                && matches!(x.at("state").as_str(), Some("open" | "doing"))
        })
        .collect();
    let ids: HashSet<String> = rows.iter().map(|x| show(x.at("id"))).collect();
    let has_parent =
        |x: &Value| x.at("parent") != &Value::Null && ids.contains(&show(x.at("parent")));
    let tr = Tree::new(&rows, items, &has_parent);
    let roots: Vec<&Value> = rows.iter().copied().filter(|x| !has_parent(x)).collect();
    let mut reached = HashSet::new();
    for r in &roots {
        tr.reach(r, 0, &mut reached);
    }
    let count = |k: &str, want: &str| {
        rows.iter()
            .filter(|x| x.at(k).as_str() == Some(want))
            .count()
    };
    let mut out = vec![format!(
        "board tree {}: {} open rows, {} agent and {} yours, {} of them epics",
        clock::local_day(t),
        rows.len(),
        count("lane", "agent"),
        count("lane", "human"),
        count("type", "epic")
    )];
    let mut groups: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for &r in &roots {
        groups.entry(board_of(r)).or_default().push(r);
    }
    for (b, set) in biggest_first(groups) {
        section(&mut out, &format!("### {b}"));
        tr.board(&set, &b, &mut out);
    }
    let mut lost: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|x| !reached.contains(&show(x.at("id"))))
        .collect();
    if !lost.is_empty() {
        section(
            &mut out,
            "### not under an open root (a parent loop, or deeper than 8)",
        );
        lost.sort_by(by_order);
        for x in lost {
            out.push(tr.line(x, 0, ""));
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// A tree section's heading and its table head.
fn section(out: &mut Vec<String>, heading: &str) {
    out.extend([
        String::new(),
        heading.into(),
        String::new(),
        "| id | title | state | priority | who | why |".into(),
        "|---|---|---|---|---|---|".into(),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn titles_lose_their_tags_and_comment() {
        assert_eq!(untag("fix(a): newest #pts/3"), "fix(a): newest");
        assert_eq!(untag("a #x b #y"), "a b");
        assert_eq!(untag("a # b ##c"), "a # b");
        assert_eq!(
            uncomment("feat(g): sub | row <!-- id:g-7 -->"),
            "feat(g): sub | row"
        );
        assert_eq!(uncomment("a <!-- x\ny --> <!-- z -->"), "a <!-- x\ny -->");
        assert_eq!(uncomment("a  <!-- x -->\n"), "a\n");
        assert_eq!(uncomment("plain"), "plain");
    }

    #[test]
    fn days_count_as_timegm_does() {
        assert_eq!(day_num("1970-01-01"), Some(0));
        assert_eq!(day_num("2000-03-01"), Some(11_017));
        assert_eq!(
            day_num("2026-02-30"),
            day_num("2026-03-02"),
            "a day past its month carries"
        );
        assert_eq!(day_num("2026-13-01"), None);
        assert_eq!(day_num("2026-1-01"), None);
    }

    #[test]
    fn a_since_reads_as_jq_test_and_strptime_read_it() {
        let today = day_num("2026-11-11").unwrap();
        let at = |s: &str| age_days(&v(&format!(r#"{{"since":{}}}"#, json::quote(s))), today);
        assert_eq!(at("2026-11-01"), Ok(Some(10)));
        assert_eq!(
            at("2026-11-01\n"),
            Ok(Some(10)),
            "jq's $ matches before a final newline"
        );
        assert_eq!(at("2026-11-01\n\n"), Ok(None));
        assert_eq!(at("soon"), Ok(None));
        assert!(
            at("2026-13-01").is_err(),
            "a since strptime refuses fails the read"
        );
    }

    #[test]
    fn order_is_priority_then_id_prefix_then_number() {
        let mut rows = [
            v(r#"{"id":"g-10","priority":"high"}"#),
            v(r#"{"id":"g-9","priority":"high"}"#),
            v(r#"{"id":"a-1"}"#),
            v(r#"{"id":"z-1","priority":"urgent"}"#),
        ];
        let mut refs: Vec<&Value> = rows.iter_mut().map(|r| &*r).collect();
        refs.sort_by(by_order);
        let got: Vec<String> = refs.iter().map(|r| show(r.at("id"))).collect();
        assert_eq!(got, ["z-1", "g-9", "g-10", "a-1"]);
    }

    #[test]
    fn capability_is_the_key_before_its_semicolon() {
        assert_eq!(
            capability(&v(
                r#"{"details":["x","capability: physical ; step: press"]}"#
            )),
            Some("physical".into())
        );
        assert_eq!(capability(&v(r#"{"details":["capability:   ;"]}"#)), None);
        assert_eq!(capability(&v(r#"{"details":"capability: x"}"#)), None);
    }

    fn reads(rows: &str, items: &str, owned: &str) -> Reads {
        Reads {
            feed: v(&format!("{{\"rows\":{rows}}}")),
            items: v(items),
            owned: v(owned),
            doctor: v(r#"{"p/a":2,"p/z":1}"#),
            room: v(r#"{"board_open":3,"board_days":null,"line":"room: x"}"#),
            chain: v(
                r#"{"urgent_per_board":{"value":1,"max":2},"stale_urgent_d":{"value":null,"max":null}}"#,
            ),
        }
    }

    #[test]
    fn the_report_counts_open_agent_rows_per_board_and_an_unread_queue_reads_null() {
        let t = 1_793_160_000;
        let today = clock::local_day(t);
        let rows = format!(
            r#"[{{"profile":"p","project":"a","lane":"agent","state":"doing","id":"a-1","since":"{today}","details":["goal: x","check: y"],"points":1,"parent":"e"}},
               {{"profile":"p","project":"a","lane":"agent","state":"doing","id":"a-2","text":"t #x"}},
               {{"profile":"p","project":"b","lane":"agent","state":"open","id":"b-1","automation":false}},
               {{"profile":"p","project":"a","lane":"human","state":"open","id":"h"}}]"#
        );
        let r = report(&reads(&rows, "[{}]", "[0]"), t, 3).unwrap();
        assert_eq!(r.at("queue_active"), &Value::Num(1.0));
        assert_eq!(r.at("doctor"), &Value::Num(3.0));
        let b = &r.at("boards").items()[0];
        assert_eq!(b.at("board").as_str(), Some("p/a"));
        assert_eq!(
            b.at("doing_stale"),
            &Value::Num(1.0),
            "a-1 is owned, a-2 not"
        );
        assert_eq!(b.at("no_brief"), &Value::Num(1.0));
        assert_eq!(b.at("no_epic"), &Value::Num(1.0));
        assert_eq!(
            b.at("oldest").to_json(),
            r#"[{"id":"a-1","age_d":0,"text":""}]"#
        );
        assert_eq!(
            r.at("boards").len(),
            1.0,
            "automation off leaves board p/b out"
        );
        let r = report(&reads(&rows, "null", "null"), t, 0).unwrap();
        assert_eq!(r.at("total").at("doing_stale"), &Value::Null);
        assert_eq!(r.at("queue_active"), &Value::Null);
        let text = table(&r, 0);
        assert!(text.contains("| total | 2 | 2 | ? | 0 |"), "{text}");
        assert!(
            text.contains("queue: ? active items; doctor: 3 finding lines"),
            "{text}"
        );
    }

    #[test]
    fn vs_reads_a_board_gone_as_0() {
        let b = v(
            r#"{"date":"d1","room":{},"chain":{},"doctor":null,"total":{"rows":5},"boards":[{"board":"x/o","rows":1},{"board":"x/g","rows":4}]}"#,
        );
        let a = v(
            r#"{"date":"d2","room":{},"chain":{},"doctor":2,"total":{"rows":4},"boards":[{"board":"x/g","rows":4}]}"#,
        );
        let out = vs(&b, &a);
        assert!(out.starts_with("board: d1 against d2\n"), "{out}");
        assert!(out.contains("| rows | 5 | 4 |\n| doing | ? | ? |"), "{out}");
        assert!(out.contains("| doctor | ? | 2 |"), "{out}");
        assert!(out.ends_with("| x/g | 4 | 4 |\n| x/o | 1 | 0 |\n"), "{out}");
    }

    #[test]
    fn the_tree_lists_epics_with_their_rows_and_loops_apart() {
        let feed = v(r#"{"rows":[
            {"profile":"p","project":"g","lane":"human","state":"open","id":"g-100","type":"epic","priority":"high","text":"epic(a)"},
            {"profile":"p","project":"g","lane":"agent","state":"doing","id":"g-3","priority":"high","prio_why":"fault","parent":"g-100","text":"fix(c) #high"},
            {"profile":"p","project":"g","lane":"agent","state":"open","id":"g-10","parent":"g-11","text":"loop a"},
            {"profile":"p","project":"g","lane":"agent","state":"open","id":"g-11","parent":"g-10","text":"loop b"},
            {"profile":"p","project":"g","lane":"focus","state":"open","id":"","text":"focus"}]}"#);
        let out = tree(&feed, &v(r#"[{"row":"g:g-3","slug":"it"}]"#), 1_793_160_000);
        let lines: Vec<&str> = out.lines().collect();
        assert!(
            lines[0].ends_with(": 4 open rows, 3 agent and 1 yours, 1 of them epics"),
            "{out}"
        );
        assert!(
            lines.contains(&"| g-100 | epic(a) | open | high | agent | - |"),
            "{out}"
        );
        assert!(
            lines.contains(&"| g-3 | + fix(c) | doing | high | agent: it | fault |"),
            "{out}"
        );
        assert!(
            lines.contains(&"| g-10 | loop a [p/g] | open | - | agent | - |"),
            "{out}"
        );
        assert!(!out.contains("focus"));
    }
}
