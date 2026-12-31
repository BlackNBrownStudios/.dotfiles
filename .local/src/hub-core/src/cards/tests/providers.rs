use super::*;

#[test]
fn provider_card_equals_the_desktop_chips_kept_answer() {
    let answer = crate::providers::parse(
        1,
        r#"[
          {"name":"GitHub","state":"incident","incidents":[{"name":"Actions","impact":"critical"}]},
          {"name":"Claude","state":"ok","incidents":[]},
          {"name":"AWS","state":"unreachable","incidents":[]}
        ]"#,
        100,
    );
    let c = providers(&answer);
    let doc = answer.doc();
    assert_eq!(c.big.full(), doc["open"].to_string());
    assert_eq!(crate::vocab::Level::from(c.level), answer.level());
    assert_eq!(c.link.href(), "#infra/providers");
    assert_eq!(c.lists[0].rows.len(), 2);
    assert_eq!(c.lists[0].rows[0].level, Level::Red);
    assert_eq!(c.lists[0].rows[1].level, Level::Warn);
    assert_eq!(crate::widget_doc::figures(&[c])["providers_headline"], 2);
}

#[test]
fn provider_unread_is_no_figure_and_clear_is_a_counted_zero() {
    for answer in [
        crate::providers::Providers::default(),
        crate::providers::Providers::failed("feed missing"),
    ] {
        let c = providers(&answer);
        assert!(c.error.is_some());
        assert!(crate::widget_doc::figures(&[c]).is_empty());
        let grid = grid(&Reads {
            providers: Some(Ok(&answer)),
            ..Default::default()
        });
        let row = strip(&grid);
        let p = row.iter().find(|p| p.label == "Providers").unwrap();
        assert_eq!((p.value.full(), p.level), ("?", Level::Warn));
    }
    let clear = crate::providers::parse(0, r#"[{"name":"GitHub","state":"ok"}]"#, 100);
    let c = providers(&clear);
    assert_eq!((c.big.full(), c.level), ("0", Level::Ok));
    assert_eq!(crate::widget_doc::figures(&[c])["providers_headline"], 0);
    let g = grid(&Reads::default());
    let reading = strip(&g)
        .into_iter()
        .find(|p| p.label == "Providers")
        .unwrap();
    assert_eq!((reading.value.full(), reading.level), ("-", Level::Nodata));
}
