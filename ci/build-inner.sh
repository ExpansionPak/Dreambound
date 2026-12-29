#!/usr/bin/env bash
set -euo pipefail
root=$PWD
tools=$ASSETS/tools
tc=$tools/squashfs-root/usr/toolchain/bin
mingw=$(ls -d "$tools"/llvm-mingw-* | head -1)
project=projects/kirby-suke01/recomp.yml
export PATH=$tc:$ASSETS/dotnet:$tools/rust-jammy/cargo/bin:$PATH
export DOTNET_ROOT=$ASSETS/dotnet DOTNET_ROLL_FORWARD=Major DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
export DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1 DOTNET_CLI_HOME=$CACHE NUGET_PACKAGES=$CACHE/nuget
export RUSTUP_HOME=$tools/rust-jammy/rustup CARGO_HOME=$CACHE/cargo
cargo=$tools/rust-jammy/cargo/bin/cargo
step() { echo "::group::$*"; }
done_() { echo "::endgroup::"; }

ln -sfn "$tools" .tools
mkdir -p game-kirby/DATA/sys
ln -sfn "$ASSETS/game/main.metafortress.dol" game-kirby/DATA/sys/main.metafortress.dol

step translator
dotnet build translator/src/Translator.Cli/Translator.Cli.csproj -c Release -v q --nologo
tr() { dotnet translator/src/Translator.Cli/bin/Release/net8.0/Translator.Cli.dll "$@"; }
done_

step translate
python3 ci/genkeep.py save generated
tr translate-recursive 0x80006310 --project "$project" --outdir generated/functions \
    --output-metadata generated/base_translation_output.json \
    --production-source-bundle generated/base_translation_sources.bin \
    --no-function-files --prune-stale --threads "$JOBS"
tr generate-data-init --project "$project"
tr emit-build-shards --project "$project" --base-metadata generated/base_translation_output.json \
    --base-functions-dir generated/functions --native-source-dir runtime/src --out generated/build_shards
python3 ci/genkeep.py restore generated
done_

common=(-G Ninja -DCMAKE_BUILD_TYPE=Release -DMKW_AURORA_DIR="$root/aurora-main" -DMKW_BUILD_PRODUCTS=ON
    -DMKW_BUILD_PLATFORM_TESTS=OFF -DMKW_SETUP_VERSION="${BUILD_SHA:0:7}"
    -DMKW_TRANSLATED_SHARD_MANIFEST="$root/generated/build_shards/shards.cmake")

step linux game
mkdir -p build-linux
[[ -f build-linux/glibc_compat.o ]] || "$tc/clang" -O2 -c packaging/linux/glibc_compat.c -o build-linux/glibc_compat.o
cmake -S runtime -B build-linux "${common[@]}" \
        -DCMAKE_C_COMPILER="$tc/clang" -DCMAKE_CXX_COMPILER="$tc/clang++" \
        -DCMAKE_EXE_LINKER_FLAGS="-fuse-ld=lld -static-libstdc++ -static-libgcc $root/build-linux/glibc_compat.o" \
        -DMKW_NATIVE_PREBUILT_DIR= -DMKW_USE_PREBUILT_RUNTIME=OFF \
        -DBUILD_SHARED_LIBS=OFF -DAURORA_SDL3_PROVIDER=vendor -DAURORA_SDL3_LINKAGE=static -DSDL_INSTALL=OFF \
        -DCMAKE_DISABLE_FIND_PACKAGE_absl=ON -DCMAKE_DISABLE_FIND_PACKAGE_PNG=ON \
        -DCMAKE_DISABLE_FIND_PACKAGE_Freetype=ON -DFT_DISABLE_BZIP2=ON \
        -DUSE_STATIC_MBEDTLS_LIBRARY=ON -DUSE_SHARED_MBEDTLS_LIBRARY=OFF
ninja -C build-linux WiiCompiled
done_

step windows game
PATH=$mingw/bin:$PATH cmake -S runtime -B build-windows "${common[@]}" \
        -DCMAKE_TOOLCHAIN_FILE="$root/packaging/windows/llvm-mingw.cmake" -DLLVM_MINGW_DIR="$mingw" \
        -DBUILD_SHARED_LIBS=OFF -DAURORA_SDL3_PROVIDER=vendor -DAURORA_SDL3_LINKAGE=static -DSDL_INSTALL=OFF \
        -DCMAKE_C_FLAGS="-isystem $root/packaging/windows/include" \
        -DCMAKE_CXX_FLAGS="-isystem $root/packaging/windows/include" \
        -DCMAKE_EXE_LINKER_FLAGS=-static -DMKW_CPPWINRT_INCLUDE_DIR="$tools/cppwinrt" \
        -DMKW_USE_PREBUILT_RUNTIME=OFF
