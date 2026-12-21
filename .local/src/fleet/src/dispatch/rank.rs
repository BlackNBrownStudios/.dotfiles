//! The candidate records and `rank_fields` of the board walk (P241 of the port plan): the object a
//! walk emits for each open row, and the counted inputs (due, age, requested) and the `why` that
//! names what ranked it. Both walks (row-facts.sh cmd_candidates, fill.sh t3_rows) hand their
//! rows over as records, a row's fields split by US and each row ended by RS (no row text holds
//! either), so one call a board builds every object, and t3_picks and trainee_rows rank rows
//! through `rank-fields`.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! rank-fields --today YYYY-MM-DD [--missing 1] < JSON lines
//!                                        each row with due, due_in, age, req and why added; with --missing 1 only a row with no `why` (trainee_rows)
//! candidate-rows --mode open|t3 --profile P --project N --stage S --repo R [--pidle POOL] < records
//!                                        open also takes --today D and --active true|false; t3 takes --observer ERE (POSIX, case-blind; one that does not compile fails the op)
//!                                        one JSON line per record: open (cmd_candidates, ranked) fields `key US text US details-json US dsig US planned US plan US line US prio US priority US tier US worker US wrank US cleanup US sprint US uncommitted US nobody US kind US krank US fault US size US off US frank US gates US gwait US rdue US owner US signed`;
//!                                        t3 (t3_rows, not ranked: t3_picks does) fields `key US text US details-json US dsig US planned US body US line US prio US priority US order US size US cleanup US frank US sprint US uncommitted US gates US row-tier US signed`.
//!                                        A record that does not read is named on stderr and left out.

use super::op::Ops;
use super::rollup::s;
use crate::call::{emit, need};
use crate::ere::Ere;
use crate::json::{self, Value};

pub(super) const OPS: &Ops = &[
    ("rank-fields", &["--today", "--missing"], 0, |c| {
        let today = Today::new(need(c, "--today")?)?;
        let missing = c.flag("--missing").is_some_and(|m| m == "1");
        let regs = Regs::new();
        let mut out = Vec::new();
        for mut row in json::slurp(&c.stdin_text()?, "rank-fields")? {
            if !missing || !row.at("why").truthy() {
                rank_fields(&mut row, &today, &regs);
            }
            out.push(row.to_json());
        }
        if !out.is_empty() {
            emit(out.join("\n"));
        }
        Ok(0)
    }),
    (
        "candidate-rows",
        &[
            "--mode",
            "--profile",
            "--project",
            "--stage",
            "--repo",
            "--today",
            "--active",
            "--pidle",
            "--observer",
        ],
        0,
        |c| {
            let b = Board {
                profile: need(c, "--profile")?,
                project: need(c, "--project")?,
                stage: need(c, "--stage")?,
                repo: need(c, "--repo")?,
                pidle: c.flag("--pidle").unwrap_or(""),
            };
            let (text, regs) = (c.stdin_text()?, Regs::new());
            let rows = text.split('\x1e').collect::<Vec<_>>();
            // every record ends in RS, so the split leaves one empty piece after the last
            let rows = &rows[..rows.len().saturating_sub(1)];
            let mut out = Vec::new();
            let mut each = |built: &dyn Fn(&[&str]) -> Result<Value, String>| {
                for r in rows {
                    let f = r.split('\x1f').collect::<Vec<_>>();
                    match built(&f) {
                        Ok(v) => out.push(v.to_json()),
                        Err(e) => eprintln!(
                            "fleet-dispatch: board row {} left out: {e}",
                            f.first().copied().unwrap_or("")
                        ),
                    }
                }
            };
            match need(c, "--mode")? {
                "open" => {
                    let today = Today::new(need(c, "--today")?)?;
                    let active = Value::Bool(need(c, "--active")? == "true");
                    each(&|f| {
                        let mut v = open_row(&b, &active, f)?;
                        rank_fields(&mut v, &today, &regs);
                        Ok(v)
                    });
                }
                "t3" => {
                    let pat = need(c, "--observer")?;
                    let (req, obs) = (Ere::new("(^| )#requested( |$)"), Ere::icase(pat));
                    if !obs.ok() {
                        return Err(format!(
                            "candidate-rows: --observer {pat:?} is no POSIX ERE"
                        ));
                    }
                    each(&|f| t3_row(&b, (&req, &obs, pat.is_empty()), f));
                }
                m => return Err(format!("candidate-rows: --mode {m} is open or t3")),
            }
            if !out.is_empty() {
                emit(out.join("\n"));
            }
            Ok(0)
        },
    ),
];

