"""Exercise the interactive console through a Unix PTY."""
import json
import fcntl
import os
from pathlib import Path
import re
import tempfile
import pty
import select
import subprocess
import sqlite3
import struct
import sys
import termios
import time


def until(fd, marker, *, next_prompt=False, timeout=6):
    output = bytearray()
    deadline = time.monotonic() + timeout
    while True:
        start = output.find(marker)
        if start >= 0 and (not next_prompt or b"sentraup > " in output[start + len(marker):]):
            return output
        remaining = max(0, deadline - time.monotonic())
        if not select.select([fd], [], [], remaining)[0]:
            raise AssertionError(f"waiting for {marker!r}, got {output[-250:]!r}")
        chunk = os.read(fd, 8192)
        if not chunk:
            raise AssertionError(f"console exited waiting for {marker!r}: {output[-250:]!r}")
        output.extend(chunk)


def winsize(fd, rows, cols):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))


def session(cli, columns):
    master, slave = pty.openpty()
    winsize(slave, 32, columns)
    env = dict(os.environ, TERM="xterm", SENTRAUP_NO_UPDATE_CHECK="1", NO_COLOR="1", SENTRAUP_BANNER="rotate", SENTRAUP_UNICODE="never")
    proc = subprocess.Popen([cli, "console"], stdin=slave, stdout=slave, stderr=slave,
                            start_new_session=True, env=env)
    os.close(slave)
    prompt = b"sentraup > "
    erase = b"\x1b[2J\x1b[3J\x1b[H"
    try:
        opening = until(master, prompt)
        assert b"\x1b[36m" not in opening
        for command in (b"cle\t\r", b"clear\r", b"clear\r"):
            old_logo = opening.split(b"\r\nOpenSentra", 1)[0]
            os.write(master, command)
            redraw = until(master, erase, next_prompt=True)
            opening = redraw.split(erase, 1)[1]
            assert b"GitHub release" in opening
            logo = opening.split(b"\r\nOpenSentra", 1)[0]
            if columns >= 70:
                assert logo != old_logo
            else:
                assert b"SentraUp" in logo
            assert max(map(len, logo.splitlines())) <= columns

            # Up on the fresh prompt must leave the line empty.
            os.write(master, b"\x1b[Aversion\r")
            until(master, b"sentra-up ", next_prompt=True)

        # Commands typed ahead while the screen redraws must still reach the editor.
        os.write(master, b"clear\rversion\r")
        typed_ahead = until(master, b"sentra-up ", next_prompt=True)
        assert erase in typed_ahead and b"GitHub release" in typed_ahead
        os.write(master, b"exit\r")
        assert proc.wait(timeout=4) == 0
    finally:
        proc.kill()
        proc.wait()
        os.close(master)


def terminal_case(cli, width, options, action):
    with tempfile.TemporaryDirectory() as home:
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("SENTRAUP_", "SSH_", "VTE_", "COLORTERM", "TERM_PROGRAM", "TMUX"))
               and k not in {"NO_COLOR", "COLORFGBG", "STY"}}
        env.update(TERM="xterm-256color", SENTRAUP_NO_UPDATE_CHECK="1", SENTRAUP_UNICODE="never", XDG_STATE_HOME=str(Path(home).resolve()),
                   XDG_CACHE_HOME=home)
        env.update(options)
        master, slave = pty.openpty()
        winsize(slave, 45, width)
        settings = termios.tcgetattr(slave)
        proc = subprocess.Popen([cli, "--source-root", home, "console"], stdin=slave,
                                stdout=slave, stderr=slave, env=env, start_new_session=True)
        try:
            open_screen = until(master, b"sentraup > ")
            action(master, slave, open_screen)
            os.write(master, b"quit\r")
            # Darwin can wait for output to drain while restoring terminal mode.
            deadline = time.monotonic() + 8
            tail = bytearray()
            while proc.poll() is None and time.monotonic() < deadline:
                if select.select([master], [], [], 0.1)[0]:
                    tail.extend(os.read(master, 8192))
            assert proc.poll() == 0, ("console did not exit", tail[-500:])
            restored = termios.tcgetattr(slave)
            if sys.platform == "darwin":
                # XNU sets PENDIN when returning to canonical input. A new
                # input line lets the kernel process it before we compare.
                os.write(master, b"tty-restored\n")
                assert select.select([slave], [], [], 2)[0], restored
                assert os.read(slave, 64) == b"tty-restored\n", restored
                restored = termios.tcgetattr(slave)
            assert restored == settings, (settings, restored)
        finally:
            proc.kill()
            proc.wait()
            os.close(master)
            os.close(slave)


