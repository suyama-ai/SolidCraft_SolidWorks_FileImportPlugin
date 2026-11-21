#!/usr/bin/env python3
"""Build an installable ZIP from the checked manifest and Wasm component."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parents[1]
COMPONENT_HEADER = bytes.fromhex("0061736d0d000100")


def package(component: Path, output: Path) -> None:
    manifest_bytes = (ROOT / "plugin.json").read_bytes()
    manifest = json.loads(manifest_bytes)
    module_name = manifest["runtime"]["module"]
    data = component.read_bytes()
    if not data.startswith(COMPONENT_HEADER):
        raise ValueError("expected a Wasm component (run wasm-tools component new first)")
    entries = {
        "plugin.json": manifest_bytes,
        module_name: data,
        "LICENSE-APACHE": (ROOT / "LICENSE-APACHE").read_bytes(),
        "LICENSE-MIT": (ROOT / "LICENSE-MIT").read_bytes(),
        "THIRD-PARTY-NOTICES.md": (ROOT / "THIRD-PARTY-NOTICES.md").read_bytes(),
    }
    for directory in sorted((ROOT / "vendor").iterdir()):
        for license_file in sorted(directory.glob("LICENSE*")):
            if license_file.is_file():
                entries[f"licenses/{directory.name}/{license_file.name}"] = license_file.read_bytes()
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, payload in sorted(entries.items()):
            entry = zipfile.ZipInfo(name, date_time=(2020, 1, 1, 0, 0, 0))
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, payload, compresslevel=9)
    with zipfile.ZipFile(output) as archive:
        if archive.testzip() is not None or set(archive.namelist()) != set(entries):
            raise ValueError("package ZIP verification failed")
    print(f"{hashlib.sha256(output.read_bytes()).hexdigest()}  {output.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("component", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    package(args.component, args.output)