/// What one board's records share.
pub(super) struct Board<'a> {
    pub(super) profile: &'a str,
    pub(super) project: &'a str,
    pub(super) stage: &'a str,
    pub(super) repo: &'a str,
    pub(super) pidle: &'a str,
}

/// The day a walk ranks against: `YYYY-MM-DD`, as `date +%F` and DISPATCH_TODAY give it.
pub(super) struct Today<'a> {
    text: &'a str,
    day: i64,
}

impl<'a> Today<'a> {
    pub(super) fn new(text: &'a str) -> Result<Today<'a>, String> {
        let day = day0(text).ok_or(format!("--today {text} is no YYYY-MM-DD date"))?;
        Ok(Today { text, day })
    }
}

/// The patterns a row's text is read by, compiled once a call.
pub(super) struct Regs {
    due: Ere,
    created: Ere,
    requested: Ere,
}

impl Regs {
    pub(super) fn new() -> Regs {
        let tag = |t: &str| {
            Ere::new(&format!(
                "(^|[[:space:]])#{t}([01][0-9])([0-3][0-9])([[:space:]]|$)"
            ))
        };
        Regs {
            due: tag("due"),
            created: tag("c"),
            requested: Ere::new("(^|[[:space:]])#requested([[:space:]]|$)"),
        }
    }
}

/// Days since 1970-01-01 of the civil date, `d` past the month's end carrying on into the next
/// month as `timegm` does for jq's `fromdateiso8601`.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468 + d - 1
}

/// jq's `"\($s)T00:00:00Z" | fromdateiso8601` in days: strptime takes a year of up to four digits, a
/// month of 1 to 12 and a day of 1 to 31 (not checked against the month), and nothing else.
fn day0(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    let part = |t: &str, len: usize, lo: i64, hi: i64| {
        let ok = !t.is_empty() && t.len() <= len && t.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| t.parse::<i64>().ok())
            .flatten()
            .filter(|n| (lo..=hi).contains(n))
    };
    if it.next().is_some() {
        return None;
    }
    Some(days_from_civil(part(y, 4, 0, 9999)?, part(m, 2, 1, 12)?, 1) + part(d, 2, 1, 31)? - 1)
}

/// Days from today to a row's `#<tag>MMDD` this year (jq's `offset`), none for a row with no such
/// tag or an impossible date.
fn offset(re: &Ere, body: &str, today: &Today) -> Option<i64> {
    if !re.is_match(body) {
        return None;
    }
    let year: String = today.text.chars().take(4).collect();
    let (m, d) = (re.group(body, 2), re.group(body, 3));
    Some(day0(&format!("{year}-{m}-{d}"))? - today.day)
}

/// The counted inputs of a row's rank: the days to its due date (its own `#due` or its release's,
/// whichever is sooner), the bucket that falls in, its age and whether it was requested.
struct Counted {
    dd: Option<i64>,
    rel: &'static str,
    due: i64,
    age: i64,
    req: i64,
}

fn counted(row: &Value, today: &Today, regs: &Regs) -> Counted {
    let text = row.at("text").as_str().unwrap_or("").to_string();
    let b = text.split("<!--").next().unwrap_or("");
    let own = offset(&regs.due, b, today).map(|n| if n < -180 { n + 365 } else { n });
    let rd = row
        .at("release_due")
        .as_str()
        .and_then(day0)
        .map(|d| d - today.day);
    let dd = [own, rd].into_iter().flatten().min();
    let release_sooner = match (rd, own) {
        (Some(_), None) => true,
        (Some(r), Some(o)) => r < o,
        _ => false,
    };
    let created = offset(&regs.created, b, today).map(|n| if n > 0 { n - 365 } else { n });
    let due = match dd {
        None => 3,
        Some(n) if n < 0 => 0,
        Some(0) => 1,
        Some(n) if n <= 3 => 2,
        Some(_) => 3,
    };
    Counted {
        dd,
        rel: if release_sooner { "release " } else { "" },
        due,
        age: created.map_or(0, |n| -n),
        req: i64::from(!regs.requested.is_match(b)),
    }
}

