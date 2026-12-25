"""#947: tools/kbd-map.py leaves canvas-rgb's output as it found it.

The tool opens the real keyboard, so nothing of it that touches hardware or a process runs here:
run_cli, cli_path, open_board, Stream and the job itself are replaced.
"""
import contextlib
import importlib.util
import io
import json
import pathlib
import subprocess
import sys

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("kbd_map", pathlib.Path(__file__).parent.parent / "kbd-map.py")
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)


class Board:
    def close(self):
        pass


def run(power, pause_fails=False, status_fails=False):
    """Runs `map` against a fake daemon; returns the output commands sent and the power after."""
    state = {"power": power}
    calls = []

    def run_cli(_path, *words):
        calls.append(words[1])
        code, out = 0, ""
        if words[1] == "status":
            code, out = (1, "") if status_fails else (0, json.dumps(state))
        elif words[1] == "pause" and pause_fails:
            code = 1
        else:
            state["power"] = "paused" if words[1] == "pause" else "running"
        return subprocess.CompletedProcess(words, code, out, "")

    tool.run_cli = run_cli
    tool.cli_path = lambda _args: "fake-cli"
    tool.open_board = Board
    tool.Stream = lambda *_: contextlib.nullcontext()
    tool.time.sleep = lambda _: None
    tool.map_slots = lambda _dev, _args: None
    sys.argv = ["kbd-map.py", "map"]
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        try:
            tool.main()
        except SystemExit:
            pass
    return calls, state["power"]


wrong = []
for power, pause_fails, status_fails in [
    ("running", False, False),
    ("paused", False, False),
    ("running", True, False),
    ("paused", True, False),
    ("paused", False, True),
]:
    calls, after = run(power, pause_fails, status_fails)
    case = f"started {power}, pause_fails={pause_fails}, status_fails={status_fails}"
    if after != power:
        wrong.append(f"{case}: ended {after} after {calls}")
    if status_fails and "pause" in calls:
        wrong.append(f"{case}: paused without knowing the state to put back")
print("\n".join(wrong) or "ok")
sys.exit(1 if wrong else 0)
