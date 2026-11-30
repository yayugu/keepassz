#!/usr/bin/env bash
set -euo pipefail
source /tmp/host.env

WIDTH="${1:-1440}"
HEIGHT="${2:-900}"
SCALE="${3:-1.0}"
THEME="${4:-light}"
BUTTON_LAYOUT="${5:-:minimize,maximize,close}"

echo "[kde] Initializing KDE Plasma session (${WIDTH}x${HEIGHT} scale=${SCALE} theme=${THEME} button_layout=${BUTTON_LAYOUT})"

mkdir -p "$XDG_CONFIG_HOME"
if [ "$THEME" = "dark" ]; then
    COLOR_SCHEME="BreezeDark"
    GTK_DARK="1"
else
    COLOR_SCHEME="BreezeLight"
    GTK_DARK="0"
fi

# Configure GTK theme to match Plasma dark/light mode
for d in gtk-3.0 gtk-4.0; do
    mkdir -p "$XDG_CONFIG_HOME/$d"
    cat >"$XDG_CONFIG_HOME/$d/settings.ini" <<EOF
[Settings]
gtk-application-prefer-dark-theme=${GTK_DARK}
gtk-theme-name=Breeze
gtk-icon-theme-name=breeze
EOF
done

# Convert GNOME button-layout string (left:right) to KWin kdecoration2 codes (I=min, A=max, X=close)
kde_buttons_side() {
    local side="$1"
    local out=""
    local tok
    IFS=',' read -ra toks <<<"$side"
    for tok in "${toks[@]}"; do
        case "$tok" in
            minimize) out+="I" ;;
            maximize) out+="A" ;;
            close) out+="X" ;;
        esac
    done
    printf '%s' "$out"
}
KDE_BTN_LEFT="$(kde_buttons_side "${BUTTON_LAYOUT%%:*}")"
KDE_BTN_RIGHT="$(kde_buttons_side "${BUTTON_LAYOUT#*:}")"

cat >"$XDG_CONFIG_HOME/kwinrc" <<EOF
[Compositing]
OpenGLIsUnsafe=false

[Desktops]
Number=1

[Xwayland]
Scale=${SCALE}

[org.kde.kdecoration2]
ButtonsOnLeft=${KDE_BTN_LEFT}
ButtonsOnRight=${KDE_BTN_RIGHT}
EOF

# Disable screen locking
cat >"$XDG_CONFIG_HOME/kscreenlockerrc" <<EOF
[Daemon]
Autolock=false
LockOnResume=false
EOF

export XDG_CURRENT_DESKTOP=KDE
export XDG_SESSION_TYPE=wayland
export DESKTOP_SESSION=plasma
export XDG_MENU_PREFIX=plasma-
export KDE_FULL_SESSION=true
export KDE_SESSION_VERSION=6
export QT_QPA_PLATFORM=wayland

# Clear any stale kdeglobals; color scheme is applied live once KWin + Plasma are running.
rm -f "$XDG_CONFIG_HOME/kdeglobals"

# Launch kwin_wayland nested inside host Wayland compositor with XWayland support
WAYLAND_DISPLAY="$HOST_WAYLAND_DISPLAY" \
KWIN_COMPOSE=Q \
kwin_wayland \
    --wayland-display "$HOST_WAYLAND_DISPLAY" \
    --width "$WIDTH" \
    --height "$HEIGHT" \
    --scale "$SCALE" \
    --xwayland \
    --socket wayland-kde \
    >/tmp/kpz-logs/kwin.log 2>&1 &
KWIN_PID=$!

DE_WAYLAND=""
for _ in $(seq 1 120); do
    if [ -S "$XDG_RUNTIME_DIR/wayland-kde" ]; then
        DE_WAYLAND="wayland-kde"
        break
    fi
    if ! kill -0 "$KWIN_PID" 2>/dev/null; then
        echo "[kde] ERROR: kwin_wayland exited early!" >&2
        cat /tmp/kpz-logs/kwin.log >&2 || true
        exit 1
    fi
    sleep 0.2
done

if [ -z "$DE_WAYLAND" ]; then
    echo "[kde] ERROR: timed out waiting for kwin_wayland socket" >&2
    cat /tmp/kpz-logs/kwin.log >&2 || true
    exit 1
fi

DE_XDISPLAY=""
for _ in $(seq 1 25); do
    for xs in /tmp/.X11-unix/X*; do
        if [ -S "$xs" ]; then
            DE_XDISPLAY=":$(basename "$xs" | sed 's/^X//')"
            break 2
        fi
    done
    sleep 0.1
done

# Ensure nested KWin window fills host sway output
SWAYSOCK="$HOST_SWAYSOCK" swaymsg 'fullscreen enable' >/dev/null 2>&1 || true

# Export Wayland/X11 env to the session D-Bus so activated Qt daemons (ksecretd, xdg-desktop-portal-kde, ...)
# never launch without a display and abort via qFatal/SIGABRT.
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software \
dbus-update-activation-environment \
    WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
    DESKTOP_SESSION XDG_MENU_PREFIX KDE_FULL_SESSION KDE_SESSION_VERSION \
    QT_QPA_PLATFORM QT_QUICK_BACKEND >/dev/null 2>&1 || true

# Start KDE core session daemons required for Plasma Shell & Kickoff app menu
KACT="$(find /usr/libexec /usr/lib -name kactivitymanagerd 2>/dev/null | head -n1 || true)"
if [ -n "$KACT" ]; then
    WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" "$KACT" >/tmp/kpz-logs/kactivitymanagerd.log 2>&1 &
fi
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" kded6 >/tmp/kpz-logs/kded6.log 2>&1 &
for _ in $(seq 1 30); do
    if qdbus6 org.kde.kded6 /kded >/dev/null 2>&1; then
        break
    fi
    sleep 0.1
done
# Load the StatusNotifierWatcher kded6 module explicitly (normally triggered by plasma-session)
# so Plasma's system tray panel applet hosts SNI tray icons inside the container.
qdbus6 org.kde.kded6 /kded loadModule statusnotifierwatcher >/dev/null 2>&1 || true

# Rebuild KDE application menu cache so newly installed .desktop entries appear in Kickoff
kbuildsycoca6 --noincremental >/tmp/kpz-logs/sycoca.log 2>&1 || true

# Launch KDE Plasma shell (panel, task manager, Kickoff launcher, wallpaper)
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
QT_QUICK_BACKEND=software \
plasmashell --no-respawn >/tmp/kpz-logs/plasmashell.log 2>&1 &

# Wait briefly for plasmashell, then apply requested color scheme live (updates KWin titlebars + Plasma panel)
sleep 2.0
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
    plasma-apply-colorscheme "$COLOR_SCHEME" >/tmp/kpz-logs/colorscheme.log 2>&1 || true

# Start KDE xdg-desktop-portal
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
    QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software \
    /usr/libexec/xdg-desktop-portal-kde >/tmp/kpz-logs/portal-kde.log 2>&1 &
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
    /usr/libexec/xdg-desktop-portal -r >/tmp/kpz-logs/portal.log 2>&1 &

cat >/tmp/session.env <<EOF
export DE_WAYLAND_DISPLAY="$DE_WAYLAND"
export DE_XDISPLAY="$DE_XDISPLAY"
export XDG_CURRENT_DESKTOP="KDE"
export XDG_SESSION_TYPE="wayland"
export DESKTOP_SESSION="plasma"
export XDG_MENU_PREFIX="plasma-"
export KDE_FULL_SESSION="true"
export KDE_SESSION_VERSION="6"
export KPZ_SCALE="$SCALE"
export KPZ_THEME="$THEME"
export KPZ_BUTTON_LAYOUT="$BUTTON_LAYOUT"
export DE_PID="$KWIN_PID"
EOF

echo "[kde] Ready: WAYLAND_DISPLAY=$DE_WAYLAND DISPLAY=${DE_XDISPLAY:-none} (pid=$KWIN_PID)"
