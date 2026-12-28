//! The status feeds read over curl, each kind's body as a Statuspage-shaped incidents array
//! (`{name, impact, components: [{name}], shortlink}`), compact as jq -c printed it. Each reader keeps
//! jq's semantics where it matters: a field read on a value that is neither an object nor null fails
//! the read, as jq's error did.

use crate::json::{self, Value};
use std::path::Path;

/// incidents <kind> <url>: the feed's open incidents; Err(1) when the feed did not answer, Err(2)
/// when it answered with something this reader cannot use (moved, a new format, an unknown kind).
pub fn incidents(kind: &str, url: &str, tmp: &Path) -> Result<String, i32> {
    let raw = tmp.join("raw");
    let _ = std::fs::remove_file(&raw);
    let (rc, code) = crate::code_and_out(std::process::Command::new("curl").args([
        "-s",
        "-m",
        "10", // mechanism: one dead feed costs this, the watch reads every few minutes
        "--retry",
        "1", // mechanism: one retry rides out a blip without stretching the read
        "--retry-all-errors",
        "--retry-delay",
        "5", // mechanism: past a status page's short rate window
        "-o",
        &raw.to_string_lossy(),
        "-w",
        "%{http_code}",
        url,
    ]));
    if rc != 0 {
        return Err(1);
    }
    match answer(&code) {
        Answer::Ok => {}
        Answer::Unread => return Err(1),
        Answer::Broken => return Err(2),
    }
    let body = std::fs::read(&raw).unwrap_or_default();
    parse(kind, &body).ok_or(2)
}

#[derive(Debug, PartialEq)]
enum Answer {
    Ok,
    /// 403, 408, 429 or a 5xx: the feed did not answer this time.
    Unread,
    /// Anything else: moved or gone, ours to repair.
    Broken,
}

/// An HTTP status as `case` read it: `2??` ok, `403|408|429|5??` not answered, the rest broken.
fn answer(code: &str) -> Answer {
    let three = code.chars().count() == 3;
    if three && code.starts_with('2') {
        Answer::Ok
    } else if matches!(code, "403" | "408" | "429") || (three && code.starts_with('5')) {
        Answer::Unread
    } else {
        Answer::Broken
    }
}

/// One feed's body as the incidents array; None when it is not that kind's shape.
fn parse(kind: &str, body: &[u8]) -> Option<String> {
    let text = || String::from_utf8_lossy(body).into_owned();
    match kind {
        "statuspage" => statuspage(&text()),
        "incidentio" => incidentio(&text()),
        "hetzner" => hetzner(&text()),
        "aws-health" => aws(body),
        _ => {
            eprintln!("provider-status: unknown kind: {kind}");
            None
        }
    }
}

/// jq's `.key`: an object's member (null when missing), null on null, None (jq's error) on anything else.
fn idx<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Obj(_) => Some(v.at(key)),
        Value::Null => Some(&Value::Null),
        _ => None,
    }
}

/// jq's `a // b`.
fn alt<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if a.truthy() {
        a
    } else {
        b
    }
}

