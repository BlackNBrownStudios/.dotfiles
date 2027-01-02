//! The fleet crates' one JSON value model: `Value`, with the jq behaviour every port copies (jq's
//! ordering, `//`, `length`, `sort_by`, `group_by`, pretty print and number printing).
//! `parse` takes one value, as jq's `fromjson` does; `stream` reads every value in a text, as
//! jq's `inputs` does; `quote` writes a string as `jq -c` would.
//!
//! Why this is not `serde_json::Value`, which agent-core brings into the build. Each point was
//! measured on serde_json 1.0.154 (the lock's), and each changes what a fleet tool prints:
//! - Keys: a `Map` is a BTreeMap, so `{"b":1,"a":2}` prints `{"a":2,"b":1}`. jq keeps the input
//!   order. The `preserve_order` feature restores it, as one new lock entry (indexmap).
//! - Numbers: `1e2` prints `100.0` and `4.0` is a float, where jq 1.8 prints `1E+2` and `4.0`.
//!   The `arbitrary_precision` feature keeps the written text, but cargo unifies a feature across
//!   the build, so it would also reach agent-core's own use of serde_json.
//! - NaN: no `Number` holds one, and `Value::from(f64::NAN)` is `null`. jq sorts nan below every
//!   number but above null. `Value::Num(NAN)` at least ranks with the numbers in `cmp`, though
//!   `cmp` treats it as equal to any number rather than below them.
//! - Sites: about 1,300 matches on this enum's variants in 56 files would each change, and the
//!   ports' parity tests run only in CI, so a miss shows after the push.
//!
//! So this stays the one jq-compatible layer, never a second model beside serde_json's: no fleet
//! code names `serde_json` (agent-core's records are serde structs, read through their own types),
//! and `fleet_names_no_other_json_model` fails the build when one does. A move onto serde_json
//! starts by dropping those three reasons: the features above, a nan stand-in, and its own diff
//! against the jq outputs the ports' tests pin.

#[derive(Debug, Clone, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Num(f64),
    /// A number read from text whose written form is not the one `num` prints (`4.0`, `0.10`):
    /// jq 1.7 and later print such a literal as written until arithmetic touches it, so a value
    /// passed through unchanged keeps its text. Only the parser makes one; read it with `as_f64`.
    Lit(f64, Box<str>),
    Str(String),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
}

/// jq's equality: numbers by value, whatever their written form.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Arr(a), Value::Arr(b)) => a == b,
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (a, b) => matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if x == y),
        }
    }
}

/// `Value::put` on any ordered key list: an existing key keeps its place and takes the value, a
/// new one goes last.
pub fn put_key<V>(kv: &mut Vec<(String, V)>, key: &str, v: V) {
    match kv.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = v,
        None => kv.push((key.to_string(), v)),
    }
}

impl Value {
    /// Whether the value is JSON null (jq's `== null`).
    pub fn is_null(&self) -> bool {
        *self == Value::Null
    }

