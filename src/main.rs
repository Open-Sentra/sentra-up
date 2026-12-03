mod acquire;
mod activity;
mod archive;
mod catalog;
mod configure;
mod console;
mod export;
mod github;
mod host;
mod logs;
mod monitor;
mod offline;
mod package;
mod release_set;
mod remove_package;
mod service;
mod update;
mod vscode;
mod web;
mod zed;

use anyhow::{ensure, Context, Result};
use catalog::selection;
use clap::{Parser, Subcommand};
use std::{
    env, fs,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Parser)]
#[command(
    version = env!("SENTRAUP_VERSION"),
    about = "Build Sentra engines and control their native Linux services"
)]
struct Cli {
    /// Directory containing the engine Git checkouts (default: current directory or its parent)
    #[arg(long, global = true)]
    source_root: Option<PathBuf>,
    /// Directory containing plans and releases
    #[arg(long, global = true)]
    output_root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}
#[derive(Subcommand, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
enum Cmd {
    /// Plan or apply a shared-host engine installation
    Configure(configure::Options),
    /// Diagnose host dependencies and engine readiness
    Doctor {
        #[arg(long)]
        json: bool,
        /// Run protected checks as their service accounts
        #[arg(long)]
        admin: bool,
    },
    /// Read service journal entries during a recorded operation
    Logs {
        #[arg(long)]
        operation: i64,
        #[arg(long)]
        json: bool,
        /// Read protected journal entries with administrator authorization
        #[arg(long)]
        admin: bool,
    },
    /// Export the last set of engine packages that passed shared-host readiness
    ReleaseSet {
        #[arg(long)]
        output: PathBuf,
    },
    /// Create or install a self-contained offline kit
    Offline {
        #[command(subcommand)]
        action: offline::Action,
    },
    /// Check for or install a newer official Sentra Up release
    Update {
        #[arg(value_enum, default_value = "check")]
        action: update::Action,
        #[arg(long, hide = true)]
        expected_version: Option<String>,
    },
    /// Inspect or install the bundled VS Code extension
    Vscode {
        #[arg(value_enum, default_value = "info")]
        action: vscode::Action,
    },
    /// Serve read-only Sentra tools to the Zed Agent panel over stdio
    #[command(hide = true)]
    ZedMcp,
    /// Prepare and verify one engine package, printing its details as JSON
    Prepare {
        component: String,
        #[arg(long, value_enum)]
        from: acquire::Source,
        #[arg(long)]
        version: Option<String>,
    },
    /// Show host metrics, engine services and recent operations
    Overview,
    /// Show current systemd unit states
    Services,
    /// List prepared packages and their versions
    Packages,
    /// Remove one or all prepared packages from the workspace releases directory
    RemovePackage {
        /// Exact release ID, or "all" to include every prepared copy (omit to select by number)
        package: Option<String>,
        /// Confirm the explicit release ID or "all" without prompting
        #[arg(long, requires = "package", conflicts_with = "dry_run")]
        yes: bool,
        /// Check the selection and show what would be removed
        #[arg(long)]
        dry_run: bool,
    },
    #[command(hide = true)]
    InstalledRelease {
        component: String,
    },
    /// Show operation history or details for one operation
    Operations {
        id: Option<i64>,
        #[arg(long)]
        before: Option<i64>,
    },
    /// Read the activity log or export it as CSV or JSON
    Activity {
        #[arg(long, default_value = "")]
        actor: String,
        #[arg(long)]
        operation: Option<i64>,
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        before: Option<i64>,
    },
    /// List local files and directories
    Browse {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Explain how operations work
    Explain {
        operation: Option<String>,
    },
    /// Open the interactive Sentra console
    Console,
    #[command(hide = true)]
    WebWorker,
    /// Download engine releases or clone sources, then offer to install
    Get {
        #[arg(default_value = "all")]
        component: String,
        #[arg(long, value_enum)]
        from: Option<acquire::Source>,
        #[arg(long, default_value = "/")]
        root: PathBuf,
    },
    /// Package a verified native build as a GitHub Release asset
    Pack {
        package: PathBuf,
        #[arg(long, default_value = ".")]
        output: PathBuf,
    },
    /// Open the Open-Sentra organization in a browser
    Github {
        /// Print the URL only
        #[arg(long)]
        url: bool,
    },
    /// Show the project license
    License {
        #[arg(long)]
        full: bool,
    },
    /// Show binary paths, upstream service assets and host inputs without a checkout
    Plan {
        #[arg(default_value = "all")]
        component: String,
    },
    /// Show selected commits, Cargo targets, service units and host requirements
    Inspect {
        component: String,
    },
    /// Build a Linux engine as the calling user. --service uses a systemd user service
    Build {
        component: String,
        #[arg(long)]
        version: String,
        #[arg(long)]
        service: bool,
    },
    /// Create an unsigned native release-manifest v2 candidate for a sentractl signer
    ExportV2 {
        package: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Public identifier of the operator's release verification key
        #[arg(long)]
        key_id: String,
    },
    /// Install the upstream loopback policy and protected-unit drop-ins on an offline or fresh appliance
    InstallPolicy {
        package: PathBuf,
        #[arg(long, default_value = "/")]
        root: PathBuf,
    },
    /// Render the upstream local Manager config for a numeric Unix UID
    ManagerConfig {
        package: PathBuf,
        #[arg(long)]
        uid: u32,
    },
    Verify {
        package: PathBuf,
    },
    /// Install engine service files. --prefix only stages a verified release
    Install {
        package: PathBuf,
        #[arg(long, conflicts_with = "prefix", default_value = "/")]
        root: PathBuf,
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// Provision this operator-supplied config for the engine service account
        #[arg(long, conflicts_with = "prefix")]
        config: Option<PathBuf>,
    },
    /// Install this executable and its alias; on Linux also enable the administration service
    Setup {
        /// Replace a previously installed controller executable
        #[arg(long)]
        upgrade: bool,
        #[arg(long, default_value = "/")]
        root: PathBuf,
    },
    /// Server entry point for sentra-up.service
    Serve,
    /// Start an installed component or all selected engines
    Start {
        #[arg(default_value = "all")]
        component: String,
    },
    Stop {
        #[arg(default_value = "all")]
        component: String,
    },
    Status {
        #[arg(default_value = "all")]
        component: String,
    },
    /// Enable engine units at boot
    Enable {
        #[arg(default_value = "all")]
        component: String,
    },
    Disable {
        #[arg(default_value = "all")]
        component: String,
    },
    /// Execute a verified release in the foreground
    Run {
        package: PathBuf,
        #[arg(last = true)]
        #[serde(skip)]
        args: Vec<std::ffi::OsString>,
    },
}
impl Cmd {
    /// Check before requesting privileges, including in the console and web panel.
    fn check_host(&self) -> Result<()> {
        if cfg!(target_os = "linux") {
            return Ok(());
        }
        let needs_linux = match self {
            Self::Install {
                root, prefix: None, ..
            }
            | Self::InstallPolicy { root, .. } => root.canonicalize().is_ok_and(|p| live(&p)),
            Self::Build { .. }
            | Self::Prepare {
                from: acquire::Source::Source,
                ..
            }
            | Self::Get {
                from: Some(acquire::Source::Source),
                ..
            } => return acquire::require_build_host(),
            Self::Run { .. }
            | Self::Start { .. }
            | Self::Stop { .. }
            | Self::Enable { .. }
            | Self::Disable { .. }
            | Self::Status { .. }
            | Self::Services
            | Self::Serve
            | Self::Configure(_)
            | Self::Logs { .. }
            | Self::Doctor { .. }
            | Self::Offline { .. } => true,
            _ => false,
        };
        ensure!(!needs_linux, "This operation requires a Linux engine host with systemd. On {}, use the controller CLI locally and run service operations on Linux.", env::consts::OS);
        Ok(())
    }