def command_history(cli):
    build = b"build web --version 0.6.13"
    def record(fd, slave, opening):
        os.write(fd, b"version\r")
        until(fd, b"sentra-up ", next_prompt=True)
        os.write(fd, build + b"\r")
        error = until(fd, b"[FAIL]", next_prompt=True)
        assert error.count(b"[FAIL]") == 1, error
        for key, line in [(b"A", build), (b"A", b"version"), (b"B", build)]:
            os.write(fd, b"\x1b[" + key)
            until(fd, line)
        os.write(fd, b"\r")
        until(fd, b"[FAIL]", next_prompt=True)
        os.write(fd, b"verify '/absent package'\r")
        until(fd, b"[FAIL]", next_prompt=True)
        os.write(fd, b"\x1b[A")
        until(fd, b"verify '/absent package'")
        os.write(fd, b"\r")
        until(fd, b"[FAIL]", next_prompt=True)

    def reopen(fd, slave, opening):
        os.write(fd, b"\x1b[A")
        until(fd, build)
        os.write(fd, b"\r")
        until(fd, b"[FAIL]", next_prompt=True)
        os.write(fd, b"clear\r")
        until(fd, b"GitHub release", next_prompt=True)

    with tempfile.TemporaryDirectory() as state:
        options = {"NO_COLOR":"1", "XDG_STATE_HOME":str(Path(state).resolve())}
        terminal_case(cli, 100, options, record)
        with sqlite3.connect(Path(state) / "sentra-up/activity.sqlite3") as db:
            rows = lambda: list(db.execute("SELECT line FROM console_history ORDER BY id"))
            assert rows() == [("version",), (build.decode(),)], rows()
            terminal_case(cli, 100, options, reopen)
            assert rows() == [], rows()


if sys.argv[2:] == ["--live-services"]:
    def live_services(fd, slave, opening):
        os.write(fd, b"status all\r")
        report = until(fd, b"SERVICE STATUS", next_prompt=True, timeout=30)
        assert all(word in report for word in (b"sentra-manager-api.service", b"active", b"SUBSTATE", b"cartograph")), report
        assert b"ActiveState=" not in report, report
        for action in (b"stop", b"start"):
            os.write(fd, action + b" control-plane\r")
            result = until(fd, b"SERVICE ACTION", next_prompt=True, timeout=30)
            assert b"sentra-manager-api.service" in result and b"OK" in result, result
        os.write(fd, b"configure plan\r")
        plan = until(fd, b"CONFIGURATION PLAN", next_prompt=True, timeout=40)
        assert all(word in plan for word in (b"ENGINE CHANGES", b"BLOCKERS", b"PORTS", b"PLANNED STEPS", b"build web --version")), plan
    terminal_case(sys.argv[1], 100, {"NO_COLOR":"1"}, live_services)
    sys.exit(0)

command_history(sys.argv[1])
if sys.argv[2:] == ["--history-only"]:
    sys.exit(0)
for width in (82, 36):
    session(sys.argv[1], width)

