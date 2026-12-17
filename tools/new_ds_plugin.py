#!/usr/bin/env python3
"""Scaffold a DS Studio plugin crate (crates/ds-<slug>) from the DS Drive template.

Usage: python3 tools/new_ds_plugin.py <slug> "<Display Name>" "<CLAP id suffix>"
Then register it in Cargo.toml and src/plugins/builtin.rs (the script prints the lines).
"""
import pathlib, sys

slug, name, clap = sys.argv[1], sys.argv[2], sys.argv[3]
root = pathlib.Path(__file__).resolve().parent.parent
tmpl = (root / "crates/ds-drive/src/lib.rs").read_text()
kind = "".join(p.capitalize() for p in slug.split("-")) + "Kind"
alias = "".join(p.capitalize() for p in slug.split("-"))
body = (
    tmpl.replace("DS Drive", name)
    .replace("org.openstudio.ds-drive", f"org.openstudio.{clap}")
    .replace("DsDriveKind", kind)
    .replace("DsDrive", alias)
    .replace("*b\"DSStudioDrive000\"", "*b\"" + (slug[:16]).ljust(16, "0") + "\"")
)
d = root / f"crates/ds-{slug}"
(d / "src").mkdir(parents=True, exist_ok=True)
(d / "src/lib.rs").write_text(body)
manifest = (root / "crates/ds-drive/Cargo.toml").read_text().replace('name = "ds-drive"', f'name = "ds-{slug}"')
(d / "Cargo.toml").write_text(manifest)
ident = f"ds_{slug.replace('-', '_')}"
print(f"created crates/ds-{slug}")
print(f'add to Cargo.toml:  ds-{slug} = {{ path = "crates/ds-{slug}", features = ["linked", "embed"] }}')
print(f"add to builtin.rs:  {ident},")
