use super::docs::{parse_docs, sections, Doc};
use super::eval::{read_cases, stated_together, Floor};
use super::query::stem;
use super::rank::{edit_distance, expand, B, PHRASE_BOOST};
use super::*;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn doc(rel: &str, content: &str) -> Doc {
    let roots = Roots {
        vault: PathBuf::from("/v"),
        knowledge: PathBuf::from("/v/knowledge"),
        sheets: PathBuf::from("/v/lab"),
    };
    parse_docs(&Path::new("/v").join(rel), content, &roots).remove(0)
}

fn corpus() -> Vec<Doc> {
    vec![
        doc(
            "knowledge/software/sso.md",
            "---\ntitle: Single sign-on for the dashboard\nsummary: OIDC login wired through the gateway\ntags: [software, auth]\n---\n# SSO\nThe dashboard uses OIDC with a client secret.\n",
        ),
        doc(
            "knowledge/software/mobile-app.md",
            "---\ntitle: Mobile app release\ntags: [software, mobile]\n---\nThe mobile build ships through the store.\nCertificate pinning keeps the security team happy.\n",
        ),
        doc(
            "employment/prep/security.md",
            "# Security interview prep\nThreat models, OWASP top ten, token storage.\n#interview\n",
        ),
        doc(
            "lab/board.md",
            "# Board\n- [ ] epic(security): mobile security to standard\n",
        ),
        doc(
            "employment/prep/pizza-app.md",
            "# Pizza app code interview\n- [ ] decided on mongoose model for schema validation\n",
        ),
        doc(
            "knowledge/home/phone-backup.md",
            "# Phone backup\nThe phone backup runs nightly to the NAS.\n",
        ),
        doc(
            "lab/notes/garden.md",
            "# Garden\nTomatoes and basil out back.\n",
        ),
    ]
}

fn names(hits: &[Hit]) -> Vec<String> {
    hits.iter()
        .map(|h| h.path.file_stem().unwrap().to_string_lossy().to_string())
        .collect()
}

fn q(s: &str) -> Vec<Hit> {
    let mut al = HashMap::new();
    al.insert(
        "oauth".to_string(),
        vec!["oidc".to_string(), "sso".to_string()],
    );
    al.insert(
        "oidc".to_string(),
        vec!["oauth".to_string(), "sso".to_string()],
    );
    al.insert(
        "sso".to_string(),
        vec!["oauth".to_string(), "oidc".to_string()],
    );
    rank(&corpus(), &parse_query(s), &al, 50)
}

