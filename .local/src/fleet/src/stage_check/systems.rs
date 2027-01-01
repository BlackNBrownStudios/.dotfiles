//! `--systems` (the systems.md Criteria a project's systems meet) and `--list` (its systems).

use super::docs::{rows, split_comma};
use super::judge::{line, Extra};
use super::{die, Ctx, R};
use fleet_base::json::{count, str_or_null, text, tsv_escape, Value};
use project_map::Registry;

/// One judged Criteria row.
struct Res {
    sys: String,
    r: &'static str,
    crit: String,
    check: String,
    na: Option<(String, String)>,
}

/// The project-map's JSON, None when it cannot be read.
pub(super) fn map_json() -> Option<Value> {
    let text = std::fs::read_to_string(project_map::map_path()).ok()?;
    fleet_base::json::parse(&text)
}

/// `.trackers[$n].<key>` of the map, null where missing; Err for a tracker that is not an object
/// or null (jq's error indexing it).
fn tracker_key(map: &Value, name: &str, key: &str) -> Result<Value, String> {
    let t = map.at("trackers");
    let t = match t {
        Value::Null => return Ok(Value::Null),
        Value::Obj(_) => t.at(name),
        _ => return Err(format!("Cannot index {} with \"{name}\"", t.kind())),
    };
    match t {
        Value::Null => Ok(Value::Null),
        Value::Obj(_) => Ok(t.at(key).clone()),
        _ => Err(format!("Cannot index {} with \"{key}\"", t.kind())),
    }
}

/// The project's `not_applicable` marks, `(system, criterion, why, until)` each. Per entry, never
/// inherited, like `systems`. A mark with no why or no until is an error naming it.
fn na_marks(name: &str) -> Result<Vec<[String; 4]>, String> {
    let map = map_json().ok_or_else(String::new)?;
    let m = match tracker_key(&map, name, "not_applicable")? {
        Value::Null | Value::Bool(false) => return Ok(Vec::new()),
        Value::Arr(a) => a,
        _ => return Err(format!("{name}: not_applicable is not an array")),
    };
    let one = |v: &Value, k: &str| match v.get(k) {
        Some(Value::Str(s)) if !s.is_empty() && !s.contains(['\t', '\n']) => Some(s.clone()),
        _ => None,
    };
    m.iter()
        .map(|e| match (one(e, "system"), one(e, "criterion"), one(e, "why"), one(e, "until")) {
            (Some(s), Some(c), Some(w), Some(u)) => Ok([s, c, w, u]),
            _ => Err(format!("{name}: a not_applicable entry needs system, criterion, why and until, each one line with no tab: {}", e.to_json())),
        })
        .collect()
}

/// The marks, loaded on the first judged row; each one that names no system, or a text no
/// Criteria row this run covers has (a criterion reworded or removed), is warned on and then
/// ignored, so the row it meant FAILs and is filed, and every other row of the run still works.
struct Marks {
    loaded: Option<Vec<[String; 4]>>,
}

impl Ctx {
    pub(super) fn known_systems(&self) -> (Vec<String>, Vec<String>) {
        let mut known = Vec::new();
        let mut ids = Vec::new();
        for r in rows(&self.systems_doc, "Systems") {
            let (id, app) = (crate::nth(&r, 0), crate::nth(&r, 1));
            known.push(id.to_string());
            if !self.applies(app) || (!self.a.only.is_empty() && id != self.a.only) {
                continue;
            }
            ids.push(id.to_string());
        }
        (known, ids)
    }

    fn load_marks(&self, marks: &mut Marks, known: &[String], ids: &[String]) -> R<()> {
        if marks.loaded.is_some() {
            return Ok(());
        }
        let name = &self.a.name;
        let got = na_marks(name).map_err(|e| {
            if !e.is_empty() {
                eprintln!("project-stage-check: {e}");
            }
            let path = project_map::map_path();
            die(&format!(
                "cannot read the not_applicable marks of \"{name}\" from {}",
                path.display()
            ))
        })?;
        let covered: Vec<(String, String)> = rows(&self.systems_doc, "Criteria")
            .iter()
            .filter(|r| ids.iter().any(|i| i == crate::nth(r, 0)) && self.applies(crate::nth(r, 1)))
            .map(|r| (crate::nth(r, 0).to_string(), crate::nth(r, 2).to_string()))
            .collect();
        for [sys, crit, _, _] in &got {
            if !known.contains(sys) {
                eprintln!("project-stage-check: \"{name}\" marks \"{sys}: {crit}\" not applicable, but \"{sys}\" is no system (want: {})", known.join(" "));
                continue;
            }
            if !ids.contains(sys) {
                continue;
            }
            if !covered.iter().any(|(s, c)| s == sys && c == crit) {
                eprintln!("project-stage-check: \"{name}\" marks \"{sys}: {crit}\" not applicable, but no Criteria row that applies to it has that text");
            }
        }
        marks.loaded = Some(got);
        Ok(())
    }
}

