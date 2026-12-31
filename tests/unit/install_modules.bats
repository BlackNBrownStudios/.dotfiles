#!/usr/bin/env bats
# Installer modules: base_functions.sh::step decides which install steps run from
# INSTALL_ONLY / INSTALL_WITH / INSTALL_WITHOUT and the opt-in list in packages.conf.
# A wrong answer either installs something nobody picked or silently skips what was
# asked for, so the selection rules and the loud failure on a typo are pinned here.
# The steps are stubs that only echo: nothing is installed.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  unset INSTALL_ONLY INSTALL_WITH INSTALL_WITHOUT INSTALL_MODE INSTALL_SKIP_STEPS
  INSTALL_OPTIONAL_MODULES="music streaming"

  step_a() { echo "ran a"; }
  step_b() { echo "ran b"; }
  step_music() { echo "ran music"; }
  step_stream() { echo "ran stream"; }
  install_all() {
    step core      step_a
    step dev       step_b
    step music     step_music
    step streaming step_stream
  }
  post_install_notes() { echo "notes"; }
}

@test "default run skips opt-in modules and runs the rest in order" {
  run run_install
  assert_success
  assert_output "$(printf 'ran a\nran b\nnotes')"
}

@test "--only runs just the named modules, opt-in or not" {
  INSTALL_ONLY=music run run_install
  assert_success
  assert_output "$(printf 'ran music\nnotes')"
}

@test "--with adds an opt-in module to the default set" {
  INSTALL_WITH=music run run_install
  assert_success
  assert_output "$(printf 'ran a\nran b\nran music\nnotes')"
}

@test "--without drops a default module" {
  INSTALL_WITHOUT=dev run run_install
  assert_success
  assert_output "$(printf 'ran a\nnotes')"
}

@test "an unknown module name fails loudly and runs nothing" {
  INSTALL_ONLY=musik run run_install
  assert_failure
  assert_output --partial "Unknown module 'musik'"
  refute_output --partial "ran "
}

@test "--skip-steps drops a named step from the selected modules and runs the rest (ar-10569)" {
  INSTALL_SKIP_STEPS=step_b INSTALL_WITH=music run run_install
  assert_success
  assert_output "$(printf 'ran a\nran music\nnotes')"
  INSTALL_SKIP_STEPS=step_b INSTALL_MODE=dry-run run run_install
  refute_output --partial "step_b"
  assert_output --partial "core         step_a"
}

@test "a step name that is not in this OS's install_all fails loudly and runs nothing (ar-10569)" {
  INSTALL_SKIP_STEPS=step_a,step_nope run run_install
  assert_failure
  assert_output --partial "Unknown step 'step_nope'"
  refute_output --partial "ran "
}

@test "dry-run prints the selected steps and runs none of them" {
  INSTALL_MODE=dry-run INSTALL_WITH=streaming run run_install
  assert_success
  assert_output --partial "streaming    step_stream"
  refute_output --partial "music"
  refute_output --partial "ran "
}

@test "list marks default modules with * and runs nothing, even under set -e" {
  run bash -ec 'source "$1"; INSTALL_OPTIONAL_MODULES=music
    a() { echo ran; }; install_all() { step core a; step music a; }
    INSTALL_MODE=list run_install' _ "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  assert_success
  assert_line --regexp '^  \* core +a$'
  assert_line --regexp '^    music +a$'
  refute_output --partial "ran"
}

@test "packages.conf declares the music module's packages and its opt-in" {
  load_config
  [[ -n "$PACKAGES_MUSIC_ARCH" ]]
  [[ " $INSTALL_OPTIONAL_MODULES " == *" music "* ]]
}

# fleet-node install skips dev, and on a Mac the Brewfile is the base, so a hook tool listed only
# under dev left the mac-mini's pre-push refusing every push (ar-7543). Debian has no kustomize package.
@test "what the pre-push hooks need is in the base set of every OS that installs it, and the Brewfile" {
  load_config
  local os list
  for os in DEBIAN ANDROID; do
    list="PACKAGES_BASIC_$os"
    [[ " ${!list} " == *" shellcheck "* ]] || { echo "$list: ${!list}"; return 1; }
  done
  for os in ARCH MAC; do
    list="PACKAGES_BASIC_$os"
    [[ " ${!list} " == *" shellcheck "* && " ${!list} " == *" kustomize "* ]] || { echo "$list: ${!list}"; return 1; }
  done
  grep -qx 'brew "shellcheck"' "$REPO_ROOT/.config/brewfile/Brewfile"
  grep -qx 'brew "kustomize"' "$REPO_ROOT/.config/brewfile/Brewfile"
}

