"""Check the CI package against its build inputs before upload."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import zipfile


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_sfo(data):
    magic, _, keys, values, count = struct.unpack_from("<4s4I", data)
    if magic != b"\0PSF":
        raise ValueError("Invalid SFO header")
    fields = {}
    for i in range(count):
        key, fmt, size, _, offset = struct.unpack_from("<HHIII", data, 20 + 16 * i)
        if fmt == 0x204:
            name = data[keys + key:].split(b"\0", 1)[0].decode()
            fields[name] = data[values + offset:values + offset + size].rstrip(b"\0").decode()
    return fields


def verify(vpk, work, build):
    expected = {"TITLE_ID": "PAL3V0002", "TITLE": "OpenPAL3 Vita Beta",
                "APP_VER": f"{build // 100:02}.{build % 100:02}"}
    with zipfile.ZipFile(vpk) as package:
        if sorted(package.namelist()) != ["eboot.bin", "sce_sys/param.sfo"]:
            raise ValueError("Unexpected VPK contents")
        for entry in package.namelist():
            content = package.read(entry)  # also validates CRC
            if not content or content != (work / Path(entry).name).read_bytes():
                raise ValueError(f"Mismatched or empty {entry}")
        fields = read_sfo(package.read("sce_sys/param.sfo"))
        for key, value in expected.items():
            if fields.get(key) != value:
                raise ValueError(f"Invalid {key}, expected {value}")
    return expected["APP_VER"]


def main():
    vpk, work = map(Path, sys.argv[1:])
    build = int(os.environ["OPENPAL3_VITA_BETA_BUILD"])
    version = verify(vpk, work, build)
    digest = sha(vpk)
    patches = ["protosept", "libffi", "xxhash", "imgui-platform"]
    manifest = {
        "build": build, "appVersion": version, "titleId": "PAL3V0002",
        "sourceCommit": os.environ["GITHUB_SHA"],
        "protoseptCommit": subprocess.check_output(
            ["git", "-C", "radiance/protosept", "rev-parse", "HEAD"], text=True).strip(),
        "rust": subprocess.check_output(["rustc", "-V"], text=True).strip(),
        "cargoLockSha256": sha(Path("Cargo.lock")),
        "patchesSha256": {p.name: sha(p) for p in (Path(f"tools/vita-{n}.patch") for n in patches)},
        "vpk": vpk.name, "vpkSha256": digest,
        "debugElfSha256": sha(work / "yaobow.elf"),
    }
    (vpk.parent / "SHA256SUMS.txt").write_text(f"{digest}  {vpk.name}\n")
    (vpk.parent / "build-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(json.dumps(manifest, indent=2))


if __name__ == "__main__":
    main()
