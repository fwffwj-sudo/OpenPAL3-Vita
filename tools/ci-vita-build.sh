#!/usr/bin/env bash
# Run with an isolated CARGO_HOME on the hosted runner, never patch user caches.
set -euo pipefail
: "${RUNNER_TEMP:?}" "${VITASDK:?}" "${FFMPEG_DIR:?}"
[[ "$CARGO_HOME" == "$RUNNER_TEMP/pal3-cargo" ]]
build=${OPENPAL3_VITA_BETA_BUILD:?}
[[ "$build" =~ ^[1-9][0-9]{0,3}$ ]]
target=armv7-sony-vita-newlibeabihf
export CC_armv7_sony_vita_newlibeabihf=arm-vita-eabi-gcc
export CXX_armv7_sony_vita_newlibeabihf=arm-vita-eabi-g++
export CFLAGS_armv7_sony_vita_newlibeabihf='-fno-pic -fno-plt'
export CXXFLAGS_armv7_sony_vita_newlibeabihf='-fno-pic -fno-plt'
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
sysroot=$VITASDK/arm-vita-eabi
export BINDGEN_EXTRA_CLANG_ARGS="--target=armv7-none-eabihf -D__vita__ --sysroot=$sysroot -I$sysroot/include -isystem $(clang-18 -print-resource-dir)/include"

cargo fetch --locked --target "$target"
patch_crate() {
    local patch=$PWD/tools/vita-$1.patch
    shift
    if [[ $# != 1 || ! -d "$1" ]]; then
        echo "Missing or ambiguous source for $patch" >&2
        exit 1
    fi
    git -C "$1" apply --check "$patch"
    git -C "$1" apply "$patch"
}
patch_crate protosept radiance/protosept
patch_crate libffi "$CARGO_HOME"/registry/src/*/libffi-sys-4.2.2
patch_crate xxhash "$CARGO_HOME"/registry/src/*/xxhash-rust-0.8.16
patch_crate imgui-platform "$CARGO_HOME"/git/checkouts/imgui-rs-vitagl-renderer-*/b8597b9

work=$RUNNER_TEMP/vita-package
out=$PWD/target/ci-vita
mkdir -p "$work" "$out"
cargo build --locked -Z build-std=std,panic_abort --target "$target" \
    --profile vita-release -p yaobow --bin yaobow -Z unstable-options --artifact-dir "$work"

printf -v version '%02d.%02d' "$((build / 100))" "$((build % 100))"
name="OpenPAL3-Vita-beta-$build-ci-${GITHUB_SHA:0:8}.vpk"
arm-vita-eabi-strip -g -o "$work/pal3.elf" "$work/yaobow.elf"
vita-elf-create "$work/pal3.elf" "$work/pal3.velf"
vita-make-fself -s "$work/pal3.velf" "$work/eboot.bin"
vita-mksfoex -s TITLE_ID=PAL3V0002 -s "APP_VER=$version" "OpenPAL3 Vita Beta" "$work/param.sfo"
vita-pack-vpk -s "$work/param.sfo" -b "$work/eboot.bin" "$out/$name"
python3 tools/verify-vita-package.py "$out/$name" "$work"
(cd "$out" && sha256sum -c SHA256SUMS.txt)
