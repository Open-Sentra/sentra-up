# Linux service contract

## Interactive console

`sentraup` and `sentra-up console` open the same Rust console. Menu choices supply arguments to `get`. The CLI, console and web jobs share the engine acquisition, verification, installation and service management code. Privileged operations use the existing sudo or web authorization path.

| Console behavior | Implementation and data source |
| --- | --- |
| Workspace and source status | `src/console/renderer.rs` reads the engine list from `catalog::ENGINES`. `catalog::source_entry` recognizes Git directories and worktree files and checks the historical Physics repository name. |
| Help, hints and Tab | `registry.rs` reads visible commands, options and possible values from Clap. `prompt.rs` completes them at the cursor. The same guide includes console commands such as `clear`, `menu`, `links` and web panel controls. |
| Keyboard menu and appearance | `menu.rs` changes the terminal input mode while a selection is active and restores it on exit. `terminal.rs` handles colors and terminal capabilities, `renderer.rs` handles links and layout, and `banner.rs` handles the logo. |
| Download and verification | `progress.rs` writes interactive progress to stderr. The download counter tracks bytes written to the destination. Integrity verification is a separate stage. |

The console uses `unicode-width` to align text. Previously a transitive Rustyline dependency, it is now declared directly and locked at 0.2.3. The existing `rustix` dependency provides `termios` and `event` for keyboard input and window size. The project builds with Rust 1.89.

`cargo test --locked` checks command registration, completion, safe text output, source selection and progress calculations. `tests/console-tty.py` exercises keyboard input, resizing, plain text, OSC 8 and failed downloads through a Linux pseudoterminal. `tests/native.sh` runs these checks alongside package and web workflows. Run its `--disposable-systemd` mode on a disposable test host to exercise a real systemd installation. [Test commands](../CONTRIBUTING.md)

## Builds and records

Both the local CLI and `build --service` use the same builder. Service builds run under the caller’s account with `systemd-run --user --wait --pipe --collect`. The build host supplies the engine’s Rust toolchain and native libraries. The TAP repository can optimize for the build CPU, so deploy its package on a compatible Linux host and CPU.

The builder checks out the selected clean commit in a temporary directory, compares the tracked Cargo.lock SHA-256 digest and runs `cargo build --locked --release`. The same checkout supplies the original engine service files. The resulting `build-record.json` follows the raw sentrapd build record for source, tools, artifact hashes, empty `bundle_artifacts` and the `BUILT_UNSIGNED` state. Use the packaged `plan.json` to inspect the plan away from the build host. Existing sentrapd operator verification also requires the hash of its installed configuration. `export-v2` verifies this raw package and creates a standalone v2 engine package from the same installation inventory. Its canonical `manifest.json` includes the Ed25519 signature location for the binary, vendor systemd paths, modes, sizes and SHA-256 hashes. The v2 registry represents Cartograph through its serve, ingest and worker roles. For signing, pass the candidate directory, manifest hash, release key and operator trust policy to sentractl’s `scripts/release/sign.mjs`. The same tool verifies the signed files offline. The distribution profile controls web-core appliance composition and activation authorization.

## Host installation

Run `setup` and `install` as root on a live host or as a normal user with an empty staging root. The CLI checks for conflicts before copying and accepts existing files with identical bytes and permissions. It publishes new files through temporary inodes. Reinstalling the same package completes an interrupted installation. A live installation reports conflicting releases. On success, `/var/lib/sentra-up/<engine>.json` records the installed files and hashes. Supply your configuration with `--config`. On the target it is owned by root and the service group, with mode 0640. The installer preserves the operator’s file on conflict.

Use `--root` to inspect a staged installation inventory. A live installation also runs systemd-sysusers, systemd-tmpfiles and daemon-reload. Use `--prefix` for a portable copy. Rebuild older community-v1 binary packages from source to include service files.

## Shared-host first boot

`configure plan` discovers the host route, service states, required paths and verified packages. The interactive client resolves choices and passes a digest of the reviewed settings, package records and public trust key to the installed privileged controller. It reconstructs the plan, locks provisioning and verifies each package snapshot before installing. For older builds, a missing allowlisted template is read from the recorded Git commit under the operator account. Rendered site files are separate from package receipts.

The `sentra-up-shared` Compose project persists PostgreSQL in its own volume and Kafka in `/var/lib/sentra-up-kafka`. The local broker uses one replica per topic and preserves the manifest's partition counts, cleanup policies, retention and message limits. TAP and Physics use the UID-restricted engine listener. Cartograph and Kafka UI authenticate separately. The controller runs Cartograph's schema migrations with its dedicated migration account, provisions four restricted runtime database roles and applies the versioned grants. Engine services depend on the Compose service through systemd drop-ins.

