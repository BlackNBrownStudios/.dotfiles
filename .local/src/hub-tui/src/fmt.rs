//! Numbers as the boards write them, and the palette.

use chrono::{Local, TimeZone};
use ratatui::style::{Color, Modifier, Style};

/// A ratio as a whole percent, or - when the series is absent.
pub fn pct(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{:.0}%", v * 100.0))
}

/// A bar's two runs, `width` cells in all: `#` for `percent` (rounded up, so any use shows), then
/// `.`. `mark` puts a `|` in the cell that percent falls in. The caller adds brackets and styles.
pub fn bar(percent: Option<u32>, mark: Option<u32>, width: usize) -> (String, String) {
    let on = percent.map_or(0, |pc| (pc as usize * width).div_ceil(100).min(width));
    let at = mark.map(|m| (m as usize * width / 100).min(width.saturating_sub(1)));
    let cell = |i: usize, c: char| if at == Some(i) { '|' } else { c };
    (
        (0..on).map(|i| cell(i, '#')).collect(),
        (on..width).map(|i| cell(i, '.')).collect(),
    )
}

/// A unix time as the local clock: HH:MM today, else MM-DD HH:MM.
pub fn clock(ts: i64, now: i64) -> String {
    let (Some(t), Some(n)) = (
        Local.timestamp_opt(ts, 0).single(),
        Local.timestamp_opt(now, 0).single(),
    ) else {
        return "-".into();
    };
    if t.date_naive() == n.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%m-%d %H:%M").to_string()
    }
}

/// Styles from the 16-colour ANSI palette only, so the terminal's theme decides the shades.
/// `NO_COLOR` keeps bold and reverse, which are not colour.
#[derive(Clone, Copy, Debug, Default)]
pub struct Palette {
    pub no_color: bool,
}

impl Palette {
    pub fn from_env() -> Palette {
        Palette {
            no_color: std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
        }
    }
    fn c(&self, s: Style) -> Style {
        if self.no_color {
            Style::new().add_modifier(s.add_modifier)
        } else {
            s
        }
    }
    pub fn head(&self) -> Style {
        Style::new().add_modifier(Modifier::BOLD)
    }
    pub fn dim(&self) -> Style {
        self.c(Style::new().fg(Color::DarkGray))
    }
    pub fn warn(&self) -> Style {
        self.c(Style::new().fg(Color::Yellow))
    }
    pub fn bad(&self) -> Style {
        self.c(Style::new().fg(Color::Red).add_modifier(Modifier::BOLD))
    }
    pub fn good(&self) -> Style {
        self.c(Style::new().fg(Color::Green))
    }
    pub fn sel(&self) -> Style {
        Style::new().add_modifier(Modifier::REVERSED)
    }
    /// A `cc:*_status` value's chip and word (`hub_core::home::Level::of` and `word`, the words
    /// agent-web's pills say): 0 is Ok, 1 Warn, 2 Red, anything else Nodata (never Ok). Black text
    /// on every chip: a theme may map red and green to light shades (batman maps both to
    /// yellows), so the word carries the state and the background only backs it up.
    pub fn status(&self, v: Option<f64>) -> (Style, String) {
        use hub_core::home::Level;
        let level = Level::of(v);
        let bg = match level {
            Level::Ok => Color::Green,
            Level::Warn => Color::Yellow,
            Level::Red => Color::Red,
            Level::Nodata => Color::Magenta,
        };
        let b = Style::new().add_modifier(Modifier::BOLD);
        (self.c(b.fg(Color::Black).bg(bg)), level.word())
    }
    /// The hue of a judged cell (`hub_core::vocab::Level`): red, amber, muted for a reading nobody
    /// takes, plain when fine.
    pub fn hue(&self, l: hub_core::vocab::Level) -> Style {
        match l {
            hub_core::vocab::Level::Bad => self.bad(),
            hub_core::vocab::Level::Warn => self.warn(),
            hub_core::vocab::Level::Neutral => self.dim(),
            hub_core::vocab::Level::Ok => Style::new(),
        }
    }
}

