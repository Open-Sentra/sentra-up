"""Create a reproducible, self-contained Zed dev-extension source archive."""
import gzip
import io
from pathlib import Path
import tarfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "zed/extension.toml").read_text())["version"]
NAME = f"sentra-up-zed-{VERSION}"
FILES = (
    "extension.toml",
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    "LICENSE",
    "src/lib.rs",
)


def pack(destination: Path) -> Path:
    destination.mkdir(parents=True, exist_ok=True)
    archive = destination / f"{NAME}.tar.gz"
    with archive.open("wb") as output:
        with gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0) as compressed:
            with tarfile.open(mode="w", fileobj=compressed, format=tarfile.PAX_FORMAT) as tar:
                for name in FILES:
                    body = (ROOT / "zed" / name).read_bytes()
                    item = tarfile.TarInfo(f"{NAME}/{name}")
                    item.size = len(body)
                    item.mode = 0o644
                    item.mtime = 0
                    tar.addfile(item, io.BytesIO(body))
    return archive


if __name__ == "__main__":
    import sys

    print(pack(Path(sys.argv[1])))
