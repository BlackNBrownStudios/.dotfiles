#!/bin/bash
# Mirror Claude Code agents + commands into OpenCode's global config.
#
# OpenCode (>=1.x) natively reads ~/.claude/CLAUDE.md (rules) and
# ~/.claude/skills/ (skills), but has NO compat path for ~/.claude/agents
# or ~/.claude/commands. This script converts those into
# ~/.config/opencode/agents/ and ~/.config/opencode/commands/.
#
# Conversion rules (derived from opencode source, packages/opencode/src/config):
#  - agents:   frontmatter is sanitized to {description, mode: subagent}.
#              Claude's `tools: "Read, Grep"` string would fail OpenCode's
#              Record<string,boolean> schema, and `name:` overrides the
#              filename-derived agent name — both are dropped.
#  - commands: frontmatter is sanitized to {description}. A `name:` key would
#              override the path-derived name and collapse namespaced commands
#              (a/b.md -> "b") into collisions — dropped.
#              Subdirectories are preserved: Claude's /a:b becomes
#              OpenCode's /a/b.
#
# Source: CLAUDE_SRC, default the deployed ~/.claude, where stow merges the public and private
# agents and commands (as file links, or a folded dir link for a dir only one repo has), so stow
# must have run first. A source with no agent or command, or a broken link in it, fails before
# anything is deleted.
#
# Generated files are tracked in a manifest so re-runs clean up renames/removals
# without touching natively-authored OpenCode agents/commands.
set -euo pipefail

# The public checkout alone left out the private agents and commands (Explore, general-purpose, kb-*, remember).
CLAUDE_SRC="${CLAUDE_SRC:-$HOME/.claude}"
OPENCODE_HOME="${OPENCODE_HOME:-$HOME/.config/opencode}"
MANIFEST="$OPENCODE_HOME/.claude-assets-manifest"

if [ ! -d "$CLAUDE_SRC" ]; then
    echo "Missing Claude source directory: $CLAUDE_SRC" >&2
    exit 1
fi
src_dirs=()
for d in "$CLAUDE_SRC/agents" "$CLAUDE_SRC/commands"; do [ -d "$d" ] && src_dirs+=("$d"); done
if [ "${#src_dirs[@]}" = 0 ] || [ -z "$(find -L "${src_dirs[@]}" -name '*.md' -print -quit 2>/dev/null)" ]; then
    echo "No agents or commands under $CLAUDE_SRC (has stow run?); opencode's mirror left as it is" >&2
    exit 1
fi
broken=$(find -L "${src_dirs[@]}" -type l 2>/dev/null)
if [ -n "$broken" ]; then
    echo "Broken links under $CLAUDE_SRC; opencode's mirror left as it is:" >&2
    printf '  %s\n' $broken >&2
    exit 1
fi

# Resolve the interpreter BEFORE the delete below. pyyaml is absent from the macOS
# system python3 and always will be, and the delete is destructive: an import error
# after it leaves OpenCode with no agents or commands at all.
PYTHON=""
for candidate in "${PYTHON3:-}" python3 /opt/homebrew/bin/python3 /usr/local/bin/python3; do
    [ -n "$candidate" ] || continue
    command -v "$candidate" >/dev/null 2>&1 || continue
    if "$candidate" -c 'import yaml' >/dev/null 2>&1; then
        PYTHON="$candidate"
        break
    fi
done
if [ -z "$PYTHON" ]; then
    echo "No python3 with pyyaml found (tried \$PYTHON3, python3, /opt/homebrew/bin/python3, /usr/local/bin/python3)." >&2
    echo "  Install pyyaml for one of them, or set PYTHON3=/path/to/python3." >&2
    exit 1
fi

mkdir -p "$OPENCODE_HOME/agents" "$OPENCODE_HOME/commands"

# Remove previously generated files (manifest-tracked) so renames don't leave strays.
if [ -f "$MANIFEST" ]; then
    while IFS= read -r rel; do
        [ -n "$rel" ] && rm -f "$OPENCODE_HOME/$rel"
    done < "$MANIFEST"
fi

CLAUDE_SRC="$CLAUDE_SRC" OPENCODE_HOME="$OPENCODE_HOME" MANIFEST="$MANIFEST" "$PYTHON" - <<'PYEOF'
import os, sys, pathlib, yaml

src = pathlib.Path(os.environ["CLAUDE_SRC"])
dst = pathlib.Path(os.environ["OPENCODE_HOME"])
manifest_path = pathlib.Path(os.environ["MANIFEST"])

def split_frontmatter(text):
    if not text.startswith("---\n"):
        return {}, text
    end = text.find("\n---", 4)
    if end == -1:
        return {}, text
    raw = text[4:end]
    body = text[end:].split("\n", 2)
    body = body[2] if len(body) > 2 else ""
    try:
        data = yaml.safe_load(raw) or {}
    except yaml.YAMLError:
        return {}, text
    return (data if isinstance(data, dict) else {}), body

def emit(path, fm, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    fm_text = yaml.safe_dump(fm, default_flow_style=False, sort_keys=False, allow_unicode=True, width=100)
    path.write_text(f"---\n{fm_text}---\n\n{body.lstrip()}")

written = []

agents_src = src / "agents"
if agents_src.is_dir():
    for f in sorted(agents_src.glob("*.md")):
        try:
            data, body = split_frontmatter(f.read_text())
        except OSError:
            print(f"skip (unreadable): {f}", file=sys.stderr)
            continue
        fm = {"description": str(data.get("description", f.stem)).strip(), "mode": "subagent"}
        rel = pathlib.Path("agents") / f.name
        emit(dst / rel, fm, body)
        written.append(str(rel))

commands_src = src / "commands"
if commands_src.is_dir():
    # os.walk with followlinks: stow folds a dir only one repo has into a dir link, which rglob skips.
    found = [pathlib.Path(d) / n for d, _, ns in os.walk(commands_src, followlinks=True) for n in ns if n.endswith(".md")]
    for f in sorted(found):
        try:
            data, body = split_frontmatter(f.read_text())
        except OSError:
            print(f"skip (unreadable): {f}", file=sys.stderr)
            continue
        fm = {"description": str(data.get("description", f.stem)).strip()}
        rel = pathlib.Path("commands") / f.relative_to(commands_src)
        emit(dst / rel, fm, body)
        written.append(str(rel))

manifest_path.write_text("\n".join(written) + "\n")
print(f"synced {len(written)} files into {dst} ({len([w for w in written if w.startswith('agents')])} agents, {len([w for w in written if w.startswith('commands')])} commands)")
PYEOF
# Rust or bash: Rust: the AI config sync renders our rules, skills, hooks and agents into each CLI's home | carried by: ar-13005 (moth P18) | system: notes
