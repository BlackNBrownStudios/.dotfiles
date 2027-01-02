#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a raw `ssh <host> ... poweroff|reboot|shutdown` goes through host-power.

2026-11-20 10:41 PST (plan harmonic-petting-zephyr, epic hc-853): an agent ran
`ssh pi5-master 'sudo -n systemctl poweroff'`. The control plane and every worker went down, and
the cluster's only record was a NodeDown storm with no cause. home-config's
`scripts/hosts/host-power.py <host> off|reboot --why <text>` writes the `planned` marker (who,
which session, why) to the downtime stream, drains the node, then acts; the quarantine and the
post-mortem read that marker.

Denied: an `ssh` or `fleet-host-run` whose remote command, walked by forge-guard as shell code (its
wrappers, `bash -c`, `;`, `&&`, a heredoc the remote shell reads, nested ssh), runs `poweroff`, `reboot`, `halt`, `shutdown` (not `-c`), `systemctl` or `loginctl`
`poweroff|reboot|halt|kexec|soft-reboot`, or `init`/`telinit` 0 or 6. The deny names the
host-power command to run. Allowed: reads (`systemctl status`, `uptime`), `shutdown -c`, and the
power command run locally or inside host-power itself (it runs `ssh` from a script, which no hook
sees). Not covered: a power command by a tool other than those two (ansible, mosh, a script that
shells out), a remote command built by a variable or $(...), `echo b > /proc/sysrq-trigger`. The human's own shell is
untouched: this guards agent tool calls only. Fail-open: any error allows the command.
"""
import hooklib

POWER_VERBS = {"poweroff": "off", "halt": "off", "reboot": "reboot", "soft-reboot": "reboot", "kexec": "reboot"}
MSG = (
    "host-power-guard: `{what}` on {host} would {does} with no record of why. A planned power-off or "
    "reboot goes through home-config's one tool, which writes the `planned` marker (who, session, why), "
    "drains the node, then acts: `scripts/hosts/host-power.py {name} {action} --why \"<why>\"` "
    "(add `--for 3h` for a long outage; pi5-master, the k3s server, also needs `--control-plane`; "
    "`--dry-run` prints the steps). Without the marker the quarantine reads a planned stop as a host fault "
    "(plan harmonic-petting-zephyr, 2026-11-20)."
)

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py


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


def here(head, argv, env, cwd):
    """A power command on this machine passes."""
    return None


def remote_power(host):
    """The check for what ssh or fleet-host-run sends to host."""
    def check(head, argv, env, cwd):
        hit = power_action(head, argv)
        if not hit:
            return None
        what, action = hit
        does = "power the machine off" if action == "off" else "reboot the machine"
        name = host.split("@")[-1].removesuffix("-lan")
        return MSG.format(host=host, what=what, does=does, name=name, action=action)

    return check


def reason_for(data):
    # gate: hook-host-power-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    cmd = hooklib.bash_command(data, ("ssh", "fleet-host-run"))
    if cmd is None:
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, hooklib.cwd_of(data), here, remote=remote_power)


decide = reason_for  # the name walker-guards.py calls on every guard


if __name__ == "__main__":
    hooklib.run(decide)
