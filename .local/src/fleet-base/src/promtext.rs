//! A Prometheus textfile's gauges in the exposition format, for every binary that writes one and for
//! a bash tool through `agent-core prom publish`: a leaf, so writing metrics does not build fleet-bench.

use crate::json::Value;
use std::path::Path;

/// The collector's directory. The workstation's node_exporter and the one on a k3s node read
/// different ones and a machine has one of them: PROM_TEXTFILE_DIR, else the first of PROM_TEXTFILE_DIRS (a PATH-style list) that exists,
/// else the list's first; None when that is no directory, a machine with no collector.
pub fn textfile_dir() -> Option<String> {
    const DIRS: &str = "/var/lib/node_exporter/textfile:/var/lib/node-exporter-textfile";
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let dir = set("PROM_TEXTFILE_DIR").unwrap_or_else(|| {
        let list = set("PROM_TEXTFILE_DIRS").unwrap_or_else(|| DIRS.into());
        let dirs: Vec<&str> = list.split(':').collect();
        let pick = dirs.iter().find(|d| Path::new(d).is_dir()).or(dirs.first());
        pick.map_or_else(String::new, |d| d.to_string())
    });
    Path::new(&dir).is_dir().then_some(dir)
}

/// One series: its labels in order and its value.
pub type Series = (Vec<(&'static str, Value)>, Value);

/// A label value as the exposition format escapes it.
fn lbl(v: &Value) -> String {
    v.text()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// The HELP and TYPE lines of `name`, a gauge.
pub fn head(out: &mut String, name: &str, help: &str) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
}

/// One series' line. A null value drops it, so no guessed 0 is written, and a boolean is 1 or 0.
fn line(out: &mut String, name: &str, labels: &[(&str, &Value)], v: &Value) {
    let v = match v {
        Value::Null => return,
        Value::Bool(b) => (*b as u8).to_string(),
        v => v.text(),
    };
    let l: Vec<String> = labels
        .iter()
        .map(|(k, x)| format!("{k}=\"{}\"", lbl(x)))
        .collect();
    match l.is_empty() {
        true => out.push_str(&format!("{name} {v}\n")),
        false => out.push_str(&format!("{name}{{{}}} {v}\n", l.join(","))),
    }
}

/// One gauge: its HELP and TYPE, then a line for each series with a value.
pub fn gauge(out: &mut String, name: &str, help: &str, series: Vec<Series>) {
    head(out, name, help);
    for (labels, v) in &series {
        let labels: Vec<(&str, &Value)> = labels.iter().map(|(k, x)| (*k, x)).collect();
        line(out, name, &labels, v);
    }
}

/// The same lines from a tool that builds its gauges as JSON: one
/// `{"name":..,"help":..,"series":[[{label: value},value],..]}` a line. No line, or one that is no
/// gauge, is an error, so a tool that failed never publishes half a file.
pub fn from_json(text: &str) -> Result<String, String> {
    let mut out = String::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let bad = || format!("no gauge: {}", l.chars().take(120).collect::<String>());
        let g = crate::json::parse(l).ok_or_else(bad)?;
        let (name, Value::Arr(series)) = (g.str_at("name"), g.at("series")) else {
            return Err(bad());
        };
        if name.is_empty() {
            return Err(bad());
        }
        head(&mut out, name, g.str_at("help"));
        for s in series {
            let [Value::Obj(labels), v] = s.items() else {
                return Err(bad());
            };
            let labels: Vec<(&str, &Value)> = labels.iter().map(|(k, x)| (&k[..], x)).collect();
            line(&mut out, name, &labels, v);
        }
    }
    match out.is_empty() {
        true => Err("no gauge was given".into()),
        false => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gauge_drops_null_writes_booleans_as_bits_and_escapes_labels() {
        let mut out = String::new();
        let s: Vec<Series> = vec![
            (
                vec![("a", Value::Str("x\"y\\\nz".into()))],
                Value::Bool(true),
            ),
            (vec![("a", Value::Num(2.0))], Value::Null),
            (vec![], Value::Num(1.5)),
        ];
        gauge(&mut out, "g", "Help.", s);
        assert_eq!(
            out,
            "# HELP g Help.\n# TYPE g gauge\ng{a=\"x\\\"y\\\\\\nz\"} 1\ng 1.5\n"
        );
    }

    #[test]
    fn a_gauge_from_json_reads_as_the_rust_one_and_a_bad_line_is_an_error() {
        let g =
            r#"{"name":"g","help":"Help.","series":[[{"a":"x\"y"},true],[{"a":2},null],[{},1.5]]}"#;
        assert_eq!(
            from_json(g).unwrap(),
            "# HELP g Help.\n# TYPE g gauge\ng{a=\"x\\\"y\"} 1\ng 1.5\n"
        );
        for bad in [
            "",
            "{}",
            "x",
            r#"{"name":"g","series":1}"#,
            r#"{"name":"g","series":[[1,2]]}"#,
        ] {
            assert!(from_json(bad).is_err(), "{bad}");
        }
    }
}