/// `--systems`: each Criteria row of the systems the project takes, judged; exit 1 on a FAIL.
pub(super) fn systems(c: &Ctx) -> R<i32> {
    let name = &c.a.name;
    let (known, ids) = c.known_systems();
    if !c.a.only.is_empty() && ids.is_empty() {
        let only = &c.a.only;
        return Err(if known.contains(only) {
            die(&format!(
                "system \"{only}\" does not apply to \"{name}\", which takes: {}",
                c.tags_text()
            ))
        } else {
            die(&format!(
                "unknown system \"{only}\" (want: {})",
                known.join(" ")
            ))
        });
    }
    let res = judged(c, &known, &ids)?;
    if c.a.json {
        println!("{}", report(c, &ids, &res).to_pretty());
    } else {
        let parts: Vec<String> = ids
            .iter()
            .map(|id| {
                let n = |f: &dyn Fn(&Res) -> bool| n_of(&res, id, f);
                format!("{id} {}/{}", n(&|x| x.r == "PASS"), n(&|x| x.r != "N/A"))
            })
            .collect();
        println!("systems: {name}: {}", parts.join(", "));
    }
    Ok(if res.iter().any(|x| x.r == "FAIL") {
        1
    } else {
        0
    })
}

/// The rows of system `id` that `f` takes.
fn n_of(res: &[Res], id: &str, f: &dyn Fn(&Res) -> bool) -> usize {
    res.iter().filter(|x| x.sys == id && f(x)).count()
}

/// Each Criteria row of the systems `ids` that applies, judged (a not_applicable mark makes a
/// failing one N/A), its line printed unless `--json`.
fn judged(c: &Ctx, known: &[String], ids: &[String]) -> R<Vec<Res>> {
    let name = &c.a.name;
    let mut marks = Marks { loaded: None };
    let mut res: Vec<Res> = Vec::new();
    for row in rows(&c.systems_doc, "Criteria") {
        let (sys, app, crit, check) = (
            crate::nth(&row, 0),
            crate::nth(&row, 1),
            crate::nth(&row, 2),
            crate::nth(&row, 3),
        );
        if !known.iter().any(|k| k == sys) {
            return Err(die(&format!(
                "a Criteria row names unknown system \"{sys}\""
            )));
        }
        if !ids.iter().any(|i| i == sys) || !c.applies(app) {
            continue;
        }
        c.load_marks(&mut marks, known, ids)?;
        let m = marks
            .loaded
            .iter()
            .flatten()
            .find(|[s, cr, _, _]| s == sys && cr == crit)
            .map(|[_, _, w, u]| (w.clone(), u.clone()));
        let mut r = c.judge(check, "");
        let na = match m {
            Some(_) if r == "PASS" => {
                eprintln!("project-stage-check: \"{name}\" marks \"{sys}: {crit}\" not applicable, but its check now passes: delete the mark");
                None
            }
            Some(m) => {
                r = "N/A";
                Some(m)
            }
            None => None,
        };
        if !c.a.json {
            let extra = match &na {
                Some((w, u)) => Extra::Na(w, u),
                None => Extra::None,
            };
            println!("{}", line(10, r, sys, crit, check, &extra));
        }
        res.push(Res {
            sys: sys.into(),
            r,
            crit: crit.into(),
            check: check.into(),
            na,
        });
    }
    Ok(res)
}

/// The `--systems --json` report.
fn report(c: &Ctx, ids: &[String], res: &[Res]) -> Value {
    let (mut met, mut total) = (0, 0);
    let systems: Vec<Value> = ids
        .iter()
        .map(|id| {
            let n = |f: &dyn Fn(&Res) -> bool| n_of(res, id, f);
            let (m, t) = (n(&|x| x.r == "PASS"), n(&|x| x.r != "N/A"));
            met += m;
            total += t;
            let criteria = res
                .iter()
                .filter(|x| &x.sys == id)
                .map(criterion_json)
                .collect();
            Value::obj(vec![
                ("id", text(id)),
                ("met", count(m)),
                ("total", count(t)),
                ("na", count(n(&|x| x.r == "N/A"))),
                ("fail", count(n(&|x| x.r == "FAIL"))),
                ("human", count(n(&|x| x.r == "HUMAN"))),
                ("todo", count(n(&|x| x.r == "TODO"))),
                ("criteria", Value::Arr(criteria)),
            ])
        })
        .collect();
    Value::obj(vec![
        ("project", text(&c.a.name)),
        ("type", str_or_null(&c.typ)),
        ("met", count(met)),
        ("total", count(total)),
        ("systems", Value::Arr(systems)),
    ])
}

