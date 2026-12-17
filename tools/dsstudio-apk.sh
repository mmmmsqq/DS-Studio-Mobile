#!/bin/sh
# 打一个 DS Studio Mobile 的自研版安装包：编 arm64 原生库 → 换进上一版 APK → 对齐 → 签名。
#
# 用法：tools/dsstudio-apk.sh <底板.apk> <输出名>
#   例：DSSTUDIO_KEYSTORE=~/.keys/release.jks tools/dsstudio-apk.sh DSStudio-base.apk DSStudio.apk
#
# 需要：cargo（target aarch64-linux-android）、zip、zipalign、apksigner，以及 DS Studio Mobile 的发布签名
# 密钥（和已安装的 DS Studio Mobile 是同一把密钥，才能覆盖安装）。签名信息不进仓库：
#   - 环境变量 DSSTUDIO_KEYSTORE、DSSTUDIO_KEYSTORE_PASSWORD、DSSTUDIO_KEY_ALIAS、DSSTUDIO_KEY_PASSWORD，
#   - 或本地未跟踪的 tools/signing.env（KEY=VALUE，见 tools/signing.example）。
set -eu
cd "$(dirname "$0")/.."

base=${1:?用法: tools/dsstudio-apk.sh <上一版.apk> <输出名>}
out=${2:?用法: tools/dsstudio-apk.sh <上一版.apk> <输出名>}

export PATH="$HOME/.cargo/bin:/usr/local/bin:$PATH"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=aarch64-linux-android-clang
export CC_aarch64_linux_android=aarch64-linux-android-clang
export CXX_aarch64_linux_android=aarch64-linux-android-clang++
export AR_aarch64_linux_android=aarch64-linux-android-ar

# 本地配置（未跟踪）：签名信息与可选的本机路径（tools/signing.env，见 tools/signing.example）。
signing=${DSSTUDIO_SIGNING_ENV:-"$(dirname "$0")/signing.env"}
if [ -f "$signing" ]; then
    set -a
    . "$signing"
    set +a
fi
out_dir=${DSSTUDIO_OUT_DIR:-/sdcard/Download/DSH-Go}
aap_libs=${DSSTUDIO_AAP_LIBS:-"$PWD/android/aap/prebuilt"}

# 版本号：Cargo.toml（含预发布后缀，如 1.0.0-beta）。底包 APK 的 manifest 带着自己的 versionName，
# 打包时把它改成这个版本（否则安装器/系统显示旧版本 0.5.6）。
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
: "${version:?Cargo.toml has no version}"
major=${version%%.*}; rest=${version#*.}; minor=${rest%%.*}; patch=${rest#*.}; patch=${patch%%-*}
version_code=$((major * 1000000 + minor * 1000 + patch))
echo "==> 版本 $version ($version_code)"

echo "==> 编译 arm64 release 库"
cargo build --release --target aarch64-linux-android --lib

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/lib/arm64-v8a"
cp target/aarch64-linux-android/release/libhoneydew.so "$work/lib/arm64-v8a/libhoneydew.so"
cp "$base" "$work/app.apk"
echo "==> 写入版本号到 manifest"
python3 "$PWD/tools/apk_version.py" "$work/app.apk" "$version" "$version_code"

echo "==> 替换 lib/arm64-v8a/libhoneydew.so（保持 Stored）"
(cd "$work" && zip -0 -q app.apk lib/arm64-v8a/libhoneydew.so)

# Gridline 交叉编译出的 CLAP 插件（assets/clap/*.clap，由 android/gridline/build.sh 从源码构建）+ NDK 的 libc++ 共享库。
# libc++_shared.so 进 lib/arm64-v8a（Android 自动解压并加载）；.clap 进 assets/clap（运行时解压到数据目录扫描）。
cxx_shared=${DSSTUDIO_LIBCXX_SHARED:-/tmp/libc++_shared.so}
if [ ! -f "$cxx_shared" ] && [ -n "${ANDROID_NDK_HOME:-}" ]; then
    cxx_shared=$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so 2>/dev/null | head -n 1 || true)
fi
if [ -f "$cxx_shared" ]; then
    cp "$cxx_shared" "$work/lib/arm64-v8a/libc++_shared.so"
    (cd "$work" && zip -0 -q app.apk lib/arm64-v8a/libc++_shared.so)
    echo "==> 已打包 libc++_shared.so"
