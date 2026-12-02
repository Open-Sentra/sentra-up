#!/usr/bin/env python3
"""Copy the Sentra Up Zed tasks into one selected worktree without replacing files."""

import argparse
import os
from pathlib import Path


SOURCE = Path(__file__).resolve().parents[1] / ".zed"
FILES = {"tasks.json": 0o644, "sentra-up-task": 0o755}


def install(worktree: Path) -> None:
    root = worktree.resolve(strict=True)
    if not root.is_dir():
        raise ValueError(f"Not a directory: {root}")
    destination = root / ".zed"
    if destination.is_symlink():
        raise ValueError(f"Refusing symlinked Zed directory: {destination}")
    for name in FILES:
        target = destination / name
        if target.is_symlink():
            raise ValueError(f"Refusing symlinked file: {target}")
        if target.exists() and target.read_bytes() != (SOURCE / name).read_bytes():
            raise ValueError(f"Existing file differs: {target}. Merge its tasks manually.")
    destination.mkdir(exist_ok=True)
    for name, mode in FILES.items():
        target = destination / name
        if not target.exists():
            with target.open("xb") as output:
                output.write((SOURCE / name).read_bytes())
            os.chmod(target, mode)
    print(f"Sentra Up tasks ready in {destination}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worktree", type=Path, help="Existing Zed project or engine checkout")
    arguments = parser.parse_args()
    install(arguments.worktree)