    /// A number's value, whatever its written form; `None` for any other value (jq's `numbers`).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(n) | Value::Lit(n, _) => Some(*n),
            _ => None,
        }
    }

    /// The value of `key` in an object; `None` for a missing key or a non-object.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The items of an array, none for any other value (jq's `.[]?`).
    pub fn items(&self) -> &[Value] {
        match self {
            Value::Arr(a) => a,
            _ => &[],
        }
    }

    /// The entries of an object, none for any other value (jq's `to_entries[]?`).
    pub fn entries(&self) -> &[(String, Value)] {
        match self {
            Value::Obj(kv) => kv,
            _ => &[],
        }
    }

    /// How jq's string interpolation shows it: a string raw, anything else as compact JSON.
    pub fn text(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            other => other.to_json(),
        }
    }

    pub fn to_json(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Num(n) => num(*n),
            Value::Lit(_, text) => text.to_string(),
            Value::Str(s) => quote(s),
            Value::Arr(a) => format!(
                "[{}]",
                a.iter().map(Value::to_json).collect::<Vec<_>>().join(",")
            ),
            Value::Obj(kv) => format!(
                "{{{}}}",
                kv.iter()
                    .map(|(k, v)| format!("{}:{}", quote(k), v.to_json()))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}

impl Value {
    /// jq's `type`: the name its errors give a value.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Num(_) | Value::Lit(..) => "number",
            Value::Str(_) => "string",
            Value::Arr(_) => "array",
            Value::Obj(_) => "object",
        }
    }

    /// jq's truth: everything but `null` and `false`.
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Null | Value::Bool(false))
    }

    /// `.key` as jq reads it on an object: the last value a repeated key has, `null` for a
    /// missing key or a non-object.
    pub fn at(&self, key: &str) -> &Value {
        match self {
            Value::Obj(kv) => kv
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map_or(&Value::Null, |(_, v)| v),
            _ => &Value::Null,
        }
    }

    /// The string at `.key`, empty for anything else.
    pub fn str_at(&self, key: &str) -> &str {
        self.at(key).as_str().unwrap_or("")
    }

    /// `a // b` for a key: its value unless that is `null` or `false`.
    pub fn or<'a>(&'a self, key: &str, alt: &'a Value) -> &'a Value {
        Some(self.at(key)).filter(|v| v.truthy()).unwrap_or(alt)
    }

    /// jq's `length`: of an array or object its entries, of a string its codepoints, of a number
    /// its absolute value, of null 0 (a boolean has none; read as 0).
    pub fn len(&self) -> f64 {
        match self {
            Value::Arr(a) => a.len() as f64,
            Value::Obj(kv) => kv.len() as f64,
            Value::Str(s) => s.chars().count() as f64,
            Value::Num(n) | Value::Lit(n, _) => n.abs(),
            Value::Null | Value::Bool(_) => 0.0,
        }
    }

    /// What `jq` (no `-c`) prints: two-space indent, `"key": value`, an empty array or object
    /// on one line.
    pub fn to_pretty(&self) -> String {
        let mut out = String::new();
        self.pretty_into(&mut out, 0);
        out
    }

    fn pretty_into(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, d: usize| out.extend(std::iter::repeat_n("  ", d));
        match self {
            Value::Arr(a) if !a.is_empty() => {
                out.push_str("[\n");
                for (i, v) in a.iter().enumerate() {
                    pad(out, depth + 1);
                    v.pretty_into(out, depth + 1);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push(']');
            }
            Value::Obj(kv) if !kv.is_empty() => {
                out.push_str("{\n");
                for (i, (k, v)) in kv.iter().enumerate() {
                    pad(out, depth + 1);
                    out.push_str(&quote(k));
                    out.push_str(": ");
                    v.pretty_into(out, depth + 1);
                    out.push_str(if i + 1 < kv.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push('}');
            }
            v => out.push_str(&v.to_json()),
        }
    }
}

impl Value {
    /// An object of these keys in this order, as a jq object literal builds it.
    pub fn obj(kv: Vec<(&str, Value)>) -> Value {
        Value::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// The value at `path`, a key per step; null where one is missing, as jq's `.a.b`.
    pub fn dig(&self, path: &[&str]) -> &Value {
        path.iter().fold(self, |v, k| v.at(k))
    }

    /// The fields named, null where one is missing, as jq's `{a, b}`.
    pub fn fields(&self, keys: &[&str]) -> Value {
        Value::obj(keys.iter().map(|k| (*k, self.at(k).clone())).collect())
    }

    /// jq's `. + {key: v}` on an object: an existing key keeps its place and takes the value,
    /// a new one goes last. A non-object is left as it is.
    pub fn put(&mut self, key: &str, v: Value) {
        if let Value::Obj(kv) = self {
            put_key(kv, key, v);
        }
    }

    /// jq's `del(.key)` on an object; a non-object is left as it is.
    pub fn remove(&mut self, key: &str) {
        if let Value::Obj(kv) = self {
            kv.retain(|(k, _)| k != key);
        }
    }

    /// The number a value holds; anything else reads 0 (jq's arithmetic on the fields read here,
    /// which are always numbers when present).
    pub fn f(&self) -> f64 {
        self.as_f64().unwrap_or(0.0)
    }
}

/// `.key // ""` of a string field: "" when it is missing, null or no string.
pub fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.at(key).as_str().unwrap_or("")
}

/// jq's `sort_by(f)`: a stable sort by jq's order of each item's key.
pub fn sort_by<T>(items: Vec<T>, f: impl Fn(&T) -> Value) -> Vec<T> {
    let mut keyed: Vec<(Value, T)> = items.into_iter().map(|x| (f(&x), x)).collect();
    keyed.sort_by(|a, b| cmp(&a.0, &b.0));
    keyed.into_iter().map(|(_, x)| x).collect()
}

/// jq's `unique`: sorted, one of each run of equal values.
pub fn unique(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by(cmp);
    v.dedup_by(|a, b| cmp(a, b).is_eq());
    v
}

/// jq's `group_by(f)`: `sort_by(f)`, then each run of equal keys as one group, in key order.
pub fn group_by<T>(items: Vec<T>, f: impl Fn(&T) -> Value) -> Vec<Vec<T>> {
    let mut keyed: Vec<(Value, T)> = items.into_iter().map(|x| (f(&x), x)).collect();
    keyed.sort_by(|a, b| cmp(&a.0, &b.0));
    let mut out: Vec<Vec<T>> = Vec::new();
    let mut last: Option<Value> = None;
    for (k, x) in keyed {
        match (&last, out.last_mut()) {
            (Some(l), Some(g)) if cmp(l, &k).is_eq() => g.push(x),
            _ => {
                out.push(vec![x]);
                last = Some(k);
            }
        }
    }
    out
}

/// `v >= min` in jq's order.
pub fn at_least(v: &Value, min: i64) -> bool {
    cmp(v, &Value::Num(min as f64)) != std::cmp::Ordering::Less
}

/// jq's order of values: null, false, true, numbers, strings (by bytes), arrays (element by
/// element), objects (by their sorted keys, then those keys' values).
pub fn cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let rank = |v: &Value| match v {
        Value::Null => 0,
        Value::Bool(false) => 1,
        Value::Bool(true) => 2,
        Value::Num(_) | Value::Lit(..) => 3,
        Value::Str(_) => 4,
        Value::Arr(_) => 5,
        Value::Obj(_) => 6,
    };
    match (a, b) {
        (Value::Num(x) | Value::Lit(x, _), Value::Num(y) | Value::Lit(y, _)) => {
            x.partial_cmp(y).unwrap_or(Ordering::Equal)
        }
        (Value::Str(x), Value::Str(y)) => x.as_bytes().cmp(y.as_bytes()),
        (Value::Arr(x), Value::Arr(y)) => x
            .iter()
            .zip(y)
            .map(|(p, q)| cmp(p, q))
            .find(|o| o.is_ne())
            .unwrap_or(x.len().cmp(&y.len())),
        (Value::Obj(x), Value::Obj(y)) => {
            fn keys(kv: &[(String, Value)]) -> Vec<&str> {
                let mut k: Vec<&str> = kv.iter().map(|(k, _)| k.as_str()).collect();
                k.sort_unstable();
                k.dedup();
                k
            }
            let (kx, ky) = (keys(x), keys(y));
            kx.cmp(&ky).then_with(|| {
                kx.iter()
                    .map(|k| cmp(a.at(k), b.at(k)))
                    .find(|o| o.is_ne())
                    .unwrap_or(Ordering::Equal)
            })
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// jq's `unique | length`: how many distinct values, as `cmp` tells them apart.
/// jq's `.key`: the value, null for a missing key or a null, an error for any other non-object.
pub fn index<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(key)),
        _ => Err(format!("cannot index {} with \"{key}\"", v.to_json())),
    }
}

/// `agent_core::percentile` of the values in jq's order, null for none.
pub fn pct(mut v: Vec<&Value>, p: usize) -> Value {
    v.sort_by(|a, b| cmp(a, b));
    agent_core::percentile(&v, p).map_or(Value::Null, |x| (*x).clone())
}

/// `pct` of plain numbers.
pub fn pct_of(mut v: Vec<f64>, p: usize) -> Value {
    v.sort_by(f64::total_cmp);
    agent_core::percentile(&v, p).map_or(Value::Null, |x| Value::Num(*x))
}

/// The middle value in jq's order, as it was written, or `agent_core::median` of the two middle
/// numbers (null when either is not one, where the jq failed).
pub fn median(mut v: Vec<&Value>) -> Value {
    v.sort_by(|a, b| cmp(a, b));
    let n = v.len();
    match (n, n % 2) {
        (0, _) => Value::Null,
        (_, 1) => v[n / 2].clone(),
        _ => match (v[n / 2 - 1].as_f64(), v[n / 2].as_f64()) {
            (Some(a), Some(b)) => median_of(&[a, b]),
            _ => Value::Null,
        },
    }
}

/// `agent_core::median` as a value, null for none.
pub fn median_of(v: &[f64]) -> Value {
    agent_core::median(v).map_or(Value::Null, Value::Num)
}

pub fn distinct<'a>(items: impl IntoIterator<Item = &'a Value>) -> usize {
    let mut v: Vec<&Value> = items.into_iter().collect();
    v.sort_by(|a, b| cmp(a, b));
    v.dedup_by(|a, b| cmp(a, b) == std::cmp::Ordering::Equal);
    v.len()
}

