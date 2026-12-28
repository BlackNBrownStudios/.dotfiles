//! fleet-bench board: the board-cleanup report over the files board_run.rs reads
//! into the read cache. `report` counts the open agent rows per board, `table` and `vs`
//! render that report, `tree` lists every open row of both owners as epic trees. Each prints what
//! the jq it replaced printed, byte for byte.

use super::vals::{cnt, str_or_empty};
use crate::clock;
use crate::json::{self, Value};
use crate::store::text::cut;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

/// A board row dispatch may pull: an agent's, in a project whose automation is on.
pub fn agent_row(r: &Value) -> bool {
    r.at("owner").as_str() == Some("agent") && r.at("automation") != &Value::Bool(false)
}

/// Every JSON value in `f` (jq's `--slurpfile`); a file jq could not read fails it.
pub fn values(f: &Path) -> Result<Vec<Value>, String> {
    values_with(f, |v| v)
}

/// `values` with `each` applied to each value as it is read, so a reader that keeps a few fields
/// never holds the whole of every row.
pub fn values_with(f: &Path, each: impl FnMut(Value) -> Value) -> Result<Vec<Value>, String> {
    values_in_with(&crate::outcomes::read(f)?, &f.display().to_string(), each)
}

/// Every JSON value in `text`, read from `name`; one that is not JSON fails it.
pub fn values_in(text: &str, name: &str) -> Result<Vec<Value>, String> {
    values_in_with(text, name, |v| v)
}

