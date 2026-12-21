#!/usr/bin/env bash
# Package already-built `keepassz` + `keepassz-proxy` into `KeePassZ.app` and a `.dmg` on macOS.
#
#   cargo build --release --locked -p keepassz -p keepassz-proxy
#   scripts/build-macos-app.sh [--app-only] [--unsigned] [BIN_DIR] [OUT_DIR]
#       defaults: BIN_DIR=target/release, OUT_DIR=target/dist
#
# Uses tools shipped with macOS / Xcode (`sips`, `iconutil`, `actool`, `codesign`, `hdiutil`).
# Reads local signing defaults from `data/macos/Signing.local.env` if present (gitignored);
# environment variables (`CODESIGN_IDENTITY`, `MACOS_TEAM_ID`, `MACOS_BUNDLE_ID`,
# `MACOS_PROVISIONING_PROFILE`) always take precedence. Falls back to ad-hoc signing (`-`).
set -euo pipefail

app_only=0
force_unsigned=0
while [ $# -gt 0 ]; do
  case "$1" in
    --app-only) app_only=1; shift ;;
    --unsigned) force_unsigned=1; shift ;;
    *) break ;;
  esac
done

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"

_env_identity="${CODESIGN_IDENTITY:-}"
_env_team="${MACOS_TEAM_ID:-}"
_env_bundle="${MACOS_BUNDLE_ID:-}"
_env_profile="${MACOS_PROVISIONING_PROFILE:-}"

if [ "$force_unsigned" -eq 0 ] && [ -f "$repo_root/data/macos/Signing.local.env" ]; then
  # shellcheck disable=SC1091
  . "$repo_root/data/macos/Signing.local.env"
fi

if [ "$force_unsigned" -eq 1 ]; then
  sign_identity="-"
  team_id=""
  bundle_id="${_env_bundle:-org.keepassz.KeePassZ}"
  profile_path=""
