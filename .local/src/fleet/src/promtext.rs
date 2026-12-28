//! A Prometheus textfile's gauges in the exposition format (prom-textfile.sh), for every binary that writes
//! one: a leaf, so writing metrics does not build fleet-bench.

use crate::json::Value;
use std::path::Path;

/// The collector's directory as prom-textfile.sh's `prom_textfile_target` finds it with no dir
/// given: PROM_TEXTFILE_DIR, else the first of PROM_TEXTFILE_DIRS (a PATH-style list) that exists,
/// else the list's first; None when that is no directory, a machine with no collector.
pub(crate) fn textfile_dir() -> Option<String> {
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
pub(crate) type Series = (Vec<(&'static str, Value)>, Value);

/// prom-textfile.sh `lbl`: a label value as the exposition format escapes it.
fn lbl(v: &Value) -> String {
    v.text()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// prom-textfile.sh `gauge($name; $help; series)`.
pub(crate) fn gauge(out: &mut String, name: &str, help: &str, series: Vec<Series>) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
    for (labels, v) in series {
        let v = match v {
            Value::Null => continue,
            Value::Bool(b) => (b as u8).to_string(),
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
}
