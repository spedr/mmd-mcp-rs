#!/usr/bin/env bash
# Builds the zip that a release offers, and prints its path.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
name="mmd-mcp-rs-$version-windows-x64"
dist=target/dist

cargo build --release --locked
rm -rf "$dist"
mkdir -p "$dist/$name"
cargo about generate --locked --fail about.hbs --output-file "$dist/$name/THIRD-PARTY-LICENSES.txt"
cp target/release/{mmd-mcp-rs.exe,mmd_bridge.dll} LICENSE README.md README.ja.md "$dist/$name"
# Git Bash has no zip, but the tar of Windows writes them.
(cd "$dist" && "$SYSTEMROOT/System32/tar.exe" -a -cf "$name.zip" "$name")
echo "$dist/$name.zip"
