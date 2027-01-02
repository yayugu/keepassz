#!/usr/bin/env bash
set -euo pipefail

APPIMAGETOOL_VERSION=1.9.1
RUNTIME_VERSION=20251108
APP_ID=org.keepassz.KeePassZ

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
bin_dir="${1:-$repo_root/target/release}"
out_dir="${2:-$repo_root/target/dist}"
work_dir="$repo_root/target/appimage"
tools_dir="$work_dir/tools"
appdir="$work_dir/AppDir"

arch="$(uname -m)"
case "$arch" in
  x86_64)
    tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    tool_sha256=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime_sha256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *)
    echo "Unsupported architecture: $arch" >&2
    exit 1
    ;;
esac

if [ -z "${VERSION:-}" ]; then
  workspace_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo_root/Cargo.toml" | head -n1)"
  VERSION="$workspace_version-$(git -C "$repo_root" rev-parse --short=7 HEAD)"
fi

for bin in keepassz keepassz-proxy; do
  if [ ! -x "$bin_dir/$bin" ]; then
    echo "Missing $bin_dir/$bin (build it first)" >&2
    exit 1
  fi
done

fetch() {
  local url="$1"
  local dest="$2"
  local expected_sha256="$3"
  if [ ! -f "$dest" ] || ! echo "$expected_sha256  $dest" | sha256sum -c --status; then
    curl -fsSL --retry 3 -o "$dest.tmp" "$url"
    echo "$expected_sha256  $dest.tmp" | sha256sum -c --quiet
    mv "$dest.tmp" "$dest"
  fi
  chmod +x "$dest"
}

mkdir -p "$tools_dir" "$out_dir"
appimagetool="$tools_dir/appimagetool-$APPIMAGETOOL_VERSION-$arch.AppImage"
runtime="$tools_dir/runtime-$RUNTIME_VERSION-$arch"
fetch "https://github.com/AppImage/appimagetool/releases/download/$APPIMAGETOOL_VERSION/appimagetool-$arch.AppImage" \
  "$appimagetool" "$tool_sha256"
fetch "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION/runtime-$arch" \
  "$runtime" "$runtime_sha256"

rm -rf "$appdir"
install -Dm755 "$bin_dir/keepassz" "$appdir/usr/bin/keepassz"
install -Dm755 "$bin_dir/keepassz-proxy" "$appdir/usr/bin/keepassz-proxy"
install -Dm644 "$repo_root/data/linux/$APP_ID.desktop" "$appdir/usr/share/applications/$APP_ID.desktop"
install -Dm644 "$repo_root/data/linux/$APP_ID.metainfo.xml" "$appdir/usr/share/metainfo/$APP_ID.metainfo.xml"
mkdir -p "$appdir/usr/share/icons"
cp -r "$repo_root/data/icons/linux/hicolor" "$appdir/usr/share/icons/"
# AppRun is a symlink so `current_exe()` resolves into usr/bin/, where keepassz finds the proxy.
ln -s usr/bin/keepassz "$appdir/AppRun"
ln -s "usr/share/applications/$APP_ID.desktop" "$appdir/$APP_ID.desktop"
ln -s "usr/share/icons/hicolor/256x256/apps/$APP_ID.png" "$appdir/$APP_ID.png"
ln -s "$APP_ID.png" "$appdir/.DirIcon"

output="$out_dir/KeePassZ-$VERSION-linux-$arch.AppImage"
rm -f "$output"
# Extract-and-run: CI runners don't necessarily have FUSE to mount appimagetool itself.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$arch" VERSION="$VERSION" \
  "$appimagetool" --no-appstream --runtime-file "$runtime" "$appdir" "$output"

echo "$output"
