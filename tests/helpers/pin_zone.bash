# shellcheck shell=bash
# A test that counts "today" (since local midnight) splits its fixture when a midnight falls between
# writing it and reading the count. Pin the zone instead of skipping the assert:
#   pin_west_zone [<utc hour>]   exports TZ=Etc/GMT+N, N in 1..12, the west-of-UTC zone whose local clock
#                                now reads farthest from midnight (06:00 to 18:00). West, so last night's
#                                23:59 local is already today in UTC. The hour defaults to now.
pin_west_zone() {
  local h=$(( 10#${1:-$(date -u +%H)} )) n
  # local hour = h - n: noon from h 13..23, else the end of 1..12 farther from midnight
  if (( h > 12 )); then n=$(( h - 12 )); elif (( h > 6 )); then n=1; else n=12; fi
  export TZ="Etc/GMT+$n"
}
