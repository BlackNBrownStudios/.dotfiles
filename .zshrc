# --- Shell config loading order ---
# .zshrc (this file) loads, in order:
#   1. .commonrc  — shared PATH helpers, env vars, aliases, functions
#                   (also sourced by .bashrc — anything cross-shell goes here)
#   2. .workrc    — optional work-specific overrides (not tracked)
#   3. .bash_profile (line ~102) — secrets / API tokens
#                   NOTE: sourced directly by .zshrc, NOT via .commonrc.
#                   Interactive bash shells do NOT pick this up — only
#                   zsh and login-bash see these env vars.
# ---
[ -f "$HOME/.commonrc" ] && source "$HOME/.commonrc"
[ -f "$HOME/.workrc" ] && source "$HOME/.workrc"

# This is my personal Zsh configuration file.
# It is organized for clarity and easy management.

# --- Zsh/Oh My Zsh Configuration ---
# Oh My Zsh is a framework for managing your Zsh configuration.
export ZSH="$HOME/.oh-my-zsh"

# Set the Zsh theme.
ZSH_THEME="robbyrussell"

# Disable compfix to stop insecure directory warnings.
ZSH_DISABLE_COMPFIX="true"

# .zshenv points SSH_AUTH_SOCK at the systemd ssh-agent.socket; honor-existing makes the
# plugin reuse it and only add keys.
zstyle :omz:plugins:ssh-agent honor-existing yes

# List of Oh My Zsh plugins to load.
plugins=(
    git
    zsh-autosuggestions
    ssh-agent
)

# Load Oh My Zsh. This must come before any keybindings.
source $ZSH/oh-my-zsh.sh

# kblab's completion is generated from its tree (docs/cli.md).
(( $+commands[kblab] )) && source <(kblab completion zsh)

# --- History Settings ---
# Configure how Zsh handles command history.
HISTSIZE=5000
SAVEHIST=$HISTSIZE
HISTFILE=~/.zsh_history

# Prevent duplicate commands from being saved in history.
setopt appendhistory
setopt sharehistory
setopt hist_ignore_space
setopt hist_ignore_dups
setopt hist_ignore_all_dups
setopt hist_save_no_dups
setopt hist_find_no_dups

# Disable history expansion (e.g., `!`).
setopt NO_HIST_EXPAND

# --- Key Bindings & Editor Mode ---
# Set key bindings for command-line editing.
# Use vi-mode for editing commands.
bindkey -v

# Fix the small delay when entering vi-mode.
KEYTIMEOUT=1

# # --- Path & Environment Variables ---

# # Neovim-related environment variables.
# export MANPAGER='/snap/nvim/current/usr/bin/nvim +Man!'
# export MANWIDTH=999
#
# # --- Third-Party Tool & Plugin Loading ---
# # Source other configuration files and tools.
#
# # Source the starship prompt.
eval "$(starship init zsh)"
#
# # Source zsh-syntax-highlighting.
[ -f /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ] && source /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
[ -f /opt/homebrew/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ] && source /opt/homebrew/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
#
# # Source NVM (Node Version Manager).
# export NVM_DIR="$([ -z "${XDG_CONFIG_HOME-}" ] && printf %s "${HOME}/.nvm" || printf %s "${XDG_CONFIG_HOME}/nvm")"
# [ -s "$NVM_DIR/nvm.sh" ] && \. "$NVM_DIR/nvm.sh" # This loads nvm
# [ -s "$NVM_DIR/bash_completion" ] && \. "$NVM_DIR/bash_completion" # This loads nvm bash_completion

# Initialize zoxide (smarter cd command)
eval "$(zoxide init zsh)"

# --- Tmux Window Naming ---
# Window named after the git branch, else the dir (function and why: window-name.sh).
[[ -r "$HOME/.local/src/tmux/window-name.sh" ]] && source "$HOME/.local/src/tmux/window-name.sh"
autoload -Uz add-zsh-hook
(( $+functions[_tmux_rename_window] )) && add-zsh-hook precmd _tmux_rename_window