/// The "+N older" line under a capped list: nothing when every row was shown.
pub fn older(total: usize, shown: usize, p: Palette) -> Option<ratatui::text::Line<'static>> {
    (total > shown)
        .then(|| ratatui::text::Line::styled(format!("  +{} older", total - shown), p.dim()))
}

/// A reader's `unread:` warn line, None when it read everything.
pub fn unread(
    errors: &[hub_core::display::Shown],
    p: Palette,
) -> Option<ratatui::text::Line<'static>> {
    (!errors.is_empty()).then(|| {
        ratatui::text::Line::styled(
            format!("unread: {}", hub_core::display::Shown::joined(errors, "; ")),
            p.warn(),
        )
    })
}

/// The string at `v[k]`, "" when it is missing or not a string.
pub fn str_at<'a>(v: &'a serde_json::Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// A blank word as `-`, the way every table shows one.
pub fn dash<S: AsRef<str> + Into<String>>(s: S) -> String {
    if s.as_ref().is_empty() {
        "-".into()
    } else {
        s.into()
    }
}

/// A section's heading: the title, then `rest` dimmed. A caller that wants a gap puts it in `rest`.
pub fn heading(title: &str, rest: impl Into<String>, p: Palette) -> ratatui::text::Line<'static> {
    ratatui::text::Line::from(vec![
        ratatui::text::Span::styled(title.to_string(), p.head()),
        ratatui::text::Span::styled(rest.into(), p.dim()),
    ])
}

/// A running action's `Running <what>...`, else the last one's answer in good or bad; blank before any.
pub fn run_said(
    running: Option<&str>,
    said: Option<&Result<String, String>>,
    p: Palette,
) -> ratatui::text::Line<'static> {
    use ratatui::text::Line;
    match (running, said) {
        (Some(r), _) => Line::styled(format!("Running {r}..."), p.dim()),
        (None, Some(Ok(s))) => Line::styled(s.clone(), p.good()),
        (None, Some(Err(e))) => Line::styled(e.clone(), p.bad()),
        (None, None) => Line::raw(""),
    }
}

/// The line under a windowed table that says how many rows lie above and below it; None when the
/// window shows them all.
pub fn rows_beyond(
    before: usize,
    after: usize,
    p: Palette,
) -> Option<ratatui::text::Line<'static>> {
    (before + after > 0)
        .then(|| ratatui::text::Line::styled(format!("  {before} above, {after} below"), p.dim()))
}

/// A machine or pool page's top line: its name as the head, then what it says, when it was read
/// and its own keys, dimmed.
pub fn page_head(
    name: &str,
    says: &hub_core::display::Shown,
    at: i64,
    keys: &str,
    now: i64,
    p: Palette,
) -> ratatui::text::Line<'static> {
    heading(
        &name.to_uppercase(),
        format!("  {}  read {}  {keys}", says.text(), clock(at, now)),
        p,
    )
}

