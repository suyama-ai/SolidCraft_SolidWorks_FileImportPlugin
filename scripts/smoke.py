#!/usr/bin/env python3
"""Exercise both entries and the folder grant through the real host's plugin test runner."""
import argparse
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import zipfile
import zlib

XML = b"""<manifest>
  <swFile id="assembly" swPath="X:/original/Sample.SLDASM"/>
  <swFile id="body" swPath="X:/original/Model.SLDPRT"/>
  <swModel id="root" swFileRef="assembly" swConfigurationName="Default">
    <swReference swModelRef="part" swName="Model" swReferenceNumber="1"/>
  </swModel>
  <swModel id="part" swFileRef="body" swConfigurationName="Default"
           swConfigurationId="1" swBoundingBox="0 0 0 .01 .02 .03"/>
  <swConfiguration swName="Default" swMostRecentConfiguration="YES" swModelRef="root"/>
</manifest>"""


def make_assembly() -> bytes:
    name = b"swXmlContents/COMPINSTANCETREE"
    compressor = zlib.compressobj(wbits=-15)
    compressed = compressor.compress(XML) + compressor.flush()
    encoded = bytes(((byte >> 4) | (byte << 4)) & 255 for byte in name)
    return (
        bytes.fromhex("140006000800") + b"\0" * 4
        + struct.pack("<4I", zlib.crc32(XML), len(compressed), len(XML), len(name))
        + encoded + compressed
    )


def write_case(tests: Path, name: str, **case) -> None:
    (tests / f"{name}.json").write_text(json.dumps(case), encoding="utf-8")


def smoke(cli: Path, package: Path) -> None:
    cli = cli.resolve(strict=True)
    package = package.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="solidworks-plugin-smoke-") as scratch:
        root = Path(scratch)
        with zipfile.ZipFile(package) as archive:
            manifest = json.loads(archive.read("plugin.json"))
            folder = root / manifest["id"]
            folder.mkdir()
            for name in ("plugin.json", manifest["runtime"]["module"]):
                (folder / name).write_bytes(archive.read(name))
        limits = root / "limits.json"
        limits.write_text(
            json.dumps({"max_fuel": manifest["runtime"]["limits"]["fuel"]}), encoding="utf-8"
        )
        host = [str(cli), "--plugin-limits", str(limits), "plugin"]
        subprocess.run([*host, "check", str(package)], cwd=root, check=True)
        tests = folder / "tests"
        tests.mkdir()
        (tests / "malformed.sldprt").write_text("Synthetic malformed input", encoding="utf-8")
        (tests / "missing-reference.sldasm").write_bytes(make_assembly())
        write_case(tests, "malformed-part", entry="part", file="malformed.sldprt",
                   expect={"error": "invalid_input"})
        write_case(tests, "missing-sibling", entry="assembly", file="missing-reference.sldasm",
                   expect={"error": "invalid_input", "message": "missing referenced part Model.SLDPRT"})
        write_case(tests, "folder-denied", entry="assembly", file="missing-reference.sldasm",
                   grants={"input_folder": False, "memory_mib": manifest["runtime"]["limits"]["memory_mib"]},
                   expect={"error": "permission_denied"})
        subprocess.run([*host, "test", str(folder), "--require-cases", "--json"], cwd=root, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    smoke(args.cli, args.package)
