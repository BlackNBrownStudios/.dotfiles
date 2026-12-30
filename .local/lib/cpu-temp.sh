# shellcheck shell=bash
# cpu-temp.sh - the one CPU temperature reader, sourced by fleet-assess; boot-cause (fleet checks::boot_cause) has its Rust twin, and the fleet build embeds FLEET_HOT_TCTL from here.
#
# read_tctl -> Tctl from the k10temp hwmon (AMD), else the hottest thermal zone, else "-", in C to one
# decimal. An AMD desktop has no thermal zones, only hwmon: a zone-only reader saw 0 C on every
# boot-cause sample while the box died four times under load (2026-11-19 to 11-23).
# Roots, for tests: CPU_TEMP_HWMON (default /sys/class/hwmon), CPU_TEMP_THERMAL (default /sys/class/thermal).
# FLEET_HOT_TCTL is the throttle point (C), the one threshold fleet-assess holds at and boot-cause calls
# thermal-suspect at: this Zen part boosts until Tctl reads 95, so low 90s under load are by design.
# FLEET_CRIT_TCTL is the critical mark (C): past the boost ceiling, so fleet-assess holds at any load and
# pages urgent, and fleet-dispatch places nothing on a worker reading it. tuf-b550 read 101-105 C at a
# load of 0.5-0.85x cores and powered off at 110 C (2026-11-25), under the hot rule's load bar.
: "${FLEET_HOT_TCTL:=95}"
: "${FLEET_CRIT_TCTL:=100}"
read_tctl() {
  local h z v max=''
  for h in "${CPU_TEMP_HWMON:-/sys/class/hwmon}"/hwmon*; do
    [ "$(cat "$h/name" 2>/dev/null)" = k10temp ] || continue
    v=$(cat "$h/temp1_input" 2>/dev/null)
    [[ $v =~ ^[0-9]+$ ]] || continue
    awk -v v="$v" 'BEGIN { printf "%.1f\n", v / 1000 }'
    return
  done
  for z in "${CPU_TEMP_THERMAL:-/sys/class/thermal}"/thermal_zone*/temp; do
    # A zone that answers a read with EINVAL reads as empty, and some ACPI zones report a negative
    # sentinel: both are skipped, not fatal.
    v=$(cat "$z" 2>/dev/null)
    [[ $v =~ ^[0-9]+$ ]] && [ "$v" -gt 0 ] || continue
    if [ -z "$max" ] || [ "$v" -gt "$max" ]; then max=$v; fi
  done
  if [ -n "$max" ] && [ "$max" != 0 ]; then awk -v v="$max" 'BEGIN { printf "%.1f\n", v / 1000 }'; else echo -; fi
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
