#!/bin/bash
# Builds the AAP hosting pieces: libaapbridge.so (C ABI over aap-core's host API) and
# classes3.dex (aap-core's Kotlin classes + kotlin-stdlib + kotlinx-coroutines + our bootstrap).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# prebuilt/: aap-core 的 libandroidaudioplugin.so 与 include/（来自 aap-core 发行包 / Maven），见 prebuilt/README.md。
libs=${AAP_LIBS:-"$here/prebuilt"}
CXX=${CXX:-aarch64-linux-android-clang++}
# Extra include / library paths for a host with c++_shared.h outside the NDK (e.g. a Termux prefix).
extra_inc=${AAP_EXTRA_INCLUDES:-}
extra_lib=${AAP_EXTRA_LIBS:-}
mkdir -p "$here/out"

echo "== libaapbridge.so =="
$CXX -std=c++17 -O2 -fPIC -shared -DANDROID \
    -I"$libs/include" $extra_inc \
    -o "$here/out/libaapbridge.so" "$here/aap_bridge.cpp" \
    -L"$libs" -landroidaudioplugin \
    -L/system/lib64 -lbinder_ndk -landroid -llog -lm -ldl \
    -L/tmp $extra_lib -lc++_shared \
    -Wl,--gc-sections 2>&1 | grep -v "ld.config" | grep -iE "error|warning: unused|undefined" | head -20 || true
ls -la "$here/out/libaapbridge.so" 2>/dev/null || echo "!! libaapbridge.so not built"