fn criterion_json(x: &Res) -> Value {
    let mut v = Value::obj(vec![
        ("result", text(x.r)),
        ("criterion", text(&x.crit)),
        ("check", text(&x.check)),
    ]);
    if let Some((w, u)) = &x.na {
        v.put("why", text(w));
        v.put("until", text(u));
    }
    v
}

/// `^[a-z][a-z0-9-]*$` (an alias) or, with `digits` false, `^[a-z][a-z-]*$` (an id).
fn word(s: &str, digits: bool) -> bool {
    let mut b = s.bytes();
    b.next().is_some_and(|f| f.is_ascii_lowercase())
        && b.all(|x| x.is_ascii_lowercase() || x == b'-' || (digits && x.is_ascii_digit()))
}

/// The own systems of the project (`trackers.<name>.systems`), checked; Err says which entry is bad.
fn own_systems(map: &Value, name: &str) -> Result<Vec<(String, Value)>, String> {
    let s = match tracker_key(map, name, "systems")? {
        Value::Null | Value::Bool(false) => return Ok(Vec::new()),
        Value::Obj(kv) => kv,
        _ => return Err(format!("{name}: systems is not an object")),
    };
    let entry = |v: &Value| {
        matches!(v, Value::Obj(_))
            && match v.at("aliases") {
                Value::Null | Value::Bool(false) => true,
                Value::Arr(a) => a.iter().all(|x| x.as_str().is_some_and(|w| word(w, true))),
                _ => false,
            }
            && matches!(v.at("is"), Value::Null | Value::Bool(false) | Value::Str(_))
    };
    let bad: Vec<&str> = s
        .iter()
        .filter(|(k, v)| !word(k, false) || !entry(v))
        .map(|(k, _)| k.as_str())
        .collect();
    if !bad.is_empty() {
        return Err(format!("{name}: bad systems entries: {}; want {{\"<id>\": {{\"is\": \"<line>\", \"aliases\": [\"<word>\"]}}}}, ids and aliases lowercase", bad.join(", ")));
    }
    Ok(s)
}

/// `(.x // [])`'s strings.
fn aliases(v: &Value) -> Vec<String> {
    v.at("aliases")
        .items()
        .iter()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect()
}

/// `--list`: the systems the project takes, the doc's that apply and its own, with their aliases.
pub(super) fn list(c: &Ctx) -> R<i32> {
    let name = &c.a.name;
    let own = map_json()
        .ok_or_else(String::new)
        .and_then(|map| own_systems(&map, name));
    let own = own.map_err(|e| {
        if !e.is_empty() {
            eprintln!("project-stage-check: {e}");
        }
        die(&format!(
            "cannot read the systems of \"{name}\" from {}",
            project_map::map_path().display()
        ))
    })?;
    let out = build_list(&c.systems_doc, &c.typ, &c.tags, &own).map_err(|e| {
        eprintln!("project-stage-check: {e}");
        die(&format!("\"{name}\": the systems list did not build"))
    })?;
    if c.a.json {
        println!("{}", Value::Arr(out).to_pretty());
    } else {
        let lines: Vec<String> = out
            .iter()
            .map(|v| {
                let al: Vec<String> = aliases(v);
                let is = match v.at("is") {
                    Value::Str(s) => tsv_escape(s),
                    Value::Null => String::new(),
                    o => o.to_json(),
                };
                format!(
                    "{}\t{}\t{}\t{is}",
                    tsv_escape(v.str_at("id")),
                    tsv_escape(v.str_at("source")),
                    tsv_escape(&al.join(","))
                )
            })
            .collect();
        println!("{}", lines.join("\n"));
    }
    Ok(0)
}