/// The first `n` codepoints of `s` (jq's `.[0:n]` on a string).
pub fn head(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// A value as jq's `join` writes it: null as nothing, a string raw, any other value as JSON.
pub fn join_cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        v => v.text(),
    }
}

/// One `@tsv` cell: null as nothing, a string with its backslash, tab, newline and return
/// escaped, any other scalar as JSON; an array or object is an error, as jq's.
pub fn tsv_cell(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Null => String::new(),
        Value::Str(s) => tsv_escape(s),
        Value::Arr(_) | Value::Obj(_) => {
            return Err(format!("{} is not valid in a tsv row", v.to_json()))
        }
        v => v.to_json(),
    })
}

/// `@tsv`'s escape of a string: a backslash, tab, newline and return.
pub fn tsv_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// `. != ""` on `(.k // "")`: set to anything but null, false or "".
pub fn set(v: &Value) -> bool {
    v.truthy() && v.as_str() != Some("")
}

/// The value's text, "" for null or false.
pub fn truthy_text(v: &Value) -> String {
    or_alt(v, "")
}

/// jq's `.k // "alt"` as text: the value's text unless it is null or false, else ALT.
pub fn or_alt(v: &Value, alt: &str) -> String {
    if v.truthy() {
        v.text()
    } else {
        alt.to_string()
    }
}

