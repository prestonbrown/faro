#!/usr/bin/env bash
# Builds dist/faro-x86_64-linux.tar.gz and dist/faro_<version>_amd64.deb from a
# release build. Run from the repository root.
set -euo pipefail

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
cargo build --locked --release --workspace
rm -rf dist && mkdir -p dist

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# Tarball: the binary plus the files a user needs to read.
mkdir -p "$stage/faro"
mkdir -p "$stage/faro/docs"
cp target/release/faro target/release/faro-settings README.md LICENSE THIRD-PARTY-LICENSES.md packaging/faro.1 packaging/faro-settings.1 "$stage/faro/"
cp -r docs/MANUAL.md docs/screenshots "$stage/faro/docs/"
tar -C "$stage" -czf dist/faro-x86_64-linux.tar.gz faro

# Debian package.
deb="$stage/deb"
install -Dm755 target/release/faro "$deb/usr/bin/faro"
install -Dm755 target/release/faro-settings "$deb/usr/bin/faro-settings"
install -Dm644 packaging/io.github.prestonbrown.Faro.svg "$deb/usr/share/icons/hicolor/scalable/apps/io.github.prestonbrown.Faro.svg"
install -Dm644 packaging/io.github.prestonbrown.Faro.desktop "$deb/usr/share/applications/io.github.prestonbrown.Faro.desktop"
install -Dm644 packaging/io.github.prestonbrown.Faro.metainfo.xml "$deb/usr/share/metainfo/io.github.prestonbrown.Faro.metainfo.xml"
install -Dm644 README.md "$deb/usr/share/doc/faro/README.md"
install -Dm644 docs/MANUAL.md "$deb/usr/share/doc/faro/docs/MANUAL.md"
cp -r docs/screenshots "$deb/usr/share/doc/faro/docs/"
for page in faro faro-settings; do
  install -d "$deb/usr/share/man/man1"
  gzip -9n < "packaging/$page.1" > "$deb/usr/share/man/man1/$page.1.gz"
done
install -Dm644 LICENSE "$deb/usr/share/doc/faro/copyright"
gzip -9n < THIRD-PARTY-LICENSES.md > "$deb/usr/share/doc/faro/THIRD-PARTY-LICENSES.md.gz"
chmod 644 "$deb/usr/share/doc/faro/THIRD-PARTY-LICENSES.md.gz"
install -Dm644 packaging/faro-autostart.desktop "$deb/etc/xdg/autostart/faro.desktop"
install -Dm644 packaging/system76-scheduler.kdl "$deb/usr/share/system76-scheduler/process-scheduler/faro.kdl"
mkdir -p "$deb/DEBIAN"
install -m755 packaging/postinst packaging/postrm "$deb/DEBIAN/"
echo /etc/xdg/autostart/faro.desktop > "$deb/DEBIAN/conffiles"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: faro
Version: $version
Section: x11
Priority: optional
Architecture: amd64
Depends: libc6 (>= 2.35), libxkbcommon0, libwayland-client0, procps
Recommends: libvulkan1 | libegl1, libnotify-bin
Maintainer: Preston Brown <pbrown@brown-house.net>
Homepage: https://github.com/prestonbrown/faro
Description: Alt+Tab window switcher for COSMIC with window previews
 Faro shows a preview of each open window and has six layouts: grid,
 icons, strip, list, carousel and fan. Typing filters the list. Faro uses the
 COSMIC theme colors and fonts.
CONTROL
dpkg-deb --root-owner-group --build "$deb" "dist/faro_${version}_amd64.deb" >/dev/null

ls -l dist