fi
if ls assets/clap/*.clap >/dev/null 2>&1; then
    mkdir -p "$work/assets/clap"
    cp assets/clap/*.clap "$work/assets/clap/"
    (cd "$work" && zip -q app.apk assets/clap/*)
    echo "==> 已打包 assets/clap/$(ls assets/clap | tr '\n' ' ')"
fi
# AAP（Audio Plugins For Android）：aap-core 的宿主库 + 我们的 C ABI 桥（arm64），以及带 aap-core 的 Kotlin 类
# （Service 连接/元数据解析，Java 侧）和 kotlin-stdlib 的 classes3.dex。插件本身是别的 app，不需要打进包。
if [ -f "$aap_libs/libandroidaudioplugin.so" ] && [ -f android/aap/out/libaapbridge.so ]; then
    cp "$aap_libs/libandroidaudioplugin.so" "$work/lib/arm64-v8a/libandroidaudioplugin.so"
    cp android/aap/out/libaapbridge.so "$work/lib/arm64-v8a/libaapbridge.so"
    (cd "$work" && zip -0 -q app.apk lib/arm64-v8a/libandroidaudioplugin.so lib/arm64-v8a/libaapbridge.so)
    echo "==> 已打包 AAP 原生库（libandroidaudioplugin.so + libaapbridge.so）"
fi
if [ -f android/aap/out/dex/classes.dex ]; then
    cp android/aap/out/dex/classes.dex "$work/classes3.dex"
    (cd "$work" && zip -q app.apk classes3.dex)
    echo "==> 已打包 classes3.dex（AAP Kotlin 侧）"
fi

# Gridline 编辑器的字体（插件按自己所在目录找 assets/fonts）。
if ls assets/gridline/fonts/*.ttf >/dev/null 2>&1; then
    mkdir -p "$work/assets/gridline/fonts"
    cp assets/gridline/fonts/*.ttf "$work/assets/gridline/fonts/"
    (cd "$work" && zip -q app.apk assets/gridline/fonts/*)
    echo "==> 已打包 assets/gridline/fonts/"
fi

# 刘海开关的窗口侧代码：android/notch/HoneydewNotch.java 只用反射，不引用 Android 类型，所以用 JDK 就能编，
# 单独打成 classes2.dex 放进包（不动 app 自己的 classes.dex）。
dx=/usr/lib/android-sdk/build-tools/debian/dx
if [ -x "$dx" ] && [ -f android/notch/HoneydewNotch.java ]; then
    echo "==> 编 classes2.dex（刘海开关）"
    rm -rf "$work/notch"
    mkdir -p "$work/notch/cls"
    javac -source 8 -target 8 -nowarn -d "$work/notch/cls" android/notch/HoneydewNotch.java 2>/dev/null
    (cd "$work/notch" && "$dx" --dex --output=classes2.dex cls)
    (cd "$work/notch" && zip -q "$work/app.apk" classes2.dex)
else
    echo "!! 跳过 classes2.dex：缺 dx 或 android/notch/HoneydewNotch.java"
fi

echo "==> 4K 对齐"
zipalign -p -f 4 "$work/app.apk" "$work/aligned.apk"

echo "==> 签名"
# 签名信息从环境变量或本地未跟踪的 tools/signing.env 读（不进仓库，脚本开头已加载）。
: "${DSSTUDIO_KEYSTORE:?缺少 DSSTUDIO_KEYSTORE（见 tools/signing.example）}"
: "${DSSTUDIO_KEYSTORE_PASSWORD:?缺少 DSSTUDIO_KEYSTORE_PASSWORD}"
: "${DSSTUDIO_KEY_ALIAS:?缺少 DSSTUDIO_KEY_ALIAS}"
: "${DSSTUDIO_KEY_PASSWORD:?缺少 DSSTUDIO_KEY_PASSWORD}"
apksigner sign --ks "$DSSTUDIO_KEYSTORE" \
    --ks-key-alias "$DSSTUDIO_KEY_ALIAS" \
    --ks-pass "env:DSSTUDIO_KEYSTORE_PASSWORD" \
    --key-pass "env:DSSTUDIO_KEY_PASSWORD" \
    --v4-signing-enabled false \
    --out "$out_dir/$out" "$work/aligned.apk"

apksigner verify --print-certs "$out_dir/$out" | head -3
ls -la "$out_dir/$out"

# 只留底板与最新一版：删掉 DSH-Go 里其它自研版 APK（用户 2026-12-13 定下的规矩）
for old in "$out_dir"/DSStudio-自研版-*.apk; do
    [ -e "$old" ] || continue
    [ "$old" = "$out_dir/$out" ] && continue
    echo "==> 删除旧包 $(basename "$old")"
    rm -f "$old"
done
ls -la "$out_dir"/*.apk
