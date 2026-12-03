#!/usr/bin/env python3
"""Create offline image metadata for the CLI fixture. The live Compose tests use Docker."""
import hashlib
import io
import json
import platform
import sys
import tarfile
from pathlib import Path

out = Path(sys.argv[1])
out.mkdir(parents=True)
arch = platform.machine()
cpu = {"x86_64": "amd64", "aarch64": "arm64", "arm64": "arm64"}[arch]
descriptor = ["WEB_IMAGE_ARCH=" + ("aarch64" if cpu == "arm64" else "x86_64")]
manifest = []
with tarfile.open(out / "images.tar", "w") as archive:
    def add(name, data):
        value = json.dumps(data).encode()
        member = tarfile.TarInfo(name)
        member.size = len(value)
        archive.addfile(member, io.BytesIO(value))

    for role in ("app", "postgres", "redis"):
        digest = hashlib.sha256(role.encode()).hexdigest()
        tag = f"sentra-web-local/{role}:{digest}"
        descriptor.append(f"WEB_{role.upper()}_IMAGE={tag}")
        config = digest + ".json"
        add(config, {"architecture":cpu, "os":"linux"})
        manifest.append({"RepoTags":[tag],"Config":config,"Layers":[]})
    add("manifest.json",manifest)
(out / "images.env").write_text("\n".join(descriptor)+"\n")
