#!/usr/bin/env python3
"""Cross-platform Linux desktop verification harness for KeePassZ (Podman & Docker).

Runs isolated Ubuntu 26.04 GNOME (Wayland CSD + Nautilus + Yaru) or KDE Plasma
(Wayland SSD + Dolphin + Breeze) sessions with Mesa lavapipe (software Vulkan),
XWayland, fractional scaling, live light/dark switching, noVNC for humans, and
screenshot + RFB input automation for agents.

Zero external Python dependencies — runs on Linux, Windows, and macOS.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent.parent
DEFAULT_SHOT_DIR = REPO_ROOT / ".dev" / "linux-shots"

CARGO_VOL = "keepassz-verify-cargo"
TARGET_VOL = "keepassz-verify-target"


def image_name(de: str) -> str:
    return f"keepassz-verify:{de}"


def container_name(de: str) -> str:
    return f"keepassz-verify-{de}"


def detect_runtime(requested: str) -> str:
    if requested != "auto":
        if not shutil.which(requested):
            raise SystemExit(f"Container runtime '{requested}' not found in PATH")
        return requested

    # Prefer rootless podman when usable, otherwise fall back to docker.
    for cand in ("podman", "docker"):
        if shutil.which(cand):
            res = subprocess.run([cand, "info"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if res.returncode == 0:
                return cand
    raise SystemExit("Neither usable 'podman' nor 'docker' runtime was found.")


def run_cmd(
    cmd: list[str],
    *,
    check: bool = True,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        check=check,
        text=True,
        capture_output=capture,
    )


def ensure_volumes(rt: str) -> None:
    for vol in (CARGO_VOL, TARGET_VOL):
        res = run_cmd([rt, "volume", "inspect", vol], check=False, capture=True)
        if res.returncode != 0:
            run_cmd([rt, "volume", "create", vol], capture=True)


def image_exists(rt: str, de: str) -> bool:
    res = run_cmd([rt, "image", "inspect", image_name(de)], check=False, capture=True)
    return res.returncode == 0


def container_running(rt: str, de: str) -> bool:
    res = run_cmd(
        [rt, "inspect", "-f", "{{.State.Running}}", container_name(de)],
        check=False,
        capture=True,
    )
    return res.returncode == 0 and res.stdout.strip() == "true"


def find_active_de(rt: str, requested_de: str | None) -> str:
    if requested_de:
        return requested_de
    for de in ("gnome", "kde"):
        if container_running(rt, de):
            return de
    raise SystemExit("No verification container is running. Start one with: verify.py up --de gnome|kde")


def exec_in(
    rt: str,
    de: str,
    inner_cmd: list[str],
    *,
    capture: bool = False,
    check: bool = True,
    interactive: bool = False,
) -> subprocess.CompletedProcess[str]:
    cmd = [rt, "exec"]
    if interactive:
        cmd.append("-it")
    cmd.append(container_name(de))
    cmd.extend(inner_cmd)
    return run_cmd(cmd, check=check, capture=capture)


def cmd_build_image(rt: str, args: argparse.Namespace) -> int:
    targets = ["gnome", "kde"] if args.de == "all" else [args.de]
    for de in targets:
        print(f"[verify] Building image {image_name(de)} using {rt} ...")
        cmd = [rt, "build", "--target", de, "-t", image_name(de)]
        if args.no_cache:
            cmd.append("--no-cache")
        cmd.append(str(SCRIPT_DIR))
        run_cmd(cmd)
    return 0


def cmd_up(rt: str, args: argparse.Namespace) -> int:
    de = args.de
    if not image_exists(rt, de) or args.rebuild_image:
        cmd_build_image(rt, argparse.Namespace(de=de, no_cache=False))

    ensure_volumes(rt)

    # Replace existing container of the same DE cleanly
    run_cmd([rt, "rm", "-f", container_name(de)], check=False, capture=True)

    width, height = args.size.lower().split("x", 1)
    cmd = [
        rt,
        "run",
        "-d",
        "--name",
        container_name(de),
        "--shm-size=1g",
        "--ulimit",
        "core=0",
        "-p",
        f"127.0.0.1:{args.port}:6080",
        "-e",
        f"KPZ_DE={de}",
        "-e",
        f"KPZ_WIDTH={width}",
        "-e",
        f"KPZ_HEIGHT={height}",
        "-e",
        f"KPZ_SCALE={args.scale}",
        "-e",
        f"KPZ_THEME={args.theme}",
        "-e",
        f"KPZ_BUTTON_LAYOUT={args.button_layout}",
        "-v",
        f"{REPO_ROOT}:/workspace:ro",
        "-v",
        f"{CARGO_VOL}:/cargo",
        "-v",
        f"{TARGET_VOL}:/target",
    ]
    if rt == "podman":
        cmd.extend(["--userns=keep-id:uid=1000,gid=1000"])
    cmd.append(image_name(de))

    print(f"[verify] Starting {container_name(de)} ({de}, {width}x{height}, scale={args.scale}, theme={args.theme}) ...")
    run_cmd(cmd)

    # Wait for desktop session readiness
    deadline = time.time() + args.timeout
    while time.time() < deadline:
        if not container_running(rt, de):
            print("[verify] ERROR: container exited during startup. Logs:", file=sys.stderr)
            run_cmd([rt, "logs", container_name(de)], check=False)
            return 1
        res = exec_in(rt, de, ["test", "-f", "/tmp/kpz-ready"], check=False, capture=True)
        if res.returncode == 0:
            break
        time.sleep(0.5)
    else:
        print("[verify] ERROR: timed out waiting for desktop session. Logs:", file=sys.stderr)
        run_cmd([rt, "logs", container_name(de)], check=False)
        return 1

    print(f"[verify] Ready! Open noVNC in your browser:")
    print(f"         http://127.0.0.1:{args.port}/vnc.html?autoconnect=1&resize=scale")

    if args.build:
        exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "build"])
    return 0


def cmd_down(rt: str, args: argparse.Namespace) -> int:
    targets = ["gnome", "kde"] if args.de == "all" else [args.de]
    for de in targets:
        res = run_cmd([rt, "rm", "-f", container_name(de)], check=False, capture=True)
        if res.returncode == 0:
            print(f"[verify] Stopped {container_name(de)}")
    if args.purge_cache:
        for vol in (CARGO_VOL, TARGET_VOL):
            run_cmd([rt, "volume", "rm", "-f", vol], check=False, capture=True)
        print("[verify] Removed cargo/target cache volumes")
    return 0


def cmd_status(rt: str, args: argparse.Namespace) -> int:
    targets = [args.de] if args.de else ["gnome", "kde"]
    result: dict[str, object] = {"runtime": rt, "sessions": {}}
    for de in targets:
        if container_running(rt, de):
            res = exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "status"], check=False, capture=True)
            if res.returncode == 0:
                try:
                    result["sessions"][de] = json.loads(res.stdout)  # type: ignore[index]
                except json.JSONDecodeError:
                    result["sessions"][de] = {"running": True, "raw": res.stdout}  # type: ignore[index]
            else:
                result["sessions"][de] = {"running": True, "error": res.stderr}  # type: ignore[index]
        else:
            result["sessions"][de] = {"running": False, "image_built": image_exists(rt, de)}  # type: ignore[index]
    print(json.dumps(result, indent=2))
    return 0


def cmd_build(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    inner = ["/opt/linux-verify/de-ctl.sh", "build"]
    if args.release:
        inner.append("--release")
    exec_in(rt, de, inner)
    return 0


def cmd_theme(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "theme", args.mode])
    return 0


def cmd_scale(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "scale", str(args.factor)])
    return 0


def cmd_button_layout(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "button-layout", args.layout])
    return 0


def cmd_launch(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    inner = ["/opt/linux-verify/de-ctl.sh", "launch", args.target]
    if args.target == "keepassz":
        inner.extend(["--backend", args.backend])
        if args.fresh:
            inner.append("--fresh")
        if args.app_theme == "dark":
            inner.append("--dark")
        elif args.app_theme == "light":
            inner.append("--light")
        if args.vault:
            inner.extend(["--vault", args.vault])
    elif args.target == "files" and args.dir:
        inner.append(args.dir)
    exec_in(rt, de, inner)
    return 0


def cmd_kill_apps(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    exec_in(rt, de, ["/opt/linux-verify/de-ctl.sh", "kill-apps"])
    return 0


def copy_out(rt: str, de: str, container_path: str, host_path: Path) -> None:
    host_path.parent.mkdir(parents=True, exist_ok=True)
    run_cmd([rt, "cp", f"{container_name(de)}:{container_path}", str(host_path)])


def cmd_shot(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    if args.output:
        host_out = Path(args.output)
    else:
        DEFAULT_SHOT_DIR.mkdir(parents=True, exist_ok=True)
        ts = datetime.now().strftime("%Y%m%d_%H%M%S")
        suffix = "_grid" if args.grid else ""
        host_out = DEFAULT_SHOT_DIR / f"{de}_{ts}{suffix}.png"

    tmp_in = f"/tmp/shot_{os.getpid()}.png"
    inner = ["python3", "/opt/linux-verify/shot.py", tmp_in]
    if args.grid:
        inner.extend(["--grid", "--step", str(args.step)])
    exec_in(rt, de, inner, capture=True)
    copy_out(rt, de, tmp_in, host_out)
    exec_in(rt, de, ["rm", "-f", tmp_in], check=False, capture=True)
    print(str(host_out.resolve()))
    return 0


def cmd_input(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    if args.subcmd == "seq":
        # Translate host-side shot:/shot-grid: destinations to temp paths inside container, then copy back
        rewritten: list[str] = []
        shots_to_copy: list[tuple[str, Path]] = []
        for idx, op in enumerate(args.ops):
            if op.startswith("shot:") or op.startswith("shot-grid:"):
                kind, dest = op.split(":", 1)
                cpath = f"/tmp/seq_shot_{os.getpid()}_{idx}.png"
                rewritten.append(f"{kind}:{cpath}")
                shots_to_copy.append((cpath, Path(dest)))
            else:
                rewritten.append(op)
        exec_in(rt, de, ["python3", "/opt/linux-verify/vnc_input.py", "seq", *rewritten])
        for cpath, hpath in shots_to_copy:
            copy_out(rt, de, cpath, hpath)
            exec_in(rt, de, ["rm", "-f", cpath], check=False, capture=True)
            print(str(hpath.resolve()))
        return 0

    exec_in(rt, de, ["python3", "/opt/linux-verify/vnc_input.py", args.subcmd, *args.rest])
    return 0


def cmd_logs(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    if args.name:
        exec_in(rt, de, ["cat", f"/tmp/kpz-logs/{args.name}.log"])
    else:
        exec_in(rt, de, ["sh", "-c", "ls -la /tmp/kpz-logs && head -n 40 /tmp/kpz-logs/*.log"])
    return 0


def cmd_shell(rt: str, args: argparse.Namespace) -> int:
    de = find_active_de(rt, args.de)
    exec_in(rt, de, ["bash", "-l"], interactive=True)
    return 0


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="KeePassZ Linux desktop verification harness (GNOME / KDE via Podman/Docker)")
    p.add_argument("--runtime", choices=["auto", "podman", "docker"], default="auto", help="Container runtime")
    p.add_argument("--de", choices=["gnome", "kde"], default=None, help="Target running DE (auto-detects if omitted)")

    sub = p.add_subparsers(dest="subcmd", required=True)

    bi = sub.add_parser("build-image", help="Build verification container image(s)")
    bi.add_argument("--de", choices=["gnome", "kde", "all"], default="gnome")
    bi.add_argument("--no-cache", action="store_true")

    up = sub.add_parser("up", help="Start a GNOME or KDE verification container")
    up.add_argument("--de", choices=["gnome", "kde"], default="gnome")
    up.add_argument("--scale", default="1.0", help="Display scale factor (e.g. 1.0, 1.25, 1.5, 2.0)")
    up.add_argument("--theme", choices=["light", "dark"], default="light")
    up.add_argument(
        "--button-layout",
        default=":minimize,maximize,close",
        help="Window button layout (e.g. 'appmenu:close', ':minimize,maximize,close', 'close,minimize,maximize:')",
    )
    up.add_argument("--size", default="1440x900", help="Virtual display WxH (default: 1440x900)")
    up.add_argument("--port", type=int, default=6080, help="Local noVNC port (default: 6080)")
    up.add_argument("--timeout", type=int, default=90, help="Startup readiness timeout in seconds")
    up.add_argument("--build", action="store_true", help="Also build keepassz inside container right after startup")
    up.add_argument("--rebuild-image", action="store_true", help="Force rebuild of container image")

    dn = sub.add_parser("down", help="Stop and remove verification container(s)")
    dn.add_argument("--de", choices=["gnome", "kde", "all"], default="all")
    dn.add_argument("--purge-cache", action="store_true", help="Also delete cargo/target cache volumes")

    sub.add_parser("status", help="Show running status and desktop metadata as JSON")

    b = sub.add_parser("build", help="Build keepassz + gen_fixture inside the running container")
    b.add_argument("--release", action="store_true")

    th = sub.add_parser("theme", help="Switch OS theme live (light|dark)")
    th.add_argument("mode", choices=["light", "dark"])

    sc = sub.add_parser("scale", help="Switch display scale factor live (e.g. 1.0, 1.25, 1.5, 2.0)")
    sc.add_argument("factor")

    bl = sub.add_parser(
        "button-layout",
        help="Switch OS window button layout live (gnome|ubuntu|macos|elementary or raw 'left:right')",
    )
    bl.add_argument("layout")

    ln = sub.add_parser("launch", help="Launch keepassz, file manager, or app launcher inside DE")
    ln.add_argument("target", choices=["keepassz", "files", "launcher"])
    ln.add_argument("--backend", choices=["wayland", "x11"], default="wayland")
    ln.add_argument("--app-theme", choices=["light", "dark"], default=None, help="Seed KeePassZ config dark_mode")
    ln.add_argument("--fresh", action="store_true", help="Reset KeePassZ config before launching")
    ln.add_argument("--vault", default=None, help="Path to .kdbx inside container")
    ln.add_argument("--dir", default=None, help="Directory to open in file manager")

    sub.add_parser("kill-apps", help="Close KeePassZ and file managers inside container")

    sh = sub.add_parser("shot", help="Capture desktop screenshot to host")
    sh.add_argument("output", nargs="?", default=None, help="Output PNG path (default: .dev/linux-shots/...)")
    sh.add_argument("--grid", action="store_true", help="Overlay 100px coordinate grid")
    sh.add_argument("--step", type=int, default=100)

    for icmd in ("click", "rclick", "dclick", "move", "drag", "scroll", "type", "key"):
        sp = sub.add_parser(icmd, help=f"Send VNC {icmd} input to desktop")
        sp.add_argument("rest", nargs="+")

    sq = sub.add_parser("seq", help="Run a sequence of VNC input/sleep/shot operations")
    sq.add_argument("ops", nargs="+")

    lg = sub.add_parser("logs", help="Show container desktop/app logs")
    lg.add_argument("name", nargs="?", default=None)

    sub.add_parser("shell", help="Open interactive bash shell inside container")
    return p


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    rt = detect_runtime(args.runtime)

    dispatch = {
        "build-image": cmd_build_image,
        "up": cmd_up,
        "down": cmd_down,
        "status": cmd_status,
        "build": cmd_build,
        "theme": cmd_theme,
        "scale": cmd_scale,
        "button-layout": cmd_button_layout,
        "launch": cmd_launch,
        "kill-apps": cmd_kill_apps,
        "shot": cmd_shot,
        "logs": cmd_logs,
        "shell": cmd_shell,
    }
    if args.subcmd in dispatch:
        return dispatch[args.subcmd](rt, args)
    return cmd_input(rt, args)


if __name__ == "__main__":
    raise SystemExit(main())
