#!/bin/sh
# Builds out/dex/classes.dex (packaged as classes3.dex): the AAP hosting classes (aap-core's aap-classes.jar),
# kotlin-stdlib and kotlinx-coroutines, plus our bootstrap (HoneydewAap.java, Java.java).
# The jars are in prebuilt/ (see prebuilt/README.md); needs javac, java and an Android platform android.jar
# (ANDROID_JAR, or the newest one under $ANDROID_HOME/platforms).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
pre=$here/prebuilt
out=$here/out
android_jar=${ANDROID_JAR:-$(ls "${ANDROID_HOME:-/usr/lib/android-sdk}"/platforms/*/android.jar 2>/dev/null | tail -n 1 || true)}
if [ -z "$android_jar" ] || [ ! -f "$android_jar" ]; then
    echo "set ANDROID_JAR to an Android platform android.jar" >&2
    exit 1
fi
rm -rf "$out/javac" "$out/dex"
mkdir -p "$out/javac" "$out/dex"
javac --release 8 -nowarn \
    -cp "$android_jar:$pre/aap-classes.jar:$pre/kotlin-stdlib.jar:$pre/kotlinx-coroutines.jar" \
    -d "$out/javac" "$here/HoneydewAap.java" "$here/Java.java"
# d8 from the R8 jar; the aap-core classes and the Kotlin runtimes come along in the same dex.
java -cp "$pre/r8.jar" com.android.tools.r8.D8 --min-api 26 --lib "$android_jar" --output "$out/dex" \
    "$pre/aap-classes.jar" "$pre/kotlin-stdlib.jar" "$pre/kotlinx-coroutines.jar" \
    $(find "$out/javac" -name '*.class' | sort)
ls -la "$out/dex/classes.dex"
