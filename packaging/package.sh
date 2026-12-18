#!/usr/bin/env bash
# Builds dist/faro-x86_64-linux.tar.gz and dist/faro_<version>_amd64.deb from a
# release build. Run from the repository root.
set -euo pipefail

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --locked --release
rm -rf dist && mkdir -p dist

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# Tarball: the binary plus the files a user needs to read.
mkdir -p "$stage/faro"
cp target/release/faro README.md LICENSE "$stage/faro/"
tar -C "$stage" -czf dist/faro-x86_64-linux.tar.gz faro

# Debian package.
deb="$stage/deb"
install -Dm755 target/release/faro "$deb/usr/bin/faro"
install -Dm644 README.md "$deb/usr/share/doc/faro/README.md"
install -Dm644 LICENSE "$deb/usr/share/doc/faro/copyright"
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: faro
Version: $version
Section: x11
Priority: optional
Architecture: amd64
Depends: libc6 (>= 2.35), libxkbcommon0, libwayland-client0
Recommends: libvulkan1 | libegl1
Maintainer: Preston Brown <pbrown@brown-house.net>
Homepage: https://github.com/prestonbrown/faro
Description: window switcher for COSMIC that deals your windows like cards
 Hold Alt and flick through live previews of every window in one of six
 layouts (grid, icons, strip, list, 3D carousel, card fan). Search as you
 type, follows the COSMIC theme, renders on the GPU.
CONTROL
dpkg-deb --root-owner-group --build "$deb" "dist/faro_${version}_amd64.deb" >/dev/null

ls -l dist
