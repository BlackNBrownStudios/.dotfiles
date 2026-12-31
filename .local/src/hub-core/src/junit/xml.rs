//! The results file scanner: a bats JUnit report or an NUnit `test-run` file as suites.

use super::{Case, Suite, MESSAGE_BYTES, STACK_LINES};

/// `name` of an attribute list, unescaped.
fn attr(attrs: &[(String, String)], name: &str) -> String {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&j| j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The attributes of a tag's inside (`name a="1" b='2'`), after the name.
fn attrs_of(s: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = s.trim_start();
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let body = &after[1..];
        let Some(end) = body.find(q) else { break };
        out.push((key, unescape(&body[..end])));
        rest = body[end + 1..].trim_start();
    }
    out
}

/// The index of the `>` that closes the tag `s` opens, skipping any inside a quoted value.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn clip(s: String) -> String {
    let mut s = crate::reading::in_repo(&s).trim().to_string();
    if s.len() > MESSAGE_BYTES {
        let mut cut = MESSAGE_BYTES;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n...");
    }
    s
}

/// One piece of a document as the scanner sees it.
enum Tok<'a> {
    /// Character data, unescaped; a CDATA section's comes as written.
    Text(String),
    Open {
        name: &'a str,
        attrs: Vec<(String, String)>,
        empty: bool,
    },
    Close(&'a str),
}

/// Walks `xml` piece by piece until `f` returns false. A comment, CDATA section, declaration or
/// tag that never closes is an error, so a truncated download is not read as a short run.
fn scan<'a>(xml: &'a str, mut f: impl FnMut(Tok<'a>) -> bool) -> Result<(), String> {
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        if lt > 0 && !f(Tok::Text(unescape(&rest[..lt]))) {
            return Ok(());
        }
        rest = &rest[lt..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let end = body.find("-->").ok_or("a comment never closes")?;
            rest = &body[end + 3..];
            continue;
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("a CDATA section never closes")?;
            if !f(Tok::Text(body[..end].to_string())) {
                return Ok(());
            }
            rest = &body[end + 3..];
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = rest.find('>').ok_or("a declaration never closes")?;
            rest = &rest[end + 1..];
            continue;
        }
        let end = tag_end(&rest[1..]).ok_or("a tag never closes")?;
        let inside = &rest[1..1 + end];
        rest = &rest[end + 2..];
        let tok = if let Some(name) = inside.strip_prefix('/') {
            Tok::Close(name.trim())
        } else {
            let empty = inside.ends_with('/');
            let inside = inside.trim_end_matches('/');
            let (name, attrs) = inside
                .split_once(char::is_whitespace)
                .map_or((inside, ""), |(n, a)| (n, a));
            Tok::Open {
                name,
                attrs: attrs_of(attrs),
                empty,
            }
        };
        if !f(tok) {
            return Ok(());
        }
    }
    Ok(())
}

/// The suites of one results file, each tagged with `tier`: an NUnit file when its root is
/// `test-run`, else a bats JUnit report. An empty report has none.
pub fn parse(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut root = "";
    scan(xml, |t| match t {
        Tok::Open { name, .. } => {
            root = name;
            false
        }
        _ => true,
    })?;
    if root == "test-run" {
        parse_nunit(xml, tier)
    } else {
        parse_junit(xml, tier)
    }
}