#[test]
fn parse_splits_tags_phrases_excludes_and_drops_stopwords() {
    let p = parse_query(r#"how did I do #AI "token storage" -garden oauth"#);
    assert_eq!(p.tags, vec!["ai"]);
    assert_eq!(p.phrases, vec!["token storage"]);
    assert_eq!(p.exclude, vec!["garden"]);
    assert_eq!(p.words, vec!["token", "storage", "oauth"]);
}

#[test]
fn two_words_that_are_one_word_in_the_note_still_cover_the_query() {
    let h = q("how do i back up my phone");
    assert_eq!(names(&h)[0], "phone-backup");
    assert_eq!(h[0].coverage, 1.0, "back up should cover via backup");
}

#[test]
fn all_words_beat_some_words() {
    let h = q("mobile security");
    assert_eq!(names(&h)[0], "mobile-app", "{:?}", names(&h));
    assert!(names(&h).contains(&"security".to_string()));
}

#[test]
fn task_rows_count_except_on_lab_sheets() {
    assert!(!names(&q("mobile security")).contains(&"board".to_string()));
    assert_eq!(names(&q("mongoose model"))[0], "pizza-app");
}

/// A merged knowledge page: three `## ` sections of filler around one that answers the
/// query, long enough to be split.
fn long_page() -> String {
    let filler = "lorem ipsum dolor amet consectetur ".repeat(120);
    format!(
        "---\ntitle: Device handbook\n---\n# Device handbook\nIntro.\n## Power\n{filler}\n## Storage\nThe sd card layout puts boot first.\n## Network\n{filler} zebra\n"
    )
}

#[test]
fn a_long_knowledge_page_is_scored_by_section_and_listed_once() {
    let rel = "knowledge/devices/handbook.md";
    let content = long_page();
    let roots = Roots {
        vault: PathBuf::from("/v"),
        knowledge: PathBuf::from("/v/knowledge"),
        sheets: PathBuf::from("/v/lab"),
    };
    let parts = parse_docs(&Path::new("/v").join(rel), &content, &roots);
    assert_eq!(parts.len(), 4, "intro plus three sections");
    let mut docs = corpus();
    docs.extend(parts);
    for i in 0..6 {
        docs.push(doc(
            &format!("notes/card-{i}.md"),
            &format!("# Card {i}\nA card for the layout of shelf {i}.\n"),
        ));
    }
    docs.sort_by(|a, b| a.path.cmp(&b.path));
    let hits = rank(&docs, &parse_query("sd card layout"), &HashMap::new(), 50);
    let page: Vec<&Hit> = hits.iter().filter(|h| h.path.ends_with(rel)).collect();
    assert_eq!(page.len(), 1, "one hit per path");
    let at = hits.iter().position(|h| h.path.ends_with(rel)).unwrap();
    assert!(at < 5, "ranked {at}");
    let want = content
        .lines()
        .position(|l| l.contains("sd card layout"))
        .unwrap()
        + 1;
    assert_eq!(
        page[0].line, want,
        "the hit line is the file's, inside the section"
    );
    // `-word` drops the whole page, though the word is in another section.
    let hits = rank(
        &docs,
        &parse_query("sd card layout -zebra"),
        &HashMap::new(),
        50,
    );
    assert!(!hits.iter().any(|h| h.path.ends_with(rel)));
    // Words in different sections still cover the page.
    let hits = rank(&docs, &parse_query("sd card zebra"), &HashMap::new(), 50);
    let h = hits.iter().find(|h| h.path.ends_with(rel)).unwrap();
    assert_eq!(h.coverage, 1.0, "coverage is the page's");
    // A phrase found in another part of the page (here the title in the intro) boosts
    // the section that scores best.
    let score = |q: &str| {
        rank(&docs, &parse_query(q), &HashMap::new(), 50)
            .into_iter()
            .find(|h| h.path.ends_with(rel))
            .unwrap()
            .score
    };
    let plain = score("device handbook sd card layout");
    let quoted = score("\"device handbook\" sd card layout");
    assert!(
        (quoted / plain - PHRASE_BOOST).abs() < 0.01,
        "{quoted} vs {plain}"
    );
    // Negative control: the same page under the length threshold, or outside knowledge/,
    // is one Doc.
    let short = "# Short\n## A\nOne.\n## B\nTwo.\n";
    assert_eq!(
        parse_docs(Path::new("/v/knowledge/s.md"), short, &roots).len(),
        1
    );
    assert_eq!(
        parse_docs(Path::new("/v/notes/h.md"), &content, &roots).len(),
        1
    );
}

#[test]
fn alias_group_finds_the_synonym() {
    assert_eq!(names(&q("oauth"))[0], "sso");
}

#[test]
fn typo_and_half_typed_word_still_land() {
    assert!(names(&q("secruity")).contains(&"security".to_string()));
    assert_eq!(names(&q("tomat"))[0], "garden");
}

#[test]
fn tag_filter_phrase_and_exclude() {
    assert_eq!(names(&q("#interview")), vec!["security"]);
    assert_eq!(names(&q("#mobile security")), vec!["mobile-app"]);
    assert_eq!(names(&q("\"token storage\" security"))[0], "security");
    assert!(!names(&q("security -pinning")).contains(&"mobile-app".to_string()));
}

#[test]
fn negative_control_unrelated_words_and_unknown_tag_find_nothing() {
    assert!(q("quantum chromodynamics").is_empty());
    assert!(q("").is_empty());
    assert!(q("   ").is_empty());
    assert!(q("#nosuchtag").is_empty());
    assert!(q("#nosuchtag security").is_empty());
}

#[test]
fn a_negative_matches_only_words_stated_in_one_paragraph() {
    let docs = vec![
        doc(
            "lab/resume.md",
            "# Resume\nData: Kafka, Spark.\n\nConsumer apps shipped.\n\nGrouping by team.\n",
        ),
        doc(
            "knowledge/software/kafka.md",
            "# Kafka\nKafka consumer groups split a topic's partitions.\n",
        ),
        doc(
            "lab/sheet.md",
            "# Sheet\n- fix(kafka): bump the client\n- fix: grouping\n  wrapped kafka consumer note\n",
        ),
        doc(
            "lab/rows.md",
            "# Rows\n- fix(kafka): bump the client\n- feat: consumer page\n1. grouping\n",
        ),
    ];
    let query = parse_query("kafka consumer groups");
    let terms = expand(&query.words, &query.joins, &docs, &HashMap::new());
    let together = |rel: &str| stated_together(&docs, &Path::new("/v").join(rel), &terms);
    assert!(!together("lab/resume.md"), "scattered words are no match");
    assert!(together("knowledge/software/kafka.md"));
    // Each row of a sheet is its own paragraph; a wrapped line stays with its row.
    assert!(
        together("lab/sheet.md"),
        "the last row and its wrapped line hold all three"
    );
    assert!(!together("lab/rows.md"), "three rows, one word each");
}

#[test]
fn stem_meets_inflections() {
    assert_eq!(stem("tests"), stem("testing"));
    assert_eq!(stem("tested"), "test");
    assert_eq!(stem("policies"), "policy");
    assert_eq!(stem("class"), "class");
}

#[test]
fn edit_distance_counts_a_swap_as_one() {
    assert_eq!(edit_distance("secruity", "security", 2), Some(1));
    assert_eq!(edit_distance("abc", "xyz", 1), None);
}

#[test]
fn floor_is_read_from_the_eval_file_comment() {
    let d = std::env::temp_dir().join(format!("notes-find-floor-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let f = d.join("eval.tsv");
    fs::write(
        &f,
        "# a note\n# floor: recall5=0.9 ms=400\nai oauth\tknowledge/sso\n",
    )
    .unwrap();
    assert_eq!(
        read_floor(&f),
        Floor {
            recall5: Some(0.9),
            ms: Some(400.0)
        }
    );
    assert_eq!(read_cases(&f).unwrap().len(), 1);
    fs::write(&f, "ai oauth\tknowledge/sso\n").unwrap();
    assert_eq!(read_floor(&f), Floor::default());
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn skip_dirs_count_only_below_the_search_dir() {
    // The root itself sits under a dir named `agent`: its notes must still be found,
    // while an `_log` dir inside it is skipped.
    let d = std::env::temp_dir().join(format!("notes-find-skip-{}", std::process::id()));
    let root = d.join("agent/vault");
    fs::create_dir_all(root.join("_log")).unwrap();
    fs::write(root.join("keep.md"), "# Keep\n").unwrap();
    fs::write(root.join("_log/drop.md"), "# Drop\n").unwrap();
    let got = files(std::slice::from_ref(&root), &root.join("knowledge"));
    fs::remove_dir_all(&d).unwrap();
    assert_eq!(got, vec![root.join("keep.md")]);
}
