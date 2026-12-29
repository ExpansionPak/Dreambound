#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
assets=${DREAMBOUND_CI_ASSETS:-$HOME/assets}
cache=${DREAMBOUND_CI_CACHE:-$HOME/cache}
mkdir -p "$cache"
sha=${GITHUB_SHA:-$(git -C "$root" rev-parse HEAD)}
exec podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME="$cache" --network=host \
    -v "$root:$root" -v "$assets:$assets" -v "$cache:$cache" \
    -e ASSETS="$assets" -e CACHE="$cache" -e JOBS="$(nproc)" -e BUILD_SHA="$sha" \
    -w "$root" localhost/dreambound-build:jammy bash ci/build-inner.sh
