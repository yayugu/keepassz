#!/usr/bin/env bash
set -euo pipefail

source /tmp/host.env
if [ -f /tmp/session.env ]; then
    source /tmp/session.env
fi

cmd="${1:-status}"
shift || true

ensure_fixture() {
    local vault_path="${1:-$HOME/Vault.kdbx}"
    local count="${2:-50}"
    local password="${3:-demo1234}"
    if [ ! -f "$vault_path" ]; then
        if [ -x /target/debug/examples/gen_fixture ]; then
            /target/debug/examples/gen_fixture "$vault_path" "$count" "$password"
        else
            (cd /workspace && cargo run -p keepassz-core --example gen_fixture -- "$vault_path" "$count" "$password")
        fi
    fi
    # Also place a copy in ~/Documents so file managers show .kdbx alongside normal files
    mkdir -p "$HOME/Documents"
    cp -n "$vault_path" "$HOME/Documents/SampleVault.kdbx" 2>/dev/null || true
}

case "$cmd" in
    build)
        PROFILE="debug"
        CARGO_ARGS=()
        if [ "${1:-}" = "--release" ]; then
            PROFILE="release"
            CARGO_ARGS+=(--release)
        fi
        echo "[de-ctl] Building keepassz and gen_fixture (profile=$PROFILE)..."
        (cd /workspace && cargo build "${CARGO_ARGS[@]}" -p keepassz --bin keepassz)
        (cd /workspace && cargo build -p keepassz-core --example gen_fixture)
        ln -sf "/target/${PROFILE}/keepassz" "$HOME/.local/bin/keepassz"
        if [ -x /workspace/scripts/install-linux-desktop.sh ]; then
            /workspace/scripts/install-linux-desktop.sh
        fi
        if [ "$KPZ_DE" = "kde" ] && command -v kbuildsycoca6 >/dev/null 2>&1; then
            XDG_MENU_PREFIX=plasma- kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
        fi
        ensure_fixture "$HOME/Vault.kdbx" 50 demo1234
        echo "[de-ctl] Build complete: $(readlink -f "$HOME/.local/bin/keepassz")"
        ;;

    install-desktop)
        if [ -x /workspace/scripts/install-linux-desktop.sh ]; then
            /workspace/scripts/install-linux-desktop.sh
        fi
        if [ "$KPZ_DE" = "kde" ] && command -v kbuildsycoca6 >/dev/null 2>&1; then
            XDG_MENU_PREFIX=plasma- kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
        fi
        ;;

    theme)
        THEME="${1:?usage: de-ctl.sh theme <light|dark>}"
        if [ "$KPZ_DE" = "gnome" ]; then
            if [ "$THEME" = "dark" ]; then
                gsettings set org.gnome.desktop.interface color-scheme 'prefer-dark'
                gsettings set org.gnome.desktop.interface gtk-theme 'Yaru-dark'
            else
                gsettings set org.gnome.desktop.interface color-scheme 'default'
                gsettings set org.gnome.desktop.interface gtk-theme 'Yaru'
            fi
        elif [ "$KPZ_DE" = "kde" ]; then
            if [ "$THEME" = "dark" ]; then
                WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" DISPLAY="${DE_XDISPLAY:-}" plasma-apply-colorscheme BreezeDark || true
                GTK_DARK=1
            else
                WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" DISPLAY="${DE_XDISPLAY:-}" plasma-apply-colorscheme BreezeLight || true
                GTK_DARK=0
            fi
            for d in gtk-3.0 gtk-4.0; do
                mkdir -p "$XDG_CONFIG_HOME/$d"
                cat >"$XDG_CONFIG_HOME/$d/settings.ini" <<EOF