# An Arch base install has no hostname binary, so scripts and a pinned canary tree failed on hp-victus (hc-2004).
@test "the Arch base set provides the hostname binary (inetutils)" {
  load_config
  [[ " $PACKAGES_BASIC_ARCH " == *" inetutils "* ]] || { echo "PACKAGES_BASIC_ARCH: $PACKAGES_BASIC_ARCH"; return 1; }
}

# A pre-commit secret scan refuses a commit without gitleaks 8.19+ (kbp-72). Arch and Mac carry a new
# enough package; Debian's predates it, so Debian and WSL run the upstream-release step instead.
@test "every installer provides gitleaks: Arch and Mac by package and the Brewfile, Debian and WSL by release" {
  load_config
  local os list f
  for os in ARCH MAC; do
    list="PACKAGES_BASIC_$os"
    [[ " ${!list} " == *" gitleaks "* ]] || { echo "$list: ${!list}"; return 1; }
  done
  grep -qx 'brew "gitleaks"' "$REPO_ROOT/.config/brewfile/Brewfile"
  for f in install_debian install_wsl; do
    grep -Eq '^\s*step base +install_gitleaks_release$' "$REPO_ROOT/.local/src/installation_scripts/linux/$f.sh" ||
      { echo "$f.sh has no install_gitleaks_release step"; return 1; }
  done
}

# setup_dotfiles_private under a throwaway HOME, with stow and deploy_skills stubbed. `load
# sandbox` alone leaves HOME live, and this function pulls, configures and links under it.
overlay_install() {
  sandbox_init
  [ "$HOME" != "$(getent passwd "$(id -u)" | cut -d: -f6)" ]
  mkdir -p "$HOME/.dotfiles-private" "$BATS_TEST_TMPDIR/bin"
  [ "${1:-}" = not-a-repo ] || git init -q "$HOME/.dotfiles-private"
  printf '#!/bin/sh\nexit 0\n' >"$BATS_TEST_TMPDIR/bin/stow"
  chmod +x "$BATS_TEST_TMPDIR/bin/stow"
  deploy_skills() { :; }
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run setup_dotfiles_private
}

@test "the Mac install attaches the private overlay right after the public stow" {
  # The mac-mini ran no committed hook of its work clones: install_mac never called this step, so
  # it had no ~/.dotfiles-private and no owners.private for the git hook dispatcher (ar-7726).
  run bash -c 'source "$1/.local/src/installation_scripts/mac/install_mac.sh" && INSTALL_MODE=dry-run install_all' _ "$REPO_ROOT"
  assert_success
  local order
  order=$(printf '%s\n' "$output" | awk '{print $2}' | grep -nxE 'apply_dotfiles|setup_dotfiles_private|setup_firefox' | cut -d: -f2 | paste -sd' ')
  [ "$order" = "apply_dotfiles setup_dotfiles_private setup_firefox" ]
}

@test "the private overlay gets its hooks wired by the installer" {
  overlay_install
  assert_success
  run git -C "$HOME/.dotfiles-private" config core.hooksPath
  assert_output ".githooks"
}

@test "a private overlay that is not a repo warns and the install carries on" {
  overlay_install not-a-repo
  assert_success
  assert_output --partial "secret scan is off"
}

@test "with gh signed in, the private overlay is cloned over https with gh's credentials" {
  # A worker signed in to gh has no github.com host key, so an ssh clone fails (razer-laptop,
  # 2026-11-13), and `gh repo clone` follows the login's git_protocol, ssh on hp-victus (hc-1365).
  sandbox_init
  [ "$HOME" != "$(getent passwd "$(id -u)" | cut -d: -f6)" ]
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nexit 0\n' >"$BATS_TEST_TMPDIR/bin/stow"
  # gh's own clone succeeds here, as it does on a login over https, so the base fails on the call.
  gh_script "echo \"gh \$*\" >>\"$BATS_TEST_TMPDIR/calls\"; [ \"\$1 \$2\" = \"repo clone\" ] && git init -q \"\$4\"; exit 0"
  printf '#!/bin/sh\necho "ssh $*" >>"%s/calls"\nexit 255\n' "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/ssh"
  local real_git
  real_git=$(command -v git)
  cat >"$BATS_TEST_TMPDIR/bin/git" <<STUB
#!/bin/sh
case " \$* " in
  *" clone "*) echo "git \$*" >>"$BATS_TEST_TMPDIR/calls"; for a; do last=\$a; done; exec "$real_git" init -q "\$last" ;;
