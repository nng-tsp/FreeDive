#!/usr/bin/env bash
# Build FreeDive-<version>-amd64.deb using pure ar + tar (no dpkg-deb required).
# Works on Arch/CachyOS, Ubuntu, Debian, Fedora, and GitHub Actions.
#
#   clients/linux/packaging/build-deb.sh [--appdir <path>] [--version <ver>] [--out <dir>] [--no-pipewire]
#
# Output: .scratch/packages/FreeDive-<version>-amd64.deb
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
APPDIR=""
VERSION=""
OUT="$ROOT/.scratch/packages"
BUILD_FLAGS=()

while [ $# -gt 0 ]; do
  case "$1" in
    --appdir)
      APPDIR="$2"
      shift 2
      ;;
    --version)
      VERSION="$2"
      shift 2
      ;;
    --out)
      OUT="$2"
      shift 2
      ;;
    --no-pipewire)
      BUILD_FLAGS+=(--no-pipewire)
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--appdir <path>] [--version <ver>] [--out <dir>] [--no-pipewire]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

if [ -z "$VERSION" ]; then
  VERSION=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/clients/Cargo.toml" | head -n 1)
fi
if [ -z "$VERSION" ]; then
  echo "error: could not determine version from clients/Cargo.toml" >&2
  exit 1
fi

if [ -z "$APPDIR" ]; then
  DEFAULT_APPDIR="$ROOT/.scratch/appimage/FreeDive.AppDir"
  if [ -d "$DEFAULT_APPDIR/usr/bin" ] && [ -d "$DEFAULT_APPDIR/python" ]; then
    APPDIR="$DEFAULT_APPDIR"
  else
    echo "No --appdir provided; building AppDir via build-appimage.sh..."
    "$ROOT/clients/linux/packaging/build-appimage.sh" "${BUILD_FLAGS[@]}"
    APPDIR="$DEFAULT_APPDIR"
  fi
fi

if [ ! -d "$APPDIR/usr/bin" ] || [ ! -d "$APPDIR/python" ]; then
  echo "error: invalid AppDir at $APPDIR (expected usr/bin/ and python/)" >&2
  exit 1
fi

for cmd in ar tar gzip; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found in PATH" >&2
    exit 1
  fi
done

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/freedive-deb.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT

DATA="$STAGE/data"
CTRL="$STAGE/control"
mkdir -p \
  "$DATA/opt/freedive" \
  "$DATA/usr/bin" \
  "$DATA/usr/share/applications" \
  "$DATA/usr/share/icons/hicolor/scalable/apps" \
  "$CTRL"

# Copy AppDir payload into /opt/freedive preserving symlinks and permissions.
cp -a "$APPDIR/." "$DATA/opt/freedive/"
rm -f "$DATA/opt/freedive/.DirIcon"
ln -sfn usr/bin "$DATA/opt/freedive/bin"

if [ -d "$ROOT/assets" ] && [ ! -e "$DATA/opt/freedive/assets" ]; then
  cp -a "$ROOT/assets" "$DATA/opt/freedive/assets"
fi

# Launcher wrapper in /usr/bin/freedive
cat >"$DATA/usr/bin/freedive" <<'EOF'
#!/bin/sh
exec /opt/freedive/AppRun "$@"
EOF
chmod 0755 "$DATA/usr/bin/freedive"

# Desktop entry & scalable icon
install -m 0644 "$ROOT/clients/linux/packaging/freedive.desktop" \
  "$DATA/usr/share/applications/freedive.desktop"
install -m 0644 "$ROOT/clients/linux/packaging/freedive.svg" \
  "$DATA/usr/share/icons/hicolor/scalable/apps/freedive.svg"
if [ -f "$ROOT/clients/linux/packaging/io.github.nng_tsp.FreeDive.metainfo.xml" ]; then
  mkdir -p "$DATA/usr/share/metainfo"
  install -m 0644 "$ROOT/clients/linux/packaging/io.github.nng_tsp.FreeDive.metainfo.xml" \
    "$DATA/usr/share/metainfo/io.github.nng_tsp.FreeDive.metainfo.xml"
fi

INSTALLED_SIZE=$(du -sk "$DATA" | awk '{print $1}')

cat >"$CTRL/control" <<EOF
Package: freedive
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_SIZE}
Maintainer: FreeDive Contributors <maintainers@freedive.local>
Depends: libc6 (>= 2.31), libpipewire-0.3-0t64 | libpipewire-0.3-0
Recommends: xdg-desktop-portal, pipewire
Homepage: https://github.com/nng-tsp/FreeDive
Description: Voice-controlled Linux desktop assistant
 FreeDive is a voice-controlled desktop assistant supporting Wayland
 (Niri, Hyprland, Sway, KDE, GNOME) and X11 with local speech recognition,
 click-through screen annotations, and a floating HUD.
EOF

cat >"$CTRL/postinst" <<'EOF'
#!/bin/sh
set -e
if [ -d /etc/apt/sources.list.d ] && [ ! -f /etc/apt/sources.list.d/freedive.list ]; then
  printf 'deb [trusted=yes] https://nng-tsp.github.io/FreeDive/apt ./\n' > /etc/apt/sources.list.d/freedive.list || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
EOF
chmod 0755 "$CTRL/postinst"

cat >"$CTRL/postrm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "purge" ]; then
  rm -f /etc/apt/sources.list.d/freedive.list || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
exit 0
EOF
chmod 0755 "$CTRL/postrm"

printf '2.0\n' >"$STAGE/debian-binary"
(cd "$CTRL" && tar --owner=0 --group=0 -czf "$STAGE/control.tar.gz" ./control ./postinst ./postrm)
(cd "$DATA" && tar --owner=0 --group=0 -czf "$STAGE/data.tar.gz" .)

mkdir -p "$OUT"
DEB_PATH="$OUT/FreeDive-${VERSION}-amd64.deb"
rm -f "$DEB_PATH"
(cd "$STAGE" && ar rcs "$DEB_PATH" debian-binary control.tar.gz data.tar.gz)

sha256sum "$DEB_PATH"
echo "built $DEB_PATH"
