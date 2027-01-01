#!/usr/bin/env bash
# Jackie Brown Theme Palette
# Sourced by theme-switch to apply colors across all tools.
# ANSI 1-15 are lifted to 4.5:1 on BG by lightness only, hue kept (tests/unit/theme_contrast.bats).

THEME_NAME="jackie-brown"
THEME_WALLPAPER_PREFIX="jackie-brown"  # matches wallpapers/jackie-brown-*.{jpg,png,webp}
THEME_NVIM_COLORSCHEME="jackie-brown"

# ── Core ──────────────────────────────────────────────────────────────
THEME_BG="#2c1c15"
THEME_BG_LIGHT="#3d2a1f"
THEME_BG_DARK="#231611"
THEME_FG="#ffcc2f"
THEME_FG_DIM="#ae8c20"

# ── Cursor / Selection ────────────────────────────────────────────────
THEME_CURSOR="#23ff18"
THEME_SELECTION_BG="#ae8c20"
THEME_SELECTION_FG="#2c1c15"

# ── ANSI 0-7 (normal) ────────────────────────────────────────────────
THEME_BLACK="#2c1d16"
THEME_RED="#ef5734"
THEME_GREEN="#2baf2b"
THEME_YELLOW="#bdbe00"
THEME_BLUE="#3a8bd7"
THEME_MAGENTA="#cf5ec0"
THEME_CYAN="#00acee"
THEME_WHITE="#bfbfbf"

# ── ANSI 8-15 (bright) ───────────────────────────────────────────────
THEME_BRIGHT_BLACK="#878787"
THEME_BRIGHT_RED="#ff3535"
THEME_BRIGHT_GREEN="#86a83e"
THEME_BRIGHT_YELLOW="#e5e500"
THEME_BRIGHT_BLUE="#7878ff"
THEME_BRIGHT_MAGENTA="#ed00ed"
THEME_BRIGHT_CYAN="#00e5e5"
THEME_BRIGHT_WHITE="#e5e5e5"

# ── Kitty tabs ────────────────────────────────────────────────────────
THEME_TAB_ACTIVE_FG="#eeeeee"
THEME_TAB_ACTIVE_BG="#ae8c20"
THEME_TAB_INACTIVE_FG="#ffcc2f"
THEME_TAB_INACTIVE_BG="#231611"

# ── Starship semantic ─────────────────────────────────────────────────
THEME_FILL="#666666"
THEME_SUCCESS="#2baf2b"
THEME_ERROR="#ef5734"
THEME_GIT_BRANCH="#2baf2b"
THEME_DIRECTORY="#ffcc2f"
THEME_DURATION="#ae8c20"

# ── Nvim / Lualine / Neo-tree ────────────────────────────────────────
THEME_BRANCH_LUALINE="#ffcc2f"
THEME_NEOTREE_MODIFIED="#ae8c20"

# ── Hyprland (rgba without #) ────────────────────────────────────────
THEME_HYPR_ACTIVE1="ffcc2fee"
THEME_HYPR_ACTIVE2="ae8c20ee"
THEME_HYPR_INACTIVE="2c1c15aa"
THEME_HYPR_SHADOW="2c1c15ee"

# ── Lazygit ───────────────────────────────────────────────────────────
THEME_LG_ACTIVE_BORDER="#ffcc2f"
THEME_LG_INACTIVE_BORDER="#ae8c20"
THEME_LG_SEARCH_ACTIVE="#00acee"
THEME_LG_OPTIONS="#00acee"
THEME_LG_SELECTED_BG="#3d2a1f"
THEME_LG_CHERRY_FG="#00acee"
THEME_LG_CHERRY_BG="#cf5ec0"
THEME_LG_MARKED_FG="#00acee"
THEME_LG_MARKED_BG="#bdbe00"
THEME_LG_UNSTAGED="#ef5734"
THEME_LG_DEFAULT_FG="#ffcc2f"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
