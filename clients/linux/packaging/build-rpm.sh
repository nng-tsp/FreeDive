#!/usr/bin/env bash
# Build FreeDive-<version>-1.x86_64.rpm using rpmbuild and freedive.spec.
#
#   clients/linux/packaging/build-rpm.sh [--appdir <path>] [--version <ver>] [--out <dir>] [--no-pipewire]
#
# Output: .scratch/packages/FreeDive-<version>-1.x86_64.rpm
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
PKG_DIR="$ROOT/clients/linux/packaging"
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

if ! command -v rpmbuild >/dev/null 2>&1; then
  echo "error: rpmbuild not found in PATH (install rpm-build / rpm-tools)" >&2
  exit 1
fi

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
    "$PKG_DIR/build-appimage.sh" "${BUILD_FLAGS[@]}"
    APPDIR="$DEFAULT_APPDIR"
  fi
fi

APPDIR=$(cd "$APPDIR" && pwd)
if [ ! -d "$APPDIR/usr/bin" ] || [ ! -d "$APPDIR/python" ]; then
  echo "error: invalid AppDir at $APPDIR (expected usr/bin/ and python/)" >&2
  exit 1
fi

TOPDIR=$(mktemp -d "${TMPDIR:-/tmp}/freedive-rpm.XXXXXX")
trap 'rm -rf "$TOPDIR"' EXIT
mkdir -p "$TOPDIR"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}

rpmbuild -bb \
  --define "_topdir $TOPDIR" \
  --define "_version $VERSION" \
  --define "_appdir $APPDIR" \
  --define "_packaging_dir $PKG_DIR" \
  --define "_assets_dir $ROOT/assets" \
  "$PKG_DIR/freedive.spec"

BUILT_RPM=$(find "$TOPDIR/RPMS" -name '*.rpm' -type f | head -n 1)
if [ -z "$BUILT_RPM" ]; then
  echo "error: rpmbuild did not produce an .rpm file" >&2
  exit 1
fi

mkdir -p "$OUT"
RPM_PATH="$OUT/FreeDive-${VERSION}-1.x86_64.rpm"
cp -f "$BUILT_RPM" "$RPM_PATH"

sha256sum "$RPM_PATH"
echo "built $RPM_PATH"