/// A value as `$(jq -r ...)` hands it to bash: a string raw, anything else as compact JSON, with
/// the trailing newlines command substitution strips.
pub fn shell_text(v: &Value) -> String {
    v.text().trim_end_matches('\n').to_string()
}

/// `$(jq -r '.key // empty')`: the key's text when jq reads it as true, else nothing.
pub fn key_text(it: &Value, key: &str) -> String {
    let v = it.at(key);
    if v.truthy() {
        shell_text(v)
    } else {
        String::new()
    }
}

/// jq's `.[]?`: an array's items or an object's values, nothing for any other value.
pub fn each(v: &Value) -> Vec<&Value> {
    match v {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, x)| x).collect(),
        _ => vec![],
    }
}

/// jq's `.[]`: an array's items or an object's values; any other value cannot be iterated.
pub fn each_strict(v: &Value) -> Result<Vec<&Value>, String> {
    match v {
        Value::Arr(a) => Ok(a.iter().collect()),
        Value::Obj(kv) => Ok(kv.iter().map(|(_, x)| x).collect()),
        other => Err(format!("cannot iterate over {}", other.to_json())),
    }
}

/// jq's `x // null`: the value, null for false.
pub fn truthy_or_null(v: &Value) -> Value {
    if v.truthy() {
        v.clone()
    } else {
        Value::Null
    }
}

/// Each item's text.
pub fn texts(v: &Value) -> Vec<String> {
    v.items().iter().map(Value::text).collect()
}

/// `s` as a JSON string, null when empty (jq's `if . == "" then null end`).
pub fn str_or_null(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::Str(s.into())
    }
}

/// The number, null with none.
pub fn num_or_null(n: Option<f64>) -> Value {
    n.map_or(Value::Null, Value::Num)
}

/// The text at `key` as jq's `// ""` reads it: empty for null, false and none.
pub fn text_at(v: &Value, key: &str) -> String {
    truthy_text(v.at(key))
}

/// A count as a JSON number.
pub fn count(n: usize) -> Value {
    Value::Num(n as f64)
}

/// A string as a value.
pub fn text(s: &str) -> Value {
    Value::Str(s.to_string())
}

/// `.k // empty` as `jq -r` prints it: empty for a missing, null or false value.
pub fn or_empty(v: &Value, k: &str) -> String {
    let x = v.at(k);
    if x.truthy() {
        x.text()
    } else {
        String::new()
    }
}

/// `v // "-"` as text: the value unless it is null or false.
pub fn or_dash(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        "-".into()
    }
}

/// jq's largest double, which it prints for infinity.
const BIGGEST: &str = "1.7976931348623157e+308";

/// A number value.
pub fn n(x: f64) -> Value {
    Value::Num(x)
}