/// The words of a row's `why`, in the order the ranking reads them.
fn why_words(row: &Value, k: &Counted) -> Vec<String> {
    let nonempty = |key: &str| {
        row.at(key)
            .as_str()
            .filter(|w| !w.is_empty())
            .map(String::from)
    };
    let mut why: Vec<String> = Vec::new();
    if row.at("sprint").as_f64() == Some(0.0) {
        let unc = row.at("uncommitted").as_f64() == Some(1.0);
        why.push(
            if unc {
                "open sprint, uncommitted"
            } else {
                "open sprint"
            }
            .into(),
        );
    }
    if row.at("cleanup").as_f64() == Some(0.0) {
        why.push("cleanup".into());
    }
    why.extend(nonempty("pool_idle").map(|p| format!("idle pool {p}")));
    let rel = k.rel;
    match k.dd {
        Some(n) if n < 0 => why.push(format!("{rel}overdue {}d", -n)),
        Some(0) => why.push(format!("{rel}due today")),
        Some(n) if n <= 3 => why.push(format!("{rel}due in {n}d")),
        _ => {}
    }
    if k.req == 0 {
        why.push("requested".into());
    }
    why.extend(nonempty("worker"));
    why.extend(
        match row.at("prio").as_f64() {
            Some(0.0) => Some("#urgent"),
            Some(1.0) => Some("#high"),
            Some(2.0) => Some("#normal"),
            Some(3.0) => Some("#low"),
            _ => None,
        }
        .map(String::from),
    );
    if row.at("fault").truthy() {
        why.push("fault".into());
    }
    // join turns a null stage into an empty word, as jq's join does
    why.push(match row.at("stage") {
        Value::Null => String::new(),
        s => s.text(),
    });
    if k.age > 0 {
        why.push(format!("{}d old", k.age));
    }
    why
}

/// rank_fields: due (0 overdue, 1 today, 2 within three days, 3 later or none), due_in, age, req
/// and the `why` that names the counted inputs. A due date half a year back is next year's, a
/// created date in the future is last year's. The row's own `#due` against the release's
/// `release_due`: the sooner one counts, and the why says "release" when it is the release's.
pub(super) fn rank_fields(row: &mut Value, today: &Today, regs: &Regs) {
    let k = counted(row, today, regs);
    let int = |n: Option<i64>| n.map_or(Value::Null, |n| Value::Num(n as f64));
    row.put("due", int(Some(k.due)));
    row.put("due_in", int(k.dd));
    row.put("age", int(Some(k.age)));
    row.put("req", int(Some(k.req)));
    let why = why_words(row, &k).join(", ");
    row.put("why", Value::Str(why));
}

/// One record's field as the JSON jq's `fromjson` reads from it.
fn fj(s: &str) -> Result<Value, String> {
    json::parse(s).ok_or(format!("{s:?} is no JSON"))
}

fn is_one(v: &Value) -> Value {
    Value::Bool(v.as_f64() == Some(1.0))
}

/// The fields every record keeps in a place, or the refusal that leaves the row out.
fn fields<'a>(f: &[&'a str], n: usize) -> Result<Vec<&'a str>, String> {
    if f.len() < n {
        return Err(format!("a record of {} fields, {n} wanted", f.len()));
    }
    Ok(f.to_vec())
}

/// A cmd_candidates record's object, before it is ranked.
pub(super) fn open_row(b: &Board, active: &Value, f: &[&str]) -> Result<Value, String> {
    let f = fields(f, 27)?;
    let (plan, planned, fault) = (fj(f[5])?, fj(f[4])?, fj(f[18])?);
    let mut v = Value::obj(vec![
        ("profile", s(b.profile)),
        ("project", s(b.project)),
        ("stage", s(b.stage)),
        ("owner", s(f[25])),
        ("key", s(f[0])),
        ("text", s(f[1])),
        ("repo", s(b.repo)),
        ("prio", fj(f[7])?),
        ("priority", s(f[8])),
        ("tier", fj(f[9])?),
        ("line", s(f[6])),
        ("worker", s(f[10])),
        ("wrank", fj(f[11])?),
        ("frank", fj(f[21])?),
        ("cleanup", fj(f[12])?),
        ("sprint", fj(f[13])?),
        ("uncommitted", fj(f[14])?),
        ("details", fj(f[2])?),
        ("dsig", s(f[3])),
        ("planned", is_one(&planned)),
        ("kind", s(f[16])),
        ("krank", fj(f[17])?),
        ("fault", is_one(&fault)),
        ("row_size", s(f[19])),
    ]);
    if is_one(&plan) == Value::Bool(true) {
        v.put("plan", Value::Bool(true));
    }
    if !f[20].is_empty() {
        v.put("off", s(f[20]));
    }
    if !f[24].is_empty() {
        v.put("release_due", s(f[24]));
    }
    if !b.pidle.is_empty() {
        v.put("pool_idle", s(b.pidle));
    }
    if !f[23].is_empty() {
        v.put("gate_wait", s(f[23]));
    } else if !f[22].is_empty() && f[25] == "agent" {
        v.put("gated", Value::Bool(true));
        v.put("gates", s(f[22]));
        v.put("signed", Value::Bool(!f[26].is_empty()));
    }
    if !f[15].is_empty() {
        v.put("nobody", s(f[15]));
        v.put("active", active.clone());
    }
    Ok(v)
}