esac
exec "$real_git" "\$@"
STUB
  chmod +x "$BATS_TEST_TMPDIR/bin/"*
  deploy_skills() { :; }
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run setup_dotfiles_private
  assert_success
  [ -d "$HOME/.dotfiles-private/.git" ]
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output --partial "credential.https://github.com.helper=!gh auth git-credential clone https://github.com/Kblack0610/.dotfiles-private.git $HOME/.dotfiles-private"
  refute_output --partial "repo clone"
  refute_output --partial "ssh "
}

# install_agent_harnesses under a throwaway HOME, with claude already there and codex and opencode
# stubbed on PATH, so only the agy step does anything. The curl stub serves an installer shaped like
# Google's: it writes agy into --dir, then runs `agy install`, which appends a PATH line to $HOME's rc.
harness_install() {
  sandbox_init
  [ "$HOME" != "$(getent passwd "$(id -u)" | cut -d: -f6)" ]
  local b="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$HOME/.local/bin" "$b"
  echo original > "$HOME/.bashrc"
  printf '#!/bin/sh\necho 1.0\n' > "$HOME/.local/bin/claude"
  printf '#!/bin/sh\nexit 0\n' > "$b/codex"
  cp "$b/codex" "$b/opencode"
  cat > "$b/curl" <<'SH'
#!/bin/sh
echo "curl $*" >> "$BATS_TEST_TMPDIR/calls"
cat <<'INSTALLER'
[ "$1" = --dir ] || exit 9
mkdir -p "$2"
cat > "$2/agy" <<'AGY'
#!/bin/sh
echo "agy $*" >> "$BATS_TEST_TMPDIR/calls"
case "$1" in
  install) echo 'export PATH="/home/x/.local/bin:$PATH"' >> "$HOME/.bashrc" ;;
  --version) echo 1.5.13 ;;
esac
AGY
chmod +x "$2/agy"
"$2/agy" install
INSTALLER
SH
  chmod +x "$HOME/.local/bin/claude" "$b/codex" "$b/opencode" "$b/curl"
  # present: an agy already installed, one that logs its calls as the installer's does
  if [ "${1:-}" = present ]; then
    printf '#!/bin/sh\necho "agy $*" >> "%s/calls"\n[ "$1" != --version ] || echo 1.5.13\n' "$BATS_TEST_TMPDIR" > "$HOME/.local/bin/agy"
    chmod +x "$HOME/.local/bin/agy"
  fi
  # offline: the download fails, under the installer's set -e, and the next module still runs
  if [ "${1:-}" = offline ]; then
    printf '#!/bin/sh\nexit 22\n' > "$b/curl"
    PATH="$b:$PATH" run bash -ec 'source "$1"; install_agent_harnesses; echo next-module' _ \
      "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
    return
  fi
  PATH="$b:$PATH" run install_agent_harnesses
}

@test "install_agent_harnesses installs agy into ~/.local/bin and its installer never edits the rc files" {
  harness_install
  assert_success
  assert_output --partial "agy installed (1.5.13)"
  [ -x "$HOME/.local/bin/agy" ]
  # the installer's own `agy install` ran, under the scratch HOME, not this one
  grep -qx 'agy install' "$BATS_TEST_TMPDIR/calls"
  assert_equal "$(cat "$HOME/.bashrc")" original
  [ ! -e "$HOME/.zshrc" ]
}

@test "install_agent_harnesses updates an agy already there instead of running the installer" {
  harness_install present
  assert_success
  assert_output --partial "agy up to date (1.5.13)"
  grep -qx 'agy update' "$BATS_TEST_TMPDIR/calls"
  run grep -q '^curl' "$BATS_TEST_TMPDIR/calls"
  assert_failure
}

@test "a failed agy download warns and the install carries on, even under set -e" {
  harness_install offline
  assert_success
  assert_output --partial "agy install failed"
  assert_output --partial next-module
  [ ! -e "$HOME/.local/bin/agy" ]
}

