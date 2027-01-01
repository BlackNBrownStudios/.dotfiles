use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

fn tokens() -> &'static Regex {
    static TOKENS: OnceLock<Regex> = OnceLock::new();
    TOKENS.get_or_init(|| {
        Regex::new(r###"(?s)//[^\n]*|/\*|(?:br|r)(#*)"|b?"(?:\\.|[^"\\])*"|b?'(?:\\.|[^'\\])'"###)
            .unwrap()
    })
}

fn block_end(source: &str, mut at: usize) -> usize {
    let mut depth = 1;
    let bytes = source.as_bytes();
    while at + 1 < bytes.len() {
        match &bytes[at..at + 2] {
            b"/*" => depth += 1,
            b"*/" => {
                depth -= 1;
                if depth == 0 {
                    return at + 2;
                }
            }
            _ => {
                at += 1;
                continue;
            }
        }
        at += 2;
    }
    source.len()
}

fn masked_source(source: &str) -> String {
    let mut out = source.as_bytes().to_vec();
    let mut at = 0;
    while let Some(caps) = tokens().captures(&source[at..]) {
        let token = caps.get(0).unwrap();
        let start = at + token.start();
        let mut end = at + token.end();
        let comment = token.as_str().starts_with('/');
        if token.as_str() == "/*" {
            end = block_end(source, end);
        } else if let Some(hashes) = caps.get(1) {
            let close = format!("\"{}", hashes.as_str());
            end = source[end..]
                .find(&close)
                .map_or(source.len(), |n| end + n + close.len());
        }
        for byte in &mut out[start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        if !comment {
            out[start] = b'"';
            out[start + 1] = b'"';
        }
        at = end;
    }
    String::from_utf8(out).unwrap()
}

fn second_argument(source: &str) -> Option<&str> {
    let mut depth = 1;
    let mut start = None;
    for (at, byte) in source.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return start.map(|start| source[start..at].trim());
                }
            }
            b',' if depth == 1 => match start {
                None => start = Some(at + 1),
                Some(start) => return Some(source[start..at].trim()),
            },
            _ => {}
        }
    }
    None
}

fn violations(source: &str) -> Vec<String> {
    let source = masked_source(source);
    let calls = Regex::new(r"\bPart\s*::\s*(line|lines|labelled)\s*\(").unwrap();
    calls
        .captures_iter(&source)
        .filter_map(|caps| {
            let call = caps.get(0).unwrap();
            let name = caps.get(1).unwrap().as_str();
            let tone = second_argument(&source[call.end()..]);
            (name == "labelled" || tone != Some("Tone::Plain")).then(|| {
                format!(
                    "{name} at line {}",
                    source[..call.start()]
                        .bytes()
                        .filter(|b| *b == b'\n')
                        .count()
                        + 1
                )
            })
        })
        .collect()
}

fn scan_sources(dir: &Path, errors: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan_sources(&path, errors);
        } else if path.extension().is_some_and(|e| e == "rs")
            && path != Path::new(env!("CARGO_MANIFEST_DIR")).join("src/view.rs")
        {
            let source = std::fs::read_to_string(&path).unwrap();
            errors.extend(
                violations(&source)
                    .into_iter()
                    .map(|why| format!("{}: {why}", path.display())),
            );
        }
    }
}

#[test]
fn small_text_is_plain_and_labelled_lines_are_gone() {
    let mut errors = vec![];
    scan_sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut errors,
    );
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_guard_rejects_multiline_nested_and_computed_tones() {
    for source in [
        "Part::line(\"failed\", Tone::Bad)",
        "Part::line(\n &format!(\"{}, {}\", x, y),\n Tone::Warn,\n)",
        "Part::lines(items.map(|item| item.text()), Tone::warn_if(bad, Tone::Plain))",
        "Part::line(text, tone)",
        "Part::labelled(\"State\", \"ready\", Tone::Plain)",
    ] {
        assert_eq!(violations(source).len(), 1, "{source}");
    }
}

#[test]
fn the_guard_accepts_plain_sentences_and_ignores_literals_and_comments() {
    let source = r###"
        Part::line(&format!("{}, {}", x, y), Tone::Plain);
        Part::lines(items.map(|item| item.text()), Tone::Plain,);
        let fixture = "Part::line(text, Tone::Bad)";
        let raw = r#"Part::labelled("State", "bad", Tone::Bad)"#;
        let raw_without_hash = r"Part::line(text, Tone::Bad)";
        let character = ',';
        // Part::line(text, Tone::Warn)
        /* Part::line(text, Tone::Dim) /* nested */ */
    "###;
    assert!(violations(source).is_empty());
}
