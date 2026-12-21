#!/usr/bin/env bats
# tests/helpers/pin_zone.bash pin_west_zone: the zone the shipped_today tests pin, for every UTC hour.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/pin_zone'
}

@test "pin_west_zone picks a west zone with local time 06:00 to 18:00 at every UTC hour" {
  local h n local_h bad=
  for h in 00 01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23; do
    pin_west_zone "$h"
    n="${TZ#Etc/GMT+}"
    local_h=$(( (10#$h - n + 24) % 24 ))
    (( n >= 1 && n <= 12 && local_h >= 6 && local_h <= 18 )) || bad+="$h:$TZ:$local_h "
  done
  assert_equal "$bad" ""
}

@test "pin_west_zone reads the UTC hour from the clock when given none" {
  local local_h
  pin_west_zone
  [[ "$TZ" =~ ^Etc/GMT\+([1-9]|1[0-2])$ ]]
  local_h=$(( 10#$(date +%H) ))
  (( local_h >= 5 && local_h <= 19 )) # one wider each side: the UTC hour may turn between the two reads
}