PATH=$mingw/bin:$PATH ninja -C build-windows WiiCompiled
done_

pkg=$(grep -m1 '^name' dreambound-modman/gui/Cargo.toml | cut -d'"' -f2)
step linux launcher
(cd dreambound-modman && LZMA_API_STATIC=1 LIBZ_SYS_STATIC=1 \
    "$cargo" build --release -p "$pkg" --features static-sdl --target-dir "$root/build-launcher-linux")
# sdl skips sound drivers it has no headers for
for lib in libpulse.so.0 libpipewire-0.3.so.0 libasound.so.2; do
    grep -qaF "$lib" build-launcher-linux/release/Dreambound || { echo "::error::launcher can't use $lib, no sound"; exit 1; }
done
done_

step windows launcher
(cd dreambound-modman && PATH=$mingw/bin:$PATH \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=$mingw/bin/x86_64-w64-mingw32-clang \
    CC_x86_64_pc_windows_gnullvm=$mingw/bin/x86_64-w64-mingw32-gcc \
    CXX_x86_64_pc_windows_gnullvm=$mingw/bin/x86_64-w64-mingw32-g++ \
    AR_x86_64_pc_windows_gnullvm=$mingw/bin/llvm-ar \
    CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_gnullvm=$root/packaging/windows/llvm-mingw.cmake \
    CMAKE_GENERATOR=Ninja RUSTFLAGS="-C link-arg=-static" LZMA_API_STATIC=1 LIBZ_SYS_STATIC=1 \
    "$cargo" build --release -p "$pkg" --features static-sdl --target x86_64-pc-windows-gnullvm \
    --target-dir "$root/build-launcher-windows")
done_

step package
rm -rf dist && mkdir -p dist
# the ones on the signed list right now, the launcher checks them
build-launcher-linux/release/Dreambound --fetch-stock-mods dist/stock-mods || { echo "::error::no stock mods for the downloads"; exit 1; }
ls -la dist/stock-mods
pack() {
    local os=$1 exe=$2 launcher=$3; shift 3
    local d=dist/$os/Dreambound
    mkdir -p "$d/bin"
    cp "$exe" "$d/bin/KirbyRecomp${exe##*WiiCompiled}"
    cp -r "$ASSETS/bin-extras/." "$d/bin/"
    cp "$launcher" recomplauncher.json "$d/"
    cp -r dist/stock-mods "$d/"
    for f in "$@"; do cp "$f" "$d/bin/"; done
    "$mingw/bin/llvm-strip" "$d/bin/KirbyRecomp"* "$d/$(basename "$launcher")"
    echo "$BUILD_SHA" > "$d/bin/build.txt"
    (cd "dist/$os" && python3 -m zipfile -c "$root/dist/Dreambound-$os-x64.zip" Dreambound)
}
deps() {
    local os=$1 dir=dist/$1/Dreambound f lib bad=0
    for f in "$dir/bin/KirbyRecomp"* "$dir/Dreambound"*; do
        if [[ $os == windows ]]; then
            libs=$("$mingw/bin/llvm-readobj" --coff-imports "$f" | awk '/Name: .*\.dll$/{print $2}' | sort -u)
        else
            libs=$("$mingw/bin/llvm-readobj" --needed-libs "$f" | awk '/\.so/{print $1}' | sort -u)
        fi
        for lib in $libs; do
            l=${lib,,}
            [[ $l =~ ^(api-ms-win-|ext-ms-win-) || -f "$dir/bin/$lib" ]] && continue
            grep -qxF "$l" ci/system-libs-$os.txt && continue
            echo "::error::$(basename "$f") needs $lib, not shipped and not a system library"
            bad=1
        done
    done
    return $bad
}
pack linux build-linux/WiiCompiled build-launcher-linux/release/Dreambound
pack windows build-windows/WiiCompiled.exe build-launcher-windows/x86_64-pc-windows-gnullvm/release/Dreambound.exe \
    build-windows/webgpu_dawn.dll build-windows/dxcompiler.dll build-windows/dxil.dll
deps linux
deps windows
ls -la dist/*.zip
done_
