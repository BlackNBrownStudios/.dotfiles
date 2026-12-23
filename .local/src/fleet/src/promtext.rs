//! A Prometheus textfile's gauges in the exposition format (prom-textfile.sh), for every binary that writes
//! one: a leaf, so writing metrics does not build fleet-bench.

use crate::json::Value;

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