# --- Tmux Servers ---
# hub and lab are separate tmux SERVERS (see `tmx`, .local/src/fleet/src/tmx/).
# A bare `tmux` typed at a prompt outside tmux should land in `hub` — today's daily
# note — rather than the unnamed default socket, which is deliberately empty.
#
# This is a function and NOT an alias on purpose. `alias tmux='tmux -L hub'` would
# append -L hub to EVERY tmux call, including ones made from inside the lab server,
# where -L overrides $TMUX — `tmux ls` inside lab would then report hub's sessions.
# Passing through untouched whenever there are args, or whenever $TMUX is set,
# keeps every other invocation honest.
tmux() {
    if [[ -z "$TMUX" && $# -eq 0 ]] && (( $+commands[tmx] )); then
        tmx hop hub
    else
        command tmux "$@"
    fi
}

# # Source VS Code shell integration.
# [[ "$TERM_PROGRAM" == "vscode" ]] && . "$(code --locate-shell-integration-path zsh)"
#
# Source .bash_profile — holds API keys / secrets.
# Lives at ~/.bash_profile (NOT symlinked into .dotfiles, so not in git).
# Sourced here so zsh picks up env vars. Bash interactive shells get it via
# their own login flow; bashrc does NOT source it.
if [ -f "$HOME/.bash_profile" ]; then
    . "$HOME/.bash_profile"
fi


# PATH is now managed in .commonrc with conditional helpers

alias zephyr-env="source ~/zephyr-env/bin/activate"

# Webcam snapshot to clipboard (Wayland)
# Uses 5th frame for better exposure/brightness
alias websnap='ffmpeg -f v4l2 -i /dev/video0 -vf "select=gte(n\,5)" -frames:v 1 -f image2pipe -c:v png - 2>/dev/null | wl-copy'

# Terminal image viewers. `icat` = true Kitty graphics (best quality, needs allow-passthrough in tmux).
# `img` = chafa fallback that works in any terminal/tmux without gibberish.
alias icat='kitten icat --passthrough=tmux'
alias img='chafa'

# MCP servers are per repo (.mcp.json); the rarely used ones load on demand from
# ~/.claude/mcp-optional/<name>.json. Usage: claude-mcp context7 playwright -- [claude args]
# The flag goes last because --mcp-config is variadic and would swallow a prompt argument.
claude-mcp() {
  local -a cfg=()
  while (( $# )) && [[ "$1" != -- ]]; do cfg+=(--mcp-config ~/.claude/mcp-optional/"$1".json); shift; done
  [[ "$1" == -- ]] && shift
  claude "$@" "${cfg[@]}"
}

# --- Bottom Prompt (Ergonomic) ---
# Push prompt to bottom of terminal on new shell
# Helps reduce neck strain by looking down instead of up
bottom-prompt() {
    # Calculate lines needed (leave room for cowsay ~10 lines + prompt)
    local cowsay_height=12
    local lines=$((LINES - cowsay_height))

    # Clear screen and print newlines to push to bottom
    clear
    printf '\n%.0s' {1..$lines}

    # Print cowsay at the bottom
    if command -v cowsay &>/dev/null && command -v fortune &>/dev/null; then
        fortune | cut -c 1-200 | cowsay
    fi
}

# Run on shell startup
if [[ -z "$INSIDE_EMACS" && -t 1 ]]; then
    bottom-prompt
fi

# Alias to manually push prompt down anytime
alias bp='bottom-prompt'
export PATH="$HOME/.local/bin:$PATH"

# bun completions
[ -s "/home/kblack0610/.bun/_bun" ] && source "/home/kblack0610/.bun/_bun"

# bun
export BUN_INSTALL="$HOME/.bun"
export PATH="$BUN_INSTALL/bin:$PATH"

# Keep ~/.dotfiles current across machines: throttled (6h), ff-only, silent.
# Fully detached subshell so it never blocks startup or prints job-control noise.
# A work machine carries work-deploy in its place (docs/operations/work-machine.md).
if [[ -o interactive ]] && command -v dotfiles-autopull >/dev/null 2>&1; then
  (dotfiles-autopull &) >/dev/null 2>&1
elif [[ -o interactive ]] && command -v work-deploy >/dev/null 2>&1; then
  (mkdir -p "$HOME/.cache" && work-deploy --apply --quiet >>"$HOME/.cache/work-deploy.log" 2>&1 &) >/dev/null 2>&1
fi

# Bitbucket Cloud headless auth (API token; app passwords deprecated)
[ -f "$HOME/.config/bitbucket/secrets.env" ] && source "$HOME/.config/bitbucket/secrets.env"

# metavr
[ -d "$HOME/.metavr/bin" ] && export PATH="$HOME/.metavr/bin:$PATH"

# Keep this last. A shell that reads this file without being interactive is an agent's Bash tool
# taking its snapshot. Aliases there break `g() { ...; }`, a nomatch glob kills the command and
# `echo ==` is a lookup, and agents write bash. grep stays for its --exclude-dir, which keeps
# .git out of grep -r.
if [[ ! -o interactive ]]; then
  for a in ${(k)aliases:#grep}; do unalias "$a"; done
  unset a
  setopt no_nomatch no_equals
fi
