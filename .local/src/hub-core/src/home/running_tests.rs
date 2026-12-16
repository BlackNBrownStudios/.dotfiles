//! The card's running rows title by a phase's words (ar-8062).
use super::*;
use crate::queue::{Item, Queue, State};
use serde_json::json;

fn running_item(slug: &str, title: &str) -> Item {
    Item {
        slug: slug.into(),
        state: State::Running,
        project: "p".into(),
        item_text: format!("Do {slug}."),
        title: crate::display::Shown::name(title),
        ..Default::default()
    }
}

#[test]
fn a_running_phase_title_with_no_plan_file_is_its_words() {
    let q = Queue {
        items: vec![
            running_item("hand", "zz-no-plan-file P6: re-measure every tab"),
            running_item("plain", ""),
        ],
        ..Default::default()
    };
    let run = running(&json!({"sessions": []}), &q, None);
    let titles: Vec<&str> = run.iter().map(|r| r.title.text()).collect();
    assert_eq!(titles, ["re-measure every tab", "Do plain"]);
}
