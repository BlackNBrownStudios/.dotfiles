use super::*;

fn board(name: &str, intake: &'static str, inbox: &'static str) -> ProjectRow {
    ProjectRow {
        profile: "home".into(),
        project: name.into(),
        intake: intake.into(),
        inbox: inbox.into(),
        ..ProjectRow::default()
    }
}

fn hour(at: i64, n: [usize; 5]) -> Hour {
    Hour {
        at,
        came_in: n[0],
        admitted: n[1],
        refused: n[2],
        started: n[3],
        done: n[4],
    }
}

fn table_of(s: &Section) -> &Table {
    s.parts
        .iter()
        .find_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .expect("a table")
}

#[test]
fn the_hours_hold_each_old_column_and_the_head_sums_them() {
    let s = hours(
        &[hour(7200, [3, 2, 1, 1, 1]), hour(3600, [2, 2, 0, 0, 1])],
        &[],
    );
    let t = table_of(&s);
    let cols: Vec<_> = t.cols.iter().map(|c| (c.key, c.name)).collect();
    assert_eq!(
        cols,
        [
            ("hour", "hour"),
            ("came_in", "came in"),
            ("admitted", "admitted"),
            ("refused", "refused"),
            ("started", "started"),
            ("done", "done"),
        ]
    );
    assert_eq!(t.rows.len(), 2);
    let h = s.head.as_ref().unwrap();
    assert_eq!(h.name.full(), "Last 2 hours");
    assert_eq!(h.count.as_deref(), Some("5 in, 2 done"));
    assert_eq!(h.tone, Tone::Warn, "a refusal in the window warns");
}

#[test]
fn a_figure_is_warm_only_when_refused_and_dim_at_zero() {
    let s = hours(&[hour(0, [1, 1, 2, 0, 0])], &[]);
    let tones: Vec<_> = table_of(&s).rows[0].cells[1..]
        .iter()
        .map(|c| c.tone)
        .collect();
    assert_eq!(
        tones,
        [Tone::Plain, Tone::Plain, Tone::Warn, Tone::Dim, Tone::Dim]
    );
}

#[test]
fn negative_control_a_quiet_window_does_not_warn_and_read_errors_lead() {
    let s = hours(
        &[hour(0, [1, 1, 0, 0, 0])],
        &[Shown::note("intake log unreadable")],
    );
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Plain);
    assert!(matches!(&s.parts[0], Part::Line { runs } if runs[0].tone == Tone::Bad));
}

#[test]
fn each_board_carries_its_two_switches_to_the_other_state() {
    let (a, b) = (
        board("dotfiles", "paused", "on"),
        board("lab", "open", "off"),
    );
    let t = boards(&[&a, &b], 2, None);
    assert_eq!((t.pre, t.id, t.hint), (BOARDS_PRE, BOARDS_ID, BOARDS_HINT));
    let ctl = |r: usize, c: usize| t.rows[r].cells[c].ctl.as_ref().unwrap();
    assert_eq!(
        (ctl(0, 1).ctl, ctl(0, 1).target.as_str()),
        (INTAKE_SWITCH, "home/dotfiles")
    );
    assert!(ctl(0, 1).flip.unwrap().to, "paused opens");
    assert!(!ctl(0, 2).flip.unwrap().to, "on turns off");
    assert!(!ctl(1, 1).flip.unwrap().to, "open pauses");
    assert!(ctl(1, 2).flip.unwrap().to, "off turns on");
    assert_eq!(t.rows[0].cells[1].tone, Tone::Warn);
    assert_eq!(t.rows[0].cells[2].tone, Tone::Plain);
    assert_eq!(t.rows[1].cells[2].tone, Tone::Warn);
}

#[test]
fn the_gates_lead_with_the_registry_and_a_failed_read_draws_no_table() {
    let a = board("dotfiles", "open", "on");
    let s = gates(&[&a], 1, None, None);
    assert!(matches!(&s.parts[0], Part::Ctl(c) if c.ctl == REGISTRY && c.target == "intake"));
    assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("1 boards"));
    let why = Shown::note("stats failed");
    let s = gates(&[], 0, Some(&why), None);
    assert!(!s.parts.iter().any(|p| matches!(p, Part::Table(_))));
    assert_eq!(s.head.as_ref().unwrap().count, None);
    let none = gates(&[], 0, None, None);
    assert!(table_of(&none).empty.is_some(), "no board says so");
}

#[test]
fn a_cut_with_no_row_says_none_is_paused_or_off_and_an_empty_fleet_says_none_is_set_up() {
    let words = |t: Table| t.empty.unwrap().full().to_string();
    assert_eq!(
        words(boards(&[], 4, None)),
        "None of the 4 boards is paused or off."
    );
    // the control: no board at all is the setup sentence
    assert_eq!(words(boards(&[], 0, None)), "No board is set up.");
}
