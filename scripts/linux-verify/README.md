# Linux Desktop Verification Sandbox (`scripts/linux-verify/`)

On-demand, container-based Ubuntu 26.04 LTS desktop sandbox for testing KeePassZ on mainstream Linux desktop environments from **any host OS** (Omarchy/Hyprland, Ubuntu, Windows Docker Desktop, macOS).

Uses **Podman** (rootless, auto-detected first) or **Docker**, runs GPU-free via Mesa **lavapipe** (software Vulkan), builds native-architecture images (`x86_64` or `arm64`) locally, and shares Cargo build caches across GNOME and KDE via named volumes.

## What You Can Test

| Dimension | Values | Notes |
|---|---|---|
| **Desktop (`--de`)** | `gnome`, `kde` | **GNOME 50** (Wayland CSD + Nautilus + Yaru) / **KDE Plasma 6.6** (Wayland SSD + Dolphin + Breeze) |
| **Scaling (`--scale`)** | `1.0`, `1.25`, `1.5`, `2.0`, ... | Real Wayland fractional scaling (`gdctl` on GNOME, `kwin_wayland` / `kscreen-doctor` on KDE) |
| **OS Theme (`--theme`)** | `light`, `dark` | Live system light/dark switching (window chrome, file manager, launcher, portals) |
| **Button Layout (`--button-layout`)** | `gnome` (`appmenu:close`), `ubuntu` (`:minimize,maximize,close`), `macos` (`close,minimize,maximize:`), `elementary` (`close:maximize`) | Live CSD caption button layout testing |
| **Display Backend (`--backend`)** | `wayland`, `x11` | Native Wayland or XWayland (`WAYLAND_DISPLAY=""`) |
| **Desktop Integration** | Auto-installed | Runs `scripts/install-linux-desktop.sh` so launcher, taskbar/dock, and file manager icons can be verified |

## Quick Start (Humans & Agents)

Requires Python 3 (standard library only) and either `podman` or `docker`.

```bash
# 1. Start GNOME (first run builds the image locally; --build compiles KeePassZ into the shared cache volume)
python3 scripts/linux-verify/verify.py up --de gnome --scale 1.25 --theme light --build

# Human interactive viewing: open the printed noVNC URL in any browser
#   http://127.0.0.1:6080/vnc.html?autoconnect=1&resize=scale

# 2. Launch KeePassZ (Wayland or X11)
python3 scripts/linux-verify/verify.py launch keepassz --backend wayland --app-theme light
python3 scripts/linux-verify/verify.py launch keepassz --backend x11 --app-theme dark

# 3. Inspect file manager (.kdbx files) and app launcher (desktop icon)
python3 scripts/linux-verify/verify.py launch files
python3 scripts/linux-verify/verify.py launch launcher

# 4. Switch theme, fractional scale, or window button layout live
python3 scripts/linux-verify/verify.py theme dark
python3 scripts/linux-verify/verify.py scale 1.5
python3 scripts/linux-verify/verify.py button-layout gnome   # close-only (appmenu:close)
python3 scripts/linux-verify/verify.py button-layout macos   # left-aligned (close,minimize,maximize:)
python3 scripts/linux-verify/verify.py button-layout ubuntu  # right-aligned (:minimize,maximize,close)

# 5. Capture screenshots (with optional 100px coordinate grid) and drive input
python3 scripts/linux-verify/verify.py shot .dev/linux-shots/gnome.png --grid
python3 scripts/linux-verify/verify.py seq "click:720,515" "type:demo1234" "key:Return" "sleep:1.5" "shot:.dev/linux-shots/unlocked.png"

# 6. Start KDE Plasma (reuses the binary already compiled in the shared /target volume!)
python3 scripts/linux-verify/verify.py up --de kde --port 6081 --scale 1.25 --theme dark
python3 scripts/linux-verify/verify.py --de kde launch keepassz --app-theme dark

# 7. Tear down containers when finished (keeps Cargo build cache volumes; add --purge-cache to remove them)
python3 scripts/linux-verify/verify.py down
```

## Subcommands Reference

- `build-image --de gnome|kde|all [--no-cache]` — Pre-build container image(s)
- `up --de gnome|kde [--scale 1.0] [--theme light|dark] [--size 1440x900] [--port 6080] [--build]` — Start a desktop session
- `down [--de gnome|kde|all] [--purge-cache]` — Stop and remove containers
- `status` — Print JSON status of GNOME/KDE sessions and running processes
- `build [--release]` — Compile `keepassz` + `gen_fixture` inside the container into shared cache volumes
- `launch keepassz|files|launcher [--backend wayland|x11] [--app-theme light|dark] [--fresh]` — Launch apps
- `kill-apps` — Close KeePassZ and file managers inside the session
- `theme light|dark` — Toggle OS color scheme live
- `scale <factor>` — Change display scale live (e.g. `1.0`, `1.25`, `1.5`, `2.0`)
- `shot [path.png] [--grid] [--step 100]` — Capture full desktop screenshot to host (defaults to `.dev/linux-shots/`)
- `click / rclick / dclick / move / drag / scroll / type / key / seq` — RFB (VNC) input automation (no `/dev/uinput` required)
- `logs [name]` — View session/app logs from `/tmp/kpz-logs/`
- `shell` — Open an interactive bash shell inside the container
