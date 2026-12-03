"""Exercise direct `get tap --from source` offline on a Linux PTY."""
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time


PREPARING = b"==> Preparing TAP"
READY = b"==> TAP ready"
APPROVAL = b"Install the prepared packages? [y/N]"
INSTALLING = b"==> Installing TAP"
INSTALLED = b"==> TAP installed"


def tap_fixture(cli, base, env):
    # console.sh exports the native fixture; standalone runs only need a committed inventory.
    if "FIXTURE_ROOT" in os.environ:
        return Path(os.environ["FIXTURE_ROOT"]) / "sentra-tap"
    repo = base / "sentra-tap"
    repo.mkdir()
    plan, = json.loads(subprocess.check_output([cli, "plan", "tap"], env=env))
    for name in ["Cargo.lock", *(asset["src"] for asset in plan["package_assets"])]:
        path = repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("fixture\n")
    subprocess.run(["git", "init", "-q"], cwd=repo, env=env, check=True)
    subprocess.run(["git", "add", "."], cwd=repo, env=env, check=True)
    subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"], cwd=repo, env=env, check=True)
    return repo


def mock_tools(base):
    for tool, body in {
        "gh": '''case "$1 $2" in
            'auth token') exit 0;;
            'repo clone') echo 'fixture clone output' >&2; exec git clone --quiet -- "$TAP_REPO" "$4";;
            *) exit 99;;
        esac''',
        "rustc": "echo 'rustc fixture'",
        "cargo": '''case "$1" in
            --version) echo 'cargo fixture';;
            build)
                echo 'fixture-cargo-stdout'; echo 'Compiling fixture-tap' >&2
                if [ "$OUTCOME" = build-error ]; then
                    while [ -d "$BUILD_GATE" ]; do sleep 0.05; done
                    echo 'fixture compiler diagnostic' >&2; exit 17
                fi
                mkdir -p "$CARGO_TARGET_DIR/release"
                cp /usr/bin/true "$CARGO_TARGET_DIR/release/sentra-tap";;
            *) exit 99;;
        esac''',
    }.items():
        path = base / tool
        path.write_text("#!/bin/sh\nset -eu\n" + body + "\n")
        path.chmod(0o755)


def read_to(fd, pattern=None):
    """Collect combined stdout/stderr through a prompt, matching frame, or PTY EOF."""
    data = bytearray()
    deadline = time.monotonic() + 10
    while pattern is None or not re.search(pattern, data):
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise AssertionError(f"timed out waiting for {pattern or 'EOF'!r}: {data[-1200:]!r}")
        try:
            chunk = os.read(fd, 8192)
        except OSError as err:
            if err.errno != errno.EIO:  # Linux's PTY EOF; macOS returns an empty read.
                raise
            chunk = b""
        if not chunk:
            assert pattern is None, f"EOF waiting for {pattern!r}: {data[-1200:]!r}"
            break
        data.extend(chunk)
    return bytes(data)


def direct_build(cli, base, env, capture_path):
    master, slave = pty.openpty()
    try:
        with subprocess.Popen([cli, "--source-root", Path(env["TAP_REPO"]).parent,
                               "--output-root", base / ("captured" if capture_path else "interactive"),
                               "build", "tap", "--version", "1.2.3"],
                              stdin=slave, stdout=subprocess.PIPE if capture_path else slave, stderr=slave,
                              env=dict(env, OUTCOME="success")) as proc:
            os.close(slave)
            slave = None
            progress = read_to(master)
            path, _ = proc.communicate(timeout=5)
            assert proc.returncode == 0, progress
            if capture_path:
                assert Path(os.fsdecode(path.strip())).is_dir(), path
            else:
                assert b"ENGINE BUILD" in progress and b"BUILT  TAP  v1.2.3" in progress, progress
                package = re.search(rb"Package  ([^\r\n]+)", progress)
                assert package and Path(os.fsdecode(package[1])).is_dir(), progress
            assert re.search(rb"==> Preparing TAP +\[[ #]+\]", progress), progress
            assert b"fixture-cargo-stdout" not in progress and b"Compiling fixture-tap" not in progress
    finally:
        if slave is not None:
            os.close(slave)
        os.close(master)


