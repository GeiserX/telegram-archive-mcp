#!/usr/bin/env bash
# Usage: pack.sh <os> <arch> <binary>
#
# Writes dist/telegram-archive-mcp_<version>_<os>_<arch>.tar.gz (.zip on
# Windows) with the binary, the license and the README at its root.
# postinstall.js downloads the archive by that name and takes the binary out.
set -euo pipefail

os=$1 arch=$2 binary=$3
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
name="telegram-archive-mcp_${version}_${os}_${arch}"

mkdir -p dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp "$binary" LICENSE README.md "$stage"
if [ "$os" = windows ]; then
  (cd "$stage" && 7z a -tzip -bso0 archive.zip ./*)
  mv "$stage/archive.zip" "dist/$name.zip"
else
  chmod 755 "$stage/$(basename "$binary")"
  tar -czf "dist/$name.tar.gz" -C "$stage" .
fi
ls -l dist