    fn tracked(&self) -> bool {
        !matches!(
            self,
            Self::Configure(configure::Options {
                action: configure::Action::Plan,
                ..
            }) | Self::Console
                | Self::WebWorker
                | Self::Serve
                | Self::Update { .. }
                | Self::Vscode { .. }
                | Self::ZedMcp
                | Self::Github { .. }
                | Self::License { .. }
                | Self::Overview
                | Self::Doctor { .. }
                | Self::Logs { .. }
                | Self::Services
                | Self::Packages
                | Self::InstalledRelease { .. }
                | Self::Operations { .. }
                | Self::Activity { .. }
                | Self::Explain { .. }
                | Self::Browse { .. }
        )
    }
}
fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!(
        "{}",
        console::terminal::document(&serde_json::to_string_pretty(value)?)
    );
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!(
                "sentra-up: {}",
                console::terminal::error_detail(&format!("{e:#}"))
            );
            if e.is::<github::ReleaseUnavailable>() {
                ExitCode::from(3)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
fn checked(c: &mut Command) -> Result<()> {
    let status = c
        .status()
        .with_context(|| format!("execute {:?}", c.get_program()))?;
    ensure!(status.success(), "{:?} returned {status}", c.get_program());
    Ok(())
}
fn workspace(cli: &Cli) -> Result<PathBuf> {
    let cwd = env::current_dir()?;
    let default = if cwd.file_name().is_some_and(|s| s == "sentra-up") {
        cwd.parent().unwrap_or(&cwd)
    } else {
        &cwd
    };
    Ok(fs::canonicalize(
        cli.source_root.as_deref().unwrap_or(default),
    )?)
}
fn run() -> Result<()> {
    dispatch(&Cli::parse())
}
fn dispatch(cli: &Cli) -> Result<()> {
    if let Some(cmd) = &cli.cmd {
        cmd.check_host()?;
    }
    activity::tracked(cli, || {
        if let Some(cmd @ (Cmd::Install { .. } | Cmd::Start { .. } | Cmd::Stop { .. })) = &cli.cmd {
            if vscode::client() && unsafe { libc::geteuid() } != 0 && console::elevated(cmd) {
                return console::native(&env::args_os().skip(1).collect::<Vec<_>>(), true);
            }
        }
        execute(cli)
    })
}
fn execute(cli: &Cli) -> Result<()> {
    let Some(cmd) = &cli.cmd else {
        return console::open(cli);
    };
    match cmd {
        Cmd::Doctor { json, admin } => configure::doctor(*admin, *json)?,
        Cmd::Logs {
            operation,
            json,
            admin,
        } => logs::show(*operation, *json, *admin)?,
        Cmd::ReleaseSet { output } => {
            let set = release_set::ReleaseSet::read(Path::new(release_set::LAST_READY))
                .context("Run configure start successfully before exporting a release set")?;
            release_set::write(output, &set, false)?;
            println!(
                "Saved release set to {}",
                console::terminal::field(output.display())
            );
        }
        Cmd::Offline { action } => offline::run(cli, action)?,
        Cmd::Update {
            action,
            expected_version,
        } => {
            update::run(*action, expected_version.as_deref())?;
        }
        Cmd::Configure(options) => configure::run(cli, options)?,
        Cmd::Vscode { action } => vscode::run(*action)?,
        Cmd::ZedMcp => zed::serve()?,
        Cmd::Prepare {
            component,
            from,
            version,
        } => {
            let path =
                acquire::prepare(cli, catalog::engine(component)?, *from, version.as_deref())?;
            let verified = package::verify(&path)?;
            print_json(
                &serde_json::json!({"path": path, "component": verified.engine.id, "release_id": verified.id, "artifact_verified": true}),
            )?;
        }
        Cmd::Overview => print_json(&monitor::overview(&activity::Journal::open()?)?)?,
        Cmd::Services => {
            let report = monitor::services();
            if let Some(text) = console::service_view::inventory(&report) {
                print!("{text}");
            } else {
                print_json(&report)?;
            }
        }
        Cmd::Packages | Cmd::RemovePackage { .. } => {
            let out = match &cli.output_root {
                Some(p) => std::path::absolute(p)?,
                None => acquire::source_dir(cli)?.join("sentra-up-output"),
            };
            if let Cmd::RemovePackage {
                package,
                yes,
                dry_run,
            } = cmd
            {
                remove_package::run(&out, package.as_deref(), *yes, *dry_run)?;
            } else {
                print_json(&monitor::packages(&out)?)?;
            }
        }
        Cmd::InstalledRelease { component } => {
            print_json(&remove_package::installed(catalog::engine(component)?)?)?
        }
        Cmd::Operations { id, before } => {
            let db = activity::Journal::open()?;
            if let Some(id) = id {
                print_json(&activity::detail(&db, *id)?)?;
            } else {
                print_json(&db.operations(None, *before)?)?;
            }
        }
        Cmd::Activity {
            actor,
            operation,
            format,
            output,
            before,
        } => {
            let filter = activity::Filter {
                actor: actor.clone(),
                operation: *operation,
                before: *before,
            };
            let rows =
                activity::Journal::open()?.events(&filter, output.is_some() || format == "csv")?;
            activity::write_export(&activity::export(&rows, format)?, output.as_deref())?;
        }
        Cmd::Browse { path, offset } => print_json(&monitor::browse(path, *offset)?)?,
        Cmd::Explain { operation } => monitor::explain(operation.as_deref())?,
        Cmd::Console => console::open(cli)?,
        Cmd::Get {
            component,
            from,
            root,
        } => acquire::get(cli, component, *from, root)?,
        Cmd::Github { url } => console::github(*url)?,
        Cmd::License { full } => console::license(*full),
        Cmd::Pack { package, output } => println!(
            "{}",
            console::terminal::field(archive::pack(package, output)?.display())
        ),
        Cmd::Plan { component } => {
            let mut plans = Vec::new();
            for engine in selection(component)? {
                let mut plan = serde_json::to_value(engine)?;
                if engine.docker() {
                    plan["runtime"] = "docker-compose".into();
                }
                plan["package_assets"] =
                    serde_json::to_value(catalog::package_assets(engine).collect::<Vec<_>>())?;
                plans.push(plan);
            }
            println!("{}", serde_json::to_string_pretty(&plans)?)
        }
        Cmd::Inspect { component } => {
            let root = workspace(cli)?;
            let mut reports = vec![];
            for e in selection(component)? {
                reports.push(package::inspect(&root, e)?);
            }
            println!("{}", serde_json::to_string_pretty(&reports)?);
        }
        Cmd::Build {
            component,
            version,
            service,
        } => {
            let root = workspace(cli)?;
            let out = std::path::absolute(
                cli.output_root
                    .clone()
                    .unwrap_or_else(|| root.join("sentra-up-output")),
            )?;
            let engines = selection(component)?;
            catalog::valid_version(version)?;
            if *service {
                let mut runner = Command::new("/usr/bin/systemd-run");
                runner.args([
                    "--user",
                    "--wait",
                    "--pipe",
                    "--collect",
                    "--service-type=exec",
                    "--setenv=PATH",
                ]);
                activity::attach(&mut runner);
                if runner.get_envs().any(|(k, _)| k == "_SENTRA_UP_OPERATION") {
                    runner.arg("--setenv=_SENTRA_UP_OPERATION");
                }
                if env::var_os("XDG_STATE_HOME").is_some() {
                    runner.arg("--setenv=XDG_STATE_HOME");
                }
                // Pass the terminal through to the controller running inside the service.
                return checked(
                    runner
                        .arg(env::current_exe()?)
                        .arg("--source-root")
                        .arg(root)
                        .arg("--output-root")
                        .arg(out)
                        .args(["build", component, "--version", version]),
                );
            }
            let term = console::terminal::Terminal::interactive();
            if let Some(term) = term {
                console::section(term, "ENGINE BUILD");
            }
            for e in engines {
                let started = std::time::Instant::now();
                let label = format!("Preparing {}", acquire::display_name(e));
                let path = console::progress::build_work(&label, |output| {
                    package::build(&root, &out, e, version, false, output)
                })?;
                if let Some(term) = term {
                    println!(
                        "{}  {}  v{}  ({:.1}s)\n  Package  {}",
                        term.color.paint(console::terminal::Role::Good, "BUILT"),
                        acquire::display_name(e),
                        console::terminal::field(version),
                        started.elapsed().as_secs_f64(),
                        console::terminal::field(path.display())
                    );
                } else {
                    println!("{}", console::terminal::field(path.display()));
                }
            }
        }
        Cmd::ExportV2 {
            package,
            output,
            key_id,
        } => {
            println!("{}", export::candidate(package, output, key_id)?);
        }
        Cmd::InstallPolicy { package, root } => host::install_policy(package, root)?,
        Cmd::ManagerConfig { package: p, uid } => {
            let v = package::verify(p)?;
            ensure!(
                v.engine.id == "control-plane" && !v.legacy,
                "select a native Control Plane release"
            );
            let template = fs::read_to_string(
                p.join(v.engine.project)
                    .join("config/templates/sentra-manager.local-cli.toml"),
            )?;
            let token = "\"REPLACE_WITH_HOST_UID\"";
            ensure!(
                template.matches(token).count() == 1,
                "expected one quoted UID token in the local Manager config"
            );
            print!(
                "{}",
                console::terminal::document(&template.replace(token, &uid.to_string()))
            );
        }
        Cmd::Verify { package: p } => {
            let v = package::verify(p)?;
            println!(
                "{}",
                serde_json::json!({"component":v.engine.id,"release_id":v.id,"artifact_verified":true,"signature_verified":false,"production_accepted":false})
            );
        }
        Cmd::Install {
            package: p,
            root,
            prefix,
            config,
        } => {
            if let Some(prefix) = prefix {
                println!(
                    "{}",
                    console::terminal::field(package::stage(p, prefix)?.display())
                );
            } else {
                host::install(p, root, config.as_deref())?;
            }
        }
        Cmd::Setup { root, upgrade } => host::setup(root, *upgrade)?,
        Cmd::Serve => service::serve()?,
        Cmd::WebWorker => web::worker(cli)?,
        Cmd::Start { component } if component == "all" => configure::start(cli)?,
        Cmd::Start { component } => service::client("start", component)?,
        Cmd::Stop { component } => service::client("stop", component)?,
        Cmd::Status { component } => service::client("status", component)?,
        Cmd::Enable { component } => service::client("enable", component)?,
        Cmd::Disable { component } => service::client("disable", component)?,
        Cmd::Run { package: p, args } => {
            let lock = package::hold_directory(p)?;
            let v = package::verify(p)?;
            // Keep the package in use for the lifetime of the foreground engine.
            rustix::io::fcntl_setfd(&lock, rustix::io::FdFlags::empty())?;
            activity::delegated();
            let mut command = Command::new(p.join(&v.binary_path));
            if v.engine.docker() {
                let root = p.canonicalize()?;
                command.env(
                    "WEB_BUNDLE_DIR",
                    root.join(v.engine.project).join("target/sentra-web"),
                );
                if env::var_os("WEB_STATE_DIR").is_none() {
                    let state = env::var_os("XDG_STATE_HOME")
                        .map(PathBuf::from)
                        .or_else(|| {
                            env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state"))
                        })
                        .context("Set WEB_STATE_DIR")?;
                    command.env("WEB_STATE_DIR", state.join("sentra-web"));
                }
                if args.is_empty() {
                    command.arg("foreground");
                }
            }
            return Err(command.args(args).exec().into());
        }
    }
    Ok(())
}
fn systemctl() -> Command {
    let mut c = Command::new("/usr/bin/systemctl");
    c.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .args(["--system", "--no-pager", "--no-ask-password"]);
    c
}
fn live(root: &Path) -> bool {
    root == Path::new("/")
}