def matrix(width, options):
    def check(fd, slave, opening):
        assert b"OpenSentra" in opening and b"sentra-cartograph" in opening
        assert b"[1]" in opening and b"[2]" in opening
        if width < 70:
            assert re.sub(rb"\x1b\[[0-9;]*m", b"", opening).startswith(b"SentraUp\r\n")
        links = re.findall(rb'\x1b\]8;;(https://[^\x1b]+)\x1b\\', opening)
        expected_links = width >= 40 and options.get("TERM_PROGRAM") == "vscode" and not options.get("SSH_TTY") and not options.get("TMUX") and not options.get("NO_COLOR") and options.get("TERM") != "dumb"
        if expected_links:
            assert len(links) == 4 and opening.count(b"\x1b]8;;\x1b\\") == 4
        else:
            assert not links and b"https://github.com/Open-Sentra/sentra-up/releases" in opening
        if options.get("TERM") == "dumb":
            assert b"\x1b" not in opening
        elif options.get("NO_COLOR") or width < 40:
            assert not re.search(rb'\x1b\[[0-9;]+m',opening)
        elif options.get("COLORFGBG"):
            assert b"38;2;" not in opening and b"38;5;" not in opening
        elif options.get("COLORTERM"):
            assert b"38;2;" in opening
        else:
            assert b"38;5;" in opening
        # The URL itself can soft-wrap in the terminal and remains copyable.
        for row in re.sub(rb'\x1b\]8;;[^\x1b]*\x1b\\|\x1b\[[0-9;]*m', b'', opening).splitlines():
            plain = row.decode(errors="replace")
            if "https://" not in plain and "\x1b" not in plain:
                assert len(plain) <= width, (width, plain)
    return check


for width, options in [
    (120, {"TERM_PROGRAM":"vscode","COLORTERM":"truecolor"}),
    (80, {"TERM_PROGRAM":"vscode","SSH_TTY":"/dev/pts/example"}),
    (80, {"TERM_PROGRAM":"vscode","TMUX":"example"}),
    (80, {"COLORFGBG":"0;15","COLORTERM":"truecolor"}),
    (60, {}), (40, {}), (32, {}),
    (80, {"NO_COLOR":"1","TERM_PROGRAM":"vscode"}),
    (80, {"TERM":"dumb","SENTRAUP_HYPERLINKS":"always","SENTRAUP_COLOR":"always"}),
]:
    terminal_case(sys.argv[1], width, options, matrix(width, options))


def keyboard(fd, slave, opening):
    for cancel in (b"\x1b", b"\x03", b"\r"):
        os.write(fd, b"menu\r")
        until(fd,b"Esc: cancel")
        if cancel != b"\r":
            os.write(fd,b"\x1b[B")
            until(fd,b"> [1] Download a GitHub release")
        winsize(slave, 45, 60)
        os.write(fd,cancel)
        until(fd,b"sentraup > ")
        os.write(fd,b"clear\r")
        redraw = until(fd,b"GitHub release",next_prompt=True)
        assert b"SentraUp\r\n" in re.sub(rb"\x1b\[[0-9;]*m", b"", redraw)
    # Complete in the original editor and dispatch through clap.
    os.write(fd,b"plan phy\t\r")
    view=until(fd,b'"id": "physics"',next_prompt=True)
    assert b'"unit": "sentra-physics.service"' in view

terminal_case(sys.argv[1], 100, {}, keyboard)


def failed_download(fd, slave, opening):
    os.write(fd, b"get tap --from release\r")
    result = until(fd, b"[y/N]")
    assert b"[FAIL]" in result and b"[WARN]" in result, result[-600:]
    assert b"100%" in result and b"8/8" in result
    assert b"\x1b[41m" not in result and b"\xc2\x9b" not in result
    assert b"\\u{1b}" in result and b"\\u{9b}" in result
    assert "Verified".encode() not in result
    os.write(fd, b"n\n")
    until(fd, b"sentraup > ")


# The transport supplies actual bytes and a deliberately mismatched checksum.
# The tag and transport diagnostics exercise both terminal output boundaries.
with tempfile.TemporaryDirectory() as fixture:
    gh = Path(fixture) / "gh"
    meta = {"tag_name": "v1\x1b[41m\u009b", "assets": [{"name":"sentra-tap", "id":1,
            "digest":"sha256:"+"0"*64, "size":8}]}
    gh.write_text("#!/usr/bin/env python3\nimport sys\n"
                  "if sys.argv[1]=='auth': sys.exit(0)\n"
                  "if sys.argv[-1].endswith('/latest'): print("+repr(json.dumps(meta))+")\n"
                  "else: sys.stderr.write('test\\x1b[41m\\n'); sys.stdout.write('12345678')\n")
    gh.chmod(0o755)
    terminal_case(sys.argv[1], 100, {"PATH":fixture+os.pathsep+os.environ["PATH"]}, failed_download)