[Settings]
gtk-application-prefer-dark-theme=${GTK_DARK}
gtk-theme-name=Breeze
gtk-icon-theme-name=breeze
EOF
            done
        fi
        sed -i "s/^export KPZ_THEME=.*/export KPZ_THEME=\"${THEME}\"/" /tmp/session.env 2>/dev/null || true
        echo "[de-ctl] Theme set to $THEME"
        ;;

    scale)
        SCALE="${1:?usage: de-ctl.sh scale <1.0|1.25|1.5|2.0>}"
        if [ "$KPZ_DE" = "gnome" ]; then
            MON="$(WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" gdctl show 2>/dev/null | awk '/Monitor / {print $2; exit}' || true)"
            if [ -n "$MON" ]; then
                WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" gdctl set --logical-monitor --primary --scale "$SCALE" --monitor "$MON"
            else
                echo "[de-ctl] WARN: could not detect monitor via gdctl" >&2
                exit 1
            fi
        elif [ "$KPZ_DE" = "kde" ]; then
            OUT="$(WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '/Output:/ {print $3; exit}' || true)"
            if [ -n "$OUT" ]; then
                WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" kscreen-doctor "output.${OUT}.scale.${SCALE}"
            else
                echo "[de-ctl] WARN: could not detect output via kscreen-doctor" >&2
                exit 1
            fi
        fi
        sed -i "s/^export KPZ_SCALE=.*/export KPZ_SCALE=\"${SCALE}\"/" /tmp/session.env 2>/dev/null || true
        echo "[de-ctl] Scale set to $SCALE"
        ;;

    button-layout)
        RAW="${1:?usage: de-ctl.sh button-layout <gnome|ubuntu|macos|left|raw-layout>}"
        case "$RAW" in
            gnome|close-only) LAYOUT="appmenu:close" ;;
            ubuntu|windows|default) LAYOUT=":minimize,maximize,close" ;;
            macos|left) LAYOUT="close,minimize,maximize:" ;;
            elementary) LAYOUT="close:maximize" ;;
            *) LAYOUT="$RAW" ;;
        esac
        if [ "$KPZ_DE" = "gnome" ]; then
            gsettings set org.gnome.desktop.wm.preferences button-layout "$LAYOUT"
        elif [ "$KPZ_DE" = "kde" ]; then
            python3 - "$LAYOUT" "$XDG_CONFIG_HOME" <<'PY'
import configparser, pathlib, sys
layout, cfg_dir = sys.argv[1], pathlib.Path(sys.argv[2])
left_s, right_s = (layout.split(":", 1) if ":" in layout else ("", layout))
def conv(side):
    m = {"minimize": "I", "maximize": "A", "close": "X"}
    return "".join(m.get(t.strip(), "") for t in side.split(",") if t.strip())
kwinrc = cfg_dir / "kwinrc"
cp = configparser.RawConfigParser()
cp.optionxform = str
if kwinrc.exists():
    cp.read(kwinrc)
if not cp.has_section("org.kde.kdecoration2"):
    cp.add_section("org.kde.kdecoration2")
cp.set("org.kde.kdecoration2", "ButtonsOnLeft", conv(left_s))
cp.set("org.kde.kdecoration2", "ButtonsOnRight", conv(right_s))
with kwinrc.open("w") as f:
    cp.write(f, space_around_delimiters=False)
for g in ("gtk-3.0", "gtk-4.0"):
    p = cfg_dir / g / "settings.ini"
    p.parent.mkdir(parents=True, exist_ok=True)
    gcp = configparser.RawConfigParser()
    gcp.optionxform = str
    if p.exists():
        gcp.read(p)
    if not gcp.has_section("Settings"):
        gcp.add_section("Settings")
    gcp.set("Settings", "gtk-decoration-layout", layout)
    with p.open("w") as f:
        gcp.write(f, space_around_delimiters=False)
