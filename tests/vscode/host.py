"""Install the released VSIX in a temporary profile and run tests in a real Extension Host."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from zipfile import ZipFile

code, vsix, controller = map(lambda x: Path(x).resolve(), sys.argv[1:])
version = subprocess.check_output([controller, "--version"], text=True).split()[1]
with ZipFile(vsix) as package:
    manifest = json.loads(package.read("extension/package.json"))
    identity = ET.fromstring(package.read("extension.vsixmanifest")).find(".//{*}Identity")
    assert manifest["version"] == version == identity.attrib["Version"]
    assert manifest["capabilities"]["untrustedWorkspaces"]["supported"] is False
    assert package.read("extension/LICENSE") == (Path(__file__).resolve().parents[2] / "LICENSE").read_bytes()

suite = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix="sentra-ide-host-") as tmp:
    base = Path(tmp)
    checkout = base / "sources with spaces" / "sentra-pyhsics"
    checkout.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", checkout], check=True)
    user = base / "profile"
    (user / "User").mkdir(parents=True)
    (user / "User/settings.json").write_text(json.dumps({
        "sentraUp.controllerPath": str(controller), "update.mode": "none",
        "workbench.startupEditor": "none", "telemetry.telemetryLevel": "off",
        "extensions.autoUpdate": False, "security.workspace.trust.enabled": False
    }))
    args = ["--user-data-dir", str(user), "--extensions-dir", str(base / "extensions")]
    env = dict(os.environ, XDG_STATE_HOME=str(base / "state"))
    for name in ("ELECTRON_RUN_AS_NODE", "VSCODE_IPC_HOOK_CLI"):
        env.pop(name, None)
    subprocess.run([code / "bin/code", *args, "--install-extension", vsix], env=env, check=True, timeout=60)
    subprocess.run([code / "code", *args, "--disable-gpu", "--no-sandbox", "--skip-welcome",
                    "--skip-release-notes", "--extensionDevelopmentPath=" + str(suite / "harness"),
                    "--extensionTestsPath=" + str(suite / "host.cjs"), checkout],
                   env=env, check=True, timeout=120)
