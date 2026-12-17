#!/usr/bin/env python3
"""Guard: every DS plugin must declare as many CONTROLS as SETTINGS, inside its panel."""
import pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
bad = []
for crate in sorted((root / "crates").glob("ds-*")):
    f = crate / "src/lib.rs"
    if not f.exists() or crate.name in {"ds-dsp", "ds-kit", "ds-trim"}:
        continue
    s = f.read_text()

    # 参数/控件数量：在各自的数组块里数条目，兼容 `[Setting; 12]` 与 `[Setting; PARAMS]`。
    def block_count(name, item):
        i = s.find(f"const {name}:")
        if i < 0:
            return None
        j = s.find("];", i)
        pat = r"\bControl\s*::" if item == "Control" else r"\bSetting\s*\{"
        return len(re.findall(pat, s[i:j]))

    n_set = block_count("SETTINGS", "Setting")
    n_ctl = block_count("CONTROLS", "Control")
    if not n_set or not n_ctl:
        bad.append((crate.name, "missing SETTINGS/CONTROLS"))
        continue
    # 推子/动态生成的控件（`from_fn`）数量在运行时才定，不做严格相等检查。
    if n_set != n_ctl and "Fader" not in s and "from_fn" not in s:
        bad.append((crate.name, f"settings {n_set} vs controls {n_ctl}"))

    # 旋钮要落在页面内；自绘面板（backdrop）不再要求落在卡片里。
    size = re.search(r"size: \((\d+), (\d+)\)", s)
    own_backdrop = "backdrop: Some(" in s
    cards = [tuple(map(float, m)) for m in re.findall(r"Card \{ x0: ([-\d.]+), x1: ([-\d.]+), y0: ([-\d.]+), y1: ([-\d.]+)", s)]
    for cx, cy, r in re.findall(r"Knob \{[^}]*cx: ([-\d.]+), cy: ([-\d.]+), r: ([-\d.]+)", s):
        cx, cy, r = float(cx), float(cy), float(r)
        if size and not (0.0 <= cx - r and cx + r <= float(size.group(1))):
            bad.append((crate.name, f"knob at {cx} outside width {size.group(1)}"))
        if cards and not own_backdrop and not any(c[0] <= cx <= c[1] and c[2] <= cy <= c[3] for c in cards):
            bad.append((crate.name, f"knob at ({cx},{cy}) outside every card"))
print("DS plugin check:", "OK" if not bad else "FAILED")
for name, why in bad:
    print(" ", name, "->", why)
sys.exit(1 if bad else 0)
