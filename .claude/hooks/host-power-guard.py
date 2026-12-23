#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a raw `ssh <host> ... poweroff|reboot|shutdown` goes through host-power.

2026-11-20 10:41 PST (plan harmonic-petting-zephyr, epic hc-853): an agent ran
`ssh pi5-master 'sudo -n systemctl poweroff'`. The control plane and every worker went down, and
the cluster's only record was a NodeDown storm with no cause. home-config's
`scripts/hosts/host-power.py <host> off|reboot --why <text>` writes the `planned` marker (who,
which session, why) to the downtime stream, drains the node, then acts; the quarantine and the
post-mortem read that marker.

Denied: an `ssh` whose remote command, walked as shell code (sudo, env, `bash -c`, `;`, `&&`,
nested ssh), runs `poweroff`, `reboot`, `halt`, `shutdown` (not `-c`), `systemctl` or `loginctl`
`poweroff|reboot|halt|kexec|soft-reboot`, or `init`/`telinit` 0 or 6. The deny names the
host-power command to run. Allowed: reads (`systemctl status`, `uptime`), `shutdown -c`, and the
power command run locally or inside host-power itself (it runs `ssh` from a script, which no hook
sees). Not covered: a power command by a tool other than ssh (ansible, mosh, a script that
shells out), a remote command built by a variable or $(...), `echo b > /proc/sysrq-trigger`. The human's own shell is
untouched: this guards agent tool calls only. Fail-open: any error allows the command.
"""
import os
import re

import hooklib

# ssh options that take a value as the next word
SSH_OPT_ARG = set("bcDEeFIiJLlmOopQRSWw")
POWER_VERBS = {"poweroff": "off", "halt": "off", "reboot": "reboot", "soft-reboot": "reboot", "kexec": "reboot"}
MSG = (
    "host-power-guard: `ssh {host} ... {what}` would {does} with no record of why. A planned power-off or "
    "reboot goes through home-config's one tool, which writes the `planned` marker (who, session, why), "
    "drains the node, then acts: `scripts/hosts/host-power.py {name} {action} --why \"<why>\"` "
    "(add `--for 3h` for a long outage; pi5-master, the k3s server, also needs `--control-plane`; "
    "`--dry-run` prints the steps). Without the marker the quarantine reads a planned stop as a host fault "
    "(plan harmonic-petting-zephyr, 2026-11-20)."
)

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py


def ssh_target(argv):
    """(host, remote words) of an ssh argv; (None, []) when it names no remote command. ssh reads its options after
    the host too (`ssh h -p 22 cmd`, `ssh h -- cmd`), up to a `--` or the command's first word."""
    i, host = 1, None
    while i < len(argv):
        a = argv[i]
        if a == "--":
            if host is not None:
                return host, argv[i + 1:]
        elif a.startswith("-") and len(a) > 1:
            # `-p 22` takes the next word; `-p22` and `-oX=y` carry it; a cluster ends at its option letter
            letters = a[1:]
            k = next((k for k, ch in enumerate(letters) if ch in SSH_OPT_ARG), None)
            if k is not None and k == len(letters) - 1:
                i += 1
        elif host is None:
            host = a
        else:
            return host, argv[i:]
        i += 1
    return host, []


def power_action(head, argv):
    """(what, action) when the simple command argv powers the machine off or reboots it, else None."""
    args = argv[1:]
    pos = [a for a in args if not a.startswith("-")]
    if head in ("poweroff", "halt", "reboot"):
        return head, POWER_VERBS[head]
    if head == "shutdown":
        if any(a == "-c" or (a.startswith("-") and not a.startswith("--") and "c" in a) for a in args):
            return None
        return "shutdown", "reboot" if any(a == "--reboot" or (a.startswith("-") and not a.startswith("--") and "r" in a) for a in args) else "off"
    if head in ("systemctl", "loginctl") and pos and pos[0] in POWER_VERBS:
        return "%s %s" % (head, pos[0]), POWER_VERBS[pos[0]]
    if head in ("init", "telinit") and pos and pos[0] in ("0", "6"):
        return "%s %s" % (head, pos[0]), "off" if pos[0] == "0" else "reboot"
    return None


def ssh_power(head, argv, env, cwd):
    if head != "ssh":
        return None
    host, rest = ssh_target(argv)
    if not host or not rest:
        return None
    found = []

    def inner(h, a, e, c):
        hit = power_action(h, a)
        if hit:
            found.append(hit)
            return "hit"
        return ssh_power(h, a, e, c)

    r = FORGE.reason(" ".join(rest), cwd, inner)
    if found:
        what, action = found[0]
        name = host.split("@")[-1]
        name = re.sub(r"-lan$", "", name)
        does = "power the machine off" if action == "off" else "reboot the machine"
        return MSG.format(host=host, what=what, does=does, name=name, action=action)
    return r if r and r != "hit" else None


def reason_for(data):
    # gate: hook-host-power-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    cmd = data.get("tool_input", {}).get("command", "") if data.get("tool_name", "Bash") == "Bash" else ""
    if "ssh" not in (cmd or ""):
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, data.get("cwd") or os.getcwd(), ssh_power)


decide = reason_for  # the name walker-guards.py calls on every guard


if __name__ == "__main__":
    hooklib.run(decide)