@test "a codex npm install is tried three times, then fails the step with npm's words; one that recovers installs (ar-5027)" {
  sandbox_init
  local b="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$HOME/.local/bin" "$b"
  printf '#!/bin/sh\necho 1.0\n' > "$HOME/.local/bin/claude"
  printf '#!/bin/sh\nexit 0\n' > "$HOME/.local/bin/agy"
  printf '#!/bin/sh\nexit 0\n' > "$b/opencode"
  # npm fails its first NPM_FAILS calls, as a registry fetch that times out does
  cat > "$b/npm" <<'SH'
#!/bin/sh
n=$(($(cat "$BATS_TEST_TMPDIR/npm-calls" 2>/dev/null || echo 0) + 1))
echo "$n" > "$BATS_TEST_TMPDIR/npm-calls"
[ "$n" -gt "$NPM_FAILS" ] || { echo "npm error ETIMEDOUT fetch" >&2; exit 1; }
SH
  chmod +x "$HOME/.local/bin/claude" "$HOME/.local/bin/agy" "$b/opencode" "$b/npm"
  export HARNESS_NPM_BACKOFF_S=0 NPM_FAILS=2
  PATH="$b:/usr/bin:/bin" run install_agent_harnesses
  assert_success
  assert_output --partial "codex install failed (npm @openai/codex), try 2 of 3"
  assert_output --partial "codex installed"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/npm-calls")" 3
  # Negative control: three failures are a failed step, not a warning the image builds past.
  rm "$BATS_TEST_TMPDIR/npm-calls"
  NPM_FAILS=9 PATH="$b:/usr/bin:/bin" run install_agent_harnesses
  assert_failure
  assert_output --partial "codex install failed (npm @openai/codex): npm error ETIMEDOUT fetch"
  refute_output --partial "codex installed"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/npm-calls")" 3
  assert_output --partial "agy up to date"   # the rest of the step still ran
}

@test "a claude download that drops is tried three times, then fails the step; one that recovers installs" {
  sandbox_init
  local b="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$HOME/.local/bin" "$b"
  # curl fails its first CURL_FAILS calls, as a download cut mid-transfer does; the script it
  # then serves plants the claude binary the step checks for.
  cat > "$b/curl" <<'SH'
#!/bin/sh
n=$(($(cat "$BATS_TEST_TMPDIR/curl-calls" 2>/dev/null || echo 0) + 1))
echo "$n" > "$BATS_TEST_TMPDIR/curl-calls"
[ "$n" -gt "$CURL_FAILS" ] || { echo "curl: (56) recv failure" >&2; exit 56; }
echo "printf '#!/bin/sh\\necho 1.0\\n' > \"$HOME/.local/bin/claude\"; chmod +x \"$HOME/.local/bin/claude\""
SH
  chmod +x "$b/curl"
  printf '#!/bin/sh\nexit 0\n' > "$HOME/.local/bin/agy"
  printf '#!/bin/sh\nexit 0\n' > "$b/codex"
  printf '#!/bin/sh\nexit 0\n' > "$b/opencode"
  chmod +x "$HOME/.local/bin/agy" "$b/codex" "$b/opencode"
  export HARNESS_NPM_BACKOFF_S=0 CURL_FAILS=2
  PATH="$b:/usr/bin:/bin" run install_agent_harnesses
  assert_success
  assert_output --partial "claude install failed, try 2 of 3"
  assert [ -x "$HOME/.local/bin/claude" ]
  assert_equal "$(cat "$BATS_TEST_TMPDIR/curl-calls")" 3
  # Negative control: three drops are a failed step.
  rm "$BATS_TEST_TMPDIR/curl-calls" "$HOME/.local/bin/claude"
  CURL_FAILS=9 PATH="$b:/usr/bin:/bin" run install_agent_harnesses
  assert_failure
  assert_output --partial "claude install failed"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/curl-calls")" 3
}

# install_fleet_build_tools on a PATH of stubs and only the coreutils it calls, so a real pnpm, uv or
# kubectl on the runner cannot answer for it. npm plants pnpm under --prefix; curl serves an installer
# shaped like astral's, which writes uv into UV_INSTALL_DIR and, unless UV_NO_MODIFY_PATH is set, edits
# ~/.bashrc, and dl.k8s.io's three files: the stable version, a kubectl and that kubectl's sha256.
build_tools_path() {
  local b="$BATS_TEST_TMPDIR/bin" t
  mkdir -p "$b" "$HOME/.local/bin"
  for t in mkdir sleep cat chmod sh tail sed uname sha256sum mv rm; do ln -sf "$(command -v "$t")" "$b/$t"; done
  cat > "$b/npm" <<'SH'
#!/bin/sh
echo "npm $*" >> "$BATS_TEST_TMPDIR/calls"
[ -z "$TOOLS_FAIL" ] || { echo "npm error ETIMEDOUT" >&2; exit 1; }
mkdir -p "$4/bin" && printf '#!/bin/sh\necho 10.0.0\n' > "$4/bin/pnpm" && chmod +x "$4/bin/pnpm"
SH
  cat > "$b/curl" <<'SH'
#!/bin/sh
echo "curl $*" >> "$BATS_TEST_TMPDIR/calls"
[ -z "$TOOLS_FAIL" ] || exit 22
kubectl_body() { printf '#!/bin/sh\necho "Client Version: v1.31.0"\n'; }
case "$*" in
  *stable.txt) echo v1.31.0 ;;
  *kubectl.sha256) set -- $(kubectl_body | sha256sum); echo "$1" ;;
  *" -o "*kubectl) while [ "$1" != -o ]; do shift; done; kubectl_body > "$2" ;;
  *) cat <<'INSTALLER'
