#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0 || true

export HOME=/home/tester
export USER=tester
export LANG=C.UTF-8
export LC_ALL=C.UTF-8
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/tmp/runtime-tester}"
export XDG_CONFIG_HOME="$HOME/.config"
export XDG_DATA_HOME="$HOME/.local/share"
export XDG_CACHE_HOME="$HOME/.cache"
export PATH="$HOME/.local/bin:/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin"

# Auto-detect lavapipe Vulkan ICD for native arch (x86_64 or aarch64)
if [ -z "${VK_DRIVER_FILES:-}" ]; then
    LVP_ICD="$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -n1 || true)"
    if [ -n "$LVP_ICD" ]; then
        export VK_DRIVER_FILES="$LVP_ICD"
        export VK_ICD_FILENAMES="$LVP_ICD"
    fi
fi

mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" \
         "$HOME/.local/bin" "$HOME/Desktop" /tmp/kpz-logs
chmod 700 "$XDG_RUNTIME_DIR"

WIDTH="${KPZ_WIDTH:-1440}"
HEIGHT="${KPZ_HEIGHT:-900}"
SCALE="${KPZ_SCALE:-1.0}"
THEME="${KPZ_THEME:-light}"
BUTTON_LAYOUT="${KPZ_BUTTON_LAYOUT:-:minimize,maximize,close}"
DE="${KPZ_DE:-gnome}"

echo "[entrypoint] Starting Linux desktop sandbox: DE=$DE ${WIDTH}x${HEIGHT} scale=$SCALE theme=$THEME button_layout=$BUTTON_LAYOUT"

# 1. Start session D-Bus + mock system D-Bus (needed by GNOME Shell 50 without systemd/logind)
DBUS_ADDR="unix:path=$XDG_RUNTIME_DIR/bus"
dbus-daemon --session --address="$DBUS_ADDR" --nofork --nopidfile --syslog-only >/tmp/kpz-logs/dbus.log 2>&1 &
export DBUS_SESSION_BUS_ADDRESS="$DBUS_ADDR"

SYS_DBUS_ADDR="unix:path=$XDG_RUNTIME_DIR/sysbus"
dbus-daemon --session --address="$SYS_DBUS_ADDR" --nofork --nopidfile --syslog-only >/tmp/kpz-logs/sysbus.log 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="$SYS_DBUS_ADDR"
export GTK_A11Y=none

for _ in $(seq 1 30); do
    [ -S "$XDG_RUNTIME_DIR/bus" ] && [ -S "$XDG_RUNTIME_DIR/sysbus" ] && break
    sleep 0.1
done

# 2. Start headless sway as the unified host compositor (for grim + wayvnc + noVNC)
SWAY_CFG=/tmp/sway-host.conf
cat >"$SWAY_CFG" <<EOF
default_border none
default_floating_border none
gaps inner 0
gaps outer 0
output HEADLESS-1 resolution ${WIDTH}x${HEIGHT} scale 1.0
for_window [app_id=".*"] border none, fullscreen enable
for_window [class=".*"] border none, fullscreen enable
EOF

WLR_BACKENDS=headless \
WLR_LIBINPUT_NO_DEVICES=1 \
WLR_RENDERER=pixman \
SWAYSOCK="$XDG_RUNTIME_DIR/sway-host.sock" \
sway -c "$SWAY_CFG" >/tmp/kpz-logs/sway-host.log 2>&1 &
SWAY_PID=$!

HOST_WAYLAND=""
for _ in $(seq 1 50); do
    for sock in "$XDG_RUNTIME_DIR"/wayland-*; do
        if [ -S "$sock" ] && [[ "$sock" != *.lock ]]; then
            HOST_WAYLAND="$(basename "$sock")"
            break 2
        fi
    done
    sleep 0.1
done

if [ -z "$HOST_WAYLAND" ]; then
    echo "[entrypoint] ERROR: headless sway did not create a Wayland socket" >&2
    cat /tmp/kpz-logs/sway-host.log >&2 || true
    exit 1
fi

export HOST_WAYLAND_DISPLAY="$HOST_WAYLAND"
export HOST_SWAYSOCK="$XDG_RUNTIME_DIR/sway-host.sock"
echo "[entrypoint] Host compositor ready on $HOST_WAYLAND_DISPLAY (pid=$SWAY_PID)"

# 3. Start wayvnc + noVNC (websockify) for human viewing & RFB input injection
WAYLAND_DISPLAY="$HOST_WAYLAND_DISPLAY" \
wayvnc --output=HEADLESS-1 --render-cursor 127.0.0.1 5900 >/tmp/kpz-logs/wayvnc.log 2>&1 &

websockify --web=/usr/share/novnc 0.0.0.0:6080 127.0.0.1:5900 >/tmp/kpz-logs/novnc.log 2>&1 &
echo "[entrypoint] noVNC listening on http://0.0.0.0:6080/vnc.html?autoconnect=1&resize=scale"

# 4. Install KeePassZ desktop entry & hicolor icons from mounted repo (if present)
if [ -x /workspace/scripts/install-linux-desktop.sh ]; then
    /workspace/scripts/install-linux-desktop.sh >/tmp/kpz-logs/install-desktop.log 2>&1 || true
fi

# Link prebuilt binary if already in /target volume
if [ -x /target/debug/keepassz ]; then
    ln -sf /target/debug/keepassz "$HOME/.local/bin/keepassz"
fi

# Persist base host environment so de-ctl / shot / session scripts can source it
cat >/tmp/host.env <<EOF
export HOME="$HOME"
export USER="$USER"
export PATH="$PATH"
export XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"
export XDG_CONFIG_HOME="$XDG_CONFIG_HOME"
export XDG_DATA_HOME="$XDG_DATA_HOME"
export XDG_CACHE_HOME="$XDG_CACHE_HOME"
export DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SYSTEM_BUS_ADDRESS"
export GTK_A11Y=none
export HOST_WAYLAND_DISPLAY="$HOST_WAYLAND_DISPLAY"
export HOST_SWAYSOCK="$HOST_SWAYSOCK"
export VK_DRIVER_FILES="${VK_DRIVER_FILES:-}"
export VK_ICD_FILENAMES="${VK_ICD_FILENAMES:-}"
export LIBGL_ALWAYS_SOFTWARE=1
export GALLIUM_DRIVER=llvmpipe
export KPZ_DE="$DE"
export KPZ_WIDTH="$WIDTH"
export KPZ_HEIGHT="$HEIGHT"
export KPZ_BUTTON_LAYOUT="$BUTTON_LAYOUT"
EOF

# 5. Start target DE session inside the host compositor
if [ "$DE" = "gnome" ]; then
    /opt/linux-verify/session-gnome.sh "$WIDTH" "$HEIGHT" "$SCALE" "$THEME" "$BUTTON_LAYOUT"
elif [ "$DE" = "kde" ]; then
    /opt/linux-verify/session-kde.sh "$WIDTH" "$HEIGHT" "$SCALE" "$THEME" "$BUTTON_LAYOUT"
else
    echo "[entrypoint] Unknown KPZ_DE=$DE (expected gnome or kde)" >&2
    exit 1
fi

echo "[entrypoint] Desktop session ready. Keeping container alive."
touch /tmp/kpz-ready

# Keep container running while host sway is alive
wait "$SWAY_PID"
