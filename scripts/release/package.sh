#!/bin/sh
# Package a release build of gm and gittem for one target into dist/:
# gittem-<version>-<target>.tar.gz, and its SHA-256 in a .sha256 file beside it.
#   scripts/release/package.sh aarch64-apple-darwin 0.2.0
set -eu
target=$1
version=${2#v}
bin=${CARGO_TARGET_DIR:-target}/$target/release
name="gittem-$version-$target"
mkdir -p dist
stage=$(mktemp -d)
mkdir "$stage/$name"
cp "$bin/gm" "$bin/gittem" "$stage/$name/"
cp LICENSE README.md CHANGELOG.md "$stage/$name/"
tar -C "$stage" -czf "dist/$name.tar.gz" "$name"
rm -rf "$stage"
cd dist
if command -v sha256sum >/dev/null 2>&1; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi > "$name.tar.gz.sha256"
echo "dist/$name.tar.gz"