fn values_in_with(
    text: &str,
    name: &str,
    mut each: impl FnMut(Value) -> Value,
) -> Result<Vec<Value>, String> {
    json::stream(text)
        .map(|r| {
            r.map(|(v, _)| each(v))
                .map_err(|_| format!("{name}: not JSON"))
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

/// `.profile + "/" + .project`: the board a row sits on.
fn board_of(row: &Value) -> String {
    format!(
        "{}/{}",
        str_or_empty(row, "profile"),
        str_or_empty(row, "project")
    )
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
            clock::day_num(s)
                .map(|d| Some(today - d))
                .ok_or_else(|| format!("since {s} is no date"))
        }
        _ => Ok(None),
    }
}

/// The report's facts besides the feed: the queue items, the indices of the feed rows an item
/// owns (row_owned, links_rules.rs), doctor findings per board, and the room reading.
/// `items` and `owned` are null when the queue could not be read, `doctor` when doctor failed.
pub struct Reads {
    pub feed: Value,
    pub items: Value,
    pub owned: Value,
    pub doctor: Value,
    pub room: Value,
}

impl Reads {
    /// The files board_reads writes: board.{feed,items,owned,doctor,room} in `dir`.
    pub fn load(dir: &Path) -> Result<Reads, String> {
        let f = |n: &str| first(&dir.join(format!("board.{n}")));
        Ok(Reads {
            feed: f("feed")?,
            items: f("items")?,
            owned: f("owned")?,
            doctor: f("doctor")?,
            room: f("room")?,
        })
    }
}

/// The counts of a set of rows (board_json's `counts`); `stale` is how many are doing with no
/// item that owns them, none when the queue was unread.
fn counts(
    rows: &[(usize, &Value)],
    stale: Option<usize>,
    today: i64,
) -> Result<Vec<(String, Value)>, String> {
    let count = |f: &dyn Fn(&Value) -> bool| cnt(rows.iter().filter(|(_, r)| f(r)).count());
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
    let over = |days: i64| cnt(ages.iter().filter(|&&a| a > days).count());
    Ok(vec![
        ("rows".into(), cnt(rows.len())),
        ("doing".into(), count(&is("state", "doing"))),
        ("doing_stale".into(), stale.map_or(Value::Null, cnt)),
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

/// board_json: `{date, room, queue_active, doctor, total, boards}`, each board its counts,
/// doctor findings and `oldest` oldest rows, biggest board first. A row's age is whole calendar
/// days from its since to `t`'s local date, so it reads the same in every TZ.
pub fn report(r: &Reads, t: i64, oldest: usize) -> Result<Value, String> {
    let date = clock::local_day(t);
    let today = clock::day_num(&date).ok_or("the local date is no date")?;
    let rows: Vec<(usize, &Value)> = r
        .feed
        .at("rows")
        .items()
        .iter()
        .enumerate()
        .filter(|(_, x)| agent_row(x) && matches!(x.at("state").as_str(), Some("open" | "doing")))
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
                .filter_map(|i| i.as_f64().map(|x| x as usize))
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
                    Value::Str(cut(&untag(str_or_empty(x, "text")), 90)),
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
        Value::Obj(kv) => Value::Num(kv.iter().map(|(_, v)| v.as_f64().unwrap_or(0.0)).sum()),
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
    let fleet = ["board_open", "board_days", "doctor"];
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

/// One `--vs` metric of a report: a room fleet line, the doctor, else a total count.
fn metric(r: &Value, k: &str) -> Value {
    match k {
        "board_open" | "board_days" => r.at("room").at(k).clone(),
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
                    vec![show(k.at("owner"))]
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
        if row.at("owner").as_str() == Some("human") {
            return match capability(row) {
                Some(k) => format!("you: {k}"),
                None => "you".into(),
            };
        }
        let key = format!(
            "{}:{}",
            str_or_empty(row, "project"),
            str_or_empty(row, "id")
        );
        match self.item.get(&key).filter(|v| v.truthy()) {
            Some(slug) => format!("agent: {}", show(slug)),
            None => "agent".into(),
        }
    }

    fn line(&self, row: &Value, depth: usize, board: &str) -> String {
        let mut title =
            "+ ".repeat(depth) + &cut(&uncomment(&untag(str_or_empty(row, "text"))), 100);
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

/// board_tree: every open or started row of both owners as markdown: per board, biggest first,
/// each epic followed by its open rows, depth marked by `+ ` in the title, then the rows with no
/// open epic, then any row no root reaches (a parent loop, or deeper than 8).
pub fn tree(feed: &Value, items: &Value, t: i64) -> String {
    let rows: Vec<&Value> = feed
        .at("rows")
        .items()
        .iter()
        .filter(|x| {
            matches!(x.at("owner").as_str(), Some("agent" | "human"))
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
        count("owner", "agent"),
        count("owner", "human"),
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
    fn a_since_reads_as_jq_test_and_strptime_read_it() {
        let today = clock::day_num("2026-11-11").unwrap();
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
        }
    }

    #[test]
    fn the_report_counts_open_agent_rows_per_board_and_an_unread_queue_reads_null() {
        let t = 1_793_160_000;
        let today = clock::local_day(t);
        let rows = format!(
            r#"[{{"profile":"p","project":"a","owner":"agent","state":"doing","id":"a-1","since":"{today}","details":["goal: x","check: y"],"points":1,"parent":"e"}},
               {{"profile":"p","project":"a","owner":"agent","state":"doing","id":"a-2","text":"t #x"}},
               {{"profile":"p","project":"b","owner":"agent","state":"open","id":"b-1","automation":false}},
               {{"profile":"p","project":"a","owner":"human","state":"open","id":"h"}}]"#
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
            r#"{"date":"d1","room":{},"doctor":null,"total":{"rows":5},"boards":[{"board":"x/o","rows":1},{"board":"x/g","rows":4}]}"#,
        );
        let a = v(
            r#"{"date":"d2","room":{},"doctor":2,"total":{"rows":4},"boards":[{"board":"x/g","rows":4}]}"#,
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
            {"profile":"p","project":"g","owner":"human","state":"open","id":"g-100","type":"epic","priority":"high","text":"epic(a)"},
            {"profile":"p","project":"g","owner":"agent","state":"doing","id":"g-3","priority":"high","prio_why":"fault","parent":"g-100","text":"fix(c) #high"},
            {"profile":"p","project":"g","owner":"agent","state":"open","id":"g-10","parent":"g-11","text":"loop a"},
            {"profile":"p","project":"g","owner":"agent","state":"open","id":"g-11","parent":"g-10","text":"loop b"},
            {"profile":"p","project":"g","owner":null,"state":"open","id":"","text":"focus"}]}"#);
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

    /// The CLI-less board fixture: five open agent rows over two boards (one briefed, aged and
    /// owned each way), a human row and a closed row; `g2` is the details array of g-2.
    fn board_rows_fixture(t: i64, g2: &str) -> Vec<String> {
        let today = clock::day_num(&clock::local_day(t)).unwrap();
        let (d3, d20, d40) = (
            clock::day_of(today - 3),
            clock::day_of(today - 20),
            clock::day_of(today - 40),
        );
        [
            r#"{"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-1","priority":"urgent","untriaged":false,"points":3,"parent":"g-100","details":["goal: x","check: y"],"since":"D3","text":"fix(a): newest #pts/3"}"#.to_string(),
            r#"{"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-2","priority":"low","untriaged":true,"points":null,"parent":null,"details":G2,"since":"D40","text":"feat(b): oldest #low"}"#.replace("G2", g2),
            r#"{"profile":"personal","project":"game","owner":"agent","state":"doing","id":"g-3","priority":"high","untriaged":false,"points":5,"parent":"g-100","details":["goal: x"],"since":"D20","text":"fix(c): live item"}"#.to_string(),
            r#"{"profile":"personal","project":"game","owner":"agent","state":"doing","id":"g-4","priority":"high","untriaged":false,"points":5,"parent":"g-100","details":["check: y"],"since":"D3","text":"fix(d): no live item"}"#.to_string(),
            r#"{"profile":"bnb","project":"other","owner":"agent","state":"open","id":"o-1","priority":"normal","untriaged":false,"points":1,"parent":"o-9","details":["goal: x","check: y"],"since":"D3","text":"chore(e): other board"}"#.to_string(),
            r#"{"profile":"personal","project":"game","owner":"human","state":"open","id":"g-5","priority":"high","since":"D40","text":"a human row"}"#.to_string(),
            r#"{"profile":"personal","project":"game","owner":"agent","state":"done","id":"g-6","priority":"high","since":"D40","text":"a closed row"}"#.to_string(),
        ]
        .into_iter()
        .map(|r| r.replace("D40", &d40).replace("D20", &d20).replace("D3", &d3))
        .collect()
    }

    fn board_reads(rows: &[String], items: &str, owned: &str) -> Reads {
        Reads {
            feed: v(&format!("{{\"rows\":[{}]}}", rows.join(","))),
            items: v(items),
            owned: v(owned),
            doctor: v(r#"{"personal/game":2,"bnb/other":1,"personal/empty":1}"#),
            room: v(r#"{"board_open":3,"board_days":null,"line":"room: x"}"#),
        }
    }

    #[test]
    fn each_open_agent_row_counts_in_its_categories_per_board_and_in_total() {
        let t = 1_793_160_000;
        let rows = board_rows_fixture(t, "[]");
        // item g-3's row is the one an item owns (feed index 2); g-4 is a doing row no item owns
        let r = report(&board_reads(&rows, "[{}]", "[2]"), t, 2).unwrap();
        let boards = r.at("boards").items();
        assert_eq!(boards.len(), 2);
        let game = &boards[0];
        assert_eq!(game.at("board").as_str(), Some("personal/game"));
        assert_eq!(boards[1].at("board").as_str(), Some("bnb/other"));
        assert_eq!(boards[1].at("rows"), &Value::Num(1.0));
        let want = [
            ("rows", 4.0),
            ("doing", 2.0),
            ("doing_stale", 1.0),
            ("urgent", 1.0),
            ("high", 2.0),
            ("normal", 0.0),
            ("low", 1.0),
            ("untriaged", 1.0),
            ("no_detail", 1.0),
            ("no_brief", 3.0),
            ("no_points", 1.0),
            ("no_epic", 1.0),
            ("over_14d", 2.0),
            ("over_30d", 1.0),
            ("doctor", 2.0),
        ];
        for (k, n) in want {
            assert_eq!(game.at(k), &Value::Num(n), "{k}");
        }
        assert_eq!(r.at("total").at("rows"), &Value::Num(5.0));
        assert_eq!(r.at("doctor"), &Value::Num(4.0));
        assert_eq!(r.at("queue_active"), &Value::Num(1.0));
        assert_eq!(r.at("total").at("no_detail"), &Value::Num(1.0));
        // a row given a detail line leaves the no-detail count
        let briefed = board_rows_fixture(t, r#"["goal: now briefed"]"#);
        let r2 = report(&board_reads(&briefed, "[{}]", "[2]"), t, 2).unwrap();
        assert_eq!(r2.at("total").at("no_detail"), &Value::Num(0.0));
        // a queue it cannot read leaves stale doing unknown, never every doing row stale
        let r3 = report(&board_reads(&rows, "null", "null"), t, 2).unwrap();
        assert_eq!(r3.at("total").at("doing"), &Value::Num(2.0));
        assert_eq!(r3.at("total").at("doing_stale"), &Value::Null);
        assert_eq!(r3.at("queue_active"), &Value::Null);
    }

    fn tree_feed() -> Value {
        v(r#"{"rows":[
            {"profile":"personal","project":"game","owner":"human","state":"open","id":"g-100","type":"epic","priority":"high","text":"epic(a): the epic"},
            {"profile":"personal","project":"game","owner":"agent","state":"doing","id":"g-3","type":"fix","priority":"high","prio_why":"fault","parent":"g-100","text":"fix(c): live item #high"},
            {"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-7","type":"feat","priority":"low","prio_why":"upkeep","parent":"g-3","text":"feat(g): sub | row <!-- id:g-7 -->"},
            {"profile":"personal","project":"game","owner":"human","state":"open","id":"g-5","type":"run","priority":"normal","requested":true,"prio_why":"feature","parent":"g-100","details":["capability: physical ; step: press it"],"text":"run(r): a human row"},
            {"profile":"bnb","project":"other","owner":"agent","state":"open","id":"o-2","type":"fix","priority":"normal","parent":"g-100","text":"fix(o): other board row"},
            {"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-10","type":"fix","priority":"high","parent":"g-11","text":"fix(l): loop a"},
            {"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-11","type":"fix","priority":"high","parent":"g-10","text":"fix(l): loop b"},
            {"profile":"personal","project":"game","owner":"agent","state":"open","id":"g-1","type":"fix","priority":"urgent","parent":"g-999","text":"fix(a): epic closed"},
            {"profile":"personal","project":"game","owner":"human","state":"open","id":"g-200","type":"epic","priority":"normal","text":"epic(b): empty epic"},
            {"profile":"personal","project":"game","owner":"agent","state":"done","id":"g-6","type":"fix","priority":"high","parent":"g-100","text":"a closed row"},
            {"profile":"personal","project":"journal","owner":null,"state":"open","id":"","text":"a focus line"}]}"#)
    }

    #[test]
    fn the_tree_puts_every_open_row_of_both_lanes_under_its_epic_with_who_acts_and_why() {
        let out = tree(
            &tree_feed(),
            &v(r#"[{"row":"game:g-3","slug":"g-3-item"}]"#),
            1_793_160_000,
        );
        let lines: Vec<&str> = out.lines().collect();
        assert!(
            lines[0].ends_with(": 9 open rows, 6 agent and 3 yours, 2 of them epics"),
            "{out}"
        );
        for want in [
            "### personal/game",
            "| g-100 | epic(a): the epic | open | high | agent, you | - |",
            "| g-3 | + fix(c): live item | doing | high | agent: g-3-item | fault |",
            "| g-7 | + + feat(g): sub / row | open | low | agent | upkeep |",
            "| g-5 | + run(r): a human row | open | normal | you: physical | feature, requested |",
            "| g-200 | epic(b): empty epic | open | normal | - | - |",
            "| - | (no open epic) | | | | |",
            "| g-1 | + fix(a): epic closed | open | urgent | agent | - |",
            "| o-2 | + fix(o): other board row [bnb/other] | open | normal | agent | - |",
            "### not under an open root (a parent loop, or deeper than 8)",
            "| g-10 | fix(l): loop a [personal/game] | open | high | agent | - |",
            "| g-11 | fix(l): loop b [personal/game] | open | high | agent | - |",
        ] {
            assert!(lines.contains(&want), "{want}: {out}");
        }
        assert!(!out.contains("g-6"), "{out}");
        assert!(!out.contains("focus line"), "{out}");
    }
}
