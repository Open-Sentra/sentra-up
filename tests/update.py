"""Exercise release checks and platform-specific upgrades offline on an isolated executable."""
import hashlib
import json
import os
from pathlib import Path
import platform
import pty
import select
import shutil
import subprocess
import sys
import tempfile
import time


def until(fd, marker):
    data = bytearray()
    end = time.monotonic() + 5
    while marker not in data:
        if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
            raise AssertionError((marker, data[-250:]))
        data.extend(os.read(fd, 8192))
    return data


def console(cli, env, answer):
    fd, tty = pty.openpty()
    proc = subprocess.Popen([cli, "console"], stdin=tty, stdout=tty, stderr=tty, env=env)
    os.close(tty)
    try:
        opening = until(fd, b"[y/N]: ")
        assert b"Update available: v99.1.2" in opening
        os.write(fd, answer)
        if answer.strip():
            until(fd, b"updated console")
        else:
            until(fd, b"sentraup > ")
            os.write(fd, b"clear\r")
            redraw = until(fd, b"sentraup > ")
            assert b"Update available: v99.1.2" in redraw and b"[y/N]" not in redraw
            os.write(fd, b"version\r")
            until(fd, b"Update available: v99.1.2")
            os.write(fd, b"quit\r")
        assert proc.wait(timeout=5) == 0
    finally:
        proc.kill()
        proc.wait()
        os.close(fd)


def exercise(binary, tmp):
    cli = tmp / "sentra-up"
    shutil.copy2(binary, cli)
    macos = sys.platform == "darwin"
    machine = platform.machine()
    arch = "aarch64" if machine == "arm64" else machine
    asset = f"sentra-up-{'macos' if macos else 'linux'}-{arch}"
    (tmp / "new.c").write_text(
        '#include <stdio.h>\n#include <string.h>\n'
        'int main(int n, char **v){puts(n==2 && !strcmp(v[1],"--version") ? '
        '"sentra-up 99.1.2" : "updated console");return 0;}\n')
    subprocess.run(["cc", str(tmp / "new.c"), "-o", str(tmp / asset)], check=True)
    curl = tmp / "curl"
    curl.write_text("""#!/usr/bin/env python3
import os, sys
from pathlib import Path
root = Path(os.environ["TEST_RELEASE"])
url = sys.argv[-1]
with (root / "requests").open("a") as log: print(url, file=log)
if url == "https://api.github.com/repos/Open-Sentra/sentra-up/releases/latest":
    file = root / "metadata"
elif url == "https://github.com/Open-Sentra/sentra-up/releases/download/v99.1.2/" + os.environ["TEST_ASSET"]:
    file = root / os.environ["TEST_ASSET"]
else:
    sys.exit(22)
sys.stdout.buffer.write(file.read_bytes())
""")
    curl.chmod(0o755)
    data = (tmp / asset).read_bytes()
    row = dict(name=asset, size=len(data), digest="sha256:" + hashlib.sha256(data).hexdigest())
    meta = dict(tag_name="v99.1.2", draft=False, prerelease=False, assets=[row])
    env = dict(os.environ, TEST_RELEASE=str(tmp), TEST_ASSET=asset, TERM="dumb",
               SENTRAUP_UNICODE="never", XDG_STATE_HOME=str(tmp), PATH=str(tmp)+":"+os.environ["PATH"])
    env.pop("SENTRAUP_NO_UPDATE_CHECK", None)

    def put(**fields):
        (tmp / "metadata").write_text(json.dumps({**meta, **fields}))

    def run(*args, **kw):
        return subprocess.run([cli, *args], env=env, text=True, capture_output=True, timeout=8, **kw)

    put()
    run("console", input="clear\nquit\n", check=True)
    assert not (tmp / "requests").exists()
    if not macos:
        console(cli, env, b"\r")
        assert len((tmp / "requests").read_text().splitlines()) == 1
    current = run("--version", check=True).stdout.split()[1]
    put(tag_name="v" + current)
    expected = f"Sentra Up v{current} is up to date."
    for args in [("update",), ("update", "check"), ("update", "apply")]:
        assert run(*args, check=True).stdout.strip() == expected
    prompt = run("console", input="update\nquit\n", check=True)
    assert expected in prompt.stdout and not prompt.stderr, prompt
    put()
    assert "Update available: v99.1.2" in run("update", "check", check=True).stdout
    if macos:
        prompt = run("console", input="update\nquit\n", check=True)
        upgrade = f"sudo ./{asset} setup --upgrade"
        assert upgrade in prompt.stdout and not prompt.stderr, prompt
        apply = run("update", "apply")
        assert apply.returncode != 0 and upgrade in apply.stderr, apply
        put(assets=[{**row, "name": "sentra-up-linux-" + arch}])
        missing = run("update")
        assert missing.returncode != 0 and asset in missing.stderr, missing
        assert cli.read_bytes() == binary.read_bytes()
        assert all(url.endswith("/releases/latest") for url in (tmp / "requests").read_text().splitlines())
        return
    for fields in [dict(tag_name="v0.0.1"), dict(prerelease=True), dict(draft=True)]:
        put(**fields)
        assert "up to date" in run("update", check=True).stdout
    for fields in [dict(assets=[]), dict(tag_name="vnot-a-version"), dict(assets=[{**row,"size":1}]),
                   dict(assets=[{**row,"digest":"sha256:"+"0"*64}])]:
        put(**fields)
        assert run("update", "apply").returncode != 0
        assert cli.read_bytes() == binary.read_bytes()
    put()
    assert run("update","apply","--expected-version","99.1.1").returncode != 0
    console(cli, env, b"y\r")
    assert cli.read_bytes() == data
    assert run("--version", check=True).stdout.strip() == "sentra-up 99.1.2"


if __name__ == "__main__":
    if os.geteuid() == 0:
        sys.exit("Run the offline updater test as a normal user.")
    with tempfile.TemporaryDirectory() as directory:
        exercise(Path(sys.argv[1]).resolve(), Path(directory))
