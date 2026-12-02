<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="src/web/sentraup-white.svg">
    <source media="(prefers-color-scheme: light)" srcset="src/web/sentraup-black.svg">
    <img src="docs/images/sentraup-logo.svg" alt="Sentra Up" width="700">
  </picture>
</h1>

Sentra Up installs and operates Sentra engines on Linux. Download a prebuilt engine from GitHub Releases or build one from source. The command line, interactive console and local web panel all support the same installation workflow.

[Installation](#install-sentra-up) · [Console](#interactive-console) · [Choosing a package](#choose-an-engine-package) · [VS Code](#vs-code) · [Web panel](#web-panel) · [Manager walkthrough](#install-manager) · [Engine management](#manage-all-four-engines) · [Troubleshooting](#troubleshooting)

## Install Sentra Up

The **build machine** needs Git, Rust 1.89 or later, Cargo and a C compiler. The **service host** needs Linux, systemd, administrator privileges and the runtime dependencies of the engines you select. Sentra Up bundles SQLite support for the web panel and activity log.

Clone the repository and build the tool in a Linux terminal. If you have already cloned it, start with the `cargo build` command in your `sentra-up` directory.

```bash
git clone https://github.com/Open-Sentra/sentra-up.git
cd sentra-up
cargo build --locked --release
sudo ./target/release/sentra-up setup
```

`setup` installs the executable at `/usr/local/bin/sentra-up`, creates the `sentraup` alias and enables the management socket and service. If you built on a separate machine, copy the binary to a compatible host and run the setup step there.

```bash
systemctl is-active sentra-up.socket
sentra-up plan control-plane
```

The first command should print `active`. The second lists Manager’s file paths, systemd unit and required configuration, even before you download the engine repositories.

| Interface | Getting started |
| --- | --- |
| Linux terminal | Run a single command such as `sentra-up plan tap`. Use `sudo` for live installation and service management. |
| Sentra Up console | Run `sentraup` as your normal user. At the prompt, enter `plan tap` or `help get`. |
| Web browser | Enter `open web` in the console, visit the local address it prints and choose an operation. |

## Controller releases and updates

Each successful build of the official `main` branch publishes a GitHub Release with release notes, the tested Linux x86-64 and ARM64 executables, the matching VSIX, and `SHA256SUMS`. Choose the binary matching `uname -m`. Local Cargo builds and pull requests do not publish releases. [Sentra Up releases](https://github.com/Open-Sentra/sentra-up/releases)

To install a published build without compiling it, run these commands in a new directory on a compatible Linux host. The binaries are built on Ubuntu 24.04.

```bash
asset="sentra-up-linux-$(uname -m)"
gh release download --repo Open-Sentra/sentra-up --pattern "$asset" --pattern SHA256SUMS
sha256sum --ignore-missing --check SHA256SUMS &&
  chmod +x "$asset" &&
  sudo "./$asset" setup
```

On opening an interactive console, Sentra Up checks for a newer stable release. The version line shows both versions, for example `v0.6.0 · Update available: v0.6.1`. Enter `y` to install and reopen the console, or press Enter to keep the current version. `clear` keeps the version notice and does not repeat the question. Redirected console sessions skip this startup check. Without a network connection the console remains usable. Set `SENTRAUP_NO_UPDATE_CHECK=1` to skip automatic checks.

| Task | Linux terminal | Interactive console |
| --- | --- | --- |
| Check the official release without installing | `sentra-up update check` | `update check` |
| Install the newer stable controller | `sentra-up update apply` | `update apply` |

Updates require `curl`. Before replacing an executable, Sentra Up checks the download size, GitHub's SHA-256 digest, ELF architecture and embedded version. A system installation requests administrator authorization and uses the controller’s existing upgrade procedure. A standalone executable owned by the caller is replaced in place. An already open web panel continues running its current version until you close and reopen it. For installations predating the updater, download the new release, verify it as above, and run `sudo "./$asset" setup --upgrade`.

## VS Code

Install Sentra Up on the Linux machine that holds your repositories. In a local VS Code window, run the following command **as your normal user**. With Remote SSH, connect to the Linux host first and run the command in that window’s integrated terminal.

```bash
sentra-up vscode install
```

The controller stages its matching VSIX under `/usr/local/share/sentra-up/vscode/`. Run the same command after a controller upgrade to update your profile. To install it separately, download `sentra-up-vscode-<version>.vsix` and `SHA256SUMS` from the same GitHub Release, verify the download with `sha256sum --ignore-missing --check SHA256SUMS`, then select **Extensions: Install from VSIX** in your target window. Reload the window if prompted. [Download Sentra Up](https://github.com/Open-Sentra/sentra-up/releases)

1. Open a trusted engine checkout, the controller checkout, their parent directory or a multi-root workspace. Open **Sentra Up** in the Activity Bar. A single engine checkout selects that engine. The header identifies the host. If the controller is unavailable, select **Installation Guide** and then **Retry**. The default executable is `/usr/local/bin/sentra-up`. For a standalone development build set **Sentra Up: Controller Path** in user or remote user settings.
2. Select an engine and **Show Installation Plan** to inspect its requirements. **Prepare Engine** offers a release download or source build. Enter a package version for source builds. Review the verified package before choosing whether to install it. Build output appears under **Output → Sentra Up**.
3. Select a package to verify or install it later. The installation wizard shows the workspace host, engine and package path and offers a configuration file picker. Administrator authorization uses the integrated task terminal. Select an engine to start or stop its service once configured.
4. Open **Recent Operations** for the result and details. IDE operations carry the `vscode` channel in the shared journal. Use **Refresh** after changes made outside the IDE. The terminal button opens the interactive console on the same workspace host.

For automation, `sentra-up prepare tap --from release` and `sentra-up prepare tap --from source --version 1.2.0` verify one package and write its path and release ID to JSON on stdout. Progress goes to stderr. Exit status 3 reports an inaccessible release or missing architecture asset. Installation is a separate action.

## Choose an engine package

![Release downloads and source builds both lead to package verification, installation with configuration, service startup and a readiness check.](docs/images/package-workflow.svg)

| What you have | What to run | Result |
| --- | --- | --- |
| Access to the engine’s GitHub release | `get tap --from release` in the console | Downloads TAP for the host architecture and compares its size and SHA-256 digest against the GitHub record. |
| Engine source code or repository access | `get physics --from source` in the console | Uses the local Physics repository or clones it, then asks for approval to build. |
| A previously prepared package directory | Select **Packages → Verify** in the web panel or run `sentra-up verify` with the directory path. | Checks the files against the inventory. You can install from the same directory. |

At the welcome prompt, `1` selects releases for all four engines and `2` selects source repositories. Press Enter to skip the menu and enter a command for one engine. If a matching release asset is unavailable, `get` offers a source build. To use a private repository, sign in with an authorized account using `gh auth login`.

`get` prints the prepared package paths and asks **“Install the prepared packages?”**. Press Enter to keep the packages for later. If you proceed, enter a configuration file path for each engine or press Enter and provide the required configuration on the target host before startup.

### Interactive console

The **Workspace** table shows the engine repositories under the source directory. **AVAILABLE** means a Git checkout was found, **MISSING** means it was absent and **UNKNOWN** means the check was inconclusive. Use `services` to see whether the services are running. Use `workspace` to read the full source path.

![Sentra Up console showing the workspace, four engine repositories and a completion for get physics](docs/images/sentraup-console.png)

- **Find a command.** `help` groups commands by function. `help get` shows the actual options. Press Tab to complete a command, engine, option or local path. For example, Tab completes `get phy` to `get physics` and `get physics --from re` to `get physics --from release`. Press Enter to execute.
- **Recall history.** Use the arrow keys to recall commands or Ctrl+R to search. History is held in session memory. Commands with free-form arguments or file paths are excluded. `clear` clears the screen and history and returns to the welcome screen.
- **Choose a source.** Enter `menu` or `get tap` without a source. Navigate with the arrow keys and press Enter to select. **Return to console** is initially selected. Esc and Ctrl+C cancel. Plain terminals use a numbered prompt. Building and installing each require a separate confirmation.
- **Read progress.** `[RUN ]` marks the start of a stage, `[ OK ]` its success and `[FAIL]` a failure. `[WAIT]` means confirmation is pending and `[SKIP]` marks a skipped step. Downloads count bytes written. SHA-256 verification runs separately. Builds show the output of the engine’s build tools.
- **Open project links.** GitHub, Documentation, Releases and License are clickable in supported terminals. `links` prints copyable URLs. `github --url` prints the organization address.

<details>
<summary>Keyboard menu and terminal settings</summary>

![Keyboard menu with the release option selected and the cancellation key visible](docs/images/sentraup-menu.png)

| Environment variable | Options |
| --- | --- |
| `SENTRAUP_BANNER` | `default` displays the fixed ASCII logo, `compact` a short wordmark and `rotate` cycles through five logos. Terminals narrower than 70 columns use the short form. |
| `SENTRAUP_COLOR` | `auto` uses the terminal’s true color, 256-color or 16-color support. `always` enables basic color on unrecognized interactive terminals. `never` disables color. |
| `SENTRAUP_HYPERLINKS` | `auto` uses OSC 8 on supported terminals. SSH, tmux and screen default to plain URLs. Use `always` to enable links explicitly or `never` for plain URLs. |
| `SENTRAUP_UNICODE` | `auto` follows the UTF-8 locale. Use `always` for Unicode or `never` for ASCII prompt and rule characters. |

`NO_COLOR` takes precedence over color and hyperlink settings. The console uses plain text with `TERM=dumb` or redirected input or output. It simplifies the layout below 40 columns. To cycle logos for a single session, run `SENTRAUP_BANNER=rotate sentraup`.

</details>

[Console implementation and test coverage](docs/ARCHITECTURE.md#interactive-console)

## Web panel

1. Enter `open web` in the console. Accept port `8080` with Enter, or enter `0` to select an available port automatically.
2. Create a username for this session and enter the password twice. Open the printed `http://127.0.0.1:PORT` address in a browser **on the same machine**.
3. Try **Operations → Show the installation plan → TAP** and select **Start operation**. Expand **Web operation output** on the right to see TAP’s required files and systemd unit.

![Local web dashboard showing host metrics, engine service status and recent operations](docs/images/sentraup-web.png)

| Task | Where to find it |
| --- | --- |
| Check the machine | **Home** shows CPU, memory, disk usage, system load, engine status and recent operations. |
| Start an operation or inspect its result | On **Operations**, use the form on the left. Expand a row on the right to see parameters, events and output. The panel runs one job at a time. |
| Manage one service | Find the engine under **Services**. Check its current state and boot settings, then choose an action. |
| Find and verify a package | **Packages** shows the version, commit and directory. Choose **Browse** to select a file or directory, or enter a full path. |
| Export a shift handover log | Open **Activity log**, filter user input or system events and download the selected records as CSV or JSON. |
| Find examples or licensing terms | **Help** in the footer opens the web and CLI guides. **License** opens the downloadable GPLv3 text. |

The web password authenticates your panel session. Live installation and service management also require operating system authorization. Graphical sessions can use polkit. Without graphical approval, the web operation requires noninteractive sudo access to the installed CLI.

You can enter `exit` or close the terminal window. The panel stays available at the same address. You can answer pending questions and start another operation from the browser. To recover the address, open a new `sentraup` console under the same Linux account and enter `open web`. The panel continues to use its original source and output directories.

**Sign out** ends the browser session. To stop the panel, select **Close web panel** or enter `close web` in a new console. Closing the panel requests cancellation of the active web job. Engines started through systemd keep running. Create new credentials the next time you open the panel.

## Install Manager

This example follows one engine from package verification to application readiness. It assumes `sentra-control-plane` and `sentra-up` are sibling repositories. Run the commands from `sentra-up` in **the same Bash session**. `0.2.0` is an example version for the local package.

**1. Prepare and verify the package.** `inspect` shows the selected source and service inputs. `build` compiles the clean commit with the engine’s `Cargo.lock`. For a single engine it prints the package directory, captured below in `manager`.

```bash
sentra-up --source-root .. inspect control-plane
manager=$(sentra-up --source-root .. build control-plane --version 0.2.0)
sentra-up verify "$manager"
```

Expect `"artifact_verified": true` when the files match the inventory. For a local package the separate signature result is `"signature_verified": false`. If you already downloaded a Manager package, set `manager` to its full directory path and continue from verification.

**2. Configure local access and install.** The sample template assigns the current Unix user the `operator` role for `tenant-a`. Review the tenant and role in the generated file before installing.

```bash
manager_config=$(mktemp)
sentra-up manager-config "$manager" --uid "$(id -u)" > "$manager_config"
cat "$manager_config"
```

```bash
sudo sentra-up install "$manager" --config "$manager_config"
sudo usermod -aG sentra-manager-cli "$(id -un)"
sudo sentra-up start control-plane
sudo sentra-up status control-plane
```

**3. Check application readiness.** Look for `ActiveState=active` on `sentra-manager-api.service`. Sign in again to pick up the group membership, then query Manager’s readiness endpoint through its Unix socket.

```bash
curl --fail --show-error --unix-socket /run/sentra-manager-cli/manager.sock http://localhost/ready
```

Once the readiness check succeeds, run `sudo sentra-up enable control-plane` if Manager should start at boot.

## Manage all four engines

Prepare a package and site configuration for each engine. `sentra-up plan ENGINE` lists the expected target paths. The following engine IDs work in both the console and CLI.

| Engine | systemd unit | Required before startup |
| --- | --- | --- |
| `control-plane` | `sentra-manager-api.service` | Local user, tenant and role mapping in `/etc/sentra/manager-local-cli.toml`. |
| `physics` | `sentra-physics.service` | Tenant and Kafka consumer groups in `/etc/sentra/physics.env`. The host needs Redis tools, sufficient disk reserve and the loopback policy. |
| `tap` | `sentra-tap.service` | Capture interface and Kafka output in `/etc/sentra-tap/sentra-tap.toml`. Supply the selected profile’s trust keys, site evidence and loopback policy. |
| `cartograph` | `sentra-cartograph.target` | `/etc/sentra/cartograph.toml`, PostgreSQL/pgvector, database schema, connection files for three roles, SOCB public keys and reachable Kafka topics. |

TAP and Physics on the same host require the loopback policy from the Control Plane package. On a clean host, provision the required system accounts and run `sudo sentra-up install-policy "$manager"` before starting the protected services. Follow the maintenance procedure when migrating a running installation. Without a separate Agent, configure TAP and Physics to use the same tenant, Kafka cluster and `sentra.features.v1` topic. [Engine requirements and Kafka configuration](docs/ARCHITECTURE.md#kafka-configuration)

![Startup order is Manager, Physics, TAP and Cartograph. Physics depends on its Redis unit. The Cartograph target includes serve, ingest and worker services.](docs/images/service-order.svg)

After configuring and installing all four engines, run these commands in a Linux terminal.

```bash
sudo sentra-up start all
sudo sentra-up status all
```

In `status all`, check the Cartograph target and all three services. With the default production configuration, `curl --fail http://127.0.0.1:9465/ready` returns ingest status. The `kafka_progress` field reports partition assignments and offset reads. The operating guide lists readiness addresses for the other roles and their network requirements. [Operating guide](docs/ARCHITECTURE.md)

| Task | Terminal command |
| --- | --- |
| Start healthy engines on the next boot | `sudo sentra-up enable all` |
| Inspect one engine | `sudo sentra-up status tap` |
| Stop engines in reverse order for maintenance | `sudo sentra-up stop all` |

## Troubleshooting

| Symptom | First check |
| --- | --- |
| `get` cannot find a matching release | Check access to the engine repository and look for a release asset for the host architecture. If `get` offers a source build, use a repository you can access. |
| Build stops with `dirty checkout` | Run `git status --short` in the engine repository. Select a clean commit or use a separate clean checkout. |
| A service command cannot connect to the management socket | Run `systemctl status sentra-up.socket sentra-up.service`. The socket at `/run/sentra-up.sock` requires root access. Use `sudo` for the service command. |
| `install` reports that another version is installed | Compare `/var/lib/sentra-up/<engine>.json` with the selected package. To upgrade the management tool itself, use the new binary to run `sudo ./target/release/sentra-up setup --upgrade`. |
| A service will not start or its readiness check fails | Get the unit name from `status`. For example, `journalctl -u sentra-manager-api.service -b -n 50` shows recent Manager logs from this boot. Check the engine configuration and dependencies. |
| A privileged web operation stops | Expand the operation output on **Operations**. If graphical approval is unavailable, run the operation from an authorized terminal. |

Each Linux account has its own operation history, stored by default at `~/.local/state/sentra-up/activity.sqlite3` or under `XDG_STATE_HOME` when set. Commands run directly with `sudo` write to root’s history. Run these commands as the account whose records you need, using a new filename for the CSV.

```bash
sentra-up operations
sentra-up activity --actor system --format csv --output system-events.csv
```

## Package output and distribution

By default packages go in `sentra-up-output` under the directory containing the engine repositories. Choose a different location with `--output-root`.

```text
sentra-up-output/
├── plans/<sha256>.json
└── releases/<engine>-<first-32-characters-of-plan-id>/
    ├── build-record.json
    ├── plan.json
    └── …  engine binary and service files
```

`build-record.json` uses the `sentrapd-build-record` format for the source commit and the SHA-256 inventory. `build all --version 0.2.0` prints one package path per line. Add `--service` to run the build as a transient service in the user’s systemd session.

| Task | Example |
| --- | --- |
| Inspect installation files in a staging root | Create an empty directory with `staging_root=$(mktemp -d)`, run `sentra-up install "$manager" --root "$staging_root"` and inspect the installed files under that root. |
| Build a GitHub release archive | `sentra-up pack "$manager" --output ./dist` creates `sentra-up-<engine>-linux-<arch>.tar.gz` from the verified package. |
| Send the package through the `sentractl` distribution pipeline | `sentra-up export-v2 "$manager" --key-id community-release --output ./manager-v2` creates an unsigned `release-manifest-v2` candidate for the `development` channel. Supply the public signing key ID with `--key-id`. Give the signer the candidate directory and the SHA-256 digest printed by the command. |

`"$manager"` refers to the verified Manager package directory. For a binary-only GitHub release, `get` fetches service files from the supported tag’s commit and records their origin in `release-record.json`. Local installation uses `verify` and `install`. Distribution through `sentractl` also requires a manifest signed by a trusted Ed25519 key.

Use `install --prefix` for a portable copy. `run` starts a verified package in the foreground. Both commands support earlier `community-v1` packages.

[Architecture and operating details](docs/ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [GPLv3 license](LICENSE)
