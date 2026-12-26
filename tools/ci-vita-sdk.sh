#!/usr/bin/env bash
# Ubuntu runner only. Pin the hard-float SDK and the packages used for Beta 68.
set -euo pipefail
: "${PAL3_TOOL_DIR:?}" "${PAL3_NATIVE_SDK:?}"
repo=$PWD
mkdir -p "$PAL3_TOOL_DIR"
cd "$PAL3_TOOL_DIR"

fetch() {
    local url=$1 output=${1##*/} digest=$2
    curl --fail --silent --show-error --location --retry 4 --retry-all-errors \
        --connect-timeout 20 --max-time 300 "$url" -o "$output"
    echo "$digest  $output" | sha256sum -c -
}

sdk=vitasdk-x86_64-linux-gnu-2026-08-25_12-51-16.tar.bz2
fetch "https://github.com/vitasdk/autobuilds/releases/download/sdk-snapshot-20260825.611.1/$sdk" \
    ff0e1aa1d968222a98836fcb90ed2cd3e6f5b53074e94d69f8057c718b607a06
tar -xf "$sdk"
"$PAL3_NATIVE_SDK/bin/arm-vita-eabi-gcc" --version

base=https://github.com/vitasdk/vitasdk-autobuild/releases/download/packages-2026.08-snapshot-20261024.61.1
while read -r package digest; do
    archive=$package-vita.pkg.tar.xz
    fetch "$base/$archive" "$digest"
    tar -xf "$archive" -C "$PAL3_NATIVE_SDK" arm-vita-eabi
done <<'PACKAGES'
lame-4.0-1 24a4705c10fd557fcb561433621b456f9dd1c2223e2b07da417a840fa5a5739f
libmathneon-0.0.0.r11.g0faab81-1 a95d46d74f6e7acab5986592aec2432f8395af0975551d29dfe9a04421e25184
mpg123-1.33.7-1 5f1106afea29998566edb94e31b5ed6eb330f8a93fc7547fb7884ef920cc6849
openal-soft-1.19.1-2 1264e1e035abeea7581d86513607d851170c78a7504b9cc77cb35c12caaa2d59
SceShaccCgExt-1.0.1-2 535bd8d6845d2ec6e9924efba98c1b8cb7432fffdc84ce07dc164442d5cdd148
taihen-0.11-1 93d2075b6b61a164224a2aad651d3d6787f31f3a19c3e2bada7c99844f9fae90
vitaGL-0.0.0.r1488.g2bdbe89-1 ed35a6aaf5346bc0f4d108cd6b835ff29130e660c1dc428f660388fad01450ee
vitaShaRK-1.7-1 d41879db12c8e1434dc41d9936b14701a9d064b24b8b1c56a74680099db632a9
zlib-1.3.2-2 e5b601fe333edb3781c0821c8ea168448d0edb0195362fb391d60e2c0e5d423c
PACKAGES

fetch https://ffmpeg.org/releases/ffmpeg-7.1.1.tar.xz \
    733984395e0dbbe5c046abda2dc49a5544e7e0e1e2366bba849222ae9e3a03b1
tar -xf ffmpeg-7.1.1.tar.xz
bash "$repo/tools/build-vita-ffmpeg.sh"