/// Whether the systems list `--list` prints for `name` builds from the map and the systems doc,
/// with no lab, board or checkout; Err says which entry is bad. `project-map doctor` runs it.
pub(crate) fn builds(map: &Value, reg: &Registry, doc: &str, name: &str) -> Result<(), String> {
    let own = own_systems(map, name)?;
    let typ = reg.inherited(name, "type");
    let tags = super::tags_of(Some(map), Some(reg), name, &typ)
        .ok_or_else(|| "cannot read its targets".to_string())?;
    build_list(doc, &typ, &tags, &own).map(|_| ())
}

fn build_list(
    systems_doc: &str,
    typ: &str,
    tags: &[String],
    own: &[(String, Value)],
) -> Result<Vec<Value>, String> {
    let doc: Vec<Vec<String>> = rows(systems_doc, "Systems");
    let ids: Vec<&str> = doc.iter().map(|r| crate::nth(r, 0)).collect();
    let mut keys: Vec<&str> = own.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    let nois = without_is(own, &keys, &ids);
    if !nois.is_empty() {
        return Err(format!(
            "own systems need an \"is\" line: {}",
            nois.join(", ")
        ));
    }
    let applies: Vec<&str> = doc
        .iter()
        .filter(|r| {
            split_comma(crate::nth(r, 1))
                .iter()
                .any(|a| tags.contains(a))
        })
        .map(|r| crate::nth(r, 0))
        .collect();
    let off: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| ids.contains(k) && !applies.contains(k))
        .collect();
    if !off.is_empty() {
        let typ = if typ.is_empty() { "none" } else { typ };
        return Err(format!(
            "{} does not apply to a {typ} project, so it cannot take aliases",
            off.join(", ")
        ));
    }
    let mine: Vec<&str> = applies
        .iter()
        .copied()
        .chain(keys.iter().copied().filter(|k| !ids.contains(k)))
        .collect();
    let clash = clashes(own, &mine);
    if !clash.is_empty() {
        return Err(format!(
            "an alias names two systems or is itself a system id: {}",
            clash.join(", ")
        ));
    }
    Ok(entries(&doc, &applies, own))
}

/// The own systems among `keys` that the doc's `ids` lack and that say no "is" line.
fn without_is<'a>(own: &[(String, Value)], keys: &[&'a str], ids: &[&str]) -> Vec<&'a str> {
    let said = |k: &str| {
        own.iter()
            .any(|(o, v)| o == k && !v.at("is").as_str().unwrap_or("").is_empty())
    };
    keys.iter()
        .copied()
        .filter(|k| !ids.contains(k) && !said(k))
        .collect()
}

/// The aliases that two own systems share or that are themselves a system id, sorted, once each.
fn clashes(own: &[(String, Value)], mine: &[&str]) -> Vec<String> {
    let mut pairs: Vec<String> = own.iter().flat_map(|(_, v)| aliases(v)).collect();
    pairs.sort();
    let mut clash: Vec<String> = Vec::new();
    for (i, a) in pairs.iter().enumerate() {
        if i > 0 && pairs[i - 1] == *a {
            continue;
        }
        let n = pairs.iter().filter(|p| *p == a).count();
        if n > 1 || mine.contains(&a.as_str()) {
            clash.push(a.clone());
        }
    }
    clash
}

/// The list: the doc's systems that apply, then the project's own.
fn entries(doc: &[Vec<String>], applies: &[&str], own: &[(String, Value)]) -> Vec<Value> {
    let ids: Vec<&str> = doc.iter().map(|r| crate::nth(r, 0)).collect();
    let own_at = |k: &str| own.iter().find(|(o, _)| o == k).map(|(_, v)| v);
    let al = |v: Option<&Value>| {
        Value::Arr(
            v.map(aliases)
                .unwrap_or_default()
                .iter()
                .map(|a| text(a))
                .collect(),
        )
    };
    let mut out: Vec<Value> = doc
        .iter()
        .filter(|r| applies.contains(&crate::nth(r, 0)))
        .map(|r| {
            Value::obj(vec![
                ("id", text(crate::nth(r, 0))),
                ("source", text("doc")),
                ("aliases", al(own_at(crate::nth(r, 0)))),
                ("is", r.get(2).map(|s| text(s)).unwrap_or(Value::Null)),
            ])
        })
        .collect();
    out.extend(
        own.iter()
            .filter(|(k, _)| !ids.contains(&k.as_str()))
            .map(|(k, v)| {
                Value::obj(vec![
                    ("id", text(k)),
                    ("source", text("own")),
                    ("aliases", al(Some(v))),
                    ("is", v.at("is").clone()),
                ])
            }),
    );
    out
}
