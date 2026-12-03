"""Start the real console and drive its localhost HTTP interface on a disposable fixture."""
import csv
import io
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen


class Panel:
    def __init__(self, binary, sources, output):
        self.command = [binary, "--source-root", str(sources), "--output-root", str(output)]
        self.new_console()
        self.token = ""
        self.password = secrets.token_urlsafe(24)
        try:
            self.open()
        except BaseException:
            self.proc.kill()
            self.proc.wait()
            raise

    def new_console(self):
        self.proc = subprocess.Popen(
            self.command,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, env={**os.environ, "NO_COLOR": "1"}, start_new_session=True,
        )

    def separate_console(self, commands):
        return subprocess.run(self.command, input=commands, text=True, capture_output=True,
                              check=True, timeout=10).stdout

    def send(self, text):
        self.proc.stdin.write(text + "\n")
        self.proc.stdin.flush()

    def open(self):
        self.token = ""
        self.send(f"open web\n0\noperator\nshort\n{self.password}\n{self.password}")
        password_hint = False
        for line in self.proc.stdout:
            assert self.password not in line
            if "sentra-up:" in line or "[FAIL]" in line:
                raise AssertionError(f"panel startup failed: {line.strip()}")
            if "Enter a password of at least 8 characters." in line:
                password_hint = True
            assert "Web panel is running:" not in line, "previous panel still running"
            match = re.search(r"Web panel: (http://127\.0\.0\.1:\d+)", line)
            if match:
                assert password_hint, "missing password length feedback"
                self.url = match[1]
                return
        raise AssertionError("console exited before opening the listener")

    def call(self, path, data=None, status=200, headers=None):
        h = {"Origin": self.url, "Content-Type": "application/json"}
        if self.token:
            h["Authorization"] = "Bearer " + self.token
        req = Request(self.url + "/api/" + path, headers={**h, **(headers or {})},
                      data=None if data is None else json.dumps(data).encode())
        try:
            response = urlopen(req, timeout=10)
        except HTTPError as e:
            response = e
        with response:
            body = response.read()
            assert response.status == status, (path, response.status, body[:500])
            if body and response.headers.get_content_type() == "application/json":
                return json.loads(body)
            return body

    def login(self):
        self.token = self.call("login", {"username": "operator", "password": self.password})["token"]

    def start(self, operation, **options):
        self.call("job", {"operation": operation, **options}, 202)

    def wait(self, prompt=False, expected="done"):
        end = time.monotonic() + 50
        while time.monotonic() < end:
            job = self.call("job")
            if prompt and job["prompt"]:
                return job
            if job["status"] != "running":
                assert not prompt and job["status"] == expected, job
                return job
            time.sleep(.04)
        raise AssertionError(job)

    def reply(self, message, answer):
        job = self.wait(prompt=True)
        assert message in job["prompt"]["text"], job
        self.call("answer", {"id": job["id"], "number": job["prompt"]["number"], "answer": answer}, 204)

    def closed(self):
        port = int(self.url.rsplit(":", 1)[1])
        for _ in range(100):
            with socket.socket() as sock:
                if sock.connect_ex(("127.0.0.1", port)) != 0:
                    return
            time.sleep(.04)
        raise AssertionError("port is still listening")

    def finish(self):
        try:
            if self.proc.poll() is None:
                try:
                    self.send("exit")
                except BrokenPipeError:
                    pass
            self.proc.wait(timeout=8)
        finally:
            self.proc.kill()
            self.proc.wait()
            self.separate_console("close web\nexit\n")


