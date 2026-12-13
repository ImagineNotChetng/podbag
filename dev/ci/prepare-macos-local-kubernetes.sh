#!/usr/bin/env bash
# Prepare the signed CLI's companion tools and the Desktop lifecycle test executable.
set -euo pipefail
export LC_ALL=C
if [[ $# != 1 ]]; then
  echo "Usage: $0 OUTPUT_DIRECTORY" >&2
  exit 2
fi
tools=$1
mkdir -p "$tools/bin" "$tools/app"

case "$(uname -sm)" in
  "Darwin arm64")
    arch=arm64
    docker_arch=aarch64
    kubectl_sha=c9e4f713d6fee0043a3d835cca13077cda2bc0973840eb9779360df0b5bdfc69
    docker_sha=79145e169bca0b9571d02de8e1cd311a36e0e8fdb4599b6661a87b1bb3afbe13
    ;;
  *)
    echo "The local Kubernetes VM test requires macOS on Apple Silicon." >&2
    exit 2
    ;;
esac

download() {
  local url=$1 file=$2 sha=$3
  curl --fail --silent --show-error --location --retry 3 --proto '=https' --output "$file" "$url"
  printf '%s  %s\n' "$sha" "$file" | shasum -a 256 --check
}

kubectl_version=v1.36.4
docker_version=29.9.3
sh desktop/kind/fetch.sh darwin "$arch" "$tools/app/podbag-kind"
download "https://dl.k8s.io/release/$kubectl_version/bin/darwin/$arch/kubectl" "$tools/bin/kubectl" "$kubectl_sha"
download "https://download.docker.com/mac/static/stable/$docker_arch/docker-$docker_version.tgz" "$tools/docker.tgz" "$docker_sha"
tar -xOzf "$tools/docker.tgz" docker/docker > "$tools/bin/docker"
chmod +x "$tools/bin/kubectl" "$tools/bin/docker"

# Put the production backend's test executable next to Kind, like the installed app.
cargo test --locked --lib --no-run --message-format=json > "$tools/cargo.json"
test_bin=$(jq -er 'select(.reason == "compiler-artifact" and .target.name == "podbag" and .profile.test and .executable != null) | .executable' "$tools/cargo.json")
cp "$test_bin" "$tools/app/podbag-test"
