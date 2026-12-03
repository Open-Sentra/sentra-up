#!/usr/bin/env python3
"""Add the two local engine connections to an existing Sentra Up installation."""
import copy
import fcntl
import grp
import json
import os
from pathlib import Path
import pwd
import re
import stat
import subprocess
import sys
import tempfile
import time
import tomllib

CONFIG = Path("/etc/sentra/manager-local-cli.toml")
SOCKET = "/run/sentra-manager-cli/manager.sock"
UNIT = "sentra-manager-api.service"
SOURCES = {"tap": {"base_url": "http://127.0.0.1:9090"},
           "physics": {"base_url": "http://127.0.0.1:8082", "health_url": "http://127.0.0.1:8083"}}


def candidate(original):
    text = original.decode()
    before = tomllib.loads(text)
    if before.get("server", {}).get("unix_socket_path") != SOCKET:
        raise ValueError("Expected the local Manager socket profile")
    expected = copy.deepcopy(before)
    for engine, values in SOURCES.items():
        target = expected.setdefault("integrations", {}).setdefault(engine, {})
        additions = []
        for key, value in values.items():
            if key not in target:
                target[key] = value
                additions.append(f'{key} = "{value}"\n')
        if not additions:
            continue
        section = f"integrations.{engine}"
        header = re.search(r"(?m)^\s*\[" + re.escape(section) + r"\][ \t]*(?:#[^\n]*)?$", text)
        if header:
            text = text[:header.end()] + "\n" + "".join(additions) + text[header.end():]
        else:
            text += f"\n[{section}]\n" + "".join(additions)
    if tomllib.loads(text) != expected:
        raise ValueError("Nonstandard TOML layout requires review")
    return text.encode()


def stage(data, gid, mode, label):
    with tempfile.NamedTemporaryFile(dir=CONFIG.parent, prefix=label, delete=False) as f:
        os.fchmod(f.fileno(), mode)
        os.fchown(f.fileno(), 0, gid)
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
        return Path(f.name)


def ready(user):
    for _ in range(30):
        result = subprocess.run(["/usr/sbin/runuser", "-u", user, "--", "/usr/bin/curl", "-q", "-fsS",
                                 "--max-time", "2", "--unix-socket", SOCKET, "http://localhost/ready"],
                                capture_output=True)
        if result.returncode == 0 and json.loads(result.stdout).get("status") == "ready":
            return
        time.sleep(1)
    raise RuntimeError("Manager readiness failed")


def repair():
    if os.geteuid() != 0:
        raise RuntimeError("Run this maintenance command as administrator")
    metadata = CONFIG.lstat()
    group = grp.getgrnam("sentra-manager").gr_gid
    if not (stat.S_ISREG(metadata.st_mode) and metadata.st_nlink == 1 and metadata.st_uid == 0
            and metadata.st_gid == group and stat.S_IMODE(metadata.st_mode) == 0o640):
        raise RuntimeError("Unexpected Manager config ownership, type or mode")
    original = CONFIG.read_bytes()
    updated = candidate(original)
    if updated == original:
        print("Local Manager engine addresses already configured")
        return
    operator = pwd.getpwuid(int(json.loads(Path("/etc/sentra-up/shared-host.json").read_bytes())["uid"])).pw_name
    subprocess.run(["/usr/bin/systemctl", "is-active", "--quiet", UNIT], check=True)
    staged = stage(updated, group, 0o640, ".manager-source-candidate-")
    try:
        subprocess.run(["/usr/sbin/runuser", "-u", "sentra-manager", "--",
                        "/usr/local/bin/sentra-manager-api", "--config", str(staged), "--check-config"], check=True)
        if CONFIG.read_bytes() != original:
            raise RuntimeError("Manager configuration changed during validation")
        backup = stage(original, 0, 0o600, "manager-local-cli.backup-")
        print(f"Manager configuration backup: {backup}", flush=True)
        os.replace(staged, CONFIG)
        try:
            subprocess.run(["/usr/bin/systemctl", "restart", UNIT], check=True)
            ready(operator)
        except BaseException:
            os.replace(stage(original, group, 0o640, ".manager-source-rollback-"), CONFIG)
            subprocess.run(["/usr/bin/systemctl", "restart", UNIT], check=True)
            ready(operator)
            raise
        print("Manager restarted and ready")
    finally:
        staged.unlink(missing_ok=True)


if __name__ == "__main__":
    try:
        if os.geteuid() != 0:
            raise RuntimeError("Administrator authentication required")
        with open("/run/lock/sentra-up-manager-sources.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            repair()
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
