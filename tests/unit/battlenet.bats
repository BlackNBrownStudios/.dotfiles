#!/usr/bin/env bats
# .local/bin/battlenet: doctor fails on what would stop Battle.net or put WoW on the wrong GPU,
# and install and run refuse or no-op on the prefix state. Every host path comes from a
# temp battlenet.conf, so nothing here reads the real GPU, prefix or Proton.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  BN="$BATS_TEST_DIRNAME/../../.local/bin/battlenet"
  T=$BATS_TEST_TMPDIR
  mkdir -p "$T/bin" "$T/proton" "$T/prefix"
  stub() { printf '#!/bin/sh\n%s\n' "$2" >"$T/bin/$1"; chmod +x "$T/bin/$1"; }
  stub umu-run 'exit 0'
  stub gamemoderun 'exec "$@"'
  stub curl 'echo curl-called >&2; exit 1'
  vulkan_devices "AMD Radeon RX 7700 XT (RADV NAVI32)" "NVIDIA GeForce RTX 4060 Ti" "AMD Ryzen 9 9950X3D 16-Core Processor (RADV RAPHAEL_MENDOCINO)"
  printf '#!/bin/sh\n' >"$T/proton/proton"; chmod +x "$T/proton/proton"
  : >"$T/libvulkan_radeon.so"
  : >"$T/ntsync"
  echo 1048576 >"$T/max_map_count"
  cat >"$T/battlenet.conf" <<EOF
PREFIX=$T/prefix
PROTONPATH=$T/proton
UMU_RUN=$T/bin/umu-run
VK32_LIB=$T/libvulkan_radeon.so
NTSYNC_DEV=$T/ntsync
MAP_COUNT_FILE=$T/max_map_count
MIN_FREE_GB=0
STATE_DIR=$T/state
CACHE_DIR=$T/cache
EOF
  export BATTLENET_CONF=$T/battlenet.conf PATH="$T/bin:$PATH"
}

# vulkaninfo --summary as the stub prints it: one deviceName line per argument.
vulkan_devices() {
  { printf '#!/bin/sh\n'; for d in "$@"; do printf 'echo "        deviceName         = %s"\n' "$d"; done; } >"$T/bin/vulkaninfo"
  chmod +x "$T/bin/vulkaninfo"
}

install_exe() {
  mkdir -p "$T/prefix/drive_c/Program Files (x86)/Battle.net"
  : >"$T/prefix/drive_c/Program Files (x86)/Battle.net/Battle.net.exe"
}

@test "doctor passes a ready host and only warns that Battle.net is not installed yet" {
  run "$BN" doctor
  assert_success
  assert_line --partial "PASS  GPU: AMD Radeon RX 7700 XT"
  assert_line --partial "WARN  Battle.net is not installed in the prefix"
  refute_line --partial "FAIL"
  assert_line ready
}

@test "doctor fails with the install command when umu-run is missing" {
  echo "UMU_RUN=$T/bin/no-such-umu" >>"$BATTLENET_CONF"
  run "$BN" doctor
  assert_failure
  assert_line "FAIL  umu-run not found"
  assert_line --partial "fix: sudo pacman -S umu-launcher"
}

@test "doctor fails when only the NVIDIA card is visible" {
  vulkan_devices "NVIDIA GeForce RTX 4060 Ti"
  run "$BN" doctor
  assert_failure
  assert_line --partial 'FAIL  no Vulkan device matches GPU_FILTER="7700 XT"'
}

@test "doctor fails when the GPU filter matches more than one device" {
  echo 'GPU_FILTER=AMD' >>"$BATTLENET_CONF"
  run "$BN" doctor
  assert_failure
  assert_line --partial 'matches 2 devices'
}

@test "doctor fails when free space is under the minimum" {
  echo 'MIN_FREE_GB=999999999' >>"$BATTLENET_CONF"
  run "$BN" doctor
  assert_failure
  assert_line --regexp '^FAIL  only [0-9]+ GB free'
}

@test "install is a no-op when Battle.net is already in the prefix" {
  install_exe
  run "$BN" install
  assert_success
  assert_output --partial "already installed"
  refute_output --partial curl-called
}

@test "install stops before downloading when doctor has failures" {
  vulkan_devices "NVIDIA GeForce RTX 4060 Ti"
  run "$BN" install
  assert_failure
  assert_output --partial "doctor has failures"
  refute_output --partial curl-called
}

@test "run refuses before install, and passes the WoW launch to the launcher" {
  run "$BN" run --wow
  assert_failure
  assert_output --partial "battlenet install"

  install_exe
  stub umu-run 'printf "%s\n" "$@" >"'"$T"'/umu-args"; echo "VKD3D=$VKD3D_FILTER_DEVICE_NAME DXVK=$DXVK_FILTER_DEVICE_NAME PREFIX=$WINEPREFIX" >>"'"$T"'/umu-args"'
  run "$BN" run --wow
  assert_success
  run cat "$T/umu-args"
  assert_line --partial "Battle.net.exe"
  assert_line "--exec=launch WoW"
  assert_line "VKD3D=7700 XT DXVK=7700 XT PREFIX=$T/prefix"
}

@test "doctor reports every check and a GPU FAIL when vulkaninfo itself errors" {
  stub vulkaninfo 'echo "ERROR: no ICD" >&2; exit 1'
  run "$BN" doctor
  assert_failure
  assert_line --partial "FAIL  no Vulkan device matches"
  assert_line --partial "Battle.net is not installed"
  assert_line "1 check(s) failed"
}

@test "doctor passes when two drivers list the same card" {
  vulkan_devices "AMD Radeon RX 7700 XT (RADV NAVI32)" "AMD Radeon RX 7700 XT (RADV NAVI32)" "NVIDIA GeForce RTX 4060 Ti"
  run "$BN" doctor
  assert_success
}

@test "install succeeds when the installer exits non-zero after Battle.net.exe lands" {
  stub curl 'while [ $# -gt 0 ]; do [ "$1" = -o ] && { printf "MZ" >"$2"; }; shift; done'
  stub file 'echo "PE32 executable (GUI) Intel 80386, for MS Windows"'
  stub umu-run 'mkdir -p "$WINEPREFIX/drive_c/Program Files (x86)/Battle.net"; : >"$WINEPREFIX/drive_c/Program Files (x86)/Battle.net/Battle.net.exe"; exit 1'
  run "$BN" install
  assert_success
  assert_output --partial "Battle.net installed"
  run find "$T/cache" -name 'Battle.net-Setup.exe'
  assert_output ""
}
