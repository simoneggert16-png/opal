#!/usr/bin/env python3
"""Package compiled Opal iOS .app bundles into unsigned .ipa archives + SHA256SUMS."""
import hashlib
import stat
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
variants = [
    (
        root / ".build/DerivedDataSideload/Build/Products/Release-iphoneos/Opal.app",
        root / ".build/opal-ios-sideloadly-unsigned.ipa",
    ),
    (
        root / ".build/DerivedDataFull/Build/Products/Release-iphoneos/Opal.app",
        root / ".build/opal-ios-full-unsigned.ipa",
    ),
]

checksums = []
for app, output in variants:
    if not app.is_dir() or not (app / "Opal").is_file():
        raise SystemExit(f"Compiled Opal.app not found at {app}; run the macOS build first.")
    for binary in [app / "Opal", *app.glob("*.dylib")]:
        data = binary.read_bytes()
        if b"AVConference.framework/" in data or b"DHAVConferenceReceiver" in data:
            raise SystemExit(f"Unexpected private AVConference receiver in {binary.name}")
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(app.rglob("*")):
            name = "Payload/Opal.app/" + path.relative_to(app).as_posix()
            if path.is_symlink():
                info = zipfile.ZipInfo(name)
                info.create_system = 3
                info.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(info, str(path.readlink()))
            elif path.is_file():
                archive.write(path, name)
    digest = hashlib.sha256(output.read_bytes()).hexdigest()
    checksums.append(f"{digest}  {output.name}")
    print(f"Unsigned archive created: {output.name} ({output.stat().st_size} bytes)")

sums_file = root / ".build/SHA256SUMS.txt"
sums_file.write_text("\n".join(checksums) + "\n", encoding="utf-8")
print(f"Wrote {sums_file.name}")
