#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "The Opal iOS build requires macOS and Xcode 27." >&2
  exit 1
fi
for tool in python3 git rustup cargo rg xcodegen xcodebuild; do
  command -v "$tool" >/dev/null || { echo "Missing build tool: $tool" >&2; exit 1; }
done
xcodebuild -version | grep -E '^Xcode 27(\.|$)' >/dev/null || { echo 'Select Xcode 27 with xcode-select.' >&2; exit 1; }

python3 Scripts/test-bootstrap.py
python3 Scripts/bootstrap.py

export RUSTUP_TOOLCHAIN=1.95.0
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal
rustup target add --toolchain "$RUSTUP_TOOLCHAIN" aarch64-apple-ios aarch64-apple-ios-sim
bash Scripts/build-glide-pairing.sh

xcodegen generate --spec project.yml

# 1. Build OpalSideload (Free Apple ID + Sideloadly / AltStore / SideStore + LocalDevVPN)
xcodebuild -resolvePackageDependencies -project OpalIOS.xcodeproj -scheme OpalSideload
xcodebuild -project OpalIOS.xcodeproj -scheme OpalSideload \
  -skipMacroValidation \
  -configuration Release -destination 'generic/platform=iOS' \
  -derivedDataPath .build/DerivedDataSideload CODE_SIGNING_ALLOWED=NO build

# 2. Build OpalFull (Paid Apple Developer Program / Xcode with embedded OpalTunnel VPN)
xcodebuild -project OpalIOS.xcodeproj -scheme OpalFull \
  -skipMacroValidation \
  -configuration Release -destination 'generic/platform=iOS' \
  -derivedDataPath .build/DerivedDataFull CODE_SIGNING_ALLOWED=NO build

python3 Scripts/package-unsigned.py

swift test
swift test --package-path Runtime
