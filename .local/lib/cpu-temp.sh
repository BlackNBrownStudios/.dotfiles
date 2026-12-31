# shellcheck shell=bash
# cpu-temp.sh - the CPU temperature knobs and read_tctl, sourced by fleet-assess; the fleet build embeds FLEET_HOT_TCTL from here.
#
# read_tctl -> `boot-cause tctl`, the one reader (fleet checks::boot_cause read_tctl): Tctl from the k10temp
# hwmon (AMD), else the hottest thermal zone, else "-", in C to one decimal. An AMD desktop has no thermal
# zones, only hwmon: a zone-only reader saw 0 C on every boot-cause sample while the box died four times
# under load (2026-11-19 to 11-23). Roots, for tests: BOOT_CAUSE_HWMON, BOOT_CAUSE_THERMAL.
# FLEET_HOT_TCTL is the throttle point (C), the one threshold fleet-assess holds at and boot-cause calls
# thermal-suspect at: this Zen part boosts until Tctl reads 95, so low 90s under load are by design.
# FLEET_CRIT_TCTL is the critical mark (C): past the boost ceiling, so fleet-assess holds at any load and
# pages urgent, and fleet-dispatch places nothing on a worker reading it. tuf-b550 read 101-105 C at a
# load of 0.5-0.85x cores and powered off at 110 C (2026-11-25), under the hot rule's load bar.
: "${FLEET_HOT_TCTL:=95}"
: "${FLEET_CRIT_TCTL:=100}"
read_tctl() {
  "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../bin/boot-cause" tctl || echo -
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