else
  sign_identity="${_env_identity:-${CODESIGN_IDENTITY:--}}"
  team_id="${_env_team:-${MACOS_TEAM_ID:-}}"
  bundle_id="${_env_bundle:-${MACOS_BUNDLE_ID:-org.keepassz.KeePassZ}}"
  profile_path="${_env_profile:-${MACOS_PROVISIONING_PROFILE:-}}"
  if [ -n "$profile_path" ]; then
    case "$profile_path" in
      /*) ;;
      *) profile_path="$repo_root/$profile_path" ;;
    esac
  fi
fi

bin_dir="${1:-$repo_root/target/release}"
out_dir="${2:-$repo_root/target/dist}"
work_dir="${MACOS_WORK_DIR:-$repo_root/target/macos-bundle}"
app_dir="$out_dir/KeePassZ.app"

arch="$(uname -m)"
case "$arch" in
  arm64|aarch64) arch_label="arm64" ;;
  x86_64)        arch_label="x86_64" ;;
  *)
    echo "Unsupported macOS architecture: $arch" >&2
    exit 1
    ;;
esac

workspace_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo_root/Cargo.toml" | head -n1)"
if [ -z "${VERSION:-}" ]; then
  git_sha="$(git -C "$repo_root" rev-parse --short=7 HEAD 2>/dev/null || echo dev)"
  VERSION="$workspace_version-$git_sha"
fi

for bin in keepassz keepassz-proxy; do
  if [ ! -x "$bin_dir/$bin" ]; then
    echo "Missing $bin_dir/$bin (build it first)" >&2
    exit 1
  fi
done

icon_light="$repo_root/data/icons/macos/keepassz-light-1024.png"
icon_dark="$repo_root/data/icons/macos/keepassz-dark-1024.png"
small_light="$repo_root/data/icons/macos/keepassz-small-light-64.png"
small_dark="$repo_root/data/icons/macos/keepassz-small-dark-64.png"
for icon_src in "$icon_light" "$icon_dark" "$small_light" "$small_dark"; do
  if [ ! -f "$icon_src" ]; then
    echo "Missing macOS icon source: $icon_src" >&2
    exit 1
  fi
done

mkdir -p "$work_dir" "$out_dir"

# The flat 64px master covers 16pt and 32pt at both 1x and 2x.
iconset_dir="$work_dir/KeePassZ.iconset"
icns_path="$work_dir/KeePassZ.icns"
if [ ! -f "$icns_path" ] || [ "$icon_light" -nt "$icns_path" ] || [ "$small_light" -nt "$icns_path" ]; then
  rm -rf "$iconset_dir" "$icns_path"
  mkdir -p "$iconset_dir"

  for spec in \
    "16:icon_16x16.png" \
    "32:icon_16x16@2x.png" \
    "32:icon_32x32.png" \
    "64:icon_32x32@2x.png" \
    "128:icon_128x128.png" \
    "256:icon_128x128@2x.png" \
    "256:icon_256x256.png" \
    "512:icon_256x256@2x.png" \
    "512:icon_512x512.png" \
    "1024:icon_512x512@2x.png"
  do
    size="${spec%%:*}"
    name="${spec#*:}"
    case "$name" in
      icon_32x32@2x.png) cp "$small_light" "$iconset_dir/$name" ;;
      icon_16x16*|icon_32x32.png) sips -z "$size" "$size" "$small_light" --out "$iconset_dir/$name" >/dev/null ;;
      icon_512x512@2x.png) cp "$icon_light" "$iconset_dir/$name" ;;
      *) sips -z "$size" "$size" "$icon_light" --out "$iconset_dir/$name" >/dev/null ;;
    esac
  done
  iconutil -c icns "$iconset_dir" -o "$icns_path"
fi

# Compile an Asset Catalog (`Assets.car`) with Light + Dark AppIcon appearances when Xcode's
# `actool` is available so Finder, Spotlight, and Dock support macOS Dark Icons natively even
# when KeePassZ is not running (also cached in $work_dir across incremental dev builds).
assets_car=""
actool_out="$work_dir/actool-out"
if [ -f "$actool_out/Assets.car" ] \
   && [ ! "$icon_light" -nt "$actool_out/Assets.car" ] \
   && [ ! "$icon_dark" -nt "$actool_out/Assets.car" ] \
   && [ ! "$small_light" -nt "$actool_out/Assets.car" ] \
   && [ ! "$small_dark" -nt "$actool_out/Assets.car" ]; then
  assets_car="$actool_out/Assets.car"
elif actool_bin="$(xcrun --find actool 2>/dev/null)" && [ -x "$actool_bin" ]; then
  xcassets_dir="$work_dir/Assets.xcassets"
  appiconset_dir="$xcassets_dir/AppIcon.appiconset"
  rm -rf "$xcassets_dir" "$actool_out"
  mkdir -p "$appiconset_dir" "$actool_out"
  cp "$icon_light" "$appiconset_dir/AppIcon-Light-1024.png"
  cp "$icon_dark" "$appiconset_dir/AppIcon-Dark-1024.png"
  cp "$small_light" "$appiconset_dir/Small-Light-64.png"
  cp "$small_dark" "$appiconset_dir/Small-Dark-64.png"
  for theme in Light Dark; do
    for size in 16 32; do
      sips -z "$size" "$size" "$appiconset_dir/Small-$theme-64.png" --out "$appiconset_dir/Small-$theme-$size.png" >/dev/null
    done
    cp "$appiconset_dir/Small-$theme-32.png" "$appiconset_dir/Small-$theme-16@2x.png"
  done
  cat > "$xcassets_dir/Contents.json" <<'JSON'
{ "info": { "author": "xcode", "version": 1 } }
JSON
  cat > "$appiconset_dir/Contents.json" <<'JSON'
{
  "images": [
    { "filename": "Small-Light-16.png", "idiom": "mac", "size": "16x16", "scale": "1x" },
    { "filename": "Small-Light-16@2x.png", "idiom": "mac", "size": "16x16", "scale": "2x" },
    { "filename": "Small-Light-32.png", "idiom": "mac", "size": "32x32", "scale": "1x" },
    { "filename": "Small-Light-64.png", "idiom": "mac", "size": "32x32", "scale": "2x" },
    { "filename": "Small-Dark-16.png", "idiom": "mac", "size": "16x16", "scale": "1x",
      "appearances": [{ "appearance": "luminosity", "value": "dark" }] },
    { "filename": "Small-Dark-16@2x.png", "idiom": "mac", "size": "16x16", "scale": "2x",
      "appearances": [{ "appearance": "luminosity", "value": "dark" }] },
    { "filename": "Small-Dark-32.png", "idiom": "mac", "size": "32x32", "scale": "1x",
      "appearances": [{ "appearance": "luminosity", "value": "dark" }] },
    { "filename": "Small-Dark-64.png", "idiom": "mac", "size": "32x32", "scale": "2x",
      "appearances": [{ "appearance": "luminosity", "value": "dark" }] },
    {
      "filename": "AppIcon-Light-1024.png",
      "idiom": "mac",
      "scale": "2x",
      "size": "512x512"
    },
    {
      "appearances": [
        { "appearance": "luminosity", "value": "dark" }
      ],
      "filename": "AppIcon-Dark-1024.png",
      "idiom": "mac",
      "scale": "2x",
      "size": "512x512"
    }
  ],
  "info": { "author": "xcode", "version": 1 }
}
JSON
  if "$actool_bin" "$xcassets_dir" \
    --compile "$actool_out" \
    --platform macosx \
    --minimum-deployment-target 12.0 \
    --app-icon AppIcon \
    --output-partial-info-plist "$work_dir/assetcatalog-info.plist" >/dev/null 2>&1 \
    && [ -f "$actool_out/Assets.car" ]; then
    assets_car="$actool_out/Assets.car"
  fi
fi

# Assemble KeePassZ.app (keeping keepassz and keepassz-proxy together in Contents/MacOS).
copy_file() {
  cp -c "$1" "$2" 2>/dev/null || cp "$1" "$2"
}
rm -rf "$app_dir"
mkdir -p "$app_dir/Contents/MacOS" "$app_dir/Contents/Resources"
copy_file "$bin_dir/keepassz" "$app_dir/Contents/MacOS/keepassz"
copy_file "$bin_dir/keepassz-proxy" "$app_dir/Contents/MacOS/keepassz-proxy"
chmod 755 "$app_dir/Contents/MacOS/keepassz" "$app_dir/Contents/MacOS/keepassz-proxy"
copy_file "$icns_path" "$app_dir/Contents/Resources/KeePassZ.icns"
if [ -n "$assets_car" ]; then
  copy_file "$assets_car" "$app_dir/Contents/Resources/Assets.car"
fi

sed \
  -e "s/@BUNDLE_ID@/$bundle_id/g" \
  -e "s/@SHORT_VERSION@/$workspace_version/g" \
  -e "s/@BUNDLE_VERSION@/$VERSION/g" \
  "$repo_root/data/macos/Info.plist.in" > "$app_dir/Contents/Info.plist"
if [ -n "$assets_car" ]; then
  /usr/libexec/PlistBuddy -c "Add :CFBundleIconName string AppIcon" "$app_dir/Contents/Info.plist" >/dev/null 2>&1 || \
    /usr/libexec/PlistBuddy -c "Set :CFBundleIconName AppIcon" "$app_dir/Contents/Info.plist"
fi

# Code signing:
# - When a real signing identity + macOS provisioning profile are configured, embed the profile,
#   generate Data Protection Keychain entitlements, sign the helper binary first, then sign the
#   main app bundle with those entitlements (enabling Secure Enclave persistent Touch ID).
# - Otherwise fall back to clean ad-hoc signing (`-`), which is required on Apple Silicon.
entitlements_path=""
if [ "$sign_identity" != "-" ] && [ -n "$profile_path" ] && [ -f "$profile_path" ]; then
  cp "$profile_path" "$app_dir/Contents/embedded.provisionprofile"
  profile_xml="$work_dir/profile.plist"
  security cms -D -i "$profile_path" > "$profile_xml" 2>/dev/null
  if [ -z "$team_id" ]; then
    team_id="$(plutil -extract TeamIdentifier.0 raw "$profile_xml" 2>/dev/null || true)"
  fi
  if [ -n "$team_id" ]; then
    entitlements_path="$work_dir/KeePassZ.entitlements"
    sed \
      -e "s/@TEAM_ID@/$team_id/g" \
      -e "s/@BUNDLE_ID@/$bundle_id/g" \
      "$repo_root/data/macos/KeePassZ.entitlements.in" > "$entitlements_path"
    if [ "$(plutil -extract Entitlements.com\.apple\.security\.get-task-allow raw "$profile_xml" 2>/dev/null || true)" = "true" ]; then
      /usr/libexec/PlistBuddy -c "Add :com.apple.security.get-task-allow bool true" "$entitlements_path" >/dev/null
    fi
  fi
fi

common_sign_args=(--force --sign "$sign_identity")
if [ -n "${CODESIGN_KEYCHAIN:-}" ]; then
  common_sign_args+=(--keychain "$CODESIGN_KEYCHAIN")
fi
is_developer_id=0
case "$sign_identity" in
  "Developer ID Application"*)
    is_developer_id=1
    ;;
esac
if [ "$is_developer_id" -eq 1 ] || [ "${CODESIGN_HARDENED_RUNTIME:-0}" = "1" ]; then
  common_sign_args+=(--options runtime --timestamp)
fi

if [ -n "$entitlements_path" ]; then
  # Sign helper binary separately so app-only entitlements aren't forced onto keepassz-proxy.
  codesign "${common_sign_args[@]}" "$app_dir/Contents/MacOS/keepassz-proxy"
  codesign "${common_sign_args[@]}" --entitlements "$entitlements_path" --generate-entitlement-der "$app_dir"
else
  codesign "${common_sign_args[@]}" --deep "$app_dir"
fi
codesign --verify --deep --strict "$app_dir"

if [ "$app_only" -eq 1 ]; then
  echo "$app_dir"
  exit 0
fi

# Package a compressed DMG with drag-to-Applications symlink.
dmg_staging="$work_dir/dmg-root"
rm -rf "$dmg_staging"
mkdir -p "$dmg_staging"
cp -R "$app_dir" "$dmg_staging/KeePassZ.app"
ln -s /Applications "$dmg_staging/Applications"

dmg_path="$out_dir/KeePassZ-$VERSION-macos-$arch_label.dmg"
rm -f "$dmg_path"
hdiutil create \
  -volname "KeePassZ" \
  -srcfolder "$dmg_staging" \
  -ov \
  -format UDZO \
  "$dmg_path" >/dev/null

if [ "$is_developer_id" -eq 1 ] || [ "${CODESIGN_HARDENED_RUNTIME:-0}" = "1" ]; then
  dmg_sign_args=(--force --sign "$sign_identity" --timestamp)
  if [ -n "${CODESIGN_KEYCHAIN:-}" ]; then
    dmg_sign_args+=(--keychain "$CODESIGN_KEYCHAIN")
  fi
  codesign "${dmg_sign_args[@]}" "$dmg_path"
  codesign --verify --verbose=2 "$dmg_path"
fi

echo "$dmg_path"
