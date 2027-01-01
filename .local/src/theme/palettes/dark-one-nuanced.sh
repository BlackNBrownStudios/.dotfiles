#!/usr/bin/env bash
# Dark One Nuanced Theme Palette (by ariasuni — kitty-themes)
# Sourced by theme-switch to apply colors across all tools.
# ANSI 1-15 are lifted to 4.5:1 on BG by lightness only, hue kept (tests/unit/theme_contrast.bats).

THEME_NAME="dark-one-nuanced"
THEME_WALLPAPER_PREFIX="dark-one-nuanced"
THEME_NVIM_COLORSCHEME="tokyonight"  # closest installed colorscheme

# ── Core ──────────────────────────────────────────────────────────────
THEME_BG="#282c34"
THEME_BG_LIGHT="#30353e"
THEME_BG_DARK="#20232a"
THEME_FG="#abb2bf"
THEME_FG_DIM="#4f5666"

# ── Cursor / Selection ────────────────────────────────────────────────
THEME_CURSOR="#abb2bf"
THEME_SELECTION_BG="#3f4451"
THEME_SELECTION_FG="#e6e6e6"

# ── ANSI 0-7 (normal) ────────────────────────────────────────────────
THEME_BLACK="#3f4451"
THEME_RED="#e17079"
THEME_GREEN="#98c379"
THEME_YELLOW="#d19a66"
THEME_BLUE="#61afef"
THEME_MAGENTA="#c678dd"
THEME_CYAN="#56b6c2"
THEME_WHITE="#e6e6e6"

# ── ANSI 8-15 (bright) ───────────────────────────────────────────────
THEME_BRIGHT_BLACK="#8b93a5"
THEME_BRIGHT_RED="#ff7b86"
THEME_BRIGHT_GREEN="#b1e18b"
THEME_BRIGHT_YELLOW="#efb074"
THEME_BRIGHT_BLUE="#67cdff"
THEME_BRIGHT_MAGENTA="#e48bff"
THEME_BRIGHT_CYAN="#63d4e0"
THEME_BRIGHT_WHITE="#ffffff"

# ── Kitty tabs ────────────────────────────────────────────────────────
THEME_TAB_ACTIVE_FG="#eeeeee"
THEME_TAB_ACTIVE_BG="#30353e"
THEME_TAB_INACTIVE_FG="#abb2bf"
THEME_TAB_INACTIVE_BG="#20232a"

# ── Starship semantic ─────────────────────────────────────────────────
THEME_FILL="#4f5666"
THEME_SUCCESS="#98c379"
THEME_ERROR="#e06c75"
THEME_GIT_BRANCH="#98c379"
THEME_DIRECTORY="#61afef"
THEME_DURATION="#4f5666"

# ── Nvim / Lualine / Neo-tree ────────────────────────────────────────
THEME_BRANCH_LUALINE="#abb2bf"
THEME_NEOTREE_MODIFIED="#d19a66"

# ── Hyprland (rgba without #) ────────────────────────────────────────
THEME_HYPR_ACTIVE1="61afefee"
THEME_HYPR_ACTIVE2="c678ddee"
THEME_HYPR_INACTIVE="282c34aa"
THEME_HYPR_SHADOW="282c34ee"

# ── Lazygit ───────────────────────────────────────────────────────────
THEME_LG_ACTIVE_BORDER="#61afef"
THEME_LG_INACTIVE_BORDER="#4f5666"
THEME_LG_SEARCH_ACTIVE="#56b6c2"
THEME_LG_OPTIONS="#56b6c2"
THEME_LG_SELECTED_BG="#30353e"
THEME_LG_CHERRY_FG="#56b6c2"
THEME_LG_CHERRY_BG="#c678dd"
THEME_LG_MARKED_FG="#56b6c2"
THEME_LG_MARKED_BG="#d19a66"
THEME_LG_UNSTAGED="#e06c75"
THEME_LG_DEFAULT_FG="#abb2bf"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