fn parse_junit(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut suites = vec![];
    let mut suite: Option<Suite> = None;
    let mut case: Option<Case> = None;
    let mut detail = false;
    scan(xml, |t| {
        match t {
            Tok::Text(text) => {
                if let (Some(c), true) = (case.as_mut(), detail) {
                    c.failure_log.push_str(&text);
                }
            }
            Tok::Close(name) => match name {
                "testsuite" => {
                    if let Some(mut s) = suite.take() {
                        s.settle();
                        suites.push(s);
                    }
                }
                "testcase" => {
                    if let (Some(c), Some(s)) = (case.take(), suite.as_mut()) {
                        s.cases.push(Case {
                            failure_log: clip(c.failure_log),
                            ..c
                        });
                    }
                }
                "failure" | "error" | "skipped" => detail = false,
                _ => {}
            },
            Tok::Open { name, attrs, empty } => {
                let time = |a: &[(String, String)]| attr(a, "time").parse::<f64>().unwrap_or(0.0);
                match name {
                    "testsuite" => {
                        let mut s = Suite {
                            tier: tier.to_string(),
                            suite: crate::reading::in_repo(&attr(&attrs, "name")),
                            time: time(&attrs),
                            ..Default::default()
                        };
                        if empty {
                            s.settle();
                            suites.push(s);
                        } else {
                            suite = Some(s);
                        }
                    }
                    "testcase" => {
                        let c = Case {
                            test: attr(&attrs, "name"),
                            result: "passed".into(),
                            time: time(&attrs),
                            ..Default::default()
                        };
                        if empty {
                            if let Some(s) = suite.as_mut() {
                                s.cases.push(c);
                            }
                        } else {
                            case = Some(c);
                        }
                    }
                    "failure" | "error" | "skipped" => {
                        if let Some(c) = case.as_mut() {
                            // A skip never hides a failure the same test also reported.
                            if name != "skipped" || c.result != "failed" {
                                c.result = if name == "skipped" {
                                    "skipped"
                                } else {
                                    "failed"
                                }
                                .into();
                            }
                            c.failure_log.push_str(&attr(&attrs, "message"));
                            detail = !empty;
                            if detail && !c.failure_log.is_empty() {
                                c.failure_log.push('\n');
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    })?;
    if suite.is_some() || case.is_some() {
        return Err("the report ends inside a testsuite".into());
    }
    Ok(suites)
}

/// NUnit's result as a test's: Inconclusive is skipped, and Warning passed with a note.
fn nunit_result(r: &str) -> &'static str {
    match r {
        "Passed" | "Warning" => "passed",
        "Failed" => "failed",
        _ => "skipped",
    }
}

/// A test-case being read: the failure's or skip's message and stack trace come in as text
/// under it and are joined when it closes.
struct Open {
    class: String,
    case: Case,
    /// The elements open inside the test-case, to tell its failure's message from its output's.
    path: Vec<String>,
    message: String,
    stack: String,
}

/// The tests of one NUnit results file, one suite per class in the order they first appear. A
/// suite's time is its tests' summed: the file times the classes it ran, not the class.
fn parse_nunit(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut at = String::new();
    let mut suites: Vec<Suite> = vec![];
    let mut open: Option<Open> = None;
    let mut put = |class: String, c: Case| match suites.iter_mut().find(|s| s.suite == class) {
        Some(s) => s.cases.push(c),
        None => suites.push(Suite {
            tier: tier.to_string(),
            suite: class,
            cases: vec![c],
            ..Default::default()
        }),
    };
    scan(xml, |t| {
        match (t, open.as_mut()) {
            (
                Tok::Open {
                    name: "test-run",
                    attrs,
                    ..
                },
                _,
            ) => {
                at = attr(&attrs, "start-time");
            }
            (
                Tok::Open {
                    name: "test-case",
                    attrs,
                    empty,
                },
                None,
            ) => {
                let case = Case {
                    test: attr(&attrs, "name"),
                    fullname: attr(&attrs, "fullname"),
                    result: nunit_result(&attr(&attrs, "result")).into(),
                    time: attr(&attrs, "duration").parse().unwrap_or(0.0),
                    failure_log: String::new(),
                    at: at.clone(),
                    repeat: None,
                    nunit_label: attr(&attrs, "label"),
                };
                let class = attr(&attrs, "classname");
                if empty {
                    put(class, case);
                } else {
                    open = Some(Open {
                        class,
                        case,
                        path: vec![],
                        message: String::new(),
                        stack: String::new(),
                    });
                }
            }
            (
                Tok::Open {
                    name: "property",
                    attrs,
                    empty,
                },
                Some(o),
            ) => {
                if attr(&attrs, "name") == "repeatIteration" {
                    o.case.repeat = attr(&attrs, "value").parse().ok();
                }
                if !empty {
                    o.path.push("property".to_string());
                }
            }
            (Tok::Open { name, empty, .. }, Some(o)) if !empty => o.path.push(name.to_string()),
            (Tok::Close("test-case"), Some(_)) => {
                let Open {
                    class,
                    mut case,
                    message,
                    stack,
                    ..
                } = open.take().expect("matched Some");
                let stack: Vec<&str> = stack.trim().lines().take(STACK_LINES).collect();
                let mut text = message.trim().to_string();
                if !stack.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&stack.join("\n"));
                }
                case.failure_log = clip(text);
                put(class, case);
            }
            (Tok::Close(_), Some(o)) => {
                o.path.pop();
            }
            (Tok::Text(text), Some(o)) => {
                let path: Vec<&str> = o.path.iter().map(String::as_str).collect();
                match path.as_slice() {
                    ["failure" | "reason", "message"] => o.message.push_str(&text),
                    ["failure", "stack-trace"] => o.stack.push_str(&text),
                    _ => {}
                }
            }
            _ => {}
        }
        true
    })?;
    if open.is_some() {
        return Err("the results end inside a test-case".into());
    }
    for s in &mut suites {
        s.time = s.cases.iter().map(|c| c.time).sum();
        s.settle();
    }
    Ok(suites)
}
