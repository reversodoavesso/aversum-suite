#!/usr/bin/env bash
# Builds a Debian package of suitefiles from this tree, for the machine it runs on (amd64 or arm64).
# Usage: packaging/linux/build-deb.sh
# Output: target/linux-deb/suitefiles_<version>_<amd64|arm64>.deb
set -euo pipefail

ROOT="$(cd "$(dirname "$(readlink -f "$0")")/../.." && pwd)"
cd "$ROOT"

VER="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
# Debian versions order a pre-release before the final release with '~' (1.3.0~beta.1 < 1.3.0).
DEBVER="${VER/-/\~}"
# The package is for the machine that builds it: cargo builds for the host (issue 3943: arm64 too).
DEBARCH="$(dpkg --print-architecture)"

cargo build --release --locked -p rf-app --bin suitefiles

OUT_DIR="$ROOT/target/linux-deb"
STAGE="$OUT_DIR/suitefiles_${DEBVER}_${DEBARCH}"
rm -rf "$STAGE"
mkdir -p "$STAGE/DEBIAN" \
         "$STAGE/usr/bin" \
         "$STAGE/usr/share/applications" \
         "$STAGE/usr/share/icons/hicolor/256x256/apps" \
         "$STAGE/usr/share/icons/hicolor/scalable/apps" \
         "$STAGE/usr/share/doc/suitefiles"

install -m 755 target/release/suitefiles "$STAGE/usr/bin/suitefiles"
install -m 644 packaging/linux/suitefiles.desktop "$STAGE/usr/share/applications/suitefiles.desktop"
install -m 644 crates/rf-app/assets/suitefiles.png "$STAGE/usr/share/icons/hicolor/256x256/apps/suitefiles.png"
install -m 644 crates/rf-app/assets/suitefiles.svg "$STAGE/usr/share/icons/hicolor/scalable/apps/suitefiles.svg"
install -m 644 packaging/linux/copyright "$STAGE/usr/share/doc/suitefiles/copyright"

SIZE="$(du -sk "$STAGE/usr" | cut -f1)"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: suitefiles
Version: ${DEBVER}
Architecture: ${DEBARCH}
Maintainer: Moses Olabhele Esangbedo <mesangbedo@gmail.com>
Installed-Size: ${SIZE}
Depends: libc6, libgcc-s1, libxcb1, libxau6, libxdmcp6, libxcb-xkb1, libxkbcommon0, libxkbcommon-x11-0, libbsd0, libmd0, libvulkan1, mesa-vulkan-drivers | vulkan-icd, libwayland-client0, libwayland-egl1, libegl1, fontconfig, fonts-dejavu-core | fonts-noto-core | fonts-liberation2 | fonts-liberation
Recommends: libglib2.0-bin, xdg-utils, gvfs-backends
Section: utils
Priority: optional
Homepage: https://github.com/gelenmedya/rustyfiles
Description: A file manager that never waits on the disk
  Tabs, dual panes, archives that open like folders and a preview on Space.
  Written from scratch in Rust, for Windows and macOS; Linux port in progress.
EOF

dpkg-deb --root-owner-group --build "$STAGE" "$OUT_DIR/suitefiles_${DEBVER}_${DEBARCH}.deb"
echo "Built $OUT_DIR/suitefiles_${DEBVER}_${DEBARCH}.deb"
