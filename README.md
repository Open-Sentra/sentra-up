<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="src/web/sentraup-white.svg">
    <source media="(prefers-color-scheme: light)" srcset="src/web/sentraup-black.svg">
    <img src="docs/images/sentraup-logo.svg" alt="Sentra Up" width="700">
  </picture>
</h1>

Use Sentra Up on Linux or macOS to inspect engines and prepare packages. Linux hosts can also build engines from source and run them as systemd services.

[Installation](#install-sentra-up) · [Console](#interactive-console) · [Choosing a package](#choose-an-engine-package) · [VS Code](#vs-code) · [Zed](#zed) · [Web panel](#web-panel) · [Manager walkthrough](#install-manager) · [Engine management](#manage-engines) · [Troubleshooting](#troubleshooting)

## Install Sentra Up

The **build machine** needs Git, Rust 1.89 or later, Cargo and a C compiler. The **service host** needs Linux, systemd, administrator privileges and the runtime dependencies of the engines you select. Sentra Up bundles SQLite support for the web panel and activity log.

Clone the repository and build the controller in a Linux or macOS terminal. If you have already cloned it, start with the `cargo build` command in your `sentra-up` directory.

```bash
git clone https://github.com/Open-Sentra/sentra-up.git
cd sentra-up
cargo build --locked --release
sudo ./target/release/sentra-up setup
```

`setup` detects the operating system. On both Linux and macOS it installs `/usr/local/bin/sentra-up`, the `sentraup` alias, and the bundled VS Code extension. On **macOS**, run `sentra-up --version` or `sentra-up plan tap` to check the CLI. No background service is installed. Engine services require a Linux host with systemd (for example, a Linux VM). On macOS, the CLI and local web panel support package downloads, verification, packing and removal. Use a Linux host or VM to compile an engine or run its services. The VSIX is staged for use in a Linux workspace, including Remote SSH.

On **Linux**, setup also enables the management socket and service. Check them with:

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

Successful main-branch CI publishes native Linux and macOS executables for x86-64 and ARM64, the editor extensions, release notes and `SHA256SUMS`. Local Cargo builds and pull requests do not publish releases. [Sentra Up releases](https://github.com/Open-Sentra/sentra-up/releases)

To install a published build without compiling it, run these commands in a new directory on a compatible Linux host. The binaries are built on Ubuntu 24.04.

```bash
asset="sentra-up-linux-$(uname -m)"
gh release download --repo Open-Sentra/sentra-up --pattern "$asset" --pattern SHA256SUMS
sha256sum --ignore-missing --check SHA256SUMS &&
  chmod +x "$asset" &&
  sudo "./$asset" setup
```

On macOS, run these commands in a new directory. The asset name uses `aarch64` for Apple Silicon. For an existing installation, append `--upgrade` to the setup command.

```bash
case "$(uname -m)" in
  arm64)  asset=sentra-up-macos-aarch64 ;;
  x86_64) asset=sentra-up-macos-x86_64 ;;
esac
gh release download --repo Open-Sentra/sentra-up --pattern "$asset" --pattern SHA256SUMS &&
  awk -v file="$asset" '$2 == file {print; found=1} END {exit !found}' SHA256SUMS > selected.sha256 &&
  shasum -a 256 -c selected.sha256 &&
  chmod +x "$asset" &&
  sudo "./$asset" setup
```

If a package manager owns a system installation directory, the verified executable can also run directly from a user-owned directory. Keep existing directory permissions.

On macOS, enter `update` in the console or run `sentra-up update check` to compare the running version with the latest stable release. If a newer version is available, the command shows the download for your Mac and the manual upgrade instructions above.

On Linux, opening an interactive console checks for a newer stable release. The version line shows both versions, for example `v0.6.0 · Update available: v0.6.1`. Enter `y` to install and reopen the console, or press Enter to keep the current version. `clear` keeps the version notice and does not repeat the question. Redirected console sessions skip this startup check. Without a network connection the console remains usable. Set `SENTRAUP_NO_UPDATE_CHECK=1` to skip automatic checks.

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

## Zed

The Zed extension in [`zed/`](zed/) adds read-only Sentra tools to Zed's Agent panel: service state, recent operations, prepared packages and engine plans. It uses the installed `/usr/local/bin/sentra-up` controller on the Linux host. Build and install the matching controller first, then in Zed choose **Extensions → Install Dev Extension** and select this repository's `zed/` directory. The extension does not install or change services. Zed's current extension API does not expose VS Code-style custom sidebars or command palette commands; the operator interface uses Zed tasks and the integrated terminal.

This repository already has `.zed/tasks.json`. Open this repository in Zed and run **task: spawn** to choose **Sentra Up: Console**, **Services**, **Packages**, **Recent Operations**, **Installation Plans**, **Health Checks** or **Prepare and Start All**. To use the tasks when opening another engine checkout or their shared parent, copy the task files into that Zed worktree without replacing an existing task file:

```bash
python3 /path/to/sentra-up/scripts/install-zed-tasks.py /path/to/sentra-tap
```

If that checkout already has `.zed/tasks.json`, the installer leaves it untouched and asks for a manual merge. Tasks resolve an engine checkout to its parent workspace, so the same tasks work when Zed opens one engine or the shared parent. The controller must be available at `/usr/local/bin/sentra-up` on that host. **Prepare and Start All** runs the existing interactive controller flow in Zed's terminal, including its review and administrator authorization prompts. Task-originated operations have the `zed` channel in the local activity log. Zed's MCP extension mechanism is [scheduled for deprecation](https://zed.dev/docs/extensions/mcp-extensions); the task interface remains independent of it.

## Choose an engine package

![Release downloads and source builds both lead to package verification, installation with configuration, service startup and a readiness check.](docs/images/package-workflow.svg)

| What you have | What to run | Result |
| --- | --- | --- |
| Access to the engine’s GitHub release | `get tap --from release` in the console | Downloads TAP for the host architecture and compares its size and SHA-256 digest against the GitHub record. |
| Engine source code or repository access | `get physics --from source` in the console | Uses the local Physics repository or clones it, then asks for approval to build. |
| A previously prepared package directory | Select **Packages → Verify** in the web panel or run `sentra-up verify` with the directory path. | Checks the files against the inventory. You can install from the same directory. |

At the welcome prompt, `1` selects releases for all engines and `2` selects source repositories. Press Enter to skip the menu and enter a command for one engine. If a matching release asset is unavailable, `get` offers a source build. To use a private repository, sign in with an authorized account using `gh auth login`.

`get` prints the prepared package paths and asks **“Install the prepared packages?”**. Press Enter to keep the packages for later. If you proceed, enter a configuration file path for each engine or press Enter and provide the required configuration on the target host before startup.

### Interactive console

The **Workspace** table shows the engine repositories under the source directory. **AVAILABLE** means a Git checkout was found, **MISSING** means it was absent and **UNKNOWN** means the check was inconclusive. Use `services` to see whether the services are running. Use `workspace` to read the full source path.

![Sentra Up console showing the workspace, four engine repositories and a completion for get physics](docs/images/sentraup-console.png)

- **Find a command.** `help` groups commands by function. `help get` shows the actual options. Press Tab to complete a command, engine, option or local path. For example, Tab completes `get phy` to `get physics` and `get physics --from re` to `get physics --from release`. Press Enter to execute.
- **Recall commands.** Press ↑ for older commands, ↓ for newer commands, or Ctrl+R to search. Press Enter to run the selected line. Each account keeps its last 100 public command lines across console sessions, including commands such as `build web --version 0.6.13`. Package commands containing paths are available in the current session. A leading space skips history. `clear` clears recalled commands for the account and returns to the welcome screen. Operation logs are kept separately.
- **Review builds and configuration.** A completed terminal build shows the engine, version, elapsed time and package directory. `configure plan` groups installed and selected packages by engine, then lists blockers, required inputs, host settings, ports and planned steps.
- **Read service results.** `status all` groups units by engine and shows their load, activity, substate and startup setting. `services` also lists the host units. Short action reports show which units started, stopped, or changed their boot setting. Redirect the output to use the existing script formats.
- **Choose a source.** Enter `menu` or `get tap` without a source. Navigate with the arrow keys and press Enter to select. **Return to console** is initially selected. Esc and Ctrl+C cancel. Plain terminals use a numbered prompt. Building and installing each require a separate confirmation.
- **Read progress.** `[RUN ]` marks the start of a stage, `[ OK ]` its success and `[FAIL]` a failure. `[WAIT]` means confirmation is pending and `[SKIP]` marks a skipped step. Downloads count bytes written. SHA-256 verification runs separately. When you choose source, `==> Preparing TAP` (for example) shows a moving bar rather than scrolling Git and Cargo output. The bar does not estimate a percentage. `Installing` appears only after approval; prompts, including administrator authorization, keep the terminal. If a tool fails, the error points to a private diagnostic log. In the web panel, expand **Operation log** for details. Interactive `build` and source `prepare` use the same progress indicator. Scripts and IDE calls with redirected output retain their package path or JSON on stdout and diagnostics on stderr. The web panel keeps compiler output in **Operation log** and respects the system’s reduced-motion preference.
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

## Sentra Web in Docker

The `web` component comes from `Open-Sentra/sentra-web`. Its package carries the Linux application image, PostgreSQL 16 and Redis 7 for the selected architecture. The systemd unit controls Docker Compose. Nginx, PHP-FPM, the collector, scheduled maintenance and both stores run in containers. The HTTP reader listens on `127.0.0.1:8095`. Web packages with the Full Manager API expose the native operations under `/manager` and the combined contract at `/openapi.json`. The collector and HTTP gateway use the local Manager socket. The gateway verifies the local calling user before forwarding operations.

```bash
pkg=$(sentra-up prepare web --from source --version 0.1.0 | jq -r .path)
sentra-up verify "$pkg"
sudo sentra-up install "$pkg"
sudo sentra-up start web
sudo sentra-up status web
curl -fsS http://127.0.0.1:8095/api/v1/visibility
```

The installer uses the operator UID and tenant from the existing Manager profile. In the browser-session profile it also selects the local Manager port and registered HTTPS origin for compatible Web packages. A standalone `--config` takes `WEB_UID` and `WEB_TENANT` and can select `WEB_MANAGER_BROWSER_PORT` and `WEB_MANAGER_BROWSER_ORIGIN`. A published `sentra-up-web-linux-<arch>.tar.gz` can be prepared with `--from release`. A source build requires Docker Engine and Compose on Linux. The archive includes the images for disconnected installations. Once installed, `start all` starts Web last and `stop all` stops it first. `sudo sentra-up enable web` enables startup at boot. Existing four-engine release sets remain usable. Before switching a host-based Web installation, follow the database adoption steps in the Web repository. [Sentra Web](https://github.com/Open-Sentra/sentra-web)

## Manage engines

From the directory containing your checkouts, prepare a package for each engine you want to install. The controller can use existing verified packages. Run the preview as your normal account.

```bash
sentra-up configure plan
sentra-up configure plan --json
sentra-up start all
```

On an unconfigured host, **start all** finds the default-route interface and IPv4 address, checks the native packages and shows the proposed ports. Select the capture NIC, tenant and Manager access method. Supply a SOCB public key document, or type `generate` to create a local Ed25519 bundle-signing key. Review the plan before authorizing installation. In the web panel choose **Operations → Prepare and Start All**. VS Code provides the same command in the Sentra Up engine view.

| First-boot choice | Effect |
| --- | --- |
| Local Manager (default) | Maps your numeric user ID to an operator on the Manager Unix socket. Start a new login session to pick up the new `sentra-manager-cli` group. |
| Web Manager | Uses your real HTTPS frontend origin for Manager and CORS, the HTTPS session-exchange URL, appliance ID and root-owned mode-0600 device-session file under `/run/secrets/sentra-manager/`. The suggested origin uses the detected host IP. The frontend and session authority must already be deployed. |
| TAP interface | Captures with AF_PACKET on the selected interface. TAP and Physics share a tenant and the direct feature topic. |
| Existing TAP rules | The preview shows the directory TAP will load. If pre-existing rule files differ from the selected package on a first installation, Sentra Up preserves those files and installs the complete verified set in `/opt/sentra-tap/rules/sentra-up/`. Existing installations continue to verify their recorded rule files. |
| Infrastructure | Starts a single-host Kafka broker, read-only Kafka UI and PostgreSQL 16 with pgvector in Docker. A dedicated Sentra Redis service has its own account, directory and port. Kafka UI prints its loopback URL on completion. |
| Existing packages | Older native packages can obtain missing templates from the recorded commit in the local engine checkout. If multiple packages match, select the intended directory. New source packages include the available first-boot files. |

The host needs systemd, Docker Engine with Docker Compose v2, nftables, iproute2, curl, redis-server and redis-cli. Physics requires at least 10 GiB and 15% free on its data filesystem. The first run needs access to the pinned Docker images or a populated local image cache. On a fresh host, default loopback ports are 19092 (engine Kafka), 19093 (authenticated Kafka), 19094 (KRaft controller), 15432 (PostgreSQL), 16379 (Sentra Redis) and 8080 (Kafka UI). The preview selects another set if needed. Sentra Up records the selection across restarts.

Use `configure apply` to provision infrastructure and configuration without starting the engines. Use `configure start` to provision and check the selected engines. Each accepts `--package PATH` multiple times, `--interface`, `--tenant` and `--uid`. Automation can supply complete choices and explicitly approve them. This example selects an existing public key.

```bash
sentra-up configure start --interface enp1s0 --tenant site-a \
  --socb-public-key /srv/site-keys/context-signer.json --yes
```

To switch engine builds, run `sentra-up configure start` and select the prepared package for each engine. Sentra Up checks the selections against the installed file inventories before stopping any engine. It stops engines whose release ID changes, replaces their verified files, and starts the stack with the selected builds. `configure apply` performs the same installation and leaves upgraded engines stopped. If interrupted, rerun the command with the same selections. Locally edited package files and conflicting configuration files are reported before replacement. The previous workspace copies are optional.

The managed profile lives in `/etc/sentra-up/shared-host.json`. Repeating the same configuration reuses credentials, key material and data. A differing configuration file reports a conflict. The generated private signing key is stored at `/var/lib/sentra-up/shared-host/socb-signing-key.pk8` with mode 0600. Back it up with the installation's secrets. To inspect infrastructure, use `systemctl status sentra-up-infra.service` and `sudo docker compose -f /etc/sentra-up/compose.yaml ps`.

| Engine | systemd unit | Required before startup |
| --- | --- | --- |
| `control-plane` | `sentra-manager-api.service` | Local user, tenant and role mapping in `/etc/sentra/manager-local-cli.toml`. |
| `physics` | `sentra-physics.service` | Tenant and Kafka consumer groups in `/etc/sentra/physics.env`. The host needs Redis tools, sufficient disk reserve and the loopback policy. |
| `tap` | `sentra-tap.service` | Capture interface and Kafka output in `/etc/sentra-tap/sentra-tap.toml`. Supply the selected profile’s trust keys, site evidence and loopback policy. |
| `cartograph` | `sentra-cartograph.target` | `/etc/sentra/cartograph.toml`, PostgreSQL/pgvector, database schema, connection files for three roles, SOCB public keys and reachable Kafka topics. |

For a manually provisioned appliance, TAP and Physics use the loopback policy from the Control Plane package. On a clean appliance host, provision the required system accounts and run `sudo sentra-up install-policy "$manager"` before starting the protected services. Follow the maintenance procedure when migrating a running installation. Without a separate Agent, configure TAP and Physics to use the same tenant, Kafka cluster and `sentra.features.v1` topic. [Engine requirements and Kafka configuration](docs/ARCHITECTURE.md#kafka-configuration)

![Startup order is Manager, Physics, TAP and Cartograph. Physics depends on its Redis unit. The Cartograph target includes serve, ingest and worker services.](docs/images/service-order.svg)

After configuring and installing the engines, run these commands in a Linux terminal.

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

## Diagnose an installation and reproduce it on another host

`configure plan` compares the installed release ID and version with the selected workspace package. Use repeated `--package PATH` options when multiple builds are available. Older receipts can supply only the release ID after their workspace copy has been removed. The removal prompt estimates the allocated file space reclaimed by your selection.

| Operator task | Terminal command | Web panel or VS Code |
| --- | --- | --- |
| Preview engine changes | `sentra-up configure plan --json` | **Preview Engine Changes** |
| Diagnose a host | `sentra-up doctor` or `sentra-up doctor --admin --json` | **Run Health Checks** on the web or **Run Engine Health Checks** in VS Code |
| Read logs for operation 42 | `sentra-up logs --operation 42` | Expand the operation on the web or use its VS Code context menu |
| Save a working set | `sentra-up release-set --output ready-set.json` | **Save a Verified Release Set** |
| Start the exact builds on another host | `sentra-up configure start --set ready-set.json` | **Start a Saved Release Set** |

Doctor checks the configured capture NIC, TAP rule files, Kafka UI's broker connection, authenticated Kafka metadata, PostgreSQL and readiness for Manager, Physics, TAP and the three Cartograph roles. The JSON report includes `healthy` and a status, observation and next step for each check. Use `--admin` for service-account probes. Logs are the most recent 200 visible system journal messages from the affected units during the operation's time interval. Other activity in the same unit and interval can appear. Use `logs --operation 42 --admin` as the account that started the operation to authorize journal access.

After a successful shared-host readiness check, Sentra Up records the selected package IDs, versions, record SHA-256 values and architecture in `/etc/sentra-up/last-ready-set.json`. On a host upgraded from an earlier controller, run **Prepare and Start All** once to capture the package identities. Copy the exported JSON and the verified package directories it lists into the destination workspace (`sentra-up-output/releases/` for the packages). Use `configure plan --set ready-set.json` to preview. Each package record pins the individual artifact checksums. Exported sets contain no tenant credentials or signing keys.

### Install a disconnected host

On a connected machine of the target architecture, keep the self-contained packages from the verified set in the workspace. Older packages that depend on a source checkout for configuration templates need a fresh build. The following command uses the system Docker engine, pulls any missing pinned images, downloads and verifies the ICU and JSON extensions for the Physics DuckDB 1.2.2 runtime, then prints the SHA-256 of the completed archive. Select a new output filename for each export.

```bash
sentra-up offline create --set ready-set.json --output sentra-offline.tar
```

Transfer the tar archive and deliver its expected checksum through a trusted channel. The kit carries the matching controller (including the VSIX), the selected engine packages, the matching DuckDB extensions, and the Kafka, Kafka UI and PostgreSQL/pgvector images. Prepare a same-architecture Linux host with systemd, Docker Engine with Compose, Redis, nftables, iproute2 and curl. Reserve disk space for the archive, temporary extraction and Docker's image store. Run the following from the target workspace, as the operator.

```bash
read -rp 'Trusted kit SHA-256: ' kit_sha
printf '%s  %s\n' "$kit_sha" sentra-offline.tar | sha256sum --check --status || exit 1
tar -xOf sentra-offline.tar sentra-up > ./sentra-up-installer
chmod 755 ./sentra-up-installer
sudo ./sentra-up-installer setup
sentra-up offline install sentra-offline.tar --sha256 "$kit_sha"
```

For an existing controller, use `setup --upgrade` with the matching bundled executable. The installer verifies the complete archive and the per-file inventory before importing images or packages. It then asks for the capture interface, tenant, Manager profile and trust key on the destination. The local Manager profile operates without an external authority. Compose uses the imported image IDs through local tags with `pull_policy: never`. On the web and in VS Code, use **Create Offline Kit** and **Install Offline Kit** after controller setup.

## Troubleshooting

| Symptom | First check |
| --- | --- |
| `get` cannot find a matching release | Check access to the engine repository and look for a release asset for the host architecture. If `get` offers a source build, use a repository you can access. |
| Build stops with `dirty checkout` | Run `git status --short` in the engine repository. Select a clean commit or use a separate clean checkout. |
| A service command cannot connect to the management socket | Run `systemctl status sentra-up.socket sentra-up.service`. The socket at `/run/sentra-up.sock` requires root access. Use `sudo` for the service command. |
| `install` reports that another version is installed | Use `sentra-up configure start` to select replacement engine releases for the shared host. |
| Cartograph ingest waits for Kafka offsets | Inspect `curl -s http://127.0.0.1:9465/ready` and `journalctl -u sentra-cartograph-ingest.service -b`. If an older build reports recurring `metadata_error` or `watermark_error` on an idle broker, select a Cartograph package built with the independent Kafka progress client (Cartograph commit `e3ec6c8` or a descendant). An empty topic can report `uninitialized_offset` with `ready: true`. |
| A service will not start or its readiness check fails | Get the unit name from `status`. For example, `journalctl -u sentra-manager-api.service -b -n 50` shows recent Manager logs from this boot. Check the engine configuration and dependencies. |
| A privileged web operation stops | Expand the operation output on **Operations**. If graphical approval is unavailable, run the operation from an authorized terminal. |

Each Linux account has its own operation history, stored by default at `~/.local/state/sentra-up/activity.sqlite3` or under `XDG_STATE_HOME` when set. Commands run directly with `sudo` write to root’s history. Run these commands as the account whose records you need, using a new filename for the CSV.

```bash
sentra-up operations
sentra-up activity --actor system --format csv --output system-events.csv
```

## Package output and distribution

By default packages go in `sentra-up-output` under the directory containing the engine repositories. Choose a different location with `--output-root`.

To remove an old build or download, run `remove-package` in the console. Select a package by number, review its version and directory, and confirm. In the web panel, choose **Packages → Remove**. In VS Code, choose **Remove Prepared Package** from the package menu.

```bash
sentra-up packages
sentra-up remove-package RELEASE_ID --dry-run
sentra-up remove-package RELEASE_ID
sentra-up remove-package all --dry-run
sentra-up remove-package all
```

You can remove the workspace copy of any prepared release, including the one currently installed. A writable workspace needs no administrator password. The installed engine has its own files and receipt.

`remove-package all` lists every prepared package in the selected workspace and asks once before removing those directories from `releases/`. It includes workspace copies of installed releases. The installed engine files, services, exported archives, build plans and source repositories stay in place. Use `--dry-run` to preview or `remove-package all --yes` in a script. The web panel offers **All prepared packages in this workspace** under **Operations → Remove prepared packages**. In VS Code, choose **Remove All Prepared Packages** from the Packages view menu.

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