/// A number as jq prints it: whole numbers without a fraction; nan as `null`, infinity as the
/// largest double.
pub fn num(n: f64) -> String {
    if n.is_nan() {
        "null".into()
    } else if n.is_infinite() {
        format!("{}{BIGGEST}", if n < 0.0 { "-" } else { "" })
    } else if n.fract() == 0.0 && n.abs() < 1e17 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// jq 1.8's `tonumber` on a string: `None` where jq fails. A decimal keeps its written digits and
/// scale, printed as decNumber's scientific string (`1.0` as `1.0`, `1e2` as `1E+2`, `007` as `7`,
/// `0.0000001` as `1E-7`); `nan` and `snan` (any case, signed) read as nan, `inf` and `infinity`
/// as the largest double. Past decNumber's exponent range (an adjusted exponent over 999999999,
/// or a scale under -1147483646) it reads as jq does: infinity, or a zero of that scale.
pub fn tonumber(s: &str) -> Option<Value> {
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let sign = if neg { "-" } else { "" };
    match body.to_ascii_lowercase().as_str() {
        "nan" | "snan" => Some(Value::Num(f64::NAN)),
        "inf" | "infinity" => Some(biggest(neg)),
        _ => decimal(body, sign),
    }
}

/// The largest double, signed, as jq prints an infinity.
fn biggest(neg: bool) -> Value {
    let big = if neg { f64::MIN } else { f64::MAX };
    Value::Lit(
        big,
        format!("{}{BIGGEST}", if neg { "-" } else { "" }).into(),
    )
}

/// An exponent's digits, signed, saturating well past decNumber's range: `None` where not digits.
fn exponent(x: &str) -> Option<i64> {
    let (eneg, x) = match x.as_bytes().first() {
        Some(b'-') => (true, &x[1..]),
        Some(b'+') => (false, &x[1..]),
        _ => (false, x),
    };
    if x.is_empty() || !x.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mag = x.bytes().fold(0i64, |a, c| {
        a.saturating_mul(10)
            .saturating_add(i64::from(c - b'0'))
            .min(1 << 60)
    });
    Some(if eneg { -mag } else { mag })
}

/// A signed decimal's body (digits, a point, an exponent) as decNumber prints it.
fn decimal(body: &str, sign: &str) -> Option<Value> {
    let (mantissa, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |t: &str| t.bytes().all(|c| c.is_ascii_digit());
    if !digits(int) || !digits(frac) || int.len() + frac.len() == 0 {
        return None;
    }
    let e = exp.map_or(Some(0), exponent)? - frac.len() as i64;
    let all = format!("{int}{frac}");
    let coef = match all.trim_start_matches('0') {
        "" => "0",
        c => c,
    };
    let zero = coef == "0";
    let adjusted = e.saturating_add(coef.len() as i64 - 1);
    if !zero && adjusted > 999_999_999 {
        return Some(biggest(sign == "-"));
    }
    let (coef, e) = if zero {
        (coef, e.clamp(-1_147_483_646, 999_999_999))
    } else if e < -1_147_483_646 {
        ("0", -1_147_483_646)
    } else {
        (coef, e)
    };
    let text = format!("{sign}{}", scientific(coef, e));
    let n = text.parse::<f64>().unwrap_or(0.0);
    Some(Value::Lit(n, text.into()))
}

/// decNumber's to-scientific-string of `coef` (digits, no leading zero but a lone 0) times 10^`e`.
fn scientific(coef: &str, e: i64) -> String {
    let n = coef.len() as i64;
    let adjusted = e + n - 1;
    if e <= 0 && adjusted >= -6 {
        let point = n + e;
        return if e == 0 {
            coef.to_string()
        } else if point > 0 {
            format!("{}.{}", &coef[..point as usize], &coef[point as usize..])
        } else {
            format!("0.{}{coef}", "0".repeat((-point) as usize))
        };
    }
    let rest = if n > 1 {
        format!(".{}", &coef[1..])
    } else {
        String::new()
    };
    let (sign, mag) = if adjusted < 0 {
        ('-', -adjusted)
    } else {
        ('+', adjusted)
    };
    format!("{}{rest}E{sign}{mag}", &coef[..1])
}

/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?`: a literal jq prints as written. One with an exponent jq
/// rewrites in decNumber's form (`1e2` as `1E+2`), which `num` does not copy; it reads as its value.
pub fn plain_decimal(t: &str) -> bool {
    let t = t.strip_prefix('-').unwrap_or(t);
    let (int, frac) = t.split_once('.').unwrap_or((t, "1"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    digits(int) && (int == "0" || !int.starts_with('0')) && digits(frac)
}

/// `s` as a JSON string literal.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The JSON number `s` spells, `None` for anything else (jq's `tonumber? // null` on JSON text).
pub fn number(s: &str) -> Option<Value> {
    parse(s).filter(|v| v.as_f64().is_some())
}

/// One JSON value filling all of `s` (whitespace around it aside); `None` when it is not one.
pub fn parse(s: &str) -> Option<Value> {
    let mut p = Parser {
        b: s.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.value()?;
    p.ws();
    (p.i == p.b.len()).then_some(v)
}

/// `text` (one JSON object) with its top-level `key` set to the JSON value `raw`, every other byte
/// kept, so a number jq would round or a layout a human chose survives. Each copy of a repeated key
/// is set; a missing key goes after the last member. `None` when `text` is not one object.
pub fn set_top_key(text: &str, key: &str, raw: &str) -> Option<String> {
    if !matches!(parse(text)?, Value::Obj(_)) {
        return None;
    }
    let open = text.bytes().position(|c| !c.is_ascii_whitespace())?;
    let (mems, close) = members(text, open)?;
    let mut out = text.to_string();
    let spans: Vec<_> = mems.iter().filter(|m| m.key == key).collect();
    if spans.is_empty() {
        let member = format!("{}: {raw}", quote(key));
        match mems.last() {
            Some(m) => out.insert_str(m.value.end, &format!(", {member}")),
            None => out.insert_str(close, &member),
        }
    } else {
        for m in spans.into_iter().rev() {
            out.replace_range(m.value.clone(), raw);
        }
    }
    Some(out)
}

/// One member of a JSON object as its text lays it out: the key, the byte offset of the key's
/// opening quote, and the byte range of the value.
pub struct Member {
    pub key: String,
    pub at: usize,
    pub value: std::ops::Range<usize>,
}

/// The members of the object whose `{` is byte `open` of `text`, and the offset of its `}`: the
/// spans an edit that keeps every other byte works from. `None` when no object starts there or it
/// does not parse.
pub fn members(text: &str, open: usize) -> Option<(Vec<Member>, usize)> {
    if text.as_bytes().get(open) != Some(&b'{') {
        return None;
    }
    let mut p = Parser {
        b: text.as_bytes(),
        i: open + 1,
        depth: 1,
    };
    let mut out = Vec::new();
    p.ws();
    if p.eat("}") {
        return Some((out, p.i - 1));
    }
    loop {
        p.ws();
        let at = p.i;
        let key = p.string()?;
        p.ws();
        if !p.eat(":") {
            return None;
        }
        p.ws();
        let start = p.i;
        p.value()?;
        out.push(Member {
            key,
            at,
            value: start..p.i,
        });
        p.ws();
        if p.eat("}") {
            return Some((out, p.i - 1));
        }
        if !p.eat(",") {
            return None;
        }
    }
}

/// Every JSON value in `s`, one after another as jq's `inputs` reads them (any whitespace or none
/// between), each with the byte range of its text. The first text that is not a value yields
/// `Err(offset)` and ends the stream.
pub fn stream(s: &str) -> Stream<'_> {
    Stream {
        p: Parser {
            b: s.as_bytes(),
            i: 0,
            depth: 0,
        },
        done: false,
    }
}

/// Each value of a JSON stream up to its first text that is not one, as jq's `inputs` reads them.
pub fn values(text: &str) -> Vec<Value> {
    stream(text).map_while(Result::ok).map(|(v, _)| v).collect()
}

/// Every JSON value of `text`, as `jq -s` or `--slurpfile` reads them; text that stops being a value
/// is an error naming `what` and the byte.
pub fn slurp(text: &str, what: &str) -> Result<Vec<Value>, String> {
    stream(text)
        .map(|v| {
            v.map(|(v, _)| v)
                .map_err(|at| format!("{what}: not JSON at byte {at}"))
        })
        .collect()
}

pub struct Stream<'a> {
    p: Parser<'a>,
    done: bool,
}

impl Iterator for Stream<'_> {
    type Item = Result<(Value, std::ops::Range<usize>), usize>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        self.p.ws();
        if self.p.i == self.p.b.len() {
            self.done = true;
            return None;
        }
        let start = self.p.i;
        Some(match self.p.value() {
            Some(v) => Ok((v, start..self.p.i)),
            None => {
                self.done = true;
                Err(start)
            }
        })
    }
}

