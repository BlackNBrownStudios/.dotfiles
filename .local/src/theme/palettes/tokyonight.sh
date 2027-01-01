#!/usr/bin/env bash
# Tokyo Night Theme Palette
# Sourced by theme-switch to apply colors across all tools.
# ANSI 1-15 are lifted to 4.5:1 on BG by lightness only, hue kept (tests/unit/theme_contrast.bats).

THEME_NAME="tokyonight"
THEME_WALLPAPER_PREFIX="tokyo-night"  # matches wallpapers/tokyo-night-*.{jpg,png,webp}
THEME_NVIM_COLORSCHEME="tokyonight"

# ── Core ──────────────────────────────────────────────────────────────
THEME_BG="#1a1b26"
THEME_BG_LIGHT="#24283b"
THEME_BG_DARK="#16161e"
THEME_FG="#c0caf5"
THEME_FG_DIM="#565f89"

# ── Cursor / Selection ────────────────────────────────────────────────
THEME_CURSOR="#c0caf5"
THEME_SELECTION_BG="#283457"
THEME_SELECTION_FG="#c0caf5"

# ── ANSI 0-7 (normal) ────────────────────────────────────────────────
THEME_BLACK="#15161e"
THEME_RED="#f7768e"
THEME_GREEN="#9ece6a"
THEME_YELLOW="#e0af68"
THEME_BLUE="#7aa2f7"
THEME_MAGENTA="#bb9af7"
THEME_CYAN="#7dcfff"
THEME_WHITE="#a9b1d6"

# ── ANSI 8-15 (bright) ───────────────────────────────────────────────
THEME_BRIGHT_BLACK="#7882ab"
THEME_BRIGHT_RED="#f7768e"
THEME_BRIGHT_GREEN="#9ece6a"
THEME_BRIGHT_YELLOW="#e0af68"
THEME_BRIGHT_BLUE="#7aa2f7"
THEME_BRIGHT_MAGENTA="#bb9af7"
THEME_BRIGHT_CYAN="#7dcfff"
THEME_BRIGHT_WHITE="#c0caf5"

# ── Kitty tabs ────────────────────────────────────────────────────────
THEME_TAB_ACTIVE_FG="#c0caf5"
THEME_TAB_ACTIVE_BG="#7aa2f7"
THEME_TAB_INACTIVE_FG="#565f89"
THEME_TAB_INACTIVE_BG="#16161e"

# ── Starship semantic ─────────────────────────────────────────────────
THEME_FILL="#414868"
THEME_SUCCESS="#9ece6a"
THEME_ERROR="#f7768e"
THEME_GIT_BRANCH="#9ece6a"
THEME_DIRECTORY="#c0caf5"
THEME_DURATION="#565f89"

# ── Nvim / Lualine / Neo-tree ────────────────────────────────────────
THEME_BRANCH_LUALINE="#c0caf5"
THEME_NEOTREE_MODIFIED="#565f89"

# ── Hyprland (rgba without #) ────────────────────────────────────────
THEME_HYPR_ACTIVE1="7aa2f7ee"
THEME_HYPR_ACTIVE2="bb9af7ee"
THEME_HYPR_INACTIVE="1a1b26aa"
THEME_HYPR_SHADOW="1a1b26ee"

# ── Lazygit ───────────────────────────────────────────────────────────
THEME_LG_ACTIVE_BORDER="#7aa2f7"
THEME_LG_INACTIVE_BORDER="#565f89"
THEME_LG_SEARCH_ACTIVE="#7dcfff"
THEME_LG_OPTIONS="#7dcfff"
THEME_LG_SELECTED_BG="#24283b"
THEME_LG_CHERRY_FG="#7dcfff"
THEME_LG_CHERRY_BG="#bb9af7"
THEME_LG_MARKED_FG="#7dcfff"
THEME_LG_MARKED_BG="#e0af68"
THEME_LG_UNSTAGED="#f7768e"
THEME_LG_DEFAULT_FG="#c0caf5"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
