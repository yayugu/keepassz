#!/usr/bin/env bash
# Build `keepassz` + `keepassz-proxy`, package & sign `KeePassZ.app`, and launch it on macOS.
#
# Uses `data/macos/Signing.local.env` automatically (via `scripts/build-macos-app.sh`) so
# local dev runs get a signed `.app` bundle with Data Protection Keychain / Secure Enclave
# Touch ID entitlements.
#
# Usage:
#   scripts/run-macos-app.sh [OPTIONS] [-- APP_ARGS...]
#
# Options:
#   --release     Build with `--release` and write `KeePassZ.app` to `target/dist/`
#                 (default: debug build to `target/dev/`).
#   --unsigned    Ad-hoc sign (`-`), ignoring `data/macos/Signing.local.env`.
#   --no-build    Skip `cargo build` and repackage existing binaries.
#   --no-open     Build and sign `KeePassZ.app` without launching it.
#   --fg          Run `KeePassZ.app/Contents/MacOS/keepassz` in the foreground with
#                 stdout/stderr attached to the terminal instead of using `open`.
#   -h, --help    Show this help.
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

usage() {
  sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'
}

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"

profile="debug"
do_build=1
do_open=1
foreground=0
build_app_args=()
app_args=()

while [ $# -gt 0 ]; do
  case "$1" in
    --release) profile="release"; shift ;;
    --unsigned) build_app_args+=(--unsigned); shift ;;
    --no-build) do_build=0; shift ;;
    --no-open) do_open=0; shift ;;
    --fg|--foreground) foreground=1; shift ;;
    -h|--help) usage; exit 0 ;;
    --) shift; app_args+=("$@"); break ;;
    -*)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
    *) app_args+=("$1"); shift ;;
  esac
done

if [ "$profile" = "release" ]; then
  bin_dir="$repo_root/target/release"
  out_dir="$repo_root/target/dist"
  cargo_args=(build --release --manifest-path "$repo_root/Cargo.toml" -p keepassz -p keepassz-proxy)
else
  bin_dir="$repo_root/target/debug"
  out_dir="$repo_root/target/dev"
  cargo_args=(build --manifest-path "$repo_root/Cargo.toml" -p keepassz -p keepassz-proxy)
fi

app_dir="$out_dir/KeePassZ.app"
app_exec="$app_dir/Contents/MacOS/keepassz"

if [ "$do_build" -eq 1 ]; then
  cargo "${cargo_args[@]}"
fi

# Stop any previous instance launched from this exact bundle before replacing and reopening it,
# so `open` runs the freshly built binary instead of bringing a stale instance to the front.
if [ "$do_open" -eq 1 ]; then
  old_pids=()
  while read -r pid comm; do
    if [ "$comm" = "$app_exec" ]; then
      old_pids+=("$pid")
    fi
  done < <(ps -axo pid=,comm=)

  if [ "${#old_pids[@]}" -gt 0 ]; then
    kill -TERM "${old_pids[@]}" 2>/dev/null || true
    for _ in $(seq 1 30); do
      alive=0
      for pid in "${old_pids[@]}"; do
        if kill -0 "$pid" 2>/dev/null; then
          alive=1
          break
        fi
      done
      [ "$alive" -eq 0 ] && break
      sleep 0.1
    done
  fi
fi

"$repo_root/scripts/build-macos-app.sh" \
  --app-only \
  ${build_app_args[@]+"${build_app_args[@]}"} \
  "$bin_dir" \
  "$out_dir"

if [ "$do_open" -eq 0 ]; then
  exit 0
fi

# Warn if another KeePassZ installation (e.g. /Applications/KeePassZ.app) is running and
# owns the default single-instance socket.
if [ -z "${KEEPASSZ_INSTANCE_SOCKET:-}" ] && [ -z "${XDG_CONFIG_HOME:-}" ]; then
  other_running=""
  while read -r _pid comm; do
    case "$comm" in
      */keepassz)
        if [ "$comm" != "$app_exec" ]; then
          other_running="$comm"
          break
        fi
        ;;
    esac
  done < <(ps -axo pid=,comm=)
  if [ -n "$other_running" ]; then
    echo "Warning: another KeePassZ instance is running ($other_running); single-instance IPC will focus it instead of launching $app_dir." >&2
  fi
fi

if [ "$foreground" -eq 1 ]; then
  exec "$app_exec" ${app_args[@]+"${app_args[@]}"}
fi

open_args=(-n)
for var in XDG_CONFIG_HOME RUST_LOG RUST_BACKTRACE; do
  if [ "${!var+x}" = "x" ]; then
    open_args+=(--env "$var=${!var}")
  fi
done
while IFS= read -r var; do
  [ -n "$var" ] && open_args+=(--env "$var=${!var}")
done < <(compgen -v KEEPASSZ_ || true)

open_args+=("$app_dir")
if [ "${#app_args[@]}" -gt 0 ]; then
  open_args+=(--args "${app_args[@]}")
fi

open "${open_args[@]}"