/// Arrays and objects nested deeper than this are no value: a corrupt line cannot recurse the stack away.
const MAX_DEPTH: usize = 512; // limit(size): a stack guard; the lines read here nest 3 deep

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        let ok = self.b[self.i..].starts_with(lit.as_bytes());
        if ok {
            self.i += lit.len();
        }
        ok
    }

    fn value(&mut self) -> Option<Value> {
        self.ws();
        match *self.b.get(self.i)? {
            b'{' | b'[' if self.depth == MAX_DEPTH => None,
            b'{' => self.nested(Self::object),
            b'[' => self.nested(Self::array),
            b'"' => self.string().map(Value::Str),
            b't' => self.eat("true").then_some(Value::Bool(true)),
            b'f' => self.eat("false").then_some(Value::Bool(false)),
            b'n' => self.eat("null").then_some(Value::Null),
            _ => self.number(),
        }
    }

    fn nested(&mut self, f: fn(&mut Self) -> Option<Value>) -> Option<Value> {
        self.depth += 1;
        let v = f(self);
        self.depth -= 1;
        v
    }

    fn object(&mut self) -> Option<Value> {
        self.i += 1;
        let mut kv = Vec::new();
        self.ws();
        if self.eat("}") {
            return Some(Value::Obj(kv));
        }
        loop {
            self.ws();
            let k = self.string()?;
            self.ws();
            if !self.eat(":") {
                return None;
            }
            kv.push((k, self.value()?));
            self.ws();
            if self.eat("}") {
                return Some(Value::Obj(kv));
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn array(&mut self) -> Option<Value> {
        self.i += 1;
        let mut a = Vec::new();
        self.ws();
        if self.eat("]") {
            return Some(Value::Arr(a));
        }
        loop {
            a.push(self.value()?);
            self.ws();
            if self.eat("]") {
                return Some(Value::Arr(a));
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.i;
        while self
            .b
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c))
        {
            self.i += 1;
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        let n = text.parse::<f64>().ok()?;
        // a form decNumber already prints (`1E+2`, `1E-7`) is kept as written, as jq keeps it
        let kept =
            plain_decimal(text) || matches!(tonumber(text), Some(Value::Lit(_, t)) if *t == *text);
        Some(if kept && text != num(n) {
            Value::Lit(n, text.into())
        } else {
            Value::Num(n)
        })
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat("\"") {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => self.escape(&mut out)?,
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Option<()> {
        let c = *self.b.get(self.i)?;
        self.i += 1;
        let ch = match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => self.unicode()?,
            _ => return None,
        };
        let mut buf = [0; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        Some(())
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }

    /// `\uXXXX`, a surrogate pair joined; a lone surrogate reads as U+FFFD, as jq reads it.
    fn unicode(&mut self) -> Option<char> {
        let hi = self.hex4()?;
        if (0xD800..0xDC00).contains(&hi) && self.b[self.i..].starts_with(b"\\u") {
            let save = self.i;
            self.i += 2;
            let lo = self.hex4()?;
            if (0xDC00..0xE000).contains(&lo) {
                return char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00));
            }
            self.i = save;
        }
        Some(char::from_u32(hi).unwrap_or('\u{fffd}'))
    }
}

/// Panics when a source or the manifest of the crate at `dir` names serde_json: this `Value` is the
/// one JSON model of the fleet crates, and each runs this over itself in a test. `floor` is the count
/// of sources the walk must pass, so a walk that finds too few files fails instead of proving nothing.
#[allow(
    clippy::unwrap_used,
    reason = "test code behind a feature, which clippy's test exemption does not reach"
)]
#[cfg(any(test, feature = "fixtures"))]
pub fn assert_only_model(dir: &std::path::Path, floor: usize) {
    fn rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rs(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    rs(&dir.join("src"), &mut files);
    assert!(files.len() > floor, "the walk found {} files", files.len());
    files.push(dir.join("Cargo.toml"));
    for f in files.iter().filter(|f| !f.ends_with(file!())) {
        let text = std::fs::read_to_string(f).unwrap();
        assert!(
            !text.contains("serde_json"),
            "{} names serde_json: use fleet_base::json::Value (see json.rs's header)",
            f.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn or_alt_and_each_read_as_jq_did() {
        let v = parse(r#"{"a":[1,"x"],"b":{"k":false},"n":null}"#).unwrap();
        assert_eq!(or_alt(v.at("n"), "-"), "-");
        assert_eq!(or_alt(v.at("b").at("k"), "0"), "0");
        assert_eq!(or_alt(&v.at("a").items()[1], "-"), "x");
        assert_eq!(each(v.at("a")).len(), 2);
        assert_eq!(each(v.at("b")), vec![&Value::Bool(false)]);
        assert!(each(v.at("n")).is_empty());
    }

    #[test]
    fn this_crate_names_no_other_json_model() {
        assert_only_model(std::path::Path::new(env!("CARGO_MANIFEST_DIR")), 10);
    }

    #[test]
    fn parses_what_jq_c_writes_and_writes_it_back() {
        for line in [
            r#"{"ts":"2026-12-07T21:00:05+00:00","wait":10,"locks":[".lock holds WRITE 4242"],"procs":[{"file":".lock","pid":4242,"cmd":"a \"b\"\tc"}]}"#,
            "[1,2.5,-3,true,false,null,\"\u{e9}\"]",
            "{}",
        ] {
            let v = parse(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(parse(&v.to_json()), Some(v), "{line}");
        }
    }

    #[test]
    fn refuses_what_is_not_one_value() {
        for bad in ["", "{", "[1,]", r#"{"a" 1}"#, "1 2", r#""\q""#, "nul"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&deep(MAX_DEPTH)).is_some());
        assert_eq!(parse(&deep(MAX_DEPTH + 1)), None);
        assert_eq!(parse(&"[".repeat(1_000_000)), None);
    }

    #[test]
    fn writes_control_characters_as_jq_does() {
        assert_eq!(
            quote("a\u{8}b\u{c}c\u{1}\u{7f}"),
            r#""a\bb\fc\u0001\u007f""#
        );
    }

    #[test]
    fn reads_escapes_and_surrogate_pairs() {
        assert_eq!(
            parse("\"\u{1f600} \\n\""),
            Some(Value::Str("\u{1f600} \n".into()))
        );
        assert_eq!(parse(r#""\ud83d""#), Some(Value::Str("\u{fffd}".into())));
        assert_eq!(quote("a\"\\\n\u{1}"), r#""a\"\\\n\u0001""#);
        assert_eq!(num(4242.0), "4242");
        assert_eq!(num(2.5), "2.5");
        assert_eq!(
            num(f64::INFINITY),
            "1.7976931348623157e+308",
            "jq prints infinite so"
        );
        assert_eq!(num(f64::NEG_INFINITY), "-1.7976931348623157e+308");
        assert_eq!(num(f64::NAN), "null");
    }

    #[test]
    fn set_top_key_keeps_every_other_byte() {
        assert_eq!(
            set_top_key("{\"n\": 1.50, \"k\": false}\n", "k", "true").unwrap(),
            "{\"n\": 1.50, \"k\": true}\n"
        );
        assert_eq!(
            set_top_key(r#"{"n":1}"#, "k", "true").unwrap(),
            r#"{"n":1, "k": true}"#
        );
        assert_eq!(set_top_key("{ }", "k", "true").unwrap(), r#"{ "k": true}"#);
        assert_eq!(
            set_top_key(r#"{"k":1,"o":{"k":2},"k":3}"#, "k", "true").unwrap(),
            r#"{"k":true,"o":{"k":2},"k":true}"#,
            "every top-level copy, never a nested one"
        );
        for bad in ["[1]", "not json", "", "{\"a\":}"] {
            assert_eq!(set_top_key(bad, "k", "true"), None, "{bad:?}");
        }
    }

    #[test]
    fn stream_reads_values_as_jq_inputs_does_with_their_text() {
        let s = "{\"a\":1}\n\n [2, 3]{}\"x\" 4\n";
        let got: Vec<_> = stream(s).map(|r| r.map(|(_, r)| &s[r])).collect();
        assert_eq!(
            got,
            [
                Ok("{\"a\":1}"),
                Ok("[2, 3]"),
                Ok("{}"),
                Ok("\"x\""),
                Ok("4")
            ]
        );
        assert_eq!(stream(" \n").count(), 0);
        let bad: Vec<_> = stream("1\n{\"a\"\n2").collect();
        assert_eq!(
            bad.len(),
            2,
            "the stream ends at the first text that is no value"
        );
        assert_eq!(bad[1], Err(2));
    }

    #[test]
    fn text_is_jq_interpolation() {
        let v = parse(r#"{"s":"x","n":3,"a":[1]}"#).unwrap();
        let got: Vec<_> = ["s", "n", "a"]
            .iter()
            .map(|k| v.get(k).unwrap().text())
            .collect();
        assert_eq!(got, ["x", "3", "[1]"]);
        assert_eq!(v.get("missing"), None);
    }

    #[test]
    fn tonumber_prints_the_decnumber_form_jq_does() {
        let t = |s: &str| tonumber(s).map(|v| v.to_json());
        let want = [
            ("1e2", "1E+2"),
            ("1.0", "1.0"),
            ("007", "7"),
            ("0.0000001", "1E-7"),
            ("0.000001", "0.000001"),
            ("1.5e3", "1.5E+3"),
            ("-0", "-0"),
            ("-0.0", "-0.0"),
            ("1e-2", "0.01"),
            ("1e1000", "1E+1000"),
            ("nan", "null"),
            ("-NaN", "null"),
            ("infinity", "1.7976931348623157e+308"),
            ("-inf", "-1.7976931348623157e+308"),
            ("0e5", "0E+5"),
            ("0.00e3", "0E+1"),
            (".5", "0.5"),
            ("5.", "5"),
            ("+5", "5"),
        ];
        for (from, to) in want {
            assert_eq!(t(from).as_deref(), Some(to), "{from}");
        }
        for bad in [
            "", "0x10", " 5", "5 ", "1e", "1e+", "-", ".", "1.2.3", "--5",
        ] {
            assert_eq!(t(bad), None, "{bad:?}");
        }
        assert_eq!(num(f64::NAN), "null");
        assert_eq!(num(f64::NEG_INFINITY), "-1.7976931348623157e+308");
    }

    #[test]
    fn a_number_already_in_decnumber_form_keeps_it() {
        assert_eq!(
            parse("[1E+2,1e2,1E-7]").unwrap().to_json(),
            "[1E+2,100,1E-7]"
        );
    }

    #[test]
    fn a_number_keeps_its_written_form_and_compares_by_value() {
        let v = parse(r#"[4.0,0.10,-0,1.5,1e2,4]"#).unwrap();
        assert_eq!(v.to_json(), "[4.0,0.10,-0,1.5,100,4]");
        let a = v.items();
        assert_eq!(a[0], a[5], "4.0 is 4");
        assert_eq!(a[0].as_f64(), Some(4.0));
        assert_eq!(cmp(&a[1], &a[3]), std::cmp::Ordering::Less);
    }

    #[test]
    fn a_median_keeps_the_middle_value_as_written() {
        let [a, b, c] = ["4.0", "1", "2.50"].map(|s| parse(s).unwrap());
        assert_eq!(median(vec![&a, &b, &c]).to_json(), "2.50");
        assert_eq!(median(vec![&a, &b]).to_json(), "2.5");
        assert_eq!(median(Vec::new()), Value::Null);
    }

    #[test]
    fn groups_keep_input_order_inside_and_jq_order_between() {
        let v: Vec<(Value, i32)> = [("b", 1), ("a", 2), ("b", 3)]
            .iter()
            .map(|(s, n)| (Value::Str(s.to_string()), *n))
            .collect();
        let g = group_by(v, |x| x.0.clone());
        let n: Vec<Vec<i32>> = g.iter().map(|g| g.iter().map(|x| x.1).collect()).collect();
        assert_eq!(n, vec![vec![2], vec![1, 3]]);
        assert_eq!(cmp(&g[0][0].0, &g[1][0].0), std::cmp::Ordering::Less);
    }
}