PY
            dbus-send --session --type=signal /KWin org.kde.KWin.reloadConfig >/dev/null 2>&1 || true
        fi
        sed -i "s/^export KPZ_BUTTON_LAYOUT=.*/export KPZ_BUTTON_LAYOUT=\"${LAYOUT}\"/" /tmp/session.env 2>/dev/null || true
        echo "[de-ctl] Button layout set to $LAYOUT"
        ;;

    launch)
        TARGET="${1:?usage: de-ctl.sh launch <keepassz|files|launcher> ...}"
        shift || true
        case "$TARGET" in
            keepassz)
                BACKEND="wayland"
                VAULT="$HOME/Vault.kdbx"
                FRESH=0
                KPZ_THEME_OVERRIDE=""
                while [ $# -gt 0 ]; do
                    case "$1" in
                        --backend) BACKEND="$2"; shift 2 ;;
                        --vault) VAULT="$2"; shift 2 ;;
                        --fresh) FRESH=1; shift ;;
                        --dark) KPZ_THEME_OVERRIDE="dark"; shift ;;
                        --light) KPZ_THEME_OVERRIDE="light"; shift ;;
                        *) shift ;;
                    esac
                done
                if [ ! -x "$HOME/.local/bin/keepassz" ]; then
                    if [ -x /target/debug/keepassz ]; then
                        ln -sf /target/debug/keepassz "$HOME/.local/bin/keepassz"
                    elif [ -x /target/release/keepassz ]; then
                        ln -sf /target/release/keepassz "$HOME/.local/bin/keepassz"
                    else
                        echo "[de-ctl] keepassz binary not built yet; run 'build' first" >&2
                        exit 1
                    fi
                fi
                ensure_fixture "$VAULT" 50 demo1234
                pkill -x keepassz 2>/dev/null || true
                sleep 0.2
                CFG_DIR="/tmp/kpz-app-cfg"
                if [ "$FRESH" = "1" ]; then
                    rm -rf "$CFG_DIR"
                fi
                mkdir -p "$CFG_DIR/keepassz" /tmp/kpz-browser-home
                if [ -n "$KPZ_THEME_OVERRIDE" ]; then
                    DARK_BOOL="false"
                    [ "$KPZ_THEME_OVERRIDE" = "dark" ] && DARK_BOOL="true"
                    cat >"$CFG_DIR/keepassz/config.json" <<EOF
{"dark_mode": ${DARK_BOOL}}
EOF
                fi
                if [ "$BACKEND" = "x11" ]; then
                    if [ -z "${DE_XDISPLAY:-}" ]; then
                        echo "[de-ctl] ERROR: XWayland DISPLAY is not available in this session" >&2
                        exit 1
                    fi
                    echo "[de-ctl] Launching keepassz (backend=x11 DISPLAY=$DE_XDISPLAY)"
                    XAUTH_ENV=()
                    if [ -n "${DE_XAUTHORITY:-}" ] && [ -f "$DE_XAUTHORITY" ]; then
                        XAUTH_ENV+=(XAUTHORITY="$DE_XAUTHORITY")
                    fi
                    env \
                        WAYLAND_DISPLAY="" \
                        DISPLAY="$DE_XDISPLAY" \
                        "${XAUTH_ENV[@]}" \
                        XDG_CONFIG_HOME="$CFG_DIR" \
                        KEEPASSZ_BROWSER_HOME="/tmp/kpz-browser-home" \
                        KEEPASSZ_BROWSER_SOCKET="/tmp/kpz-browser.sock" \
                        "$HOME/.local/bin/keepassz" "$VAULT" >/tmp/kpz-logs/keepassz.log 2>&1 &
                else
                    echo "[de-ctl] Launching keepassz (backend=wayland WAYLAND_DISPLAY=$DE_WAYLAND_DISPLAY)"
                    env \
                        WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" \
                        DISPLAY="${DE_XDISPLAY:-}" \
                        XDG_CONFIG_HOME="$CFG_DIR" \
                        KEEPASSZ_BROWSER_HOME="/tmp/kpz-browser-home" \
                        KEEPASSZ_BROWSER_SOCKET="/tmp/kpz-browser.sock" \
                        "$HOME/.local/bin/keepassz" "$VAULT" >/tmp/kpz-logs/keepassz.log 2>&1 &
                fi
                echo "[de-ctl] keepassz started (pid=$!)"
                ;;

            files)
                DIR="${1:-$HOME/Documents}"
                ensure_fixture "$HOME/Vault.kdbx" 50 demo1234
                if [ "$KPZ_DE" = "gnome" ]; then
                    WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" DISPLAY="${DE_XDISPLAY:-}" \
                        nautilus --new-window "$DIR" >/tmp/kpz-logs/files.log 2>&1 &
                elif [ "$KPZ_DE" = "kde" ]; then
                    WAYLAND_DISPLAY="$DE_WAYLAND_DISPLAY" DISPLAY="${DE_XDISPLAY:-}" \
                        QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software \
                        dolphin "$DIR" >/tmp/kpz-logs/files.log 2>&1 &
                fi
                echo "[de-ctl] File manager launched for $DIR (pid=$!)"
                ;;

            launcher)
                if [ "$KPZ_DE" = "gnome" ]; then
                    gdbus call --session --dest org.gnome.Shell \
                        --object-path /org/gnome/Shell \
                        --method org.freedesktop.DBus.Properties.Set \
                        org.gnome.Shell OverviewActive "<true>" >/dev/null 2>&1 \
                        || python3 /opt/linux-verify/vnc_input.py click 35 16
                elif [ "$KPZ_DE" = "kde" ]; then
                    dbus-send --session --type=method_call \
                        --dest=org.kde.plasmashell /PlasmaShell \
                        org.kde.PlasmaShell.activateLauncherMenu >/dev/null 2>&1 \
                        || python3 /opt/linux-verify/vnc_input.py click 36 "$((KPZ_HEIGHT - 32))"
                fi
                echo "[de-ctl] Toggled application launcher"
                ;;

            *)
                echo "Unknown launch target: $TARGET" >&2
                exit 1
                ;;
        esac
        ;;

    kill-apps)
        pkill -x keepassz 2>/dev/null || true
        pkill -x nautilus 2>/dev/null || true
        pkill -x dolphin 2>/dev/null || true
        echo "[de-ctl] Stopped apps"
        ;;

    status)
        python3 - <<'PY'
