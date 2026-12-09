use super::tests::w;
use super::*;

const RAW: &str = "- [ ] ship it #urgent <!-- pr:3 -->";

#[test]
fn a_tag_write_answers_the_row_it_left_with_its_indent_and_no_other_write_does() {
    let child = "  - [ ] ship it #urgent <!-- pr:3 -->";
    let tagged = w("agent", set_priority(child, "high").unwrap());
    assert_eq!(
        tagged_row(&tagged, "tagged - [ ] ship it #high <!-- pr:3 -->\n").as_deref(),
        Some("  - [ ] ship it #high <!-- pr:3 -->"),
        "the indent `--exact` matches on goes back on"
    );
    let top = w("agent", set_priority(RAW, "urgent").unwrap());
    assert_eq!(
        tagged_row(&top, &format!("unchanged {RAW}")).as_deref(),
        Some(RAW)
    );
    assert_eq!(tagged_row(&top, "no open task matches"), None);
    // Negative control: another verb's answer names no row, whatever it prints.
    let promote = w("agent", Verb::Promote { raw: RAW.into() });
    assert_eq!(tagged_row(&promote, &format!("tagged {RAW}")), None);
}
