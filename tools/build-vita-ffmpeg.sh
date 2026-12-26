#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) == Linux ]]; then
    sdk=${PAL3_NATIVE_SDK:?}
    tool_dir=${PAL3_TOOL_DIR:?}
    ffmpeg_prefix=$tool_dir/ffmpeg-vita
    export PATH="$sdk/bin:$PATH"
else
    sdk=$(cygpath -m "${PAL3_NATIVE_SDK:?}")
    tool_dir=$(cygpath -u "${PAL3_TOOL_DIR:?}")
    ffmpeg_prefix=$(cygpath -m "$tool_dir/ffmpeg-vita")
    export PATH="$(cygpath -u "$PAL3_NATIVE_SDK")/bin:$PATH"
fi

cd "$tool_dir/ffmpeg-7.1.1"
./configure \
    --prefix="$ffmpeg_prefix" \
    --enable-cross-compile --cross-prefix="$sdk/bin/arm-vita-eabi-" \
    --target-os=none --arch=armv7-a --cpu=cortex-a9 \
    --disable-shared --enable-static --disable-programs --disable-doc \
    --disable-network --disable-autodetect --disable-runtime-cpudetect \
    --disable-armv5te --disable-armv6t2 --disable-debug --disable-everything \
    --enable-decoder=bink,binkaudio_dct,binkaudio_rdft \
    --enable-demuxer=bink,binka --enable-protocol=file --enable-pthreads \
    --extra-cflags="-O2 -fomit-frame-pointer -fno-short-enums -D_BSD_SOURCE" \
    --extra-ldflags="-Wl,-q"
make -j8
make install
