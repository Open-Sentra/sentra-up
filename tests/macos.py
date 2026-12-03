"""Exercise the native Darwin controller with a matching Linux engine from CI."""
import json
import os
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
        assert panel.call("state")["user"] == "operator"
        panel.start("plan", engine="tap")
        assert json.loads(panel.wait()["log"])[0]["id"] == "tap"
        panel.call("close", {}, 204)
        panel.closed()
    finally:
        panel.finish()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(tmp).resolve())
