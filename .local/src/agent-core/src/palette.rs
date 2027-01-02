//! The panels' colours, read from panel-palette.sh, which the tmux panels source: embedded at build time, so
//! that file stays their one home.

const PALETTE: &str = include_str!("../../tmux/panel-palette.sh");

/// panel-palette.sh's colour `name` (C_BOLD, C_DIM...) as its escape sequence, empty when
/// PANEL_NO_COLOR or NO_COLOR is set, as the lib sets them.
pub fn colour(name: &str) -> String {
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty());
    if set("PANEL_NO_COLOR") || set("NO_COLOR") {
        return String::new();
    }
    palette_code(name)
}

/// The `$'...'` code panel-palette.sh gives `name` when colour is on.
pub fn palette_code(name: &str) -> String {
    let lead = format!("{name}=$'");
    PALETTE
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(lead.as_str()))
        .and_then(|l| l.split('\'').next())
        .map(|code| code.replace("\\033", "\x1b"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_is_the_colour_branch() {
        assert_eq!(palette_code("C_BOLD"), "\x1b[1m");
        assert_eq!(palette_code("C_SEL"), "\x1b[1;32m");
        assert_eq!(palette_code("C_OFF"), "\x1b[0m");
        assert_eq!(palette_code("C_NONE"), "");
    }
}