def exercise(cli, lab, live):
    os.environ["XDG_STATE_HOME"] = str(lab / "state")
    # The native suite checks the original releases again after the web scenarios.
    output = Path(shutil.copytree(lab / "output", lab / ("web-live-output" if live else "web-output")))
    panel = Panel(cli, lab / "sources", output)
    try:
        panel.call("state", status=401)
        panel.call("login", {"username": "operator", "password": "incorrect"}, 401)
        panel.login()
        state = panel.call("state")
        assert len(state["engines"]) == 5 and all(e["local"] for e in state["engines"])
        panel.call("job", {"operation": "plan"}, 403, {"Origin": "http://localhost.invalid"})
        panel.call("job", {"operation": "unknown"}, 400)
        panel.call("state", status=403, headers={"Host": "localhost.invalid"})
        panel.send("clear\nopen web")
        assert panel.call("state")["user"] == "operator"
        for route in ["operations", "activity", "export", "browse"]:
            panel.call(route, {}, status=401, headers={"Authorization": ""})
        overview = panel.call("overview")
        assert overview["metrics"]["memory"]["total"] > 0 and overview["metrics"]["uptime"] > 0
        units = overview["services"]["units"]
        assert sum(row["primary"] for row in units) == 5
        assert {u["unit"] for u in units} >= {"sentra-up.socket", "sentra-redis.service", "sentra-web.service"}
        assert len(state["inventory"]) >= 4
        assert next(g["group"] for g in state["guides"] if g["id"] == "configure") == "Service"
        panel.start("configure-plan")
        preview = json.loads(panel.wait()["log"])
        assert all("change" in e and "installed" in e and "version" in e for e in preview["engines"])
        panel.start("doctor")
        assert "checks" in json.loads(panel.wait()["log"])
        panel.start("configure")
        waiting = panel.wait(prompt=True)
        assert "source_progress" not in waiting
        assert "Capture interface" in waiting["prompt"]["text"] or "package" in waiting["prompt"]["text"]
        panel.call("cancel", {"id": waiting["id"]}, 204)
        panel.wait(expected="cancelled")
        assert next(g["group"] for g in state["guides"] if g["id"] == "get") == "Acquisition"
        assert all({"path", "record", "version", "commit"} <= set(p) for p in state["inventory"])
        listing = panel.call("browse", {"path": str(output / "releases")})
        assert listing["parent"] == str(output) and all(row["directory"] for row in listing["entries"])
        panel.call("browse", {"path": str(lab / "no-such-folder")}, 400)
        subprocess.run([cli, "plan", "tap"], check=True, stdout=subprocess.DEVNULL)
        cli_op = panel.call("operations", {})[0]
        assert panel.call("logs", {"id": cli_op["id"]})["units"] == []
        assert (cli_op["target"], cli_op["status"], cli_op["channel"]) == ("tap", "done", "cli")
        # Leave while a web action is waiting for input, then finish it using
        # the same HTTP session. All subsequent jobs run without this console.
        panel.start("get", engine="tap", source="source")
        waiting = panel.wait(prompt=True)
        assert not waiting["source_progress"]["active"]
        panel.proc.communicate("exit\n", timeout=8)
        assert panel.proc.returncode == 0
        assert panel.call("job")["id"] == waiting["id"]
        panel.reply("Build now", "n")
        skipped = panel.wait()["source_progress"]
        assert skipped["label"] and not skipped["active"], skipped
        reopened = panel.separate_console("open web\nexit\n")
        assert f"Web panel is running: {panel.url}" in reopened and "Web port" not in reopened
        assert panel.call("state")["user"] == "operator"
        if live:
            # The hosted runner has noninteractive sudo for the installed binary.
            packages = panel.call("state")["inventory"]
            installed = next(p for p in packages if p["component"] == "control-plane")
            panel.start("remove-package", package=installed["id"])
            panel.reply(installed["id"], "y")
            panel.wait()
            assert not Path(installed["path"]).exists()
            spare = next(p for p in packages if p["component"] == "cartograph")
            panel.start("remove-package", package=spare["id"])
            panel.reply(spare["id"], "n")
            panel.wait()
            assert Path(spare["path"]).is_dir()
            panel.start("remove-package", package=spare["id"])
            panel.reply(spare["id"], "y")
            panel.wait()
            assert not Path(spare["path"]).exists()
            panel.start("remove-package", package="all")
            panel.reply("including copies of installed releases", "y")
            panel.wait()
            assert not panel.call("state")["inventory"]
            assert not Path(installed["path"]).exists()
            for op in ["start", "status", "enable", "stop", "disable"]:
                panel.start(op, engine="control-plane")
                log = panel.wait()["log"]
                assert ("ActiveState=active" if op == "status" else " OK") in log
                if op in {"start", "stop"}:
                    manager = next(u for u in panel.call("overview")["services"]["units"]
                                   if u["unit"] == "sentra-manager-api.service")
                    assert manager["properties"]["ActiveState"] == {"start":"active", "stop":"inactive"}[op]
        else:
            # An independent CLI killed while waiting for input must leave a terminal history entry.
            waiting_cli = subprocess.Popen([cli, "--source-root", str(lab / "sources"),
                                            "get", "tap", "--from", "source"],
                                           stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
            try:
                for _ in range(100):
                    pending = panel.call("operations", {})[0]
                    if pending["operation"] == "get" and pending["status"] == "running":
                        break
                    time.sleep(.03)
                else:
                    raise AssertionError("CLI operation did not start")
            finally:
                waiting_cli.kill()
                waiting_cli.communicate()
            assert panel.call("operations", {"id": pending["id"]})["operation"]["status"] == "interrupted"
            # Existing API clients can still send the original engine field name.
            panel.start("plan", motor="tap")
            assert json.loads(panel.wait()["log"])[0]["id"] == "tap"
            target = lab / "web-image"
            target.mkdir()
            panel.start("get", engine="tap", source="release", root=str(target))
            panel.reply("Install the prepared packages", "y")
            panel.reply("configuration file", "")
            assert "source_progress" not in panel.wait()
            assert (target / "var/lib/sentra-up/tap.json").is_file()
            panel.start("get", engine="physics", source="source", root=str(target))
            panel.reply("Build now", "y")
            panel.reply("Package version", "0.4.1")
            panel.reply("Install the prepared packages", "y")
            panel.reply("configuration file", "")
            installed = panel.wait()["source_progress"]
            assert installed["label"] and not installed["active"], installed
            assert (target / "var/lib/sentra-up/physics.json").is_file()
            panel.start("get", engine="physics", source="source")
            waiting = panel.wait(prompt=True)
            panel.call("job", {"operation": "plan"}, 400)
            panel.call("answer", {"id": waiting["id"], "number": 999, "answer": "y"}, 409)
            panel.call("cancel", {"id": waiting["id"]}, 204)
            assert not panel.wait(expected="cancelled")["source_progress"]["active"]
            candidates = panel.call("state")["packages"]
            panel.start("verify", package=candidates[0])
            assert json.loads(panel.wait()["log"])["artifact_verified"]
            manager = next(p for p in candidates if Path(p).name.startswith("control-plane-"))
            panel.start("inspect", engine="tap")
            assert json.loads(panel.wait()["log"])[0]["source_commit"]
            panel.start("build", engine="tap", version="0.4.2")
            assert Path(panel.wait()["log"].splitlines()[-1]).is_dir()
            panel.start("manager-config", package=manager, uid="1234")
            assert "uid = 1234" in panel.wait()["log"]
            panel.start("pack", package=manager, output=str(lab / "web-archives"))
            assert Path(panel.wait()["log"].strip()).is_file()
            export = lab / "web-v2"
            panel.start("export-v2", package=manager, key="test-web", output=str(export))
            panel.wait()
            assert (export / "manifest.json").is_file()
            panel.start("setup", root=str(target))
            panel.wait()
            assert (target / "usr/local/bin/sentraup").is_file()
            panel.start("install", package=manager, root=str(target))
            panel.wait()
            panel.start("install-policy", package=manager, root=str(target))
            panel.wait()
            assert (target / "usr/local/libexec/sentra-loopback-policy").is_file()
        operations = panel.call("operations", {})
        latest = operations[0]["id"]
        detail = panel.call("operations", {"id": latest})
        assert detail["operation"]["channel"] == "web" and detail["operation"]["status"] == "done"
        assert detail["operation"]["user"] == "operator"
        assert set(e["actor"] for e in detail["events"]) == {"system", "user"}
        assert all(o["id"] < latest for o in panel.call("operations", {"before": latest}))
        for actor in ["user", "system"]:
            payload = panel.call("export", {"format":"csv", "actor":actor, "operation":latest})
            rows = list(csv.DictReader(io.StringIO(payload.decode())))
            assert rows and all(r["actor"] == actor and int(r["operation_id"]) == latest for r in rows)
            rows = panel.call("activity", {"actor":actor, "operation":latest})
            assert rows and all(r["actor"] == actor for r in rows)
        exported = json.loads(panel.call("export", {"format":"json"}))
        assert all(panel.password not in json.dumps(e) for e in exported)
        assert len(exported) >= len(panel.call("activity", {}))
        cli_detail = subprocess.check_output([cli,"operations",str(latest)])
        assert json.loads(cli_detail) == detail
        if not live:
            ids = [o["id"] for o in operations if o["operation"]=="get" and o["channel"]=="web"]
            assert any(e["kind"]=="answer" for e in exported if e["operation_id"] in ids)
            assert any(o["status"]=="cancelled" for o in operations)
        panel.call("logout", {}, 204)
        panel.call("state", status=401)
        panel.login()
        running_exe = None
        if not live:
            manager = next(p for p in panel.call("state")["packages"]
                           if Path(p).name.startswith("control-plane-"))
            panel.start("run", package=manager, arguments=["serve"])
            running_exe = Path(manager) / "sentra-control-plane/target/release/sentra-manager-api"
            def foreground_present():
                for entry in Path("/proc").glob("[0-9]*/exe"):
                    try:
                        if entry.readlink() == running_exe:
                            return True
                    except OSError:
                        continue
                return False
            for _ in range(100):
                if foreground_present():
                    break
                time.sleep(.03)
            assert foreground_present()
        panel.call("close", {}, 204)
        panel.closed()
        if running_exe:
            for _ in range(100):
                if not foreground_present():
                    break
                time.sleep(.03)
            assert not foreground_present()
        panel.new_console()
        panel.open()
        panel.login()
        assert panel.call("operations", {"id": latest}) == detail
        # Closing the terminal session also leaves the listener and jobs intact.
        os.killpg(panel.proc.pid, signal.SIGHUP)
        panel.proc.communicate(timeout=8)
        assert panel.proc.returncode == -signal.SIGHUP
        panel.start("plan", engine="tap")
        assert json.loads(panel.wait()["log"])[0]["id"] == "tap"
        panel.separate_console("close web\nexit\n")
        panel.closed()
        panel.new_console()
        panel.open()
        panel.login()
        panel.proc.communicate(timeout=8)  # EOF
        assert panel.proc.returncode == 0 and panel.call("state")["user"] == "operator"
        panel.call("close", {}, 204)
        panel.closed()
    finally:
        panel.finish()


if __name__ == "__main__":
    exercise(sys.argv[1], Path(sys.argv[2]), "--live" in sys.argv[3:])
