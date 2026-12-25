#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
assets=${DREAMBOUND_CI_ASSETS:-$HOME/assets}
cache=${DREAMBOUND_CI_CACHE:-$HOME/cache}
mkdir -p "$cache"
# the stock mods, exactly the ones in ci/stock-mods.toml, each version is downloaded once
mkdir -p "$cache/stock-mods"
while read -r sum zip; do
    to=$cache/stock-mods/$zip
    sha256sum -c --status <<< "$sum  $to" 2>/dev/null && continue
    curl -fsSL --retry 3 -o "$to.part" "https://github.com/ExpansionPak/Dreambound-mods/releases/download/mods/$zip" \
        && sha256sum -c --status <<< "$sum  $to.part" \
        || { echo "::error::$zip is gone or changed, update ci/stock-mods.toml"; exit 1; }
    mv "$to.part" "$to"
done < <(awk -F'"' '/^asset/{zip=$2} /^sha256/{print $2, zip}' "$root/ci/stock-mods.toml")
sha=${GITHUB_SHA:-$(git -C "$root" rev-parse HEAD)}
exec podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME="$cache" --network=host \
    -v "$root:$root" -v "$assets:$assets" -v "$cache:$cache" \
    -e ASSETS="$assets" -e CACHE="$cache" -e JOBS="$(nproc)" -e BUILD_SHA="$sha" \
    -w "$root" localhost/dreambound-build:jammy bash ci/build-inner.sh
