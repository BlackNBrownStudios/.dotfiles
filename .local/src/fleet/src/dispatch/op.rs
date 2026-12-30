//! What every `fleet-dispatch store` op table shares: the row shape, the route of a call to the
//! table that lists its op, and the readers and printers an op body uses. Each module keeps its
//! own `OPS` and the doc lines of its ops; cli.rs only lists the tables.

use fleet_base::call::{emit, need, Call};
use fleet_base::json::{self, Value};

/// An op's body: its exit code, or the refusal that is exit 64.
pub(crate) type Op = fn(&Call) -> Result<i32, String>;

/// Each op: its name, the flags it takes, how many words, and its body.
pub(crate) type Ops = [(&'static str, &'static [&'static str], usize, Op)];

/// Flag lists as one `&'static [&str]`, built at compile time: an op that takes another table's
/// flags (headroom takes the load and live-held ones) names that table's list, never a copy of it.
macro_rules! flags {
    ($($list:expr),+ $(,)?) => {{
        const N: usize = 0 $(+ $list.len())+; // mechanism: the summed list lengths, no operator choice
        const ALL: [&str; N] = {
            let mut all = [""; N];
            let mut i = 0;
            $(
                let list: &[&str] = $list;
                let mut j = 0;
                while j < list.len() {
                    all[i] = list[j];
                    i += 1;
                    j += 1;
                }
            )+
            all
        };
        &ALL
    }};
}
pub(crate) use flags;

/// None when `ops` lists no op of this call's name, else the op run once its flags and words pass.
pub(crate) fn route(c: &Call, ops: &Ops) -> Option<Result<i32, String>> {
    let (_, known, words, op) = ops.iter().find(|(name, ..)| *name == c.op)?;
    Some(takes(c, known, *words).and_then(|()| op(c)))
}

/// Refuse a flag outside `known` and more words than `words`.
fn takes(c: &Call, known: &[&str], words: usize) -> Result<(), String> {
    c.refuse_unless(|k| known.contains(&k))?;
    match c.words.get(words) {
        Some(w) => Err(format!("{}: no word {w}", c.op)),
        None => Ok(()),
    }
}

/// The item's JSON on stdin: empty stdin is null; a text that does not parse refuses the call.
pub(crate) fn item(c: &Call) -> Result<Value, String> {
    let text = c.stdin_text()?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    json::parse(text).ok_or_else(|| format!("{}: stdin is no JSON value", c.op))
}

/// Print a text unless it is empty, exit 0: an empty answer is nothing on stdout, as the bash's was.
pub(crate) fn text_out(s: &str) -> i32 {
    if !s.is_empty() {
        emit(s);
    }
    0
}

pub(crate) fn line(l: Option<String>) -> i32 {
    text_out(&l.unwrap_or_default())
}

pub(crate) fn lines(out: Vec<String>) -> Result<i32, String> {
    if !out.is_empty() {
        emit(out.join("\n"));
    }
    Ok(0)
}

pub(crate) fn json_of(c: &Call, flag: &str) -> Result<Value, String> {
    json::parse(need(c, flag)?).ok_or(format!("{} {flag} is not JSON", c.op))
}

/// A flag's value as a whole number; its absence or any other text refuses the call.
pub(crate) fn int(c: &Call, flag: &str) -> Result<i64, String> {
    let v = need(c, flag)?;
    v.parse()
        .map_err(|_| format!("{}: {flag} {v} is not a whole number", c.op))
}

/// A predicate's answer as its exit code: 0 for yes, 1 for no.
pub(crate) fn verdict(yes: bool) -> i32 {
    i32::from(!yes)
}

/// A predicate's reason on stdout and exit 1, or nothing and exit 0.
pub(crate) fn answer(why: Option<String>) -> i32 {
    match why {
        Some(why) => {
            emit(why);
            1
        }
        None => 0,
    }
}

/// Whether the item on stdin passes `is`; a text that is no JSON is no item, as jq -e read it false.
pub(crate) fn item_is(c: &Call, is: impl Fn(&Value) -> bool) -> Result<bool, String> {
    Ok(json::parse(c.stdin_text()?.trim()).is_some_and(|it| is(&it)))
}
