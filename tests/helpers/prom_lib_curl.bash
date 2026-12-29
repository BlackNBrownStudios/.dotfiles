# shellcheck shell=bash
# prom_lib_curl: a curl for the native Prometheus reader that answers from the test's $PROM_LIB stub,
# read when curl runs, so a test that repoints PROM_LIB takes effect. A query to CC_VM_URL calls vm_q,
# any other prom_q, each with the query and its time; curl exits with the stub's status. Each call's
# args go to $SANDBOX/curl.log.
prom_lib_curl() {
  export CC_PROM_URL=http://prom.test CC_VM_URL=http://vm.test
  cat > "$SANDBOX/bin/curl" <<STUB
#!/usr/bin/env bash
printf '%s\\n' "\$*" >> "$SANDBOX/curl.log"
STUB
  cat >> "$SANDBOX/bin/curl" <<'STUB'
url='' query='' at=''
while [ $# -gt 0 ]; do
  case "$1" in
    --data-urlencode) case "$2" in query=*) query=${2#query=} ;; time=*) at=${2#time=} ;; esac; shift ;;
    -m) shift ;;
    http*) url=$1 ;;
  esac
  shift
done
# shellcheck disable=SC1090
. "$PROM_LIB"
case "$url" in
  http://vm.test/*) vm_q "$query" "$at" ;;
  *) prom_q "$query" "$at" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/curl"
}
