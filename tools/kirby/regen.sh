#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# translate kirby
# needs patched dol, dotnet 8
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$root"
export DOTNET_ROLL_FORWARD=Major DOTNET_CLI_TELEMETRY_OPTOUT=1
T=translator/src/Translator.Cli/bin/Release/net8.0/Translator.Cli.dll
[ -f "$T" ] || dotnet build -c Release translator/src/Translator.Cli
P=projects/kirby-suke01/recomp.yml
dotnet "$T" translate-recursive 0x80006310 --project "$P" --outdir generated/functions \
    --output-metadata generated/base_translation_output.json \
    --production-source-bundle generated/base_translation_sources.bin --threads "$(nproc)"
dotnet "$T" emit-build-shards --project "$P" --base-metadata "$PWD/generated/base_translation_output.json" \
    --base-functions-dir "$PWD/generated/functions" --native-source-dir "$PWD/runtime/src" --out "$PWD/generated/build_shards"
dotnet build-server shutdown >/dev/null 2>&1 || true