import json, os, shutil, subprocess
out = {
    "de": os.environ.get("KPZ_DE", ""),
    "width": int(os.environ.get("KPZ_WIDTH", "0") or 0),
    "height": int(os.environ.get("KPZ_HEIGHT", "0") or 0),
    "scale": os.environ.get("KPZ_SCALE", ""),
    "theme": os.environ.get("KPZ_THEME", ""),
    "button_layout": os.environ.get("KPZ_BUTTON_LAYOUT", ""),
    "host_wayland": os.environ.get("HOST_WAYLAND_DISPLAY", ""),
    "de_wayland": os.environ.get("DE_WAYLAND_DISPLAY", ""),
    "de_xdisplay": os.environ.get("DE_XDISPLAY", ""),
    "ready": os.path.exists("/tmp/kpz-ready"),
    "binary_built": os.path.exists(os.path.expanduser("~/.local/bin/keepassz")),
    "desktop_installed": os.path.exists(os.path.expanduser("~/.local/share/applications/org.keepassz.KeePassZ.desktop")),
}
for proc in ("sway", "wayvnc", "gnome-shell", "kwin_wayland", "plasmashell", "keepassz", "nautilus", "dolphin"):
    res = subprocess.run(["pgrep", "-x", proc], capture_output=True)
    out[f"proc_{proc}"] = (res.returncode == 0)
print(json.dumps(out, indent=2))
PY
        ;;

    *)
        echo "Unknown command: $cmd" >&2
        exit 1
        ;;
esac
