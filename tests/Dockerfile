# The disposable machine the tests run on, and the toolchain CI has, in five stages (lean, editors, rust, browser, full): every tests.yml job that
# runs tests (fast, ui, rust, notes, lint) runs in this image through tests/docker.sh, so a runner
# needs only docker and a label (~/.local/src/docs/ci.md). A tool a test needs goes here, never in
# a workflow step (tests/unit/ci_gate.bats).
#
# Why the ui tier needs a disposable machine:
#
# WHY THIS EXISTS
# ---------------
# A tmux UI test has to start a real tmux server and send it keys. Run that on the
# developer's own account and it shares /tmp/tmux-$UID with their live sessions, so a
# single unscoped `tmux kill-server` -- in a teardown, in a subject script, in a stray
# probe -- destroys every session they have open. That is not theoretical; it happened
# twice in one evening while this suite was being written.
#
# Careful test code cannot fix that, because the two obvious isolation mechanisms both
# fail silently:
#   * `TMUX_TMPDIR=<sandbox>` is IGNORED when $TMUX is set (i.e. whenever you are inside
#     tmux, which is exactly when you are working on tmux scripts), and falls back to
#     /tmp when the directory does not exist. Verified both ways on tmux 3.7b.
#   * `command tmux` still honours PATH, so it finds a stub rather than bypassing one.
# Only an explicit `-S <path>` / `-L <name>` FLAG actually isolates a server, which is
# why tmux's own regress suite and fzf's test/test_tmux.rb both use one.
#
# So the suite uses the flag AND runs on a machine with nothing to lose. In here there is
# no host tmux server, no $TMUX, and a private /tmp: even a maximally buggy test can only
# kill the server it started. tests/helpers/tmux_harness.bash refuses to run the UI tier
# outside this container, so the unsafe path is unreachable rather than merely discouraged.
#
# Built and run by tests/docker.sh; `make -C tests test-ui` is the entry point.
#
# Every apt install runs under eatmydata, which skips fsync: dpkg flushed 8571 times for lean's 451 packages, which
# ran past the image job's 25 minutes on a CI host with a busy disk (run 53266252686; ar-10108).
#
# THE STAGES: lean -> editors -> rust -> browser -> full. A CI job takes its image from the LAN registry as its job
# container, so a node unpacks it once for all its pods; loaded inside each pod's own docker it was
# one copy a pod, and a full one ran out the pull budget on a slow disk (ar-11381). A job takes the
# smallest stage that
# has what it runs (TEST_IMAGE_KIND, tests/docker.sh): lean for most fast shards and lint, editors
# for the fast shards whose files run bun or nvim (tests/editors.txt, 65 MB more), rust for the
# queue-bin job, full for the ui and rust jobs and a local run; no job runs in browser, the base each
# tmux version's full stage starts from. A tool goes in the earliest stage whose
# jobs need it.

# shellcheck is pinned, and that is not fussiness: a new shellcheck release finds new
# things, so an unpinned lint gate goes red on a repo nobody touched. Bumping it is a
# deliberate, reviewable diff -- which is also when the severity ratchet gets revisited.
# It comes from the project's official image (a static binary at /bin, amd64 and arm64),
# pinned by digest, from the registry the base image already needs. Not the GitHub release
# asset: that one can answer 504 for longer than any curl retry waits.
FROM koalaman/shellcheck:v0.11.0@sha256:61862eba1fcf09a484ebcc6feea46f1782532571a34ed51fedf90dd25f925a8d AS shellcheck

# gitleaks for the lint job's secret scan (tests/secret-scan.sh), pinned like shellcheck: a new release
# adds rules. Its official image holds a static binary at /usr/bin (amd64 and arm64).
FROM zricethezav/gitleaks:v8.30.1@sha256:c00b6bd0aeb3071cbcb79009cb16a60dd9e0a7c60e2be9ab65d25e6bc8abbb7f AS gitleaks