The shared nftables table protects the selected engine ports. Its systemd monitor checks the table for drift. The dedicated Redis directory is `/var/lib/sentra-up-redis`. Standard appliance installs retain their existing loopback policy and Redis conflict checks. [First-boot commands and profiles](../README.md#manage-all-four-engines)

## Service control

`sentra-up.socket` opens the root-owned, mode-0600 socket at `/run/sentra-up.sock`. systemd passes it to `sentra-up.service`. Clients send the action and engine name. The service passes cataloged unit names and fixed argument lists to the system systemd manager. Source builds run under the operator’s account. Use `journalctl -u sentra-up.service` for controller logs and `journalctl -u <unit>` for engine startup failures.

`start all` first checks the selected installation records, file integrity and required configuration paths. Startup order is Manager, Physics, TAP, Cartograph and the installed Docker-based Web component. TAP can produce live traffic and Physics can consume it while Cartograph ingest waits for Kafka partition and offset data. systemd resolves the Cartograph target’s serve, ingest and worker dependencies and the Physics dependency on Redis. If a later unit fails, the response includes the earlier successes. Retry an individual engine as needed. `status` reports LoadState, ActiveState, SubState and UnitFileState. It lists the Cartograph target and its three services individually. Check each engine’s health endpoint for application readiness.

## Appliance requirements

- **Manager** uses the upstream service, local CLI drop-in and tmpfiles definitions. Configure the operator UID, tenant and role, and add the user to the sentra-manager-cli group. This profile provides local access over a Unix socket.
- **Cartograph** uses its own sysusers and tmpfiles definitions. Provision PostgreSQL 16/pgvector, migrations, role-specific database passwords and Kafka topics according to the upstream runbook. Serve, ingest and worker connect with different database roles. The worker requires at least one valid operator-supplied SOCB Ed25519 public key document in `context.trusted_keys_directory`. Ingest needs Kafka metadata and offset access for every subscribed topic. The optional indexer, measurement and backup timers of the native target are outside this release’s scope.
- **Physics** ships the upstream topology, MITRE files, Redis configuration and preflight, and two units. The host distribution must provide redis-server, redis-cli and the redis account. If the distribution’s Redis is already enabled, resolve port and data conflicts with sentra-redis. Set the tenant and Kafka consumer groups in the Physics environment file. Engine storage checks require at least 10 GiB and a 15% filesystem reserve.
- **TAP** builds with the core AF_PACKET profile. The package includes rules and a sample production configuration. Select the NIC, rule paths, Kafka output, site pilot evidence and feed trust inputs. For direct integration with Physics, both sides must use the same broker and canonical feature topic. The upstream ExecStartPre checks configuration, capture and pilot inputs.
- **Loopback policy** is required for TAP and Physics. `install-policy CONTROL_PLANE_PACKAGE` installs the upstream nftables helper, policy unit and drop-ins into a clean host or staging root. Stop protected services before a live installation. systemd activates the policy when the first dependent unit starts. Check it with `systemctl status sentra-loopback-policy.service` and `sudo /usr/local/libexec/sentra-loopback-policy verify`. Upstream rules require distinct non-root UIDs for `sentra-manager`, `sentra-control-api`, `sentra-tap`, `sentra-physics`, `kafka`, `redis` and `haproxy`. Installation creates engine accounts. Host provisioning supplies Kafka, Redis, HAProxy, nft and the reserved service identity for an unused Control API. When migrating a running appliance, follow the upstream Control Plane shutdown and restart procedure.

## Kafka configuration

The Cartograph production example uses `127.0.0.1:9092` for Kafka. The Control Plane loopback policy on the same host excludes Cartograph from the UIDs allowed to access that port. For a four-engine deployment, configure a Kafka listener that authorizes Cartograph. During local verification, the same Kafka cluster exposed a separate SASL/PLAIN loopback listener for Cartograph. Select it in Cartograph TOML with `kafka.brokers`, `security_protocol = "sasl_plaintext"`, `sasl_username_file` and `sasl_password_file`. For a remote broker, Cartograph requires `sasl_ssl`, an explicit CA file and a TLS-capable Kafka client.

For a four-engine deployment without a separate Agent service, set `output.kafka.topic = "sentra.features.v1"` in TAP TOML. Add the following upstream direct-profile settings to the Physics environment file. TAP and Physics must use the same tenant and Kafka cluster.

```ini
FEATURE_INGRESS_PROFILE=direct
KAFKA_INPUT_TOPIC=sentra.features.v1
GRPC_INGRESS_ENABLED=false
```

Query Manager’s `/ready` endpoint over `/run/sentra-manager-cli/manager.sock`. The production Cartograph TOML and upstream services use `http://127.0.0.1:9464/ready`, `:9465/ready` and `:9466/ready` for serve, ingest and worker respectively. Ingest’s `kafka_progress` field reports the connection, partition assignment and offset sampling state.
