"""Publish the binaries built and tested at this commit, or resume its draft."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

repo = os.environ["GITHUB_REPOSITORY"]
commit = os.environ["GITHUB_SHA"]
dist = Path(sys.argv[1]).resolve()


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def gh(*args):
    return output("gh", *args)


def git(*args):
    return output("git", *args)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def publish():
    if git("rev-parse", "HEAD") != commit:
        raise ValueError("checkout does not match the build")
    targets = [f"{os}-{arch}" for os in ("linux", "macos") for arch in ("x86_64", "aarch64")]
    versions = {(dist / f"version-{a}").read_text().strip() for a in targets}
    if len(versions) != 1:
        raise ValueError("architectures disagree on the release version")
    match = re.fullmatch(r"sentra-up (\d+\.\d+\.\d+)", versions.pop())
    if not match:
        raise ValueError("expected a stable controller build")
    tag = "v" + match[1]
    files = [dist / f"sentra-up-{a}" for a in targets]
    embedded = [dist / f"extension-{a}.vsix" for a in targets]
    if len({digest(asset) for asset in embedded}) != 1:
        raise ValueError("controller bundles contain different extensions")
    extension = dist / f"sentra-up-vscode-{match[1]}.vsix"
    extension.write_bytes(embedded[0].read_bytes())
    files.append(extension)
    zed_version = tomllib.loads(Path("zed/extension.toml").read_text())["version"]
    zed_extension = dist / f"sentra-up-zed-{zed_version}.tar.gz"
    if not zed_extension.is_file():
        raise ValueError("tested Zed extension archive is missing")
    files.append(zed_extension)
    sums = dist / "SHA256SUMS"
    sums.write_text("".join(f"{digest(f)}  {f.name}\n" for f in files))
    files.append(sums)
    expected = {f.name: "sha256:" + digest(f) for f in files}

    # Never move an existing tag or replace published assets.
    tags = git("tag", "--list", tag)
    if tags and git("rev-parse", tag + "^{commit}") != commit:
        raise ValueError(f"{tag} already identifies a different commit")
    if not tags:
        git("tag", tag, commit)
    git("push", "origin", "refs/tags/" + tag)

    releases = gh("api", "--paginate", f"repos/{repo}/releases?per_page=100",
                  "--jq", ".[] | {id,tag_name,draft} | @json")
    existing = next((r for r in map(json.loads, releases.splitlines()) if r["tag_name"] == tag), None)
    prior = git("describe", "--tags", "--abbrev=0", "--first-parent", "--always",
                "--match", "v[0-9]*", "--exclude", tag, commit)
    base = prior if re.fullmatch(r"v\d+\.\d+\.\d+", prior) else ""
    changes = git("log", "--first-parent", "--format=- %s (%h)%n%w(0,2,2)%b%w(0,0,0)", f"{base}..{commit}" if base else commit)
    notes = dist / "notes.md"
    notes.write_text(f"""Sentra Up {tag} for Linux and macOS on x86-64 and ARM64. The Linux builds passed the systemd integration suite. The macOS builds passed the controller installation and local panel tests.

The same VS Code extension is embedded in all four controllers and available below as `{extension.name}`.
The Zed extension source is available as `{zed_extension.name}`. Its WebAssembly build passed in CI; installation inside Zed requires the matching controller and a manual dev-extension import.

## Changes

{changes}

## Install or upgrade

On Linux, download the binary matching your architecture and verify it before installation.

```bash
asset="sentra-up-linux-$(uname -m)"
gh release download {tag} --repo {repo} --pattern "$asset" --pattern SHA256SUMS
sha256sum --ignore-missing --check SHA256SUMS &&
  chmod +x "$asset" &&
  sudo "./$asset" setup
```

On macOS, download `sentra-up-macos-aarch64` for Apple Silicon or `sentra-up-macos-x86_64` for Intel. Verify the asset against `SHA256SUMS`, make it executable and run its `setup` command with sudo. For an existing installation, use `setup --upgrade`. On Linux and macOS, use `sentra-up update check` to check your version. On Linux, use `sentra-up update apply` to install an update, or accept the offer at console startup.

## VS Code

Run `sentra-up vscode install` as your VS Code user to install the bundled extension offline.
Alternatively download `{extension.name}`, check it against `SHA256SUMS` and select **Extensions: Install from VSIX**.
For Remote SSH, open the SSH workspace and run the install command in its integrated terminal.
[VS Code operator guide](https://github.com/{repo}/blob/{tag}/README.md#vs-code)

## Zed

Verify `{zed_extension.name}` with `SHA256SUMS`, extract it, then choose **Extensions → Install Dev Extension** in Zed and select the extracted directory. The Agent panel provides read-only Sentra tools. Use the repository's `.zed/tasks.json` for terminal operations.
[Zed operator guide](https://github.com/{repo}/blob/{tag}/README.md#zed)

[Source at this release](https://github.com/{repo}/tree/{commit}) · [Operator guide](https://github.com/{repo}/blob/{tag}/README.md)
""")
    if not existing:
        existing = json.loads(gh("api", "--method", "POST", f"repos/{repo}/releases",
            "-f", "tag_name=" + tag, "-f", "name=Sentra Up " + tag,
            "-F", "body=@" + str(notes), "-F", "draft=true"))
    release_path = f"repos/{repo}/releases/{existing['id']}"

    def read_release():
        return json.loads(gh("api", release_path))

    release = read_release()
    actual = {a["name"]: a["digest"] for a in release["assets"]}
    if not release["draft"]:
        if actual != expected:
            raise ValueError(f"published assets differ for {tag}")
        return
    for f in files:
        if actual.get(f.name) != expected[f.name]:
            gh("release", "upload", tag, str(f), "--repo", repo, "--clobber")
    release = read_release()
    if {a["name"]: a["digest"] for a in release["assets"]} != expected:
        raise ValueError("GitHub asset digests differ from the tested build")
    # The controller reads /releases/latest. Promote the build at the tip of main;
    # a delayed workflow for an older commit must preserve the current update.
    head = git("ls-remote", "--exit-code", "origin", "refs/heads/main").split()[0]
    gh("api", "--method", "PATCH", release_path, "-F", "draft=false",
       "-f", "make_latest=" + ("true" if head == commit else "false"))


if __name__ == "__main__":
    publish()
