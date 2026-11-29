#!/usr/bin/env python3
"""Minimal RFB 3.8 (VNC) input injector for wayvnc (zero external dependencies, no /dev/uinput).

Supports:
  click <x> <y>
  rclick <x> <y>
  dclick <x> <y>
  move <x> <y>
  drag <x1> <y1> <x2> <y2>
  scroll <x> <y> <delta>      (positive = up, negative = down)
  type <text>
  key <combo>                 (e.g. Return, Escape, super, super+a, ctrl+l, alt+F4)
  seq <op1> <op2> ...         (click:x,y | rclick:x,y | dclick:x,y | move:x,y | drag:x1,y1,x2,y2 |
                               scroll:x,y,delta | type:text | key:combo | sleep:sec |
                               shot:path | shot-grid:path)
"""

from __future__ import annotations

import socket
import struct
import subprocess
import sys
import time

KEYSYMS: dict[str, int] = {
    "backspace": 0xFF08,
    "tab": 0xFF09,
    "return": 0xFF0D,
    "enter": 0xFF0D,
    "escape": 0xFF1B,
    "esc": 0xFF1B,
    "delete": 0xFFFF,
    "home": 0xFF50,
    "left": 0xFF51,
    "up": 0xFF52,
    "right": 0xFF53,
    "down": 0xFF54,
    "pageup": 0xFF55,
    "pagedown": 0xFF56,
    "end": 0xFF57,
    "insert": 0xFF63,
    "space": 0x0020,
    "comma": 0x002C,
    "period": 0x002E,
    "slash": 0x002F,
    "minus": 0x002D,
    "equal": 0x003D,
    "shift": 0xFFE1,
    "shift_l": 0xFFE1,
    "shift_r": 0xFFE2,
    "ctrl": 0xFFE3,
    "control": 0xFFE3,
    "ctrl_l": 0xFFE3,
    "alt": 0xFFE9,
    "alt_l": 0xFFE9,
    "super": 0xFFEB,
    "meta": 0xFFEB,
    "super_l": 0xFFEB,
    "f1": 0xFFBE,
    "f2": 0xFFBF,
    "f3": 0xFFC0,
    "f4": 0xFFC1,
    "f5": 0xFFC2,
    "f6": 0xFFC3,
    "f7": 0xFFC4,
    "f8": 0xFFC5,
    "f9": 0xFFC6,
    "f10": 0xFFC7,
    "f11": 0xFFC8,
    "f12": 0xFFC9,
}

SHIFTED_CHARS = set('~!@#$%^&*()_+{}|:"<>?ABCDEFGHIJKLMNOPQRSTUVWXYZ')


def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise EOFError("VNC server closed connection")
        buf.extend(chunk)
    return bytes(buf)


