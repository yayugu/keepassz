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

write_gtk_config() {
    for d in gtk-3.0 gtk-4.0; do
        mkdir -p "$XDG_CONFIG_HOME/$d"
        cat >"$XDG_CONFIG_HOME/$d/settings.ini" <<EOF
[Settings]
gtk-application-prefer-dark-theme=${GTK_DARK}
gtk-theme-name=Breeze
gtk-icon-theme-name=breeze
EOF
    done
}

# KWin kdecoration2 button codes: I=minimize, A=maximize, X=close.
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

write_kwin_config() {
    local btn_left btn_right
    btn_left="$(kde_buttons_side "${BUTTON_LAYOUT%%:*}")"
    btn_right="$(kde_buttons_side "${BUTTON_LAYOUT#*:}")"

    cat >"$XDG_CONFIG_HOME/kwinrc" <<EOF
[Compositing]
OpenGLIsUnsafe=false

[Desktops]
Number=1

[Xwayland]
Scale=${SCALE}

[org.kde.kdecoration2]
ButtonsOnLeft=${btn_left}
ButtonsOnRight=${btn_right}
EOF

    cat >"$XDG_CONFIG_HOME/kscreenlockerrc" <<EOF
[Daemon]
Autolock=false
LockOnResume=false
EOF
}

wait_for_kwin_wayland() {
    DE_WAYLAND=""
    for _ in $(seq 1 120); do
        if [ -S "$XDG_RUNTIME_DIR/wayland-kde" ]; then
            DE_WAYLAND="wayland-kde"
            return 0
        fi
        if ! kill -0 "$KWIN_PID" 2>/dev/null; then
            echo "[kde] ERROR: kwin_wayland exited early!" >&2
            cat /tmp/kpz-logs/kwin.log >&2 || true
            exit 1
        fi
        sleep 0.2
    done

    echo "[kde] ERROR: timed out waiting for kwin_wayland socket" >&2
    cat /tmp/kpz-logs/kwin.log >&2 || true
    exit 1
}

detect_xwayland_display() {
    DE_XDISPLAY=""
    for _ in $(seq 1 25); do
        for xs in /tmp/.X11-unix/X*; do
            if [ -S "$xs" ]; then
                DE_XDISPLAY=":$(basename "$xs" | sed 's/^X//')"
                return 0
            fi
        done
        sleep 0.1
    done
}

start_kde_daemons() {
    local kact
    kact="$(find /usr/libexec /usr/lib -name kactivitymanagerd 2>/dev/null | head -n1 || true)"
    if [ -n "$kact" ]; then
        WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" "$kact" >/tmp/kpz-logs/kactivitymanagerd.log 2>&1 &
    fi
    WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" kded6 >/tmp/kpz-logs/kded6.log 2>&1 &
    for _ in $(seq 1 30); do
        if qdbus6 org.kde.kded6 /kded >/dev/null 2>&1; then
            break
        fi
        sleep 0.1
    done
    # Load statusnotifierwatcher explicitly (normally triggered by plasma-session) so SNI tray icons work.
    qdbus6 org.kde.kded6 /kded loadModule statusnotifierwatcher >/dev/null 2>&1 || true

    kbuildsycoca6 --noincremental >/tmp/kpz-logs/sycoca.log 2>&1 || true
}

write_gtk_config
write_kwin_config

export XDG_CURRENT_DESKTOP=KDE
export XDG_SESSION_TYPE=wayland
export DESKTOP_SESSION=plasma
export XDG_MENU_PREFIX=plasma-
export KDE_FULL_SESSION=true
export KDE_SESSION_VERSION=6
export QT_QPA_PLATFORM=wayland

# Clear stale kdeglobals; color scheme is applied live once KWin + Plasma start.
rm -f "$XDG_CONFIG_HOME/kdeglobals"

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

wait_for_kwin_wayland
detect_xwayland_display

SWAYSOCK="$HOST_SWAYSOCK" swaymsg 'fullscreen enable' >/dev/null 2>&1 || true

# Propagate display env to session D-Bus so Qt daemons don't launch headless and abort via qFatal/SIGABRT.
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software \
dbus-update-activation-environment \
    WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
    DESKTOP_SESSION XDG_MENU_PREFIX KDE_FULL_SESSION KDE_SESSION_VERSION \
    QT_QPA_PLATFORM QT_QUICK_BACKEND >/dev/null 2>&1 || true

start_kde_daemons

WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
QT_QUICK_BACKEND=software \
plasmashell --no-respawn >/tmp/kpz-logs/plasmashell.log 2>&1 &

sleep 2.0
WAYLAND_DISPLAY="$DE_WAYLAND" DISPLAY="$DE_XDISPLAY" \
    plasma-apply-colorscheme "$COLOR_SCHEME" >/tmp/kpz-logs/colorscheme.log 2>&1 || true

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
