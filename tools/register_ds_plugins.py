#!/usr/bin/env python3
"""Register every crates/ds-* plugin crate in Cargo.toml and src/plugins/builtin.rs (idempotent)."""
import pathlib, re

root = pathlib.Path(__file__).resolve().parent.parent
crates = sorted(p.name for p in (root / "crates").glob("ds-*") if (p / "src/lib.rs").exists())
crates = [c for c in crates if c not in {"ds-dsp", "ds-kit"}]
cargo = root / "Cargo.toml"
text = cargo.read_text()
for c in crates:
    line = f'{c} = {{ path = "crates/{c}", features = ["linked", "embed"] }}'
    if c not in text:
        text = text.replace(
            '[patch.crates-io]',
            line + "\n\n[patch.crates-io]",
        )
cargo.write_text(text)

builtin = root / "src/plugins/builtin.rs"
b = builtin.read_text()
start = b.index("const ENTRIES")
end = b.index("];", start)
block = b[start:end]
missing = [c.replace("-", "_") for c in crates if f"    {c.replace('-', '_')},\n" not in block]
if missing:
    b = b[:start] + block.rstrip("\n") + "\n" + "".join(f"    {m},\n" for m in missing) + b[end:]
    builtin.write_text(b)
print("registered:", ", ".join(crates))