/// A t3_rows record's object: tier 3 by the gate, ranked `rank` -1 for what the human asked for,
/// 0 for an observer row (`obs`, case-blind; empty matches every row, as jq's `test("")` did), else 1.
pub(super) fn t3_row(
    b: &Board,
    (req, obs, any): (&Ere, &Ere, bool),
    f: &[&str],
) -> Result<Value, String> {
    let f = fields(f, 18)?;
    let (planned, order, body) = (fj(f[4])?, fj(f[9])?, f[5]);
    let row_tier = match f[16] {
        "" => Value::Null,
        t => json::tonumber(t).ok_or(format!("{t:?} is no tier"))?,
    };
    let rank = if req.is_match(body) {
        -1.0
    } else if any || obs.is_match(body) {
        0.0
    } else {
        1.0
    };
    let mut v = Value::obj(vec![
        ("profile", s(b.profile)),
        ("project", s(b.project)),
        ("stage", s(b.stage)),
        ("owner", s("agent")),
        ("key", s(f[0])),
        ("text", s(f[1])),
        ("repo", s(b.repo)),
        ("prio", fj(f[7])?),
        ("priority", s(f[8])),
        ("tier", Value::Num(3.0)),
        ("row_tier", row_tier),
        ("line", s(f[6])),
        ("order", order),
        ("wrank", Value::Num(0.0)),
        ("frank", fj(f[12])?),
        ("row_size", s(f[10])),
        ("cleanup", fj(f[11])?),
        ("sprint", fj(f[13])?),
        ("uncommitted", fj(f[14])?),
        ("details", fj(f[2])?),
        ("dsig", s(f[3])),
        ("planned", is_one(&planned)),
        ("rank", Value::Num(rank)),
    ]);
    if !b.pidle.is_empty() {
        v.put("pool_idle", s(b.pidle));
    }
    if !f[15].is_empty() {
        v.put("gated", Value::Bool(true));
        v.put("gates", s(f[15]));
        v.put("signed", Value::Bool(!f[17].is_empty()));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-11-05";

    fn ranked(row: &str) -> Value {
        let mut v = json::parse(row).unwrap();
        rank_fields(&mut v, &Today::new(TODAY).unwrap(), &Regs::new());
        v
    }

    fn why(row: &str) -> String {
        ranked(row).at("why").text()
    }

    #[test]
    fn a_date_is_days_from_the_epoch_and_a_day_past_the_month_carries_on() {
        assert_eq!(day0("1970-01-01"), Some(0));
        assert_eq!(day0("2026-11-05"), Some(20_762));
        assert_eq!(day0("2026-02-30"), day0("2026-03-02"));
        assert_eq!(day0("2026-13-01"), None);
        assert_eq!(day0("2026-00-10"), None);
        assert_eq!(day0("2026-11-32"), None);
        assert_eq!(day0("2026-11-05T00:00:00Z"), None);
        assert!(Today::new("not a day").is_err());
    }

    #[test]
    fn a_row_due_today_ranks_in_the_due_bucket_and_says_so() {
        let v = ranked(r##"{"text": "- [ ] x #due1105", "prio": 1, "stage": "beta"}"##);
        assert_eq!(v.at("due").to_json(), "1");
        assert_eq!(v.at("due_in").to_json(), "0");
        assert_eq!(v.at("req").to_json(), "1");
        assert_eq!(v.at("why").text(), "due today, #high, beta");
        // a due date past a week back reads overdue, three days ahead due in 3d, four ahead later
        assert_eq!(
            why(r##"{"text": "- [ ] x #due1101", "prio": 2, "stage": "beta"}"##),
            "overdue 4d, #normal, beta"
        );
        assert_eq!(
            why(r##"{"text": "- [ ] x #due1108", "prio": 2, "stage": "beta"}"##),
            "due in 3d, #normal, beta"
        );
        let later = ranked(r##"{"text": "- [ ] x #due1109", "prio": 2, "stage": "beta"}"##);
        assert_eq!(later.at("due").to_json(), "3");
        assert_eq!(later.at("why").text(), "#normal, beta");
    }

    #[test]
    fn a_due_date_half_a_year_back_is_next_years() {
        // #due0509 is 180 days back from 2026-11-05: still this year's, overdue
        assert_eq!(
            why(r##"{"text": "- [ ] x #due0509", "prio": 3, "stage": "prod"}"##),
            "overdue 180d, #low, prod"
        );
        // #due0301 is 249 days back, past half a year: 2027-03-01, 116 days ahead
        assert_eq!(
            ranked(r##"{"text": "- [ ] x #due0301"}"##)
                .at("due_in")
                .to_json(),
            "116"
        );
        assert_eq!(
            ranked(r##"{"text": "- [ ] x #due0101"}"##)
                .at("due_in")
                .to_json(),
            "57"
        );
    }

    #[test]
    fn the_sooner_of_the_row_and_its_release_is_the_due_date_and_the_why_names_the_release() {
        assert_eq!(
            ranked(
                r##"{"text": "- [ ] x", "release_due": "2026-11-06", "prio": 1, "stage": "beta"}"##
            )
            .at("why")
            .text(),
            "release due in 1d, #high, beta"
        );
        // the row's own date is sooner than the target
        assert_eq!(
            why(
                r##"{"text": "- [ ] x #due1105", "release_due": "2026-11-06", "prio": 1, "stage": "beta"}"##
            ),
            "due today, #high, beta"
        );
        // a release date that does not read counts for nothing
        assert_eq!(
            why(r##"{"text": "- [ ] x", "release_due": "soon", "prio": 1, "stage": "beta"}"##),
            "#high, beta"
        );
    }

    #[test]
    fn requested_is_a_whole_tag_and_a_comment_is_no_part_of_the_row() {
        assert_eq!(
            why(r##"{"text": "- [ ] x #low #requested", "prio": 3, "stage": "beta"}"##),
            "requested, #low, beta"
        );
        // NEGATIVE CONTROL: a lookalike and a tag inside the id comment are not #requested
        assert_eq!(
            why(
                r##"{"text": "- [ ] x #requested-ish <!-- #requested -->", "prio": 1, "stage": "beta"}"##
            ),
            "#high, beta"
        );
    }

    #[test]
    fn the_why_lists_sprint_cleanup_pool_worker_fault_stage_and_age_in_order() {
        let row = r##"{"text": "- [ ] x #c1104", "prio": 0, "stage": "alpha", "sprint": 0, "uncommitted": 1,
            "cleanup": 0, "pool_idle": "pool-a", "worker": "fleet", "fault": true}"##;
        assert_eq!(
            why(row),
            "open sprint, uncommitted, cleanup, idle pool pool-a, fleet, #urgent, fault, alpha, 1d old"
        );
        // a row with no sprint, cleanup or priority names only its stage; a future created date is last year's
        let v = ranked(r##"{"text": "- [ ] x #c1106", "stage": "beta"}"##);
        assert_eq!(v.at("age").to_json(), "364");
        assert_eq!(v.at("why").text(), "beta, 364d old");
        assert_eq!(
            ranked(r##"{"text": "- [ ] x", "sprint": 1}"##)
                .at("why")
                .text(),
            ""
        );
    }

    fn rec(f: &[&str]) -> Vec<&'static str> {
        f.iter()
            .map(|x| &*Box::leak(x.to_string().into_boxed_str()))
            .collect()
    }

    const BOARD: Board = Board {
        profile: "bnb",
        project: "game",
        stage: "beta",
        repo: "/r/game",
        pidle: "",
    };

    fn open_fields() -> Vec<&'static str> {
        rec(&[
            "k1",
            "- [ ] game plain #c1001",
            "\"d\"",
            "sg",
            "0",
            "0",
            "ln",
            "1",
            "high",
            "2",
            "fleet",
            "1",
            "1",
            "1",
            "0",
            "",
            "fix",
            "0",
            "0",
            "M",
            "",
            "7000000",
            "",
            "",
            "",
            "agent",
            "",
        ])
    }

    #[test]
    fn an_open_record_is_the_candidate_object_with_what_its_gates_and_nobody_add() {
        let f = open_fields();
        let v = open_row(&BOARD, &Value::Bool(false), &f).unwrap();
        assert_eq!(
            v.to_json(),
            r##"{"profile":"bnb","project":"game","stage":"beta","owner":"agent","key":"k1","text":"- [ ] game plain #c1001","repo":"/r/game","prio":1,"priority":"high","tier":2,"line":"ln","worker":"fleet","wrank":1,"frank":7000000,"cleanup":1,"sprint":1,"uncommitted":0,"details":"d","dsig":"sg","planned":false,"kind":"fix","krank":0,"fault":false,"row_size":"M"}"##
        );
    }

    #[test]
    fn an_open_records_gates_and_nobody_add_their_fields_and_a_bad_field_leaves_it_out() {
        let f = open_fields();
        // a gate wait, and a row whose gates all cleared: gated, signed by a sign-off
        let mut g = f.clone();
        g[22] = "ask/ab/x";
        g[23] = "waits on ask/ab/x";
        g[20] = "kind x is off";
        let v = open_row(&BOARD, &Value::Bool(false), &g).unwrap();
        assert_eq!(v.at("gate_wait").text(), "waits on ask/ab/x");
        assert_eq!(v.at("off").text(), "kind x is off");
        assert!(v.get("gated").is_none());
        let mut g = f.clone();
        (g[22], g[26], g[24]) = ("ask/ab/x", "1", "2026-11-06");
        let v = open_row(&BOARD, &Value::Bool(false), &g).unwrap();
        assert_eq!(v.at("gated").to_json(), "true");
        assert_eq!(v.at("signed").to_json(), "true");
        assert_eq!(v.at("release_due").text(), "2026-11-06");
        // a human-owned row's cleared gates make it no gated row
        let mut g = f.clone();
        (g[22], g[25]) = ("ask/ab/x", "human");
        assert!(open_row(&BOARD, &Value::Bool(false), &g)
            .unwrap()
            .get("gated")
            .is_none());
        // a row no worker takes names why, and says whether its repo saw work in the last day
        let mut g = f.clone();
        (g[10], g[15]) = ("", "no worker covers game");
        let v = open_row(&BOARD, &Value::Bool(true), &g).unwrap();
        assert_eq!(
            (v.at("nobody").text(), v.at("active").to_json()),
            ("no worker covers game".into(), "true".into())
        );
        // a field that is no JSON leaves the row out
        let mut g = f.clone();
        g[11] = "";
        assert!(open_row(&BOARD, &Value::Bool(false), &g).is_err());
        assert!(open_row(&BOARD, &Value::Bool(false), &f[..10]).is_err());
    }

    #[test]
    fn a_t3_record_ranks_requested_first_then_observer_rows_then_the_rest() {
        let (req, obs) = (
            Ere::new("(^| )#requested( |$)"),
            Ere::icase("#kpi/|^(fix)\\(watch\\):"),
        );
        let row = |body: &str, tier: &str, gates: &str| {
            let f = rec(&[
                "k", "- [ ] x", "\"\"", "none", "0", body, "ln", "1", "high", "4", "S", "1",
                "null", "1", "0", gates, tier, "",
            ]);
            t3_row(&BOARD, (&req, &obs, false), &f).unwrap()
        };
        assert_eq!(row("a #requested", "", "").at("rank").to_json(), "-1");
        assert_eq!(row("a #KPI/x", "", "").at("rank").to_json(), "0");
        assert_eq!(row("watch(runner): x", "", "").at("rank").to_json(), "1");
        assert_eq!(row("fix(watch): x", "", "").at("rank").to_json(), "0");
        assert_eq!(row("a plain row", "", "").at("rank").to_json(), "1");
        let v = row("a plain row", "3", "ask/ab/x");
        assert_eq!(v.at("row_tier").to_json(), "3");
        assert_eq!(v.at("order").to_json(), "4");
        assert_eq!(
            (v.at("gated").to_json(), v.at("signed").to_json()),
            ("true".into(), "false".into())
        );
        assert!(row("a plain row", "", "").get("gated").is_none());
        assert_eq!(row("a plain row", "", "").at("row_tier").to_json(), "null");
        // an empty observer pattern matches every row, as jq's test("") does
        let f = rec(&[
            "k", "- [ ] x", "\"\"", "none", "0", "plain", "ln", "1", "high", "4", "S", "1", "null",
            "1", "0", "", "", "",
        ]);
        assert_eq!(
            t3_row(&BOARD, (&req, &obs, true), &f)
                .unwrap()
                .at("rank")
                .to_json(),
            "0"
        );
    }
}