[ -n "$UV_NO_MODIFY_PATH" ] || echo 'export PATH=uv' >> "$HOME/.bashrc"
printf '#!/bin/sh\necho uv 0.9.0\n' > "$UV_INSTALL_DIR/uv" && chmod +x "$UV_INSTALL_DIR/uv"
INSTALLER
  ;;
esac
SH
  chmod +x "$b/npm" "$b/curl"
  echo "$b"
}

@test "install_fleet_build_tools puts pnpm, uv and kubectl in ~/.local/bin, leaves the rc files alone, and fails the step when neither installs (hc-746)" {
  sandbox_init
  [ "$HOME" != "$(getent passwd "$(id -u)" | cut -d: -f6)" ]
  echo original > "$HOME/.bashrc"
  local b
  b=$(build_tools_path)
  export HARNESS_NPM_BACKOFF_S=0
  PATH="$b" run install_fleet_build_tools
  assert_success
  assert_output --partial "pnpm installed (10.0.0)"
  assert_output --partial "uv installed (uv 0.9.0)"
  assert_output --partial "kubectl installed (Client Version: v1.31.0)"
  grep -qx "npm install -g --prefix $HOME/.local pnpm" "$BATS_TEST_TMPDIR/calls"
  assert_equal "$(cat "$HOME/.bashrc")" original
  # Both there now: a second run installs nothing.
  rm "$BATS_TEST_TMPDIR/calls"
  PATH="$HOME/.local/bin:$b" run install_fleet_build_tools
  assert_success
  assert_output --partial "pnpm already installed"
  assert_output --partial "uv already installed"
  assert_output --partial "kubectl already installed"
  [ ! -e "$BATS_TEST_TMPDIR/calls" ]
  # Negative control: downloads that keep failing are a failed step, three tries each.
  rm "$HOME/.local/bin/pnpm" "$HOME/.local/bin/uv" "$HOME/.local/bin/kubectl"
  TOOLS_FAIL=1 PATH="$b" run install_fleet_build_tools
  assert_failure
  assert_output --partial "pnpm install failed, try 2 of 3"
  assert_output --partial "pnpm install failed: npm error ETIMEDOUT"
  assert_output --partial "uv install failed"
  assert_output --partial "kubectl install failed"
  refute_output --partial "installed ("
  assert_equal "$(grep -c '^npm' "$BATS_TEST_TMPDIR/calls")" 3
  assert_equal "$(grep -c '^curl .*astral' "$BATS_TEST_TMPDIR/calls")" 3
  assert_equal "$(grep -c '^curl .*stable.txt' "$BATS_TEST_TMPDIR/calls")" 3
  # No npm at all: one named failure, no retries.
  rm "$b/npm" "$BATS_TEST_TMPDIR/calls"
  TOOLS_FAIL=1 PATH="$b" run install_fleet_build_tools
  assert_failure
  assert_output --partial "pnpm install failed: npm not found"
  refute_output --partial "pnpm install failed, try"
}

# --- the catalog steps and helpers every OS installer shares (base_functions.sh) ---------------

@test "install_catalog installs the common list, this OS's list and any extras through PKG_INSTALL" {
  rec() { echo "pkg $1"; }
  PACKAGES_DEMO="a b" PACKAGES_DEMO_ARCH="c" PKG_INSTALL=rec PKG_OS=arch
  run install_catalog DEMO d
  assert_success
  assert_output "$(printf 'pkg a\npkg b\npkg c\npkg d')"
}

@test "install_catalog with no package helper set installs nothing and says so" {
  PACKAGES_DEMO="a"
  run install_catalog DEMO
  assert_success
  assert_output --partial "No default implementation"
}

