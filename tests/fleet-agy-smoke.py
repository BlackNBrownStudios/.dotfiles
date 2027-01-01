#!/usr/bin/env python3
"""Exercise the gateway's agy viewer in an offline container, never a live HOME."""

import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time


PANE_POLL_SECONDS = 0.1


class StartupTimeout(RuntimeError):
    pass


def command(repo, seconds, log, untrusted=False):
    source = (repo / ".local/src/fleet/src/dispatch/gateway.rs").read_text()
    agy = source.split("fn agy(&self)", 1)[1].split("\n    ///", 1)[0]
    match = re.search(r'let viewer = format!\(("(?:[^"\\]|\\.)*")\);', agy)
    if not match:
        raise RuntimeError("agy smoke: cannot read gateway's viewer command")
    template = json.loads(match[1])
    script_match = re.search(r'const AGY_VIEWER: &str = r#"(.*?)"#;', source, re.DOTALL)
    if not script_match or "let script = q(AGY_VIEWER);" not in agy:
        raise RuntimeError("agy smoke: cannot read gateway's viewer script")
    script = script_match[1]
    if untrusted:
        trust = '--settings "$(jq -nc --arg d "$PWD" \'{trustedWorkspaces: [$d]}\')"'
        if script.count(trust) != 1:
            raise RuntimeError("agy smoke: cannot remove workspace trust for the control")
        script = script.replace(trust, "")
    for key, value in {"script": script, "seconds": str(seconds), "log": str(log)}.items():
        template = template.replace("{" + key + "}", shlex.quote(value))
    return template


class ViewerSmoke:
    def __init__(self, repo, root):
        self.repo, self.root = repo, root
        self.seconds = json.loads((repo / ".config/fleet-dispatch/run-types.json").read_text())[
            "run_types"
        ]["agy"]["ready_probe"]["timeout"]
        if type(self.seconds) is not int or self.seconds <= 0:
            raise RuntimeError("agy smoke: ready_probe has no positive timeout")
        self.env = {"HOME": str(root), "PATH": f"{repo.parent}/.local/bin:{os.environ['PATH']}", "TERM": "xterm-256color", "LANG": "C.UTF-8"}
        self.socket = str(root / "tmux.sock")

    def tmux(self, *args):
        return subprocess.check_output(["tmux", "-S", self.socket, *args], env=self.env, text=True, timeout=self.seconds)

    def run(self, label, signed_in, untrusted=False):
        home = self.root / label
        home.mkdir()
        if signed_in:
            state = home / ".gemini/antigravity-cli"
            (state / "cache").mkdir(parents=True)
            fixtures = self.repo / "tests/fixtures/agy-tui"
            shutil.copyfile(fixtures / "settings.json", state / "settings.json")
            shutil.copyfile(fixtures / "onboarding.json", state / "cache/onboarding.json")
        cwd = home / "worktree with spaces"
        subprocess.run(["git", "-C", str(self.root / "repo"), "worktree", "add", "--quiet", "--detach", str(cwd)], check=True, env=self.env)
        log, err, status = home / "run.jsonl", home / "stderr", home / "status"
        log.touch()  # A run that emitted no init opens the gateway's fresh-conversation viewer.
        viewer = command(self.repo, self.seconds, log, untrusted)
        shell = f"{viewer} 2>{shlex.quote(str(err))}; rc=$?; printf '%s\\n' \"$rc\" >{shlex.quote(str(status))}; exit \"$rc\""
        deadline = time.monotonic() + self.seconds
        self.tmux("new-window", "-d", "-t", "smoke", "-n", label, "-c", str(cwd), "-e", f"HOME={home}", "-e", f"GEMINI_API_KEY={'placeholder' if signed_in else ''}", shell)
        target = f"smoke:{label}"
        try:
            return self.observe(label, target, status, err, deadline)
        finally:
            self.tmux("kill-window", "-t", target)

    def observe(self, label, target, status, err, deadline):
        # agy emits no TUI-ready event; sample its real pane on one bounded cadence.
        while True:
            pane = self.tmux("capture-pane", "-p", "-t", target)
            stderr = err.read_text() if err.exists() else ""
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise StartupTimeout(f"agy smoke: {label} timeout after ready_probe {self.seconds}s; pane still waiting:\n{pane}\nstderr:\n{stderr}")
            if status.exists():
                rc = int(status.read_text())
                if rc == 0 or not stderr.strip():
                    raise RuntimeError(f"agy smoke: {label} exited {rc} without a failure reason: {pane}")
                return "failed", stderr
            if "? for shortcuts" in pane and "Gemini API key" in pane:
                if self.tmux("display-message", "-p", "-t", target, "#{pane_dead}").strip() != "0":
                    raise RuntimeError(f"agy smoke: {label} painted ready then exited: {pane}")
                return "ready", pane
            time.sleep(min(PANE_POLL_SECONDS, remaining))

    def check(self):
        subprocess.run(["git", "init", "--quiet", str(self.root / "repo")], check=True, env=self.env)
        subprocess.run(["git", "-C", str(self.root / "repo"), "-c", "user.name=smoke", "-c", "user.email=smoke@example.invalid", "commit", "--quiet", "--allow-empty", "-m", "fixture"], check=True, env=self.env)
        self.tmux("-f", "/dev/null", "new-session", "-d", "-s", "smoke", "-x", "120", "-y", "40")
        try:
            self.tmux("set-window-option", "-g", "remain-on-exit", "on")
            outcome, reason = self.run("ready", True)
            if outcome != "ready":
                raise RuntimeError(f"agy smoke: placeholder state never reached ready: {reason}")
            print("agy smoke: ready with placeholder state", flush=True)
            outcome, reason = self.run("unsigned", False)
            if outcome != "failed" or "agy viewer: login status failed" not in reason:
                raise RuntimeError(f"agy smoke: unsigned viewer did not fail loudly: {reason}")
            print("agy smoke: unsigned viewer exited non-zero with login status reason", flush=True)
            try:
                self.run("trust-control", True, untrusted=True)
            except StartupTimeout as error:
                if "trust" not in str(error).split("pane still waiting:", 1)[1].lower():
                    raise RuntimeError(f"agy smoke: control timed out without a trust prompt: {error}") from error
                print(f"agy smoke: trust control failed as required: {error}", flush=True)
            else:
                raise RuntimeError("agy smoke: removing workspace trust did not cause a prompt timeout")
        finally:
            self.tmux("kill-server")


if __name__ == "__main__":
    if not Path("/.dockerenv").exists():
        sys.exit("agy smoke: run only in a disposable offline container")
    if {p.name for p in Path("/sys/class/net").iterdir()} != {"lo"}:
        sys.exit("agy smoke: container must use --network none")
    # The image job supplies no volumes, accounts, or network to this disposable container.
    with tempfile.TemporaryDirectory(prefix="fleet-agy-smoke-") as directory:
        try:
            ViewerSmoke(Path(sys.argv[1]), Path(directory)).check()
        except (RuntimeError, subprocess.CalledProcessError) as error:
            print(error, file=sys.stderr)
            sys.exit(1)
