#!/bin/bash
# When the Mac already uses the shared VM subnet, podbag must move its VM to a
# free subnet and report a conflict if forced to keep the shared network.
# Where podbag has nothing to move, only the pull is checked.
# Usage: dev/ci/macos-vm-network.sh path/to/podbag
set -euo pipefail
podbag=$1
home=${PODBAG_MAC_HOME:-$HOME/.podbag}
shared=192.168.64.0/24

show() {
  echo "\$ $*"
  "$@"
}

network() {
  "$podbag" vm status --json | python3 -c 'import json, sys; print(json.load(sys.stdin)["network"])'
}

# The command must fail, and say all of the texts that follow it.
refused() {
  local said=$1
  shift
  if show "$@" > "$said" 2>&1; then
    cat "$said"
    echo "it must fail: $*" >&2
    exit 1
  fi
  cat "$said"
}

says() {
  grep -qF -- "$2" "$1" || { echo "missing in the output: $2" >&2; exit 1; }
}

show sw_vers -productVersion
echo "en0: $(ipconfig getifaddr en0 || echo no address)"

# By itself, podbag starts the VM where it reaches a registry.
show "$podbag" vm start
echo "VM network: $(network)"
show "$podbag" check
cpu=$("$podbag" run --rm mirror.gcr.io/library/alpine:3.22 uname -m)
echo "a pulled image runs on $cpu"
show "$podbag" vm stop
if ! grep -F "$shared is also a network of the Mac" "$home/run/host.log" | grep -F "the VM's network is"; then
  echo "podbag did not move the VM: this Mac does not have $shared, or macOS moves its VMs itself"
  exit 0
fi

# On the shared network, it says why nothing is reached.
out=$(mktemp)
export PODBAG_VM_SUBNET=shared
show "$podbag" vm start 2>&1 | tee "$out"
says "$out" "podbag: the VM cannot reach the internet"
says "$out" "cause: its network $shared is also a network of the Mac ("
says "$out" "fix:   unset PODBAG_VM_SUBNET, then podbag vm restart"
show "$podbag" check | tee "$out"
says "$out" "warn  VM network"
refused "$out" "$podbag" pull mirror.gcr.io/library/busybox:1.37.0
says "$out" "podbag: cannot reach registry mirror.gcr.io"
says "$out" "podbag: the VM cannot reach the internet"
show "$podbag" vm stop
rm -f "$out"