@test "install_pacman_package goes through sudo on Arch and runs pacman bare as root on WSL" {
  # The Arch and WSL copies differed only here: WSL's empty $SUDO when it runs as root with no sudo.
  # base_functions.sh sets SUDO=sudo, so an exported SUDO cannot change the Arch path.
  assert_equal "$SUDO" sudo
  local b="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$b"
  printf '#!/bin/sh\n[ "$1" = -Q ] && exit 1\necho "pacman $*" >>"%s/calls"\n' "$BATS_TEST_TMPDIR" >"$b/pacman"
  printf '#!/bin/sh\necho "sudo $1" >>"%s/calls"\nexec "$@"\n' "$BATS_TEST_TMPDIR" >"$b/sudo"
  chmod +x "$b/pacman" "$b/sudo"
  SUDO=sudo PATH="$b:$PATH" run install_pacman_package one
  assert_success
  SUDO="" PATH="$b:$PATH" run install_pacman_package two
  assert_success
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output "$(printf 'sudo pacman\npacman -S --noconfirm one\npacman -S --noconfirm two')"
}

@test "setup_theme renders this OS's THEME_TARGETS list from packages.conf" {
  sandbox_init
  mkdir -p "$HOME/.local/bin"
  printf '#!/bin/sh\necho "theme-switch $*"\n' >"$HOME/.local/bin/theme-switch"
  chmod +x "$HOME/.local/bin/theme-switch"
  THEME_TARGETS_DEMO="kitty,nvim" PKG_OS=demo
  run setup_theme
  assert_success
  assert_output --partial "theme-switch batman --only kitty,nvim"
}

@test "every OS installer names a package helper that exists and, where it renders a theme, its targets" {
  # PKG_INSTALL is called by name, so a helper renamed in one file would fail only at install time.
  local dir="$REPO_ROOT/.local/src/installation_scripts" f helper os
  load_config
  for f in "$dir"/linux/install_arch.sh "$dir"/linux/install_debian.sh "$dir"/linux/install_wsl.sh \
    "$dir"/mac/install_mac.sh "$dir"/android/install_android.sh; do
    helper=$(sed -n 's/^PKG_INSTALL=\([a-z_]*\) .*/\1/p' "$f")
    os=$(sed -n 's/^PKG_INSTALL=.* PKG_OS=\([a-z]*\)$/\1/p' "$f")
    # use_pacman (base_functions.sh) is the pacman pair; Arch and Arch-on-WSL call it rather than spell it out.
    if grep -qE '^use_pacman$' "$f"; then helper=install_pacman_package os=arch; fi
    [ -n "$helper" ] && [ -n "$os" ] || { echo "$f sets no PKG_INSTALL and PKG_OS"; return 1; }
    grep -qE "^$helper\(\) \{" "$f" "$dir/base_functions.sh" || { echo "$f: no $helper()"; return 1; }
    if grep -qE '^ *step +[a-z]+ +setup_theme$' "$f"; then
      local targets="THEME_TARGETS_${os^^}"
      [ -n "${!targets:-}" ] || { echo "$f runs setup_theme but packages.conf has no $targets"; return 1; }
    fi
  done
}

# install_apt_package swallowed apt's output, so a failed package in the fleet-agent image build
# said "Failed to install" with no reason. It now prints apt's tail and still returns 0 (callers warn and go on).
@test "install_apt_package prints apt's error on failure and still returns success" {
  eval "$(sed -n '/^install_apt_package() {/,/^}/p' "$REPO_ROOT/.local/src/installation_scripts/linux/install_debian.sh")"
  log_info() { :; }
  log_warn() { echo "WARN $*"; }
  dpkg-query() { return 1; }
  sudo() { echo 'E: Unable to locate package nosuchpkg' >&2; return 100; }
  run --separate-stderr install_apt_package nosuchpkg
  assert_success
  assert_output --partial 'Failed to install nosuchpkg'
  [[ "$stderr" == *'E: Unable to locate package nosuchpkg'* ]]
}

@test "install_apt_package prints nothing extra when apt succeeds" {
  eval "$(sed -n '/^install_apt_package() {/,/^}/p' "$REPO_ROOT/.local/src/installation_scripts/linux/install_debian.sh")"
  log_info() { :; }
  log_warn() { echo "WARN $*"; }
  dpkg-query() { return 1; }
  sudo() { echo 'Setting up pkg'; return 0; }
  run --separate-stderr install_apt_package pkg
  assert_success
  assert_output ''
  [ -z "$stderr" ]
}
