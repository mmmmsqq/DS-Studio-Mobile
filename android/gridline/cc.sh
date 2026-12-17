#!/bin/sh
# One compiler call for android/gridline/build.sh: cc.sh <source> (env: CXX, CC, SRC, GEN, OBJ).
set -eu
f=$1
case $f in /*) ;; *) f=$SRC/$f ;; esac
o=$OBJ/$(echo "$f" | sed "s|^$SRC/||; s|/|_|g").o
[ -f "$o" ] && [ "$o" -nt "$f" ] && exit 0
case $f in
  *third_party/lua/src/*.c) exec "$CXX" -x c++ -std=c++17 -O1 -fPIC -ffunction-sections -fdata-sections -DANDROID \
       ${EXTRA_INC:-} -DLUA_USER_H='"gridline_lua_user.h"' -I"$SRC/third_party/lua/src" -I"$SRC/third_party/lua" \
       -I"$SRC/third_party" -isystem "$SRC/third_party/ara" -c "$f" -o "$o" ;;
  *.c) exec "$CC" -O1 -fPIC -ffunction-sections -fdata-sections -DANDROID ${EXTRA_INC:-} \
       -I"$SRC/third_party/lua/src" -I"$SRC/third_party" -isystem "$SRC/third_party/ara" -c "$f" -o "$o" ;;
  *.s|*.S) exec "$CC" -c "$f" -o "$o" ;;
  *) exec "$CXX" -std=c++17 -O1 -fPIC -ffunction-sections -fdata-sections -DANDROID ${EXTRA_INC:-} \
       -I"$SRC/src" -I"$SRC/src/app/icons" -isystem "$SRC/third_party" -isystem "$SRC/third_party/imgui" \
       -isystem "$SRC/third_party/clap/include" -isystem "$SRC/third_party/vst3" -isystem "$GEN" -isystem "$SDL2" \
       -isystem "$SRC/third_party/monocypher" -isystem "$SRC/third_party/rubberband" \
       -isystem "$SRC/third_party/ara" -isystem "$SRC/third_party/signalsmith-stretch" \
       -DIMGUI_IMPL_OPENGL_ES3 -DIMGUI_ENABLE_TEST_ENGINE -DImDrawIdx=unsigned -c "$f" -o "$o" ;;
esac
