#!/usr/bin/env python3
"""PreToolUse(Bash) guard: an agent session on the workstation starts no privileged container that runs its own systemd.

2027-01-01 06:07 (ask MA3aHU, item ar-13536): a session ran `docker run -d --privileged ... hc2604-systemd`, an image
whose CMD is /sbin/init, and the desktop on tty1 stopped one second later. The cause is inferred from that timing, not
reproduced: a privileged systemd sees the host's consoles. Test it on another machine, never here.

Denied on a hooklib.WORKSTATIONS host: a `docker` or `podman` `run` or `create` (also `container run`), walked by
forge-guard (`cd`, `;`, `&&`, `bash -c`, `eval`, env, sudo) and past hooklib.WRAPPERS, with --privileged, when what it
starts is init or systemd: the first word of --entrypoint or of the command, else of the image's own Entrypoint or Cmd,
read with `image inspect`. An image that is not here yet has no config to read, so a name holding "systemd" counts when
the line gives no command. `/init` is s6-overlay's, not systemd.
Allowed: every other --privileged run, one sent to another daemon (`ssh <host> docker ...`, -H, --context, DOCKER_HOST),
any other host, and a person's own shell, which no hook sees. Not covered: a script, docker compose, an image or flag
held in a variable, a wrapper in front of `bash -c`, a shell command that execs init (`bash -c 'exec /sbin/init'`), and
--cap-add or --device runs without --privileged. Fail-open: any error, a slow docker included, allows the command.
"""
import json
import os
import subprocess

import hooklib

ENGINES = {"docker", "podman"}
INITS = {"init", "systemd"}
# The options of run and create that take no value; every other one takes the next word, so the first word left is the image.
FLAGS = {
    "--detach", "--disable-content-trust", "--env-host", "--help", "--http-proxy", "--init", "--interactive",
    "--no-healthcheck", "--no-hostname", "--no-hosts", "--oom-kill-disable", "--passwd", "--privileged", "--publish-all",
    "--quiet", "--read-only", "--read-only-tmpfs", "--replace", "--rm", "--rmi", "--sig-proxy", "--tls-verify", "--tty",
    "--unsetenv-all", "--use-api-socket",
}
SHORT_FLAGS = set("ditPq")  # -h is --hostname, which takes a value
ENGINE_FLAGS = {"-D", "--debug", "--tls", "--tlsverify", "-r", "--remote", "--help", "-v", "--version"}
REMOTE_OPTS = {"-H", "--host", "-c", "--context", "--connection", "--url"}
MSG = (
    "privileged-init-guard: `{what}` starts a privileged container whose first process is {init}, on the workstation: "
    "its systemd can take over the console, and the desktop here stopped one second after such a start (2027-01-01, ask "
    "MA3aHU). Run it on razer-laptop: `ssh razer-laptop docker run --privileged ...`; a local image goes there with "
    "`docker save <image> | ssh razer-laptop docker load`. Without --privileged, or with a command that is not init, it "
    "may run here."
)

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py


def options(words, flags, short_flags=frozenset()):
    """([(option, value)], the words after them): leading options, a flag's value None unless written `--flag=value`."""
    opts, i = [], 0
    while i < len(words) and words[i].startswith("-") and words[i] != "-":
        a = words[i]
        i += 1
        if a == "--":
            break
        name, eq, value = a.partition("=")
        if a.startswith("--") or a in flags:
            takes = name not in flags
        else:  # a short cluster, `-itv /a:/b` or `-v/a:/b`: flags up to the first letter that takes a value
            j = next((j for j, c in enumerate(a[1:], 1) if c not in short_flags), None)
            takes = j is not None
            name, value = ("-" + a[j], a[j + 1:]) if takes else (a, "")
            eq = value
        if takes and not eq:
            value = words[i] if i < len(words) else ""
            i += 1
        opts.append((name, value if takes or eq else None))
    return opts, words[i:]


def last(opts, name, default):
    """The value of the last `name` in opts, which is the one the engine keeps."""
    return next((v for o, v in reversed(opts) if o == name), default)


def is_init(argv):
    """True when a container argv starts init or systemd; `/init` is s6-overlay's."""
    return bool(argv) and os.path.basename(argv[0]) in INITS and argv[0] != "/init"


def elsewhere(opts, env):
    """True when the engine talks to a daemon that is not this host's."""
    named = [v for o, v in opts if o in REMOTE_OPTS]
    host = named[-1] if named else env.get("DOCKER_HOST") or os.environ.get("DOCKER_HOST") or "default"
    return host != "default" and not host.startswith("unix:")


def image_config(engine, image):
    """(Entrypoint, Cmd) of an image on this host, or None when it is not here."""
    r = subprocess.run([engine, "image", "inspect", image], capture_output=True, text=True, timeout=5)
    if r.returncode != 0:
        return None
    config = json.loads(r.stdout)[0].get("Config") or {}
    return config.get("Entrypoint") or [], config.get("Cmd") or []


def started_init(engine, opts, image, command):
    """The init that `run <opts> <image> [command]` starts, as the message names it, or None."""
    entry = last(opts, "--entrypoint", None)
    given = next((a for a in ([entry or ""], command) if is_init(a)), None)
    if given:
        return given[0]
    if entry:
        return None  # --entrypoint drops the image's own Entrypoint and Cmd
    config = image_config(engine, image)
    if config is None:
        return "systemd, by the image's name" if not command and "systemd" in image.lower() else None
    # A command replaces the image's Cmd, never its Entrypoint; an empty --entrypoint clears only the Entrypoint.
    own = ([] if entry == "" else config[0], [] if command else config[1])
    found = next((a for a in own if is_init(a)), None)
    return "%s, from the image" % found[0] if found else None


def privileged_init(head, argv, env, cwd):
    """The deny for one simple command that starts a privileged init container here, else None."""
    argv = hooklib.program_argv(head, argv, ENGINES)
    if not argv:
        return None
    engine = os.path.basename(argv[0]).lower()
    engine_opts, rest = options(argv[1:], ENGINE_FLAGS)
    if rest[:1] == ["container"]:
        rest = rest[1:]
    if rest[:1] not in (["run"], ["create"]) or elsewhere(engine_opts, env):
        return None
    opts, words = options(rest[1:], FLAGS, SHORT_FLAGS)
    # A bare --privileged has the value None, which is on.
    if not words or (last(opts, "--privileged", "false") or "true").lower() in ("false", "f", "0"):
        return None
    init = started_init(engine, opts, words[0], words[1:])
    return MSG.format(what="%s %s --privileged %s" % (engine, rest[0], words[0]), init=init) if init else None


# gate: hook-privileged-init-guard
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    cmd = hooklib.bash_command(data, ("--privileged",))
    if cmd is None or not hooklib.on_workstation():
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, hooklib.cwd_of(data), privileged_init)


if __name__ == "__main__":
    hooklib.run(decide)