# bash 5.3 with its upstream patches, the bash every fleet machine runs (5.3.20, 2026-12-28). Trixie
# ships 5.2.37, which drops a TERM trap that fires between two command substitutions of one command
# ("unexpected EOF while looking for matching )"), so a test that kills a subject there went red here
# alone (ar-11808, tests/unit/image_bash.bats). Built in its own stage so lean carries no compiler; the
# tarball and the concatenated patches are pinned by sha256. They come through ftpmirror.gnu.org, which
# redirects each request to a GNU mirror, so one slow or down host (ftp.gnu.org) cannot fail the build
# (ar-12447); the sums make any mirror as good as the origin. A new upstream patch: raise
# BASH_PATCHES and the patch sum together.
FROM debian:trixie-slim AS bash
ARG BASH_PATCHES=20
RUN apt-get update && apt-get install -y --no-install-recommends eatmydata \
    && eatmydata apt-get install -y --no-install-recommends \
      bison ca-certificates curl gcc libc6-dev libncurses-dev make patch \
    && rm -rf /var/lib/apt/lists/* \
    && printf 'retry = 8\nretry-delay = 15\nretry-all-errors\n' > /root/.curlrc \
    && cd /tmp \
    && curl -fsSL -O https://ftpmirror.gnu.org/bash/bash-5.3.tar.gz \
    && echo '0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba  bash-5.3.tar.gz' | sha256sum -c - \
    && for i in $(seq -w 1 "$BASH_PATCHES"); do curl -fsSL -O "https://ftpmirror.gnu.org/bash/bash-5.3-patches/bash53-0$i"; done \
    && echo '67aa3c11559c91dde818a8466a6a0b312de5f42b0c3f6b90cdd61ec4b7c8fd4d  -' > patches.sum \
    && cat bash53-0* | sha256sum -c patches.sum \
    && tar xf bash-5.3.tar.gz && cd bash-5.3 \
    && for p in ../bash53-0*; do patch -p0 -s < "$p"; done \
    && ./configure --prefix=/usr --without-bash-malloc --disable-nls >/dev/null \
    && make -j"$(nproc)" >/dev/null \
    && ./bash -c 'echo "$BASH_VERSION"' | grep -qx "5.3.${BASH_PATCHES}(1)-release"

FROM debian:trixie-slim AS lean

# Pinned so a CI run and a laptop run agree, and so a distro bump cannot silently change
# what is under test. The tmux and fzf pins are the full stage's (ARG TMUX_REF, ARG FZF_REF).
ENV DEBIAN_FRONTEND=noninteractive

# ncurses-term supplies the xterm-256color terminfo entry the harness pins TERM to; without
# it tmux falls back and the rendered grid differs. `column` comes from bsdextrautils on
# trixie (it moved out of bsdmainutils), and fleet.sh shells out to it.
# nodejs runs tab_keeper.bats (`node --test`); openssl and xxd sign release-state's store JWTs.
# lua5.4 loads the Hyprland Lua config for helpers/hypr-lua-dump.lua.
# gcc, libevent, libncurses, bison and pkg-config are not here: only the rust stage (a linker for
# cargo) and the full stage (tmux's build) use them, so a lean pull, the fast tier's 16 pods a run,
# unpacks them in none of its layers (ar-5740). make stays: tests/docker.sh runs `make -C tests`.
# inotify-tools: agent-ask wait-delivered, the questions panel's wait for an answer to go out.
# parallel lets the unit and integ tiers run with bats --jobs (tests/Makefile FAST_PAR).
# sqlite3: session_outcomes.bats builds a fixture opencode DB. stow: dotfiles_deploy.bats checks
# its links against stow itself. npm installs the phone harness's playwright-core and the
# tilecast checker (tests/agent-web). unzip unpacks bun.
# zstd: actions/cache packs with it when it is there, else with gzip, and never restores one as the other: without
# it a cache main saved in a job pod was a miss in the merge queue, which runs on hosted runners (ar-13227).
RUN apt-get update && apt-get install -y --no-install-recommends eatmydata \
    && eatmydata apt-get install -y --no-install-recommends \
      bash ca-certificates coreutils curl gawk git jq less procps sed tar xz-utils unzip \
      ncurses-base ncurses-bin ncurses-term bsdextrautils \
      make \
      python3 python3-yaml sqlite3 nodejs npm openssl xxd lua5.4 inotify-tools parallel stow \
      zip zstd psmisc uuid-runtime \
    && rm -rf /var/lib/apt/lists/*

# Over the apt bash, after its install so apt does not put 5.2 back (the bash stage says why).
COPY --from=bash /tmp/bash-5.3/bash /usr/bin/bash
RUN bash -c '[ "${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}" = 5.3 ]'

# The downloads here and in the later stages (bun, neovim, tmux, fzf) go to GitHub's release CDN, which answers a 504
# now and then, and a cold build (any change to what tests/docker.sh hashes) downloads them
# again. curl reads this file, so the retry lives in one place and each download keeps its plain
# `curl -fsSL`.
RUN printf 'retry = 8\nretry-delay = 15\nretry-all-errors\n' > /root/.curlrc

# python3 + PyYAML are RUNTIME dependencies of a subject, not build tools:
# sentinel-manifest parses and validates watch manifests with them. Without python3 the
# whole `sentinel_manifest` suite fails with `env: 'python3': No such file or directory`;
# with python3 but no PyYAML it fails with the subject's own honest refusal,
# `sentinel-manifest: PyYAML is required`. Both were red; both are fixed here.

# shellcheck, so `tests/docker.sh lint` runs the exact gate CI runs without anyone
# having to install a linter.
COPY --from=shellcheck /bin/shellcheck /usr/local/bin/shellcheck
RUN shellcheck --version | grep version:
COPY --from=gitleaks /usr/bin/gitleaks /usr/local/bin/gitleaks
RUN gitleaks version

# THE MARKERS. tmux_harness.bash's require_disposable_host() checks for this variable together
# with this file, and hard-fails the test otherwise. Both are needed: the variable alone could be
# exported on a real host, and the file is in this image alone, so no other container passes. It
# is not /.dockerenv: a job pod, which containerd starts from this image, has none.
ENV COCKPIT_TEST_DISPOSABLE=1
RUN touch /etc/cockpit-test-image

# Deterministic terminal env, matching what the harness expects. Repeated in sandbox_init
# so the cheaper tiers get it too; set here so an interactive `docker run ... bash` debug
# session behaves the same as a test run.
ENV TERM=xterm-256color LANG=C.UTF-8 LC_ALL=C.UTF-8

# The repo is bind-mounted here by tests/docker.sh, and the container runs as the invoking
# host UID so any artifact it writes is owned by the developer, not root. That UID has no
# /etc/passwd entry, so $HOME is set explicitly -- tmux and bash both need a writable one.
WORKDIR /work
ENV HOME=/tmp/testhome
RUN mkdir -p /tmp/testhome && chmod 1777 /tmp/testhome

# The entrypoint gives that UID a passwd and group entry named $USER (tests/docker.sh passes
# the host's), so `id -un` and `whoami` answer as on a runner instead of erroring on stderr. The
# files are writable only because the container is thrown away after the run.
RUN chmod a+w /etc/passwd /etc/group \
    && printf '%s\n' '#!/bin/sh' \
      'id -un >/dev/null 2>&1 || echo "${USER:-tester}:x:$(id -u):$(id -g)::$HOME:/bin/bash" >>/etc/passwd' \
      'id -gn >/dev/null 2>&1 || echo "${USER:-tester}:x:$(id -g):" >>/etc/group' \
      'exec "$@"' >/usr/local/bin/test-entry \
    && chmod 755 /usr/local/bin/test-entry
ENTRYPOINT ["/usr/local/bin/test-entry"]
CMD ["make", "-C", "tests", "test-container"]

# --- editors: bun and nvim, for the fast shards whose files run them (tests/editors.txt) and, through rust, every later stage ---
FROM lean AS editors

# bun runs the hunk extensions' TypeScript tests (unit/hunk_*.bats), which skip without it off CI
# and fail without it on CI. Pinned by version and each zip's sha256 (bump all three), so a new
# bun cannot turn the gate red on a repo nobody touched.
ARG BUN_VERSION=1.4.5
RUN case "$(dpkg --print-architecture)" in \
      amd64) zip=bun-linux-x64 sha=94559b3b528995a49452f9f2404cec74f2efd7d06e0a000a8cd214b02c3666eb ;; \
      arm64) zip=bun-linux-aarch64 sha=18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84 ;; \
      *) echo "unsupported arch" >&2; exit 1 ;; \
    esac \
    && curl -fsSL -o /tmp/bun.zip "https://github.com/oven-sh/bun/releases/download/bun-v${BUN_VERSION}/${zip}.zip" \
    && echo "$sha  /tmp/bun.zip" | sha256sum -c - \
    && unzip -q /tmp/bun.zip -d /tmp && install -m 755 "/tmp/${zip}/bun" /usr/local/bin/bun \
    && rm -rf /tmp/bun.zip "/tmp/${zip}" \
    && bun --version

# neovim runs the notes.nvim tests (integ/notes_tag_source.bats) and notes_mobile.bats, where the
# phone launcher switches its running editor to today. The release tarball, not trixie's 0.10.4:
# 0.10's vim.system closes stdout at process exit before reading it (neovim #30846, fixed in 0.11),
# so one of three concurrent `notes` calls came back empty now and then (ar-5107). Pinned to the
# version the workstation runs, by version and each tarball's sha256 (bump all three, here: like
# BUN_VERSION it is not a tests/docker.sh build arg, since a bump needs new sha256s anyway).
ARG NVIM_VERSION=0.12.6
RUN case "$(dpkg --print-architecture)" in \
      amd64) t=nvim-linux-x86_64 sha=474430d53e6264f6d6dd18db42d6dc9df3a1b56ca9e88a325bbf860e1a811d87 ;; \
      arm64) t=nvim-linux-arm64 sha=8f1f64a0bdb97247034038c3823c6cbad5bdf9ecd5751b85494b71c3ee04c815 ;; \
      *) echo "unsupported arch" >&2; exit 1 ;; \
    esac \
    && curl -fsSL -o /tmp/nvim.tar.gz "https://github.com/neovim/neovim/releases/download/v${NVIM_VERSION}/${t}.tar.gz" \
    && echo "$sha  /tmp/nvim.tar.gz" | sha256sum -c - \
    && tar xf /tmp/nvim.tar.gz -C /opt && mv "/opt/${t}" /opt/nvim \
    && ln -s /opt/nvim/bin/nvim /usr/local/bin/nvim \
    && rm -f /tmp/nvim.tar.gz \
    && nvim --version | head -1

# --- rust: the toolchain, for the queue-bin job and (through full) the rust and ui jobs; keeps bun and nvim from editors ---
FROM editors AS rust
# tests/rust-toolchain, passed by tests/docker.sh, which hashes it into the tag. No default: the
# build context cannot read the repo's pin.
ARG RUST_TOOLCHAIN

# The C toolchain and tmux's build libraries, which lean leaves out: cargo links with cc, and the
# full stage builds tmux from source.
RUN apt-get update && eatmydata apt-get install -y --no-install-recommends \
      gcc libc6-dev libevent-dev libncurses-dev bison pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Rust at tests/rust-toolchain, with clippy, rustfmt and the macOS std (rust.sh MAC_CHECK): the rust job, queue-bin's notes build
# and the ui tier's agent-panel build. rustup-init is pinned by version and sha256. Before tmux, so
# a TMUX_REF sweep reuses this layer. World-writable, like the official rust image, because the
# container runs as the host's UID; tests/docker.sh points CARGO_HOME at /work/.cargo-ci, so the
# registry lands in the checkout where CI's cache step saves it.
ARG RUSTUP_VERSION=1.29.3
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN : "${RUST_TOOLCHAIN:?build through tests/docker.sh, which passes tests/rust-toolchain}" \
    && case "$(dpkg --print-architecture)" in \
      amd64) t=x86_64 sha=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55 ;; \
      arm64) t=aarch64 sha=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282 ;; \
      *) echo "unsupported arch" >&2; exit 1 ;; \
    esac \
    && curl -fsSL -o /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${t}-unknown-linux-gnu/rustup-init" \
    && echo "$sha  /tmp/rustup-init" | sha256sum -c - \
    && chmod +x /tmp/rustup-init \
    && HOME=/root /tmp/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain "$RUST_TOOLCHAIN" -c clippy,rustfmt -t aarch64-apple-darwin \
    && rm /tmp/rustup-init \
    && chmod -R a+w "$RUSTUP_HOME" "$CARGO_HOME" \
    && cargo --version && cargo clippy --version && cargo fmt --version

# cargo-mutants, the break-the-code check (tests/mutants.sh, .github/workflows/mutants.yml): the
# release binary pinned by version and sha256 on amd64, where CI runs it; arm64 has no release
# binary, so it builds the same version from crates.io with its lockfile.
ARG CARGO_MUTANTS_VERSION=27.1.0
RUN case "$(dpkg --print-architecture)" in \
      amd64) curl -fsSL -o /tmp/cargo-mutants.tar.gz \
               "https://github.com/sourcefrog/cargo-mutants/releases/download/v${CARGO_MUTANTS_VERSION}/cargo-mutants-x86_64-unknown-linux-gnu.tar.gz" \
             && echo "dfe6dc37d0342c891d2829b5a695aa57c2d0edecef7e7d0399a30cc6e206411e  /tmp/cargo-mutants.tar.gz" | sha256sum -c - \
             && tar -xzf /tmp/cargo-mutants.tar.gz -C "$CARGO_HOME/bin" cargo-mutants \
             && rm /tmp/cargo-mutants.tar.gz ;; \
      *) cargo install --locked --version "$CARGO_MUTANTS_VERSION" cargo-mutants && rm -rf "$CARGO_HOME/registry" ;; \
    esac \
    && cargo mutants --version

# cargo-deny runs only in advisories.yml; pin the scanner in the shared CI image.
ARG CARGO_DENY_VERSION=0.22.3
RUN case "$(dpkg --print-architecture)" in \
      amd64) t=x86_64 sha=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c ;; \
      arm64) t=aarch64 sha=7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d ;; \
      *) echo "unsupported arch" >&2; exit 1 ;; \
    esac \
    && curl -fsSL -o /tmp/cargo-deny.tar.gz \
      "https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY_VERSION}/cargo-deny-${CARGO_DENY_VERSION}-${t}-unknown-linux-musl.tar.gz" \
    && echo "$sha  /tmp/cargo-deny.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/cargo-deny.tar.gz --strip-components=1 -C "$CARGO_HOME/bin" \
      "cargo-deny-${CARGO_DENY_VERSION}-${t}-unknown-linux-musl/cargo-deny" \
    && rm /tmp/cargo-deny.tar.gz \
    && cargo deny --version

# --- browser: the phone harness's chromium, below tmux so the drift sweep's five tmux builds share one install (7 minutes each on a slow disk; ar-10108) ---
FROM rust AS browser
# The phone render harness's playwright-core, passed by tests/docker.sh, which hashes it into the tag.
ARG PLAYWRIGHT_CORE

# The phone render harness (tests/agent-web/phone/render.mjs): playwright-core at the pinned
# version and the chromium it names, with chromium's system libraries (--with-deps, as root here).
# render.mjs finds playwright-core by PLAYWRIGHT_CORE_DIR and the browser by PLAYWRIGHT_BROWSERS_PATH.
ENV PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright \
    PLAYWRIGHT_CORE_DIR=/opt/agent-web-phone/node_modules/playwright-core
RUN : "${PLAYWRIGHT_CORE:?build through tests/docker.sh, which passes the playwright-core pin}" \
    && HOME=/root npm install --silent --no-save --no-package-lock --no-audit --no-fund --prefix /opt/agent-web-phone "playwright-core@${PLAYWRIGHT_CORE}" \
    && HOME=/root eatmydata node "$PLAYWRIGHT_CORE_DIR/cli.js" install --with-deps chromium \
    && rm -rf /var/lib/apt/lists/* /root/.npm

# --- full: tmux and fzf, for the ui and rust jobs ---
FROM browser AS full
# Pinned so a CI run and a laptop run agree. Override to sweep versions:
#   docker build --build-arg TMUX_REF=3.4 ...
# TMUX_STOCK=1 leaves 3.8 unpatched, for a regression test's negative control.
ARG TMUX_REF=3.8
ARG TMUX_STOCK=
ARG FZF_REF=0.74.1

# tmux and fzf go in /opt/ui/bin, which only the ui tier puts on PATH (tests/Makefile
# test-ui-inner): the unit and integ tiers must not need either, since they drive subjects through
# the fake tmux stub, and a test that reaches for a real binary goes red in the fast job.
#
# tmux from source. Debian trixie ships 3.5a, the mac-mini 3.6a (stock, like every version but
# 3.8); the author's machine runs 3.8 with the patch in
# .local/src/tmux/patched, which is this image's build context, so what is tested is what runs.
# Floating panes only exist from 3.7. Release tarballs ship a generated ./configure, so no
# autogen; `git apply` keeps the source's timestamps from asking for one.
COPY tree-mode-self-kill.patch /tmp/tree-mode-self-kill.patch
RUN curl -fsSL -o /tmp/tmux.tar.gz \
      "https://github.com/tmux/tmux/releases/download/${TMUX_REF}/tmux-${TMUX_REF}.tar.gz" \
    && tar xf /tmp/tmux.tar.gz -C /tmp \
    && cd "/tmp/tmux-${TMUX_REF}" \
    && if [ "$TMUX_REF" = 3.8 ] && [ -z "$TMUX_STOCK" ]; then git apply --whitespace=nowarn /tmp/tree-mode-self-kill.patch; fi \
    && ./configure --prefix=/opt/ui \
    && make -j"$(nproc)" && make install \
    && rm -rf /tmp/tmux* \
    && /opt/ui/bin/tmux -V

# fzf from the pinned release binary rather than apt. The cockpit's bindings use `transform`
# (fzf >= 0.45) and `become` (>= 0.38), and apt's version is version roulette across distros.
RUN arch="$(dpkg --print-architecture)" \
    && case "$arch" in \
         amd64) fzf_arch=amd64 ;; \
         arm64) fzf_arch=arm64 ;; \
         *) echo "unsupported arch: $arch" >&2; exit 1 ;; \
       esac \
    && curl -fsSL -o /tmp/fzf.tar.gz \
      "https://github.com/junegunn/fzf/releases/download/v${FZF_REF}/fzf-${FZF_REF}-linux_${fzf_arch}.tar.gz" \
    && tar xf /tmp/fzf.tar.gz -C /opt/ui/bin fzf \
    && rm -f /tmp/fzf.tar.gz \
    && /opt/ui/bin/fzf --version