def run_case(cli, base, env, outcome):
    case = base / outcome
    image = case / "image"
    image.mkdir(parents=True)
    receipt = image / "var/lib/sentra-up/tap.json"
    unit = image / "etc/systemd/system/sentra-tap.service"
    gate = case / "building"
    tmp = case / "tmp"
    tmp.mkdir()  # Keep even unexpected/failed assertions' retained logs inside the fixture.
    if outcome == "build-error":
        gate.mkdir()
    if outcome == "install-error":
        unit.parent.mkdir(parents=True)
        unit.write_text("operator version\n")

    args = [cli, "--source-root", case / "sources", "get", "tap", "--from", "source", "--root", image]
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 45, 100, 0, 0))
        proc = subprocess.Popen(args, stdin=slave, stdout=slave, stderr=slave, start_new_session=True,
                                env=dict(env, OUTCOME=outcome, BUILD_GATE=str(gate), TMPDIR=str(tmp)))
        os.close(slave)
        slave = None
        try:
            output = read_to(master, re.escape(b"Build now? [y/N]"))
            os.write(master, b"y\n1.2.3\n")
            if outcome == "build-error":
                # Hold Cargo until two different bracketed ASCII frames rewrite the same line.
                frame = rb"==> Preparing TAP +\[([ -~]+?)\]"
                output += read_to(master, frame + rb"\r(?:\x1b\[2K)?==> Preparing TAP +\[(?!\1\])[ -~]+?\]")
                gate.rmdir()
            else:
                output += read_to(master, re.escape(APPROVAL))
                assert output.index(PREPARING) < output.index(READY) < output.index(APPROVAL), output
                assert INSTALLING not in output and INSTALLED not in output and not receipt.exists(), output
                os.write(master, b"n\n" if outcome == "decline" else b"y\n\n")
            output += read_to(master)
            status = proc.wait(timeout=5)
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)  # Also stop a build waiting on the gate.
                proc.wait()
    finally:
        if slave is not None:
            os.close(slave)
        os.close(master)

    assert PREPARING in output and not re.search(rb"\d+%", output), output
    for raw in (b"[RUN ]", b"building tap at", b"fixture clone output", b"Compiling fixture-tap",
                b"fixture-cargo-stdout", b"fixture compiler diagnostic"):
        assert raw not in output, output
    # A published package path contains a release ID; elsewhere build hashes should stay hidden.
    labels = re.sub(rb"Package: [^\r\n]*", b"", output.split(b"Log: ", 1)[0])
    assert not re.search(rb"\b[0-9a-fA-F]{12,64}\b", labels), output
    if outcome.endswith("-error"):
        assert status != 0 and INSTALLED not in output and not receipt.exists(), output
        match = re.search(rb"Log: (/[^\r\n]+?)(?=: |\r|\n|$)", output)
        assert match, output
        log = Path(os.fsdecode(match[1]))
        assert log.parent == tmp and log.is_file() and not log.is_symlink(), log
        assert log.stat().st_mode & 0o077 == 0, log
        details = log.read_bytes()
        if outcome == "build-error":
            assert all(label not in output for label in (READY, APPROVAL, INSTALLING)), output
            assert b"Compiling fixture-tap" in details and b"fixture compiler diagnostic" in details, details
        else:
            assert INSTALLING in output and b"existing file conflicts" in details, (output, details)
            assert unit.read_text() == "operator version\n"
        log.unlink()
    elif outcome == "decline":
        assert status == 0 and INSTALLING not in output and INSTALLED not in output, output
        assert not any(image.iterdir()), image
    else:
        assert status == 0 and output.index(INSTALLING) < output.index(INSTALLED), output
        assert receipt.is_file() and unit.is_file(), image
    assert not list(tmp.iterdir()), tmp


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as fixture:
        base = Path(fixture).resolve()
        env = {k: v for k, v in os.environ.items() if not k.startswith("SENTRAUP_")}
        env.update(TERM="xterm", NO_COLOR="1", SENTRAUP_UNICODE="never", SENTRAUP_NO_UPDATE_CHECK="1",
                   GIT_ALLOW_PROTOCOL="file", XDG_STATE_HOME=str(base / "state"), XDG_CACHE_HOME=str(base / "cache"))
        env["TAP_REPO"] = str(tap_fixture(sys.argv[1], base, env))
        mock_tools(base)
        env["PATH"] = str(base) + os.pathsep + env["PATH"]
        for capture in (True, False):
            direct_build(sys.argv[1], base, env, capture)
        for outcome in ("build-error", "decline", "install-error", "success"):
            run_case(sys.argv[1], base, env, outcome)
            print(f"source progress: {outcome} passed")
