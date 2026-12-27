#!/usr/bin/env python3
"""Screen, keyboard and mouse of the virtual PC, over QEMU's QMP socket. Runs inside the container."""
import json
import socket
import struct
import sys
import time

PLAIN = {" ": "spc", "-": "minus", "=": "equal", "[": "bracket_left", "]": "bracket_right", ";": "semicolon",
         "'": "apostrophe", "`": "grave_accent", "\\": "backslash", ",": "comma", ".": "dot", "/": "slash",
         "\n": "ret", "\t": "tab"}
SHIFTED = dict(zip('!@#$%^&*()_+{}:"~|<>?', "1234567890-=[];'`\\,./"))


class Qmp:
    def __init__(self, path="/vm/run/qmp.sock"):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(60)
        self.sock.connect(path)
        self.file = self.sock.makefile("r")
        self.file.readline()
        self.run("qmp_capabilities")

    def run(self, command, **arguments):
        self.sock.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        while True:
            reply = json.loads(self.file.readline())
            if "error" in reply:
                sys.exit(f"{command}: {reply['error']['desc']}")
            if "return" in reply:
                return reply["return"]

    def press(self, names):
        self.run("send-key", keys=[{"type": "qcode", "data": name} for name in names])
        time.sleep(0.15)


def chord(char):
    shift = char.isupper() or char in SHIFTED
    base = SHIFTED.get(char, char.lower())
    name = PLAIN.get(base, base)
    return ["shift", name] if shift else [name]


def screen_size(qmp):
    path = "/vm/run/size.png"
    qmp.run("screendump", filename=path, format="png")
    with open(path, "rb") as image:
        return struct.unpack(">II", image.read(24)[16:24])


def main(action, args):
    qmp = Qmp()
    if action == "shot":
        qmp.run("screendump", filename=f"/vm/shots/{args[0]}.png", format="png")
    elif action == "key":  # each argument is one chord, for example meta_l-r or alt-y
        for arg in args:
            qmp.press(arg.split("-"))
    elif action == "type":
        for char in args[0]:
            qmp.press(chord(char))
    elif action == "click":  # pixel position as seen in a screenshot
        width, height = screen_size(qmp)
        x, y = int(args[0]), int(args[1])
        move = [{"type": "abs", "data": {"axis": "x", "value": x * 32767 // width}},
                {"type": "abs", "data": {"axis": "y", "value": y * 32767 // height}}]
        qmp.run("input-send-event", events=move)
        time.sleep(0.3)
        for down in (True, False):
            qmp.run("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(0.1)
    elif action == "powerdown":
        qmp.run("system_powerdown")
    elif action == "quit":
        qmp.run("quit")
    else:
        sys.exit(f"unknown action {action}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
