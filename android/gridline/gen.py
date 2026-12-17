#!/usr/bin/env python3
"""Generates the five files Gridline's CMake normally makes for the plugin build: DemoSongData.cpp, IconData.cpp,
WordmarkData.cpp, McpDocs.cpp and GridlineVersion.h. Run by android/gridline/build.sh (needs no CMake)."""
import sys
from pathlib import Path

src, gen = Path(sys.argv[1]), Path(sys.argv[2])
gen.mkdir(parents=True, exist_ok=True)


def write(name, text):
    path = gen / name
    if not path.exists() or path.read_text(encoding="utf-8") != text:
        path.write_text(text, encoding="utf-8")


# The demo song as a byte array (`gl::demoSongJson()`), 16 bytes a line.
data = (src / "assets/demo/Gridline.gridline.json").read_bytes()
lines = ("".join("0x%02x," % b for b in data[i:i + 16]) for i in range(0, len(data), 16))
write(
    "DemoSongData.cpp",
    "// Generated from assets/demo/Gridline.gridline.json by android/gridline/gen.py: do not edit.\n"
    "#include <string_view>\n\nnamespace gl {\nnamespace {\nconst unsigned char kDemoJson[] = {\n"
    + "\n".join(lines)
    + "0x00};\n}  // namespace\nstd::string_view demoSongJson();\n"
    f"std::string_view demoSongJson() {{ return std::string_view(reinterpret_cast<const char*>(kDemoJson), {len(data)}); }}\n"
    "}  // namespace gl\n",
)

# The interface icons (gl::icons::embeddedSvgs).
svgs = sorted((src / "assets/icons/ui").glob("*.svg"))
body = ""
for f in svgs:
    text = f.read_text(encoding="utf-8")
    if ')SVG"' in text:
        raise SystemExit(f"{f}: contains the raw-string delimiter")
    body += f'    {{"{f.stem}", R"SVG({text})SVG"}},\n'
write(
    "IconData.cpp",
    "// Generated from assets/icons/ui/*.svg by android/gridline/gen.py: do not edit.\n"
    '#include "IconAtlas.h"\n\nnamespace gl::icons {\nnamespace {\nconst SvgSource kSvgs[] = {\n'
    + body
    + "};\n}  // namespace\nconst SvgSource* embeddedSvgs(int* count) {\n"
    f"  if (count) *count = {len(svgs)};\n  return kSvgs;\n}}\n}}  // namespace gl::icons\n",
)

# The plugin wordmarks (gl::icons::wordmark::embedded).
svgs = sorted((src / "assets/wordmarks").glob("*.svg"))
body = ""
for f in svgs:
    key = f.stem[1:] if f.stem.startswith("_") else "gl." + f.stem
    text = f.read_text(encoding="utf-8")
    if ')SVG"' in text:
        raise SystemExit(f"{f}: contains the raw-string delimiter")
    body += f'    {{"{key}", R"SVG({text})SVG"}},\n'
write(
    "WordmarkData.cpp",
    "// Generated from assets/wordmarks/*.svg by android/gridline/gen.py: do not edit.\n"
    '#include "Wordmark.h"\n\nnamespace gl::icons::wordmark {\nnamespace {\nconst Source kSvgs[] = {\n'
    + body
    + "};\n}  // namespace\nconst Source* embedded(int* count) {\n"
    f"  if (count) *count = {len(svgs)};\n  return kSvgs;\n}}\n}}  // namespace gl::icons::wordmark\n",
)

# The MCP scripting reference (docs/scripting.md in raw-string pieces).
doc = (src / "docs/scripting.md").read_text(encoding="utf-8")
pieces = "      ".join(f'R"GLDOC({doc[i:i + 8000]})GLDOC"\n' for i in range(0, len(doc), 8000))
write(
    "McpDocs.cpp",
    "// Generated from docs/scripting.md by android/gridline/gen.py. Do not edit.\n"
    "namespace gl::mcp {\nconst char* scriptingReferenceText() {\n  return " + pieces +
    ";\n}\n}  // namespace gl::mcp\n",
)

# GridlineVersion.h from cmake/Version.h.in.
version = "0.7.9"
text = (src / "cmake/Version.h.in").read_text(encoding="utf-8")
for key, value in {
    "GRIDLINE_VERSION_FULL": version,
    "GRIDLINE_VERSION_NUMERIC": version,
    "GRIDLINE_VERSION_PRE": "",
    "PROJECT_VERSION_MAJOR": version.split(".")[0],
    "PROJECT_VERSION_MINOR": version.split(".")[1],
    "PROJECT_VERSION_PATCH": version.split(".")[2],
    "GRIDLINE_BUILD_ID": "",
}.items():
    text = text.replace("@" + key + "@", value)
write("GridlineVersion.h", text)
