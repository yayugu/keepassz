#!/usr/bin/env bash
# Sandboxed macOS build, launch, and screenshot verification helper for KeePassZ.
#
# Isolates XDG_CONFIG_HOME, browser manifests, IPC sockets, and uses a synthetic KDBX4 fixture
# vault so GUI verification never touches real user vaults or browser settings.
#
# Usage:
#   scripts/macos-verify.sh [--build] [--theme light|dark|system|both] [--out DIR] [--keep-open]
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
do_build=0
theme="both"
out_dir="$repo_root/.dev/macos-shots"
sandbox_dir="${TMPDIR:-/tmp}/keepassz-macos-sandbox"
keep_open=0
password="demo1234"
fixture_count=60

while [ $# -gt 0 ]; do
  case "$1" in
    --build) do_build=1; shift ;;
    --theme) theme="$2"; shift 2 ;;
    --out) out_dir="$2"; shift 2 ;;
    --sandbox) sandbox_dir="$2"; shift 2 ;;
    --keep-open) keep_open=1; shift ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

mkdir -p "$out_dir" "$sandbox_dir/config/keepassz" "$sandbox_dir/browser-home"
fixture_path="$sandbox_dir/fixture.kdbx"

if [ ! -f "$fixture_path" ]; then
  echo "[macos-verify] Generating synthetic fixture vault at $fixture_path ..."
  cargo run --manifest-path "$repo_root/Cargo.toml" -p keepassz-core --example gen_fixture -- \
    "$fixture_path" "$fixture_count" "$password"
fi

if [ "$do_build" -eq 1 ] || [ ! -x "$repo_root/target/debug/keepassz" ]; then
  echo "[macos-verify] Building keepassz and keepassz-proxy ..."
  cargo build --manifest-path "$repo_root/Cargo.toml" -p keepassz -p keepassz-proxy
fi

# Find the CGWindowID owned by a PID via Quartz (ships with macOS / Swift).
find_window_id() {
  local pid="$1"
  swift -e "
import CoreGraphics
let pid = Int32($pid)
if let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] {
  for w in list {
    if let owner = w[kCGWindowOwnerPID as String] as? Int32, owner == pid,
       let layer = w[kCGWindowLayer as String] as? Int, layer == 0,
       let num = w[kCGWindowNumber as String] as? Int,
       let bounds = w[kCGWindowBounds as String] as? [String: Any],
       let width = bounds[\"Width\"] as? Double, width > 200 {
      print(num)
      break
    }
  }
}
" 2>/dev/null || true
}

capture_shot() {
  local name="$1"
  local theme_mode="$2"
  local debug_view="$3"
  local auto_unlock="$4"
  local extra_zoom="${5:-100}"

  cat > "$sandbox_dir/config/keepassz/config.json" <<EOF
{
  "recent_vaults": ["$fixture_path"],
  "theme": "$theme_mode",
  "browser_integration": false,
  "close_to_tray": false,
  "ui_zoom_percent": $extra_zoom
}
EOF

  local env_args=(
    "XDG_CONFIG_HOME=$sandbox_dir/config"
    "KEEPASSZ_BROWSER_HOME=$sandbox_dir/browser-home"
    "KEEPASSZ_BROWSER_SOCKET=$sandbox_dir/browser.sock"
    "KEEPASSZ_INSTANCE_SOCKET=$sandbox_dir/instance.sock"
    "KEEPASSZ_AUTH_MOCK=allow"
    "KEEPASSZ_AUTH_MOCK_METHOD=touch-id"
    "KEEPASSZ_DEBUG_ZOOM=$extra_zoom"
    "KEEPASSZ_DEBUG_THEME=$theme_mode"
  )
  if [ "$auto_unlock" = "1" ]; then
    env_args+=("KEEPASSZ_DEBUG_PASSWORD=$password")
  fi
  if [ -n "$debug_view" ]; then
    env_args+=("KEEPASSZ_DEBUG_VIEW=$debug_view")
  fi

  rm -f "$sandbox_dir/instance.sock" "$sandbox_dir/browser.sock"
  env "${env_args[@]}" "$repo_root/target/debug/keepassz" "$fixture_path" &
  local pid=$!

  local wid=""
  for _ in $(seq 1 40); do
    if ! kill -0 "$pid" 2>/dev/null; then
      echo "[macos-verify] ERROR: keepassz exited early during '$name'" >&2
      return 1
    fi
    wid="$(find_window_id "$pid")"
    if [ -n "$wid" ]; then
      break
    fi
    sleep 0.25
  done

  if [ -z "$wid" ]; then
    echo "[macos-verify] ERROR: timed out waiting for window for '$name'" >&2
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    return 1
  fi

  # Let the first frame and animations settle.
  sleep 0.7
  local shot_path="$out_dir/${name}.png"
  if screencapture -x -l "$wid" "$shot_path" 2>/dev/null && [ -s "$shot_path" ]; then
    echo "[macos-verify] Captured $shot_path (window $wid)"
  else
    echo "[macos-verify] WARN: screencapture -l failed (Screen Recording permission may be required); window $wid was verified live" >&2
  fi

  if [ "$keep_open" -eq 0 ]; then
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
}

themes=()
case "$theme" in
  light) themes=("light") ;;
  dark)  themes=("dark") ;;
  system) themes=("system") ;;
  both)  themes=("light" "dark") ;;
  *) echo "Invalid --theme: $theme" >&2; exit 1 ;;
esac

for t in "${themes[@]}"; do
  capture_shot "${t}-unlock" "$t" "" "0" "100"
  capture_shot "${t}-workspace" "$t" "workspace" "1" "100"
  capture_shot "${t}-settings-general" "$t" "settings:general" "1" "100"
  capture_shot "${t}-settings-security" "$t" "settings:security" "1" "100"
done

echo "[macos-verify] Done. Screenshots in $out_dir"
