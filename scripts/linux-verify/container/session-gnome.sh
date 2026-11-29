#!/usr/bin/env bash
set -euo pipefail
source /tmp/host.env

WIDTH="${1:-1440}"
HEIGHT="${2:-900}"
SCALE="${3:-1.0}"
THEME="${4:-light}"
BUTTON_LAYOUT="${5:-:minimize,maximize,close}"

echo "[gnome] Initializing GNOME Shell session (${WIDTH}x${HEIGHT} scale=${SCALE} theme=${THEME} button_layout=${BUTTON_LAYOUT})"

# Configure GNOME / Yaru theme (GNOME 50 enables fractional scaling natively)
gsettings set org.gnome.desktop.interface icon-theme 'Yaru' || true
gsettings set org.gnome.desktop.interface font-name 'Noto Sans 11' || true
gsettings set org.gnome.desktop.interface document-font-name 'Noto Sans 11' || true
gsettings set org.gnome.desktop.interface monospace-font-name 'Noto Sans Mono 10' || true
gsettings set org.gnome.desktop.wm.preferences button-layout "$BUTTON_LAYOUT" || true
gsettings set org.gnome.desktop.session idle-delay 0 || true
gsettings set org.gnome.desktop.screensaver lock-enabled false || true

if [ "$THEME" = "dark" ]; then
    gsettings set org.gnome.desktop.interface color-scheme 'prefer-dark' || true
    gsettings set org.gnome.desktop.interface gtk-theme 'Yaru-dark' || true
else
    gsettings set org.gnome.desktop.interface color-scheme 'default' || true
    gsettings set org.gnome.desktop.interface gtk-theme 'Yaru' || true
fi

# Start PipeWire + WirePlumber (required by mutter-devkit virtual monitor stream)
pipewire >/tmp/kpz-logs/pipewire.log 2>&1 &
sleep 0.4
wireplumber >/tmp/kpz-logs/wireplumber.log 2>&1 &
sleep 0.4

export XDG_CURRENT_DESKTOP=GNOME
export XDG_SESSION_TYPE=wayland
export DESKTOP_SESSION=gnome

DE_WAYLAND="wayland-gnome"
WAYLAND_DISPLAY="$HOST_WAYLAND_DISPLAY" \
gnome-shell --devkit --wayland --wayland-display "$DE_WAYLAND" >/tmp/kpz-logs/gnome-shell.log 2>&1 &
GNOME_PID=$!

# Wait for GNOME Shell's own Wayland socket and virtual monitor
for _ in $(seq 1 120); do
    if [ -S "$XDG_RUNTIME_DIR/$DE_WAYLAND" ] && grep -q "GNOME Shell started" /tmp/kpz-logs/gnome-shell.log 2>/dev/null; then
        break
    fi
    if ! kill -0 "$GNOME_PID" 2>/dev/null; then
        echo "[gnome] ERROR: gnome-shell exited early!" >&2
        cat /tmp/kpz-logs/gnome-shell.log >&2 || true
        exit 1
    fi
    sleep 0.2
done

if [ ! -S "$XDG_RUNTIME_DIR/$DE_WAYLAND" ]; then
    echo "[gnome] ERROR: timed out waiting for gnome-shell Wayland socket" >&2
    cat /tmp/kpz-logs/gnome-shell.log >&2 || true
    exit 1
fi

# Extract public X11 display created by Mutter's Xwayland (e.g. "Using public X11 display :1")
DE_XDISPLAY="$(grep -oE 'Using public X11 display :[0-9]+' /tmp/kpz-logs/gnome-shell.log | awk '{print $NF}' | head -n1 || true)"
if [ -z "$DE_XDISPLAY" ]; then
    for xs in /tmp/.X11-unix/X*; do
        if [ -S "$xs" ]; then
            DE_XDISPLAY=":$(basename "$xs" | sed 's/^X//')"
            break
        fi
    done
fi
DE_XAUTHORITY="$(ls "$XDG_RUNTIME_DIR"/.mutter-Xwaylandauth.* 2>/dev/null | head -n1 || true)"

# Make mutter-devkit window fill the headless host sway output
for _ in $(seq 1 15); do
    SWAYSOCK="$HOST_SWAYSOCK" swaymsg 'fullscreen enable' >/dev/null 2>&1 && break
    sleep 0.2
done
sleep 0.8

# Apply requested display scale via gdctl
if command -v gdctl >/dev/null 2>&1 && [ "$SCALE" != "1.0" ] && [ "$SCALE" != "1" ]; then
    MON="$(WAYLAND_DISPLAY="$DE_WAYLAND" gdctl show 2>/dev/null | awk '/Monitor / {print $2; exit}' || true)"
    if [ -n "$MON" ]; then
        WAYLAND_DISPLAY="$DE_WAYLAND" gdctl set --logical-monitor --primary --scale "$SCALE" --monitor "$MON" >/tmp/kpz-logs/gdctl.log 2>&1 || true
    fi
fi

# Export Wayland/X11 env to session D-Bus so activated services inherit the display
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="${DE_XDISPLAY:-}" \
dbus-update-activation-environment \
    WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE DESKTOP_SESSION \
    >/dev/null 2>&1 || true

# Start xdg-desktop-portal for theme/file-dialog integration
WAYLAND_DISPLAY="$DE_WAYLAND" /usr/libexec/xdg-desktop-portal-gtk >/tmp/kpz-logs/portal-gtk.log 2>&1 &
WAYLAND_DISPLAY="$DE_WAYLAND" /usr/libexec/xdg-desktop-portal-gnome >/tmp/kpz-logs/portal-gnome.log 2>&1 &
WAYLAND_DISPLAY="$DE_WAYLAND" /usr/libexec/xdg-desktop-portal -r >/tmp/kpz-logs/portal.log 2>&1 &

cat >/tmp/session.env <<EOF
export DE_WAYLAND_DISPLAY="$DE_WAYLAND"
export DE_XDISPLAY="$DE_XDISPLAY"
export DE_XAUTHORITY="$DE_XAUTHORITY"
export XDG_CURRENT_DESKTOP="GNOME"
export XDG_SESSION_TYPE="wayland"
export DESKTOP_SESSION="gnome"
export KPZ_SCALE="$SCALE"
export KPZ_THEME="$THEME"
export KPZ_BUTTON_LAYOUT="$BUTTON_LAYOUT"
export DE_PID="$GNOME_PID"
EOF

echo "[gnome] Ready: WAYLAND_DISPLAY=$DE_WAYLAND DISPLAY=${DE_XDISPLAY:-none} (pid=$GNOME_PID)"
