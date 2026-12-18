#!/bin/sh
# Check that a tag can be released: it is v<major>.<minor>.<patch>[-pre], gm's version in
# crates/gm/Cargo.toml is that version, and CHANGELOG.md has its section. Prints the version.
#   scripts/release/check-tag.sh v0.2.0
set -eu
tag=$1
version=${tag#v}
fail() { echo "::error::$1" >&2; exit 1; }
echo "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || fail "tag $tag isn't v<major>.<minor>.<patch>"
manifest=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/gm/Cargo.toml | head -n 1)
[ "$manifest" = "$version" ] || fail "tag $tag, but crates/gm/Cargo.toml says $manifest: cut releases with \`gm changelog release\`, which sets both"
here=$(dirname "$0")
[ -n "$("$here/notes.sh" "$version")" ] || fail "CHANGELOG.md has no section for $version"
echo "$version"
