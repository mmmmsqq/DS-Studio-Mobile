#!/bin/sh
# Builds the Android Gridline CLAP plugin (assets/clap/ds_gridline.clap) from source, as the APK ships it:
# - third_party/gridline/Gridline-0.7.9: Gridline 0.7.9 (upstream GPL-3.0) with DS Studio's skin / naming changes;
# - android/gridline: the Android additions - ds_clap.cpp (CLAP entry + the bridge to the app), ds_ui.cpp (the editor
#   frames for the app), ds_stubs.cpp / ds_und_stubs.s (stubs of the desktop-only parts) and ds_clap.map.
#
# Needs: Android NDK r26+ (clang for aarch64; CXX / CC can point at another one) and python3.
# Usage: android/gridline/build.sh [output.clap]
set -eu
cd "$(dirname "$0")/../.."
root=$PWD
src=$root/third_party/gridline/Gridline-0.7.9
glue=$root/android/gridline
out=${1:-$root/assets/clap/ds_gridline.clap}
case $out in /*) ;; *) out=$root/$out ;; esac
build=${GRIDLINE_BUILD:-$root/target/gridline}
gen=$build/gen
obj=$build/obj
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${NDK_HOME:-}}}
if [ -n "$ndk" ] && [ -z "${CXX:-}" ]; then
    host=$(ls -d "$ndk"/toolchains/llvm/prebuilt/* | head -n 1)
    CXX=$host/bin/aarch64-linux-android26-clang++
    CC=$host/bin/aarch64-linux-android26-clang
fi
: "${CXX:?set CXX to an Android aarch64 clang++ (or ANDROID_NDK_HOME)}"
CC=${CC:-$(dirname "$CXX")/aarch64-linux-android26-clang}
jobs=${JOBS:-4}
mkdir -p "$gen" "$obj" "$(dirname "$out")"

echo "==> 生成内嵌数据（demo / icons / wordmarks / docs / version）"
python3 "$glue/gen.py" "$src" "$gen"

# Sources: everything under src except the desktop-only parts (CLI, the SDL main and desktop windows, the host
# backends of the other plugin formats, the Linux/Windows VST views), plus the third-party sources the plugin uses.
cd "$src"
{
    find src -name '*.cpp' | grep -v -E '^src/(cli/|host/(audio|clap|lv2|sandbox|ui|vst2|vst3)/)' | grep -v -E \
        '^src/(app/(AppIcon|AppIconImage|AraWindowSdl|CpuReport|EndlessDragSdl|GamepadSdl|GlRecovery|LinuxGestures|LiveResize|OpenDocuments|PluginWindow|VideoDriver|Viewports|WindowActivate|main)\.cpp|core/(CrashPosix|Platform|ThreadName)\.cpp|host/(CrossFormatCheck|Smoke)\.cpp|plugin/(ClapEntry|PluginViewWin|PluginViewX11|Vst3Entry)\.cpp)$'
    printf '%s\n' \
        third_party/imgui/imgui.cpp third_party/imgui/imgui_draw.cpp third_party/imgui/imgui_tables.cpp \
        third_party/imgui/imgui_widgets.cpp third_party/imgui/imgui_demo.cpp third_party/imgui/imgui_impl_opengl3.cpp \
        third_party/vst3/pluginterfaces/base/coreiids.cpp third_party/vst3/pluginterfaces/base/funknown.cpp \
        third_party/rubberband/single/RubberBandSingle.cpp third_party/rtmidi/RtMidi.cpp \
        third_party/lua/src/*.c third_party/stb/gridline_stb_image.c third_party/stb/gridline_stb_pictures.c \
        third_party/ara/ARA_Library/Debug/ARADebug.c third_party/ara/ARA_Library/Dispatch/ARAHostDispatch.cpp \
        third_party/monocypher/monocypher.c src/host/ui/QuietWindows.cpp \
        "$glue/ds_clap.cpp" "$glue/ds_ui.cpp" "$glue/ds_stubs.cpp" "$glue/ds_und_stubs.s" \
        "$gen/DemoSongData.cpp" "$gen/IconData.cpp" "$gen/McpDocs.cpp" "$gen/WordmarkData.cpp"
} | sort -u > "$build/sources.txt"
echo "==> 编译 $(wc -l < "$build/sources.txt") 个源文件（JOBS=$jobs）"
SDL2=${SDL2_INC:-"$glue/sdl2"}
export CXX CC SRC="$src" GEN="$gen" OBJ="$obj" EXTRA_INC SDL2
tr '\n' '\0' < "$build/sources.txt" | xargs -0 -n 1 -P "$jobs" "$glue/cc.sh"
echo "==> 链接 $out"
"$CXX" -shared -Wl,--version-script="$glue/ds_clap.map" -Wl,--gc-sections \
    ${EXTRA_LDFLAGS:-} -L/system/lib64 -lEGL -lGLESv2 -lc++_shared -ldl -lm -lc -pthread \
    -o "$out" "$obj"/*.o
ls -la "$out"