class VncClient:
    def __init__(self, host: str = "127.0.0.1", port: int = 5900) -> None:
        self.sock = socket.create_connection((host, port), timeout=5.0)
        self._handshake()

    def _handshake(self) -> None:
        ver = recv_exact(self.sock, 12)
        if not ver.startswith(b"RFB "):
            raise RuntimeError(f"Unexpected VNC greeting: {ver!r}")
        # Negotiate RFB 3.8
        self.sock.sendall(b"RFB 003.008\n")
        num_sec = recv_exact(self.sock, 1)[0]
        if num_sec == 0:
            err_len = struct.unpack("!I", recv_exact(self.sock, 4))[0]
            msg = recv_exact(self.sock, err_len).decode(errors="replace")
            raise RuntimeError(f"VNC handshake failed: {msg}")
        sec_types = recv_exact(self.sock, num_sec)
        if 1 not in sec_types:
            raise RuntimeError(f"VNC server does not offer None auth: {list(sec_types)}")
        self.sock.sendall(b"\x01")
        sec_result = struct.unpack("!I", recv_exact(self.sock, 4))[0]
        if sec_result != 0:
            raise RuntimeError(f"VNC auth failed: {sec_result}")
        # ClientInit (shared=1)
        self.sock.sendall(b"\x01")
        # ServerInit: width(2), height(2), pixel_format(16), name_len(4), name
        hdr = recv_exact(self.sock, 24)
        self.width, self.height = struct.unpack("!HH", hdr[:4])
        name_len = struct.unpack("!I", hdr[20:24])[0]
        recv_exact(self.sock, name_len)
        # Allow wayvnc a brief moment to register virtual keyboard/pointer before first event
        time.sleep(0.08)

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass

    def pointer(self, x: int, y: int, mask: int = 0) -> None:
        x = max(0, min(self.width - 1, int(x)))
        y = max(0, min(self.height - 1, int(y)))
        self.sock.sendall(struct.pack("!BBHH", 5, mask, x, y))

    def key_event(self, keysym: int, down: bool) -> None:
        self.sock.sendall(struct.pack("!BBHI", 4, 1 if down else 0, 0, keysym))

    def move(self, x: int, y: int) -> None:
        self.pointer(x, y, 0)
        time.sleep(0.03)

    def click(self, x: int, y: int, button_mask: int = 1) -> None:
        self.pointer(x, y, 0)
        time.sleep(0.03)
        self.pointer(x, y, button_mask)
        time.sleep(0.05)
        self.pointer(x, y, 0)
        time.sleep(0.05)

    def dclick(self, x: int, y: int) -> None:
        self.click(x, y, 1)
        time.sleep(0.06)
        self.click(x, y, 1)

    def drag(self, x1: int, y1: int, x2: int, y2: int, steps: int = 12) -> None:
        self.pointer(x1, y1, 0)
        time.sleep(0.04)
        self.pointer(x1, y1, 1)
        time.sleep(0.05)
        for i in range(1, steps + 1):
            nx = int(x1 + (x2 - x1) * i / steps)
            ny = int(y1 + (y2 - y1) * i / steps)
            self.pointer(nx, ny, 1)
            time.sleep(0.015)
        self.pointer(x2, y2, 0)
        time.sleep(0.06)

    def scroll(self, x: int, y: int, delta: int) -> None:
        # RFB bit 3 (mask 8) = wheel up, bit 4 (mask 16) = wheel down
        mask = 8 if delta > 0 else 16
        self.pointer(x, y, 0)
        time.sleep(0.02)
        for _ in range(abs(delta)):
            self.pointer(x, y, mask)
            time.sleep(0.02)
            self.pointer(x, y, 0)
            time.sleep(0.03)

    def send_key_combo(self, combo: str) -> None:
        parts = [p.strip() for p in combo.split("+") if p.strip()]
        syms: list[int] = []
        for p in parts:
            low = p.lower()
            if low in KEYSYMS:
                syms.append(KEYSYMS[low])
            elif len(p) == 1:
                syms.append(ord(p))
            else:
                raise ValueError(f"Unknown key name: {p!r}")
        for sym in syms:
            self.key_event(sym, True)
            time.sleep(0.02)
        for sym in reversed(syms):
            self.key_event(sym, False)
            time.sleep(0.02)
        time.sleep(0.04)

    def type_text(self, text: str) -> None:
        for ch in text:
            if ch == "\n":
                self.send_key_combo("Return")
                continue
            if ch == "\t":
                self.send_key_combo("Tab")
                continue
            code = ord(ch)
            sym = code if 0x20 <= code <= 0x7E else (0x01000000 | code)
            need_shift = ch in SHIFTED_CHARS
            if need_shift:
                self.key_event(KEYSYMS["shift"], True)
                time.sleep(0.01)
            self.key_event(sym, True)
            time.sleep(0.015)
            self.key_event(sym, False)
            if need_shift:
                time.sleep(0.01)
                self.key_event(KEYSYMS["shift"], False)
            time.sleep(0.015)


def run_op(vnc: VncClient, op: str) -> None:
    if ":" not in op:
        raise ValueError(f"Invalid seq op (expected kind:arg): {op!r}")
    kind, arg = op.split(":", 1)
    if kind == "click":
        x, y = map(int, arg.split(","))
        vnc.click(x, y, 1)
    elif kind == "rclick":
        x, y = map(int, arg.split(","))
        vnc.click(x, y, 4)
    elif kind == "dclick":
        x, y = map(int, arg.split(","))
        vnc.dclick(x, y)
    elif kind == "move":
        x, y = map(int, arg.split(","))
        vnc.move(x, y)
    elif kind == "drag":
        x1, y1, x2, y2 = map(int, arg.split(","))
        vnc.drag(x1, y1, x2, y2)
    elif kind == "scroll":
        x, y, delta = map(int, arg.split(","))
        vnc.scroll(x, y, delta)
    elif kind == "type":
        vnc.type_text(arg)
    elif kind == "key":
        vnc.send_key_combo(arg)
    elif kind == "sleep":
        time.sleep(float(arg))
    elif kind == "shot":
        subprocess.run(["python3", "/opt/linux-verify/shot.py", arg], check=True)
    elif kind == "shot-grid":
        subprocess.run(["python3", "/opt/linux-verify/shot.py", arg, "--grid"], check=True)
    else:
        raise ValueError(f"Unknown seq op: {kind!r}")


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 1

    cmd = sys.argv[1]
    args = sys.argv[2:]
    vnc = VncClient()
    try:
        if cmd == "click":
            vnc.click(int(args[0]), int(args[1]), 1)
        elif cmd == "rclick":
            vnc.click(int(args[0]), int(args[1]), 4)
        elif cmd == "dclick":
            vnc.dclick(int(args[0]), int(args[1]))
        elif cmd == "move":
            vnc.move(int(args[0]), int(args[1]))
        elif cmd == "drag":
            vnc.drag(int(args[0]), int(args[1]), int(args[2]), int(args[3]))
        elif cmd == "scroll":
            vnc.scroll(int(args[0]), int(args[1]), int(args[2]))
        elif cmd == "type":
            vnc.type_text(" ".join(args))
        elif cmd == "key":
            vnc.send_key_combo(args[0])
        elif cmd == "seq":
            for op in args:
                run_op(vnc, op)
        else:
            print(f"Unknown command: {cmd}", file=sys.stderr)
            return 1
    finally:
        vnc.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