/// jq's `.[]?`: an array's items, an object's values, nothing for anything else.
fn each(v: &Value) -> Vec<&Value> {
    match v {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

fn incident(name: Value, impact: &str, components: Vec<Value>, shortlink: Value) -> Value {
    Value::obj(vec![
        ("name", name),
        ("impact", Value::Str(impact.into())),
        ("components", Value::Arr(components)),
        ("shortlink", shortlink),
    ])
}

/// `.incidents | arrays`: a Statuspage feed's incidents as they are.
fn statuspage(text: &str) -> Option<String> {
    let v = json::parse(text)?;
    let list = idx(&v, "incidents")?;
    matches!(list, Value::Arr(_)).then(|| list.to_json())
}

/// An incident.io summary's ongoing incidents: full_outage critical, partial_outage major, else minor.
fn incidentio(text: &str) -> Option<String> {
    let v = json::parse(text)?;
    let Value::Arr(list) = idx(&v, "ongoing_incidents")? else {
        return None;
    };
    let empty = Value::Str(String::new());
    let mut out = Vec::new();
    for i in list {
        let name = idx(i, "name")?.clone();
        let impact = match alt(idx(i, "current_worst_impact")?, &empty) {
            Value::Str(s) if s == "full_outage" => "critical",
            Value::Str(s) if s == "partial_outage" => "major",
            Value::Str(_) => "minor",
            _ => return None,
        };
        let mut comps = Vec::new();
        for c in each(idx(i, "affected_components")?) {
            comps.push(Value::obj(vec![("name", idx(c, "name")?.clone())]));
        }
        let url = alt(idx(i, "url")?, &Value::Null).clone();
        out.push(incident(name, impact, comps, url));
    }
    Some(Value::Arr(out).to_json())
}

/// The status.hetzner.com page's Next.js data, as `sed` cut it: each line naming `__NEXT_DATA__`, from
/// past its last `<script id="__NEXT_DATA__" ...>` to its first `</script>`.
fn next_data(html: &str) -> String {
    const OPEN: &str = "<script id=\"__NEXT_DATA__\"";
    html.lines()
        .filter(|l| l.contains("__NEXT_DATA__"))
        .map(|line| {
            let mut s = line;
            let tag = line.rmatch_indices(OPEN).find_map(|(p, _)| {
                let after = p + OPEN.len();
                line[after..].find('>').map(|g| after + g + 1)
            });
            if let Some(start) = tag {
                s = &line[start..];
            }
            s.find("</script>").map_or(s, |end| &s[..end])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The Hetzner page as the incidents array: open incidents (every list, by id) whose components are
/// the system they name and its parents, so a datacenter incident also names its location. An outage
/// counts in any state but closed ones; a notice only while in_progress, since advisories sit open
/// for months as `update` or `identified`. None when the page holds no such data.
fn hetzner(html: &str) -> Option<String> {
    let docs = json::slurp(&next_data(html), "page").ok()?;
    if docs.is_empty() {
        return None;
    }
    let out: Option<Vec<String>> = docs
        .iter()
        .map(|d| hetzner_doc(d).map(|v| v.to_json()))
        .collect();
    Some(out?.join("\n"))
}

type Systems = std::collections::HashMap<String, Value>;

fn hetzner_doc(doc: &Value) -> Option<Value> {
    let p = idx(idx(doc, "props")?, "pageProps")?;
    let (systems, lists) = (idx(p, "systems")?, idx(p, "incidents")?);
    if !matches!(systems, Value::Arr(_)) || !matches!(lists, Value::Obj(_)) {
        return None;
    }
    let mut sys = Systems::new();
    for s in systems.items() {
        let key = match idx(s, "@id")? {
            Value::Str(k) => k.clone(),
            other => other.to_json(),
        };
        sys.insert(key, s.clone());
    }
    let mut all = Vec::new();
    for (_, l) in lists.entries() {
        if let Value::Arr(items) = l {
            all.extend(items.iter());
        }
    }
    for i in &all {
        idx(i, "id")?;
    }
    let unique = json::group_by(all, |i| i.at("id").clone());
    let mut out = Vec::new();
    for i in unique.into_iter().filter_map(|g| g.into_iter().next()) {
        let (kind, state) = (idx(i, "incidentType")?, idx(i, "incidentState")?);
        let is = |v: &Value, s: &str| v.as_str() == Some(s);
        let outage = is(kind, "outage");
        let open = if outage {
            !["resolved", "planned", "scheduled"]
                .iter()
                .any(|s| is(state, s))
        } else {
            !is(kind, "maintenance") && is(state, "in_progress")
        };
        if !open {
            continue;
        }
        // mechanism: deeper than the page's tree (system, datacenter, location), a guard on a parent loop
        let comps = chain(&sys, idx(i, "system")?, 8)?
            .into_iter()
            .map(|n| Value::obj(vec![("name", n)]))
            .collect();
        let link = format!(
            "https://status.hetzner.com/incident/{}",
            idx(i, "uuid")?.text()
        );
        let impact = if outage { "major" } else { "minor" };
        out.push(incident(
            idx(i, "titleEn")?.clone(),
            impact,
            comps,
            Value::Str(link),
        ));
    }
    Some(Value::Arr(out))
}

/// The titles of system `id` and its parents, `n` deep at most.
fn chain(sys: &Systems, id: &Value, n: u32) -> Option<Vec<Value>> {
    if matches!(id, Value::Null) || n == 0 {
        return Some(Vec::new());
    }
    let Value::Str(k) = id else { return None };
    let Some(s) = sys.get(k).filter(|s| !matches!(s, Value::Null)) else {
        return Some(Vec::new());
    };
    let mut out = vec![idx(s, "titleEn")?.clone()];
    out.extend(chain(sys, idx(s, "parent")?, n - 1)?);
    Some(out)
}

/// UTF-16 with a byte order mark, as `iconv -f UTF-16` reads it: the mark picks the byte order and
/// goes; None for an odd length or a lone surrogate.
fn utf16(b: &[u8]) -> Option<String> {
    if b.len() % 2 != 0 {
        return None;
    }
    let be = b.starts_with(&[0xfe, 0xff]);
    let units = b[2..].chunks(2).map(|c| {
        if be {
            u16::from_be_bytes([c[0], c[1]])
        } else {
            u16::from_le_bytes([c[0], c[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// health.aws.amazon.com/public/currentevents: UTF-16 with a byte order mark when it has events;
/// UTF-8 (a BOM dropped) is read as is. Each open event (status not 0) is an incident whose
/// components are its service and each impacted service still impacted.
fn aws(body: &[u8]) -> Option<String> {
    let text = if body.starts_with(&[0xfe, 0xff]) || body.starts_with(&[0xff, 0xfe]) {
        utf16(body)?
    } else {
        let b = body.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(body);
        String::from_utf8_lossy(b).into_owned()
    };
    let Value::Arr(events) = json::parse(&text)? else {
        return None;
    };
    let mut out = Vec::new();
    for e in &events {
        let status = idx(e, "status")?.text();
        if status == "0" {
            continue;
        }
        let name = format!(
            "{} {}: {}",
            alt(idx(e, "region_name")?, &Value::Str("global".into())).text(),
            alt(idx(e, "service_name")?, idx(e, "service")?).text(),
            alt(idx(e, "summary")?, &Value::Str("event".into())).text()
        );
        let impact = match status.as_str() {
            "2" => "major",
            "3" => "critical",
            _ => "minor",
        };
        let mut comps = vec![Value::obj(vec![("name", idx(e, "service")?.clone())])];
        if let Value::Obj(kv) = alt(idx(e, "impacted_services")?, &Value::Obj(Vec::new())) {
            for (k, v) in kv {
                if idx(v, "current")?.text() != "0" {
                    comps.push(Value::obj(vec![("name", Value::Str(k.clone()))]));
                }
            }
        }
        out.push(incident(Value::Str(name), impact, comps, Value::Null));
    }
    Some(Value::Arr(out).to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_code_is_ok_unread_or_ours_to_repair() {
        assert_eq!(answer("200"), Answer::Ok);
        for c in ["403", "408", "429", "500", "503"] {
            assert_eq!(answer(c), Answer::Unread, "{c}");
        }
        for c in ["301", "404", "410", "000", "2000"] {
            assert_eq!(answer(c), Answer::Broken, "{c}");
        }
    }

    #[test]
    fn statuspage_passes_its_incidents_through_and_refuses_another_shape() {
        let s = statuspage(
            r#"{"incidents":[{"name":"x","components":[{"name":"API","group_id":null}]}]}"#,
        );
        assert_eq!(
            s.as_deref(),
            Some(r#"[{"name":"x","components":[{"name":"API","group_id":null}]}]"#)
        );
        assert_eq!(statuspage("not json"), None);
        assert_eq!(statuspage("[]"), None);
        assert_eq!(statuspage("{}"), None);
    }

    #[test]
    fn incidentio_maps_its_impacts_onto_statuspage_words() {
        let s = incidentio(
            r#"{"ongoing_incidents":[{"name":"a","current_worst_impact":"full_outage","url":"u","affected_components":[{"name":"DERP relay servers","id":1}]},{"name":"b","current_worst_impact":"degraded_performance","affected_components":[]},{"name":"c","current_worst_impact":null}]}"#,
        );
        assert_eq!(
            s.as_deref(),
            Some(
                r#"[{"name":"a","impact":"critical","components":[{"name":"DERP relay servers"}],"shortlink":"u"},{"name":"b","impact":"minor","components":[],"shortlink":null},{"name":"c","impact":"minor","components":[],"shortlink":null}]"#
            )
        );
        assert_eq!(
            incidentio(r#"{"ongoing_incidents":[{"name":"a","current_worst_impact":3}]}"#),
            None
        );
    }

    const SYS: &str = r#"[{"@id":"/systems/13","titleEn":"Locations","parent":null},{"@id":"/systems/17","titleEn":"HEL1","parent":"/systems/13"},{"@id":"/systems/73","titleEn":"HEL1-DC2","parent":"/systems/17"}]"#;

    fn page(top: &str, info: &str) -> String {
        format!(
            "<html><head><title>x</title></head><body><script id=\"__NEXT_DATA__\" type=\"application/json\">{{\"props\":{{\"pageProps\":{{\"systems\":{SYS},\"incidents\":{{\"topNotification\":{top},\"informationList\":{info}}}}}}}}}</script></body></html>\n"
        )
    }

    #[test]
    fn hetzner_names_the_system_chain_once_per_incident() {
        let i = r#"{"id":7,"uuid":"u7","titleEn":"Net down","incidentState":"identified","incidentType":"outage","system":"/systems/73"}"#;
        let m = r#"{"id":2,"uuid":"u2","titleEn":"UPS","incidentState":"in_progress","incidentType":"maintenance","system":"/systems/73"}"#;
        let n = r#"{"id":9,"uuid":"u9","titleEn":"Advisory","incidentState":"update","incidentType":"other","system":"/systems/999"}"#;
        let got = hetzner(&page(&format!("[{i},{m}]"), &format!("[{i},{n}]"))).unwrap();
        assert_eq!(
            got,
            r#"[{"name":"Net down","impact":"major","components":[{"name":"HEL1-DC2"},{"name":"HEL1"},{"name":"Locations"}],"shortlink":"https://status.hetzner.com/incident/u7"}]"#
        );
        assert_eq!(hetzner("<html><body>maintenance</body></html>\n"), None);
    }

    #[test]
    fn aws_reads_utf16_with_a_mark_and_utf8_with_or_without_one() {
        let ev = r#"[{"region_name":"Ohio","status":"2","service":"lambda-us-east-2","service_name":"lambda-us-east-2","summary":"Errors","impacted_services":{"s3-us-east-2":{"current":"2"},"ec2-us-east-2":{"current":"0"}}},{"status":"0","service":"x"}]"#;
        let want = r#"[{"name":"Ohio lambda-us-east-2: Errors","impact":"major","components":[{"name":"lambda-us-east-2"},{"name":"s3-us-east-2"}],"shortlink":null}]"#;
        let mut le = vec![0xff, 0xfe];
        le.extend(ev.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(aws(&le).as_deref(), Some(want));
        let mut be = vec![0xfe, 0xff];
        be.extend(ev.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(aws(&be).as_deref(), Some(want));
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend(ev.bytes());
        assert_eq!(aws(&bom).as_deref(), Some(want));
        assert_eq!(aws(b"[]").as_deref(), Some("[]"));
        let mut html = vec![0xff, 0xfe];
        html.extend("<html>".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(aws(&html), None);
        assert_eq!(aws(&[0xff, 0xfe, 0x41]), None);
    }
}
