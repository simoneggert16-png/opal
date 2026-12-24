#!/bin/bash
# Exercise the production dispatcher with a simulated clock and app service.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/src"
cp Tests/LaunchWorker/worker.rs "$tmp/src/lib.rs"
cp Patches/quick-launch.rs "$tmp/src/"
cat > "$tmp/Cargo.toml" <<'EOF'
[package]
name = "launch-check"
version = "0.1.0"
edition = "2024"
[dependencies]
tokio = { version = "1.53.1", features = ["sync", "rt", "time", "macros", "test-util"] }
EOF
# Both cases exercise the single process-wide session owner.
cargo test --manifest-path "$tmp/Cargo.toml" -- --test-threads=1
