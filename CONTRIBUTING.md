# Contributing

The CLI, systemd controller and package reader share one Rust crate. Local checks on Linux use Git, Cargo, Bash and jq. The console terminal test uses the Python 3.11 or later standard library.

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
tests/native.sh target/release/sentra-up
```

The integration test uses four temporary Git repositories and real Cargo builds to exercise packaging, installation, foreground execution, file conflicts and corrupted artifacts. `tests/console.sh` uses the same packages to test the console, both release formats, fallback from GitHub to source and the installed alias. GitHub responses come from local fixtures. If engine repositories are available, also run `target/release/sentra-up --source-root .. inspect all` to validate the recipe paths.

`tests/web.py` opens the real HTTP panel with a temporary port and account. After exiting the console, it answers a pending job, starts new jobs and locates and closes the panel from a second console. It also covers terminal closure, login, interactive builds and installations, and cancellation. Linux CI manages a temporary systemd engine through the web panel.

When changing an engine’s upstream Cargo target or systemd definition, include the source path and the command you tested in your pull request. Engine sources and site configurations belong in their respective repositories.

For console changes, you can run the PTY test separately to check completion, links, color preferences, menu cancellation and terminal state restoration.

```bash
python3 tests/console-tty.py target/release/sentra-up
```

## Testing the VS Code extension

Cargo packages the files in `vscode/` into a deterministic, version-matched VSIX and embeds it in the controller. Run `node --test tests/vscode/workspace.cjs` for workspace discovery checks. To test the installed VSIX in a real Extension Host on a Linux desktop, use a temporary staging directory and profile:

```bash
cargo build --release --locked
stage=$(mktemp -d)
target/release/sentra-up setup --root "$stage"
vsix=$(target/release/sentra-up vscode info | jq -r .vsix)
python3 tests/vscode/host.py /usr/share/code "$stage$vsix" target/release/sentra-up
```

For Remote SSH acceptance, connect to a disposable Linux systemd host, install the matching controller and VSIX there, and use an engine fixture to prepare, verify, install, start and stop a service. Check the service on the remote host and its `vscode` operation history.

## Publishing a controller release

Every successful push build on the official `main` branch publishes the tested x86-64 and ARM64 binaries and their byte-identical bundled VSIX. A manually requested workflow run on `main` can retry publication for the same commit. The publish job validates both version strings and all GitHub asset digests before making the release public. Published tags and binaries are never replaced. Write a descriptive commit subject and body. Release notes include the changes since the previous published ancestor, installation instructions and the source revision.

The package version in `Cargo.toml` starts a release line. Each subsequent first-parent commit increments its patch number. For example, the root build is `v0.6.0` and the next commit on the same line builds `v0.6.1`. To start another line, change both the manifest and lockfile to a higher version. Use a full checkout for history-based builds. In tagged Git archives the exported tag supplies the version. An untagged source snapshot or shallow clone without release metadata uses the manifest version. To print the exact binary version, run `target/release/sentra-up --version`.

Run the controller updater regression test under a normal Linux account. It uses a temporary executable and an offline release fixture.

```bash
python3 tests/update.py target/release/sentra-up
```
