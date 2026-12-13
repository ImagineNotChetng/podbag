#!/bin/sh
# Fetch a pinned upstream Kind executable for a desktop package.
# Usage: sh desktop/kind/fetch.sh (darwin arm64 | linux amd64 | linux arm64) DESTINATION
set -eu
[ "$#" -eq 3 ] || {
  echo "usage: $0 (darwin arm64 | linux amd64 | linux arm64) DESTINATION" >&2
  exit 2
}

here=$(dirname "$0")
version=$(cat "$here/version")
asset=kind-$1-$2
sha=$(awk -v asset="$asset" '$2 == asset { print $1 }' "$here/checksums.txt")
[ -n "$sha" ] || {
  echo "No pinned Kind checksum for $asset" >&2
  exit 1
}

temp=$(mktemp "$3.XXXXXX")
trap 'rm -f "$temp"' EXIT
curl -fsSL --retry 3 --proto '=https' --proto-redir '=https' \
  "https://github.com/kubernetes-sigs/kind/releases/download/$version/$asset" -o "$temp"
if command -v sha256sum >/dev/null 2>&1; then
  printf '%s  %s\n' "$sha" "$temp" | sha256sum -c -
else
  printf '%s  %s\n' "$sha" "$temp" | shasum -a 256 -c -
fi
chmod 0755 "$temp"
mv -f "$temp" "$3"