/// A history's heading (`<days> DAYS`, then `what` over the window and its reading count) and, for
/// a window with no hours, the line that says so; the caller stops there when `empty`.
pub fn history_head(
    window: (u64, u64),
    readings: usize,
    what: &str,
    empty: bool,
    now: i64,
    p: Palette,
) -> Vec<ratatui::text::Line<'static>> {
    let days = (window.1.saturating_sub(window.0) / 86_400).max(1);
    let mut out = vec![heading(
        &format!("{days} DAYS"),
        format!(
            "  {what} from {}, {readings} readings",
            clock(window.0 as i64, now)
        ),
        p,
    )];
    if empty {
        out.push(ratatui::text::Line::styled(
            format!("  {} in the window", hub_core::reading::NO_DATA),
            p.dim(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_beyond_says_nothing_for_a_window_that_shows_every_row() {
        let p = Palette::default();
        assert!(rows_beyond(0, 0, p).is_none());
        let line = rows_beyond(2, 3, p).expect("rows lie outside the window");
        assert_eq!(line.to_string(), "  2 above, 3 below");
    }

    #[test]
    fn history_head_adds_the_no_data_line_only_for_an_empty_window() {
        let p = Palette::default();
        let day = 86_400;
        let full = history_head((0, 3 * day), 7, "cpu by hour", false, 3 * day as i64, p);
        assert_eq!(full.len(), 1);
        assert!(full[0].to_string().starts_with("3 DAYS"), "{}", full[0]);
        let empty = history_head((0, 3 * day), 0, "cpu by hour", true, 3 * day as i64, p);
        assert_eq!(empty.len(), 2);
        assert!(empty[1].to_string().contains("in the window"));
    }

    #[test]
    fn every_chip_is_black_text_on_its_colour() {
        // A theme may map red and green to light shades, so the text never takes the colour.
        let p = Palette::default();
        for v in [Some(0.0), Some(1.0), Some(2.0), None] {
            let (s, _) = p.status(v);
            assert_eq!(s.fg, Some(Color::Black), "{v:?}");
            assert!(s.bg.is_some_and(|b| b != Color::Black), "{v:?}");
        }
    }

    #[test]
    fn no_color_keeps_bold_and_drops_colour() {
        let p = Palette { no_color: true };
        let (s, w) = p.status(Some(2.0));
        assert_eq!(w, "RED");
        assert_eq!(s.bg, None);
        assert!(s.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_status_chip_says_hub_cores_word_for_its_level() {
        // One word per level on both surfaces: agent-web mirrors the same `home::Level::word`.
        let p = Palette::default();
        for v in [Some(0.0), Some(1.0), Some(2.0), None] {
            assert_eq!(p.status(v).1, hub_core::home::Level::of(v).word(), "{v:?}");
        }
    }

    /// The lines of `src` outside its `#[cfg(test)]` items, numbered from 1: the item after
    /// the attribute is skipped to its closing brace at its own indent, or to its own line when
    /// it has no body (`mod tests;`), so code after a test module is still read.
    fn live_lines(src: &str) -> Vec<(usize, &str)> {
        let mut out = vec![];
        let mut lines = src.lines().enumerate();
        while let Some((i, l)) = lines.next() {
            if l.trim() != "#[cfg(test)]" {
                out.push((i + 1, l));
                continue;
            }
            let Some((_, item)) = lines.next() else { break };
            if item.trim_end().ends_with('{') {
                let close = format!("{}}}", &item[..item.len() - item.trim_start().len()]);
                for (_, l) in lines.by_ref() {
                    if l.trim_end() == close {
                        break;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn only_the_test_item_is_skipped() {
        let src = "a\n#[cfg(test)]\nmod tests {\n    x\n}\nb\n#[cfg(test)]\nmod more;\nc";
        let kept: Vec<&str> = live_lines(src).into_iter().map(|(_, l)| l).collect();
        assert_eq!(kept, ["a", "b", "c"]);
    }

    #[test]
    fn no_tab_types_a_health_word() {
        // The words a health chip or head pill says are hub_core's (`home::Level::word`,
        // `alerts::head_word`); a tab that types its own copy drifts from the web's. A section's
        // name (`heading`'s title, as Alerts' Firing) is not one.
        let words = [
            "\"WARN\"",
            "\"RED\"",
            "\"NODATA\"",
            "\"NO DATA\"",
            "\"FIRING\"",
            "\"NONE FIRING\"",
        ];
        let mut bad = vec![];
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let path = e.path();
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                if path.is_dir() {
                    if name != "tests" {
                        dirs.push(path);
                    }
                    continue;
                }
                if !name.ends_with(".rs") || name == "tests.rs" {
                    continue;
                }
                let src = std::fs::read_to_string(&path).unwrap();
                let live = live_lines(&src);
                for (k, (n, l)) in live.iter().enumerate() {
                    let title = l.contains("heading(\"")
                        || k > 0 && live[k - 1].1.trim_end().ends_with("heading(");
                    if !title && words.iter().any(|w| l.contains(w)) {
                        bad.push(format!("{}:{n}", path.display()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "typed health words: {bad:#?}");
    }
}
