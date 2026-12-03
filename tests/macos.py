"""Exercise the native Darwin controller with a matching Linux engine from CI."""
import hashlib
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from web import Panel


def exercise(cli, archive, root):
    def run(*args):
        return subprocess.check_output([cli, *args], text=True, timeout=30)

    os.environ["XDG_STATE_HOME"] = str(root / ("long-state-directory-" * 6))
    os.environ["SENTRAUP_NO_UPDATE_CHECK"] = "1"
    image = root / "image"
    image.mkdir()
    run("setup", "--root", image)
    run("setup", "--upgrade", "--root", image)
    assert run("--version") == subprocess.check_output(
        [image / "usr/local/bin/sentraup", "--version"], text=True)
    assert not (image / "etc/systemd").exists()
    assert json.loads(run("plan", "tap"))[0]["id"] == "tap"
    menu = subprocess.run([cli], input="menu\nn\nexit\n", capture_output=True, text=True,
                          check=True, timeout=15).stdout
    assert "Download published Linux engine packages" in menu and "Build from source" not in menu

    for args in (["build", "tap", "--version", "1.0.0"],
                 ["prepare", "tap", "--from", "source", "--version", "1.0.0"]):
        result = subprocess.run([cli, *args], text=True, capture_output=True, timeout=10)
        assert result.returncode and "Linux engine packages" in result.stderr, result

    output = root / "output"
    releases = output / "releases"
    releases.mkdir(parents=True)
    subprocess.run(["tar", "-xzf", archive, "-C", releases], check=True)
    package, = releases.iterdir()
    assert json.loads(run("verify", package))["artifact_verified"]
    run("pack", package, "--output", root / "packed")
    # Even a matching inventory must not advertise a Mach-O as a Linux engine.
    foreign = root / "foreign" / package.name
    shutil.copytree(package, foreign)
    record = foreign / "build-record.json"
    metadata = json.loads(record.read_text())
    binary, = (key for key in metadata["artifacts"] if "/target/release/" in key)
    shutil.copyfile(cli, foreign / binary)
    metadata["artifacts"][binary] = hashlib.sha256(cli.read_bytes()).hexdigest()
    record.write_text(json.dumps(metadata))
    check = subprocess.run([cli, "verify", foreign], text=True, capture_output=True, timeout=15)
    assert check.returncode and "ELF64" in check.stderr, check

    remove = ["--output-root", output, "remove-package", package.name]
    assert "Would remove" in run(*remove, "--dry-run") and package.exists()
    run(*remove, "--yes")
    assert not package.exists()

    proc = subprocess.Popen([cli, "get", "tap"], stdin=subprocess.PIPE,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            if any(row["status"] == "running" for row in json.loads(run("operations"))):
                break
            time.sleep(.05)
        else:
            raise AssertionError("missing running operation")
    finally:
        proc.kill()
        proc.wait()
    assert any(row["status"] == "interrupted" for row in json.loads(run("operations")))

    panel = Panel(str(cli), root, output)
    try:
        panel.login()
        state = panel.call("state")
        assert state["user"] == "operator" and state["platform"] == "macos"
        metrics = json.loads(run("overview"))["metrics"]
        assert metrics["host"] and metrics["cpus"] > 0 and metrics["memory"]["total"] > 0
        panel.start("plan", engine="tap")
        assert json.loads(panel.wait()["log"])[0]["id"] == "tap"
        panel.call("close", {}, 204)
        panel.closed()
    finally:
        panel.finish()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(tmp).resolve())
