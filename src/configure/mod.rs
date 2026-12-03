//! Shared-host first boot. Discovery and prompts run as the operator. Only the
//! installed controller writes system files, after reconstructing the approved plan.
mod doctor;
mod install;
mod render;
mod view;
use crate::release_set::{self, ReleaseSet};
use crate::{acquire, catalog, console, host, package, service, Cli};
use anyhow::{ensure, Context, Result};
pub use doctor::doctor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Command,
};

pub const SETTINGS: &str = "/etc/sentra-up/shared-host.json";
const COMPLETE: &str = "/etc/sentra-up/shared-host.ready";
const STATE: &str = "/var/lib/sentra-up/shared-host";
const COMPOSE: &str = "/etc/sentra-up/compose.yaml";

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    Plan,
    Apply,
    Start,
}
#[derive(Clone, Default, clap::Args, Serialize)]
pub struct Options {
    #[arg(value_enum, default_value = "plan")]
    pub action: Action,
    #[arg(long)]
    pub json: bool,
    #[arg(long)]
    pub interface: Option<String>,
    #[arg(long)]
    pub tenant: Option<String>,
    #[arg(long)]
    pub uid: Option<u32>,
    /// Select an exact prepared package (repeat for multiple engines)
    #[arg(long = "package")]
    pub packages: Vec<PathBuf>,
    /// Pin all selected workspace packages to a saved readiness manifest
    #[arg(long, conflicts_with = "packages")]
    pub set: Option<PathBuf>,
    /// Verified local Docker image IDs from an imported offline kit
    #[arg(long, hide = true)]
    pub offline_images: Option<PathBuf>,
    #[arg(long, conflicts_with = "generate_socb_key")]
    pub socb_public_key: Option<PathBuf>,
    #[arg(long)]
    pub generate_socb_key: bool,
    /// Enable the web Manager profile using a real HTTPS origin
    #[arg(long)]
    pub origin: Option<String>,
    #[arg(long)]
    pub exchange_url: Option<String>,
    #[arg(long)]
    pub appliance_id: Option<String>,
    #[arg(long)]
    pub device_session_file: Option<PathBuf>,
    /// Approve a noninteractive installation using the supplied choices
    #[arg(long)]
    pub yes: bool,
    #[arg(long, hide = true)]
    pub approved: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Settings {
    interface: String,
    tenant: String,
    uid: u32,
    port_offset: u16,
    origin: Option<String>,
    exchange_url: Option<String>,
    appliance_id: Option<String>,
    device_session_file: Option<PathBuf>,
    socb_public_key: Option<PathBuf>,
    generate_socb_key: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    offline_images: BTreeMap<String, String>,
}
#[derive(Serialize)]
struct EngineReport {
    id: String,
    package: Option<PathBuf>,
    release: Option<String>,
    record_sha256: Option<String>,
    candidates: Vec<PathBuf>,
    installed: Option<release_set::Installed>,
    version: Option<String>,
    change: &'static str,
    service: String,
    config: String,
    configured: Option<bool>,
    missing: Vec<String>,
}
#[derive(Serialize)]
struct Preview {
    settings: Settings,
    tap_rule_directory: Option<host::TapRules>,
    address: Option<Ipv4Addr>,
    interfaces: Vec<String>,
    docker: String,
    distribution_redis: String,
    public_key_sha256: Option<String>,
    ports: BTreeMap<&'static str, u16>,
    engines: Vec<EngineReport>,
    blockers: Vec<String>,
    required_inputs: Vec<String>,
    steps: Vec<&'static str>,
}
pub(super) fn output(cmd: &mut Command) -> Result<String> {
    let res = cmd
        .output()
        .with_context(|| format!("Could not run {:?}", cmd.get_program()))?;
    ensure!(
        res.status.success(),
        "{:?} failed: {}",
        cmd.get_program(),
        String::from_utf8_lossy(&res.stderr).trim()
    );
    Ok(String::from_utf8(res.stdout)?.trim().to_owned())
}
fn system_state(unit: &str, property: &str) -> String {
    output(crate::systemctl().args(["show", "--value", "-p", property, unit])).unwrap_or_default()
}
fn input(text: &str, default: &str) -> Result<String> {
    let prompt = if default.is_empty() {
        format!("{text}:")
    } else {
        format!("{text} [{default}]:")
    };
    let a = acquire::ask(&prompt)?.context("Configuration cancelled.")?;
    Ok(if a.is_empty() { default.to_owned() } else { a })
}
pub(crate) fn validate_web_env(content: &[u8]) -> Result<()> {
    let mut fields = std::collections::BTreeSet::new();
    let mut http_port = 8095;
    let mut browser_port = None;
    for line in std::str::from_utf8(content)?.lines() {
        let (key, value) = line.split_once('=').context("Expected a Web setting")?;
        let valid = match key {
            "WEB_UID" => value.parse::<u32>().is_ok_and(|v| v > 0),
            "WEB_TENANT" => ident(value),
            "WEB_HTTP_PORT" | "WEB_MANAGER_BROWSER_PORT" => {
                let port: u16 = value.parse().context("Invalid Web port")?;
                if key == "WEB_HTTP_PORT" {
                    http_port = port;
                } else {
                    browser_port = Some(port);
                }
                port.to_string() == value && port > 0 && (key != "WEB_HTTP_PORT" || port >= 1024)
            }
            "WEB_MANAGER_BROWSER_ORIGIN" => url::Url::parse(value)
                .is_ok_and(|u| u.scheme() == "https" && u.origin().ascii_serialization() == value),
            _ => false,
        };
        ensure!(
            valid && fields.insert(key),
            "Invalid or duplicate Web setting {key}"
        );
    }
    ensure!(
        fields.contains("WEB_UID") && fields.contains("WEB_TENANT"),
        "Set WEB_UID and WEB_TENANT"
    );
    ensure!(
        browser_port != Some(http_port),
        "Manager and Web ports must differ"
    );
    ensure!(
        !fields.contains("WEB_MANAGER_BROWSER_ORIGIN") || browser_port.is_some(),
        "A browser origin requires a Manager browser port"
    );
    Ok(())
}
pub(crate) fn web_probe_url() -> Result<String> {
    let content = fs::read_to_string(render::WEB_CONFIG)?;
    let port = content
        .lines()
        .find_map(|l| l.strip_prefix("WEB_HTTP_PORT="))
        .unwrap_or("8095")
        .parse::<u16>()?;
    Ok(format!("http://127.0.0.1:{port}/api/v1/visibility"))
}
pub(crate) fn installed_web_config() -> Result<Option<Vec<u8>>> {
    read_settings()?
        .map(|s| render::web_config(&s).map(String::into_bytes))
        .transpose()
}
fn read_settings() -> Result<Option<Settings>> {
    match fs::read(host::destination(Path::new("/"), SETTINGS)?) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        && s != "."
        && s != ".."
        && !s.starts_with('-')
}
fn network() -> Result<(Vec<String>, String, Option<Ipv4Addr>)> {
    let read = |args: &[&str]| -> Result<Vec<Value>> {
        Ok(serde_json::from_str(&output(
            Command::new("/usr/sbin/ip").args(args),
        )?)?)
    };
    let links = read(&["-j", "-4", "address", "show"])?;
    let routes = read(&["-j", "-4", "route", "show", "default"])?;
    let route = routes
        .iter()
        .min_by_key(|r| r["metric"].as_u64().unwrap_or(0));
    // A disconnected sensor can have a capture NIC without a default route.
    let mut physical = links
        .iter()
        .filter_map(|l| l["ifname"].as_str())
        .filter(|n| Path::new("/sys/class/net").join(n).join("device").is_dir());
    let first = physical.next();
    let single = first.filter(|_| physical.next().is_none());
    let nic = route
        .and_then(|r| r["dev"].as_str())
        .or(single)
        .unwrap_or("")
        .to_string();
    let ip = route
        .and_then(|r| r["prefsrc"].as_str())
        .and_then(|s| s.parse().ok())
        .or_else(|| {
            links
                .iter()
                .find(|l| l["ifname"] == nic)
                .and_then(|l| l["addr_info"].as_array())
                .and_then(|a| a.iter().find(|v| v["scope"] == "global"))
                .and_then(|v| v["local"].as_str())
                .and_then(|s| s.parse().ok())
        });
    // Include mirror interfaces without an IPv4 address.
    let available = fs::read_dir("/sys/class/net")?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|s| s != "lo")
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok((available, nic, ip))
}
fn ports(offset: u16) -> BTreeMap<&'static str, u16> {
    [
        ("broker", 19092),
        ("authenticated_broker", 19093),
        ("controller", 19094),
        ("redis", 16379),
        ("postgres", 15432),
        ("kafka_ui", 8080),
    ]
    .map(|(k, v)| (k, v + offset))
    .into()
}
fn selection(cli: &Cli, o: &Options) -> Result<Preview> {
    let mut old = read_settings()?;
    let (interfaces, nic, address) = network()?;
    let uid = o
        .uid
        .or_else(|| old.as_ref().map(|s| s.uid))
        .unwrap_or_else(|| {
            std::env::var("SUDO_UID")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(unsafe { libc::getuid() })
        });
    let offset = match &old {
        Some(o) => {
            ensure!(
                o.port_offset <= 9900 && o.port_offset % 100 == 0,
                "Invalid recorded port offset"
            );
            o.port_offset
        }
        None => (0..100)
            .map(|n| n * 100)
            .find(|o| {
                ports(*o)
                    .values()
                    .all(|p| TcpListener::bind((Ipv4Addr::LOCALHOST, *p)).is_ok())
            })
            .context("No free shared-host port set")?,
    };
    let fresh = old.is_none();
    let mut s = old.clone().unwrap_or(Settings {
        interface: nic,
        tenant: "default".into(),
        uid,
        port_offset: offset,
        origin: None,
        exchange_url: None,
        appliance_id: None,
        device_session_file: None,
        socb_public_key: None,
        generate_socb_key: false,
        offline_images: Default::default(),
    });
    s.uid = uid;
    if let Some(path) = &o.offline_images {
        let images = crate::offline::read_images(path)?;
        if let Some(previous) = old.as_mut() {
            ensure!(
                previous.offline_images.is_empty() || previous.offline_images == images,
                "Existing offline image selection differs"
            );
            previous.offline_images = images.clone();
        }
        s.offline_images = images;
    }
    macro_rules! opt {
        ($field:ident) => {
            if o.$field.is_some() {
                s.$field = o.$field.clone();
            }
        };
    }
    if let Some(i) = &o.interface {
        s.interface = i.clone();
    }
    if let Some(t) = &o.tenant {
        s.tenant = t.clone();
    }
    opt!(origin);
    opt!(exchange_url);
    opt!(appliance_id);
    opt!(device_session_file);
    if o.generate_socb_key {
        s.generate_socb_key = true;
        s.socb_public_key = None;
    }
    if o.socb_public_key.is_some() {
        s.socb_public_key = o.socb_public_key.clone();
        s.generate_socb_key = false;
    }
    let mut blockers = Vec::new();
    let mut required_inputs = Vec::new();
    if old.as_ref().is_some_and(|installed| installed != &s) {
        blockers.push("A different shared-host profile is already recorded. Use the recorded settings to resume.".into());
    }
    let data_path = Path::new("/data/sentra")
        .ancestors()
        .find(|p| p.is_dir())
        .unwrap_or(Path::new("/"));
    let disk = rustix::fs::statvfs(data_path)?;
    if disk.f_bavail.saturating_mul(disk.f_frsize) < 10 * 1024u64.pow(3)
        || disk.f_bavail.saturating_mul(100) < disk.f_blocks.saturating_mul(15)
    {
        blockers.push(format!(
            "Physics requires 10 GiB and 15% free on the {} filesystem",
            data_path.display()
        ));
    }
    if fresh {
        let mut fixed = vec![9051, 9090, 8082, 8083, 9091, 9464, 9465, 9466];
        if s.origin.is_some() {
            fixed.push(8090);
        }
        for port in fixed {
            if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err() {
                blockers.push(format!(
                    "An existing listener occupies engine port 127.0.0.1:{port}"
                ));
            }
        }
        if !system_state("sentra-loopback-policy.service", "FragmentPath").is_empty() {
            blockers.push("A configured appliance loopback policy already exists.".into());
        }
    }
    let public_key_sha256 = match install::imported_key(&s) {
        Ok(k) => k.map(|bytes| format!("{:x}", Sha256::digest(bytes))),
        Err(e) => {
            blockers.push(e.to_string());
            None
        }
    };
    if !interfaces.contains(&s.interface) || !ident(&s.interface) {
        blockers.push("Select an existing capture interface.".into());
    }
    if !ident(&s.tenant) {
        blockers.push(
            "Select a tenant identifier using letters, digits, dots, hyphens or underscores."
                .into(),
        );
    }
    if uid == 0 || output(Command::new("/usr/bin/id").args(["-nu", &uid.to_string()])).is_err() {
        blockers.push("Select the numeric UID of a non-root local operator.".into());
    }
    if let Some(k) = &s.socb_public_key {
        if !k.is_absolute() || !k.is_file() {
            blockers.push("Select an existing absolute SOCB public key document path.".into());
        }
    }
    if s.socb_public_key.is_none() && !s.generate_socb_key {
        required_inputs.push(
            "Select an existing SOCB public key or explicitly generate a local signing key.".into(),
        );
    }
    if let Err(e) = render::check_web(&s) {
        blockers.push(e.to_string());
    }
    let source = acquire::source_dir(cli)?;
    let out = cli
        .output_root
        .clone()
        .unwrap_or_else(|| source.join("sentra-up-output"));
    let mut dirs = fs::read_dir(out.join("releases"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect::<Vec<_>>();
    let mut selected = Vec::new();
    let pinned = o.set.as_deref().map(ReleaseSet::read).transpose()?;
    let choices = if let Some(set) = &pinned {
        set.engines
            .values()
            .map(|pin| out.join("releases").join(&pin.release))
            .collect()
    } else {
        o.packages.clone()
    };
    for path in &choices {
        match path.canonicalize() {
            Ok(path)
                if path.is_dir()
                    && (path.join("build-record.json").is_file()
                        || path.join("release-record.json").is_file()) =>
            {
                selected.push(path)
            }
            _ => blockers.push(format!(
                "Expected a native package directory: {}",
                path.display()
            )),
        }
    }
    dirs = dirs
        .into_iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    dirs.extend(selected.iter().cloned());
    dirs.sort();
    dirs.dedup();
    let mut engines = Vec::new();
    let mut tap_rule_directory = None;
    for e in catalog::ENGINES {
        let mut candidates = dirs
            .iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&format!("{}-", e.id)))
                    && (p.join("build-record.json").is_file()
                        || p.join("release-record.json").is_file())
            })
            .collect::<Vec<_>>();
        if candidates.iter().any(|p| selected.contains(p)) {
            candidates.retain(|p| selected.contains(p));
        }
        if e.docker()
            && (pinned
                .as_ref()
                .is_some_and(|set| !set.engines.contains_key(e.id))
                || (candidates.is_empty()
                    && Path::new(COMPLETE).exists()
                    && pinned.is_none()
                    && release_set::installed(Path::new("/"), e.id)?.is_none()))
        {
            continue;
        }
        if candidates.is_empty() {
            blockers.push(format!(
                "{}: no prepared package in {}. In the console, run `build {} --version {}` or select a prepared package directory.",
                e.id, out.join("releases").display(), e.id, crate::update::CURRENT
            ));
        } else if candidates.len() > 1 {
            blockers.push(format!(
                "{}: {} matching native packages. Select one with --package PATH.",
                e.id,
                candidates.len()
            ));
        }
        let pkg = (candidates.len() == 1)
            .then(|| candidates[0])
            .and_then(|p| p.canonicalize().ok());
        let mut version = None;
        let mut release = None;
        let mut record_sha256 = None;
        if let Some(p) = &pkg {
            match package::verify(p) {
                Ok(v) => {
                    ensure!(
                        v.engine.id == e.id && !v.legacy,
                        "Invalid native package for {}",
                        e.id
                    );
                    if e.docker() && s.origin.is_some() {
                        let compose =
                            fs::read_to_string(p.join(e.project).join("backend/compose.yaml"))?;
                        if !compose
                            .lines()
                            .any(|line| line == "x-sentra-manager-api: 1")
                        {
                            blockers.push("The selected Web package requires the local Manager Unix socket profile.".into());
                        }
                    }
                    ensure!(
                        v.architecture(p)? == std::env::consts::ARCH,
                        "Incompatible package architecture for {}",
                        e.id
                    );
                    let identity = release_set::pin(p, &v)?;
                    if let Some(set) = &pinned {
                        ensure!(
                            set.engines.get(e.id) == Some(&identity),
                            "Release set mismatch for {}",
                            e.id
                        );
                    }
                    record_sha256 = Some(identity.record_sha256);
                    version = Some(identity.version);
                    release = Some(v.id);
                    if e.id == "tap" {
                        match host::TapRules::preview(Path::new("/"), p, e) {
                            Ok(layout) => tap_rule_directory = layout,
                            Err(err) => blockers.push(format!("TAP rules: {err:#}")),
                        }
                    }
                    for rel in package::supplemental(e) {
                        if (e.id != "control-plane" || s.origin.is_some())
                            && !p.join(e.project).join(rel).is_file()
                        {
                            if let Err(err) = render::source_file(p, &source, e, rel, uid) {
                                blockers.push(format!("{}: {err:#}", e.id));
                                break;
                            }
                        }
                    }
                }
                Err(err) => blockers.push(format!("{}: {err:#}", e.id)),
            }
        }
        let load = system_state(e.unit, "LoadState");
        let file_status = |name: &str| match fs::metadata(name) {
            Ok(m) => Some(m.is_file()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        };
        let missing = e
            .prerequisites
            .iter()
            .filter(|f| file_status(f) == Some(false))
            .map(|p| p.to_string())
            .collect();
        let mut installed = release_set::installed(Path::new("/"), e.id)?;
        if let Some(old) = installed.as_mut().filter(|old| old.version.is_none()) {
            let path = out.join("releases").join(&old.release);
            if let Ok(v) = package::verify(&path) {
                old.version = Some(release_set::pin(&path, &v)?.version);
            }
        }
        let change = match (&installed, &release) {
            (_, None) => "select a package",
            (Some(old), Some(new)) if old.release == *new => "reuse installed release",
            (Some(_), Some(_)) => {
                if o.action == Action::Apply {
                    "replace; leave stopped"
                } else {
                    "replace before start"
                }
            }
            (None, Some(_)) if load == "loaded" => "check existing installation",
            _ => "install",
        };
        engines.push(EngineReport {
            id: e.id.into(),
            package: pkg,
            installed,
            version,
            change,
            record_sha256,
            candidates: candidates.into_iter().cloned().collect(),
            release,
            service: if load == "loaded" {
                system_state(e.unit, "ActiveState")
            } else {
                load
            },
            config: e.prerequisites[0].into(),
            configured: file_status(e.prerequisites[0]),
            missing,
        });
    }
    let docker = output(Command::new("/usr/bin/docker").args([
        "--host",
        "unix:///var/run/docker.sock",
        "compose",
        "version",
        "--short",
    ]))
    .unwrap_or_default();
    if docker.is_empty() {
        blockers.push("Install Docker Engine with the Compose plugin on the system host.".into());
    }
    if !Path::new("/run/docker.sock").exists() {
        blockers.push("The system Docker socket is unavailable.".into());
    }
    for bin in [
        "/usr/bin/redis-server",
        "/usr/bin/redis-cli",
        "/usr/sbin/nft",
        "/usr/bin/curl",
    ] {
        if !Path::new(bin).is_file() {
            blockers.push(format!("Missing prerequisite: {bin}"));
        }
    }
    let ports = ports(s.port_offset);
    Ok(Preview {
        settings: s,
        tap_rule_directory,
        address,
        interfaces,
        distribution_redis: system_state("redis-server.service", "ActiveState"),
        public_key_sha256,
        docker,
        ports,
        engines,
        blockers,
        required_inputs,
        steps: vec![
            "Verify all selected packages against installed files; stop and replace engines selected for upgrade",
            "Render Manager, TAP, Physics and Cartograph settings",
            "Protect Sentra endpoints and provision a separate Redis data directory",
            "Start persistent Docker Kafka, Kafka UI and PostgreSQL/pgvector",
            "Create topics, database roles and schema; verify readiness",
        ],
    })
}
fn show(p: &Preview) {
    if let Some(term) = console::terminal::Terminal::interactive() {
        return view::plan(term, p);
    }
    println!(
        "Host address: {} | Capture: {} | Operator UID: {} | Tenant: {}",
        p.address.map(|a| a.to_string()).unwrap_or_default(),
        p.settings.interface,
        p.settings.uid,
        p.settings.tenant
    );
    for e in &p.engines {
        let previous = e
            .installed
            .as_ref()
            .map(|p| {
                format!(
                    "{} ({})",
                    p.version.as_deref().unwrap_or("version unknown"),
                    p.release
                )
            })
            .unwrap_or_else(|| "no recorded release".into());
        println!(
            "  {}: {} -> {} [{}]",
            e.id,
            previous,
            e.version.as_deref().unwrap_or("undecided"),
            e.change
        );
        println!(
            "  {:14} {:12} {}  {}",
            e.id,
            e.service,
            e.release.as_deref().unwrap_or("missing package"),
            match e.configured {
                Some(true) => "configured",
                Some(false) => "needs configuration",
                None => "configuration status requires administrator access",
            }
        );
    }
    println!("Available capture interfaces: {}", p.interfaces.join(", "));
    println!(
        "TAP rule directory: {}",
        p.tap_rule_directory
            .map(host::TapRules::dir)
            .unwrap_or("detect the existing layout with administrator access")
    );
    if p.tap_rule_directory == Some(host::TapRules::Packaged) {
        println!("  TAP will load the verified package rules from this directory. Existing rules in /opt/sentra-tap/rules stay in place.");
    }
    println!(
        "Manager: {} | SOCB: {}",
        p.settings.origin.as_deref().unwrap_or("local Unix socket"),
        if p.settings.generate_socb_key {
            "local key"
        } else {
            p.settings
                .socb_public_key
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("selection required")
        }
    );
    println!(
        "Distribution Redis: {} | Docker Compose: {}",
        p.distribution_redis, p.docker
    );
    for (source, id) in &p.settings.offline_images {
        println!("Local Docker image: {source} -> {id} (offline)");
    }
    println!("Ports: {:?}", p.ports);
    for line in p.steps.iter().copied().chain(
        p.blockers
            .iter()
            .chain(&p.required_inputs)
            .map(String::as_str),
    ) {
        println!("  {line}");
    }
}
fn record_hash(path: &Path) -> Result<String> {
    let file = if path.join("build-record.json").is_file() {
        "build-record.json"
    } else {
        "release-record.json"
    };
    package::hash(&path.join(file))
}
fn digest(p: &Preview) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&json!([
            p.settings,
            p.tap_rule_directory,
            p.public_key_sha256,
            p.address,
            p.ports,
            p.engines
                .iter()
                .map(|e| (
                    &e.package,
                    &e.release,
                    &e.record_sha256,
                    e.installed.as_ref().map(|i| &i.release)
                ))
                .collect::<Vec<_>>()
        ]))?)
    ))
}
fn elevate(cli: &Cli, p: &Preview, o: &Options) -> Result<()> {
    let s = &p.settings;
    let mut c = console::native_command(true, crate::web::jobs::is_web_get())?;
    c.arg("--source-root").arg(acquire::source_dir(cli)?);
    if let Some(out) = &cli.output_root {
        c.arg("--output-root").arg(std::path::absolute(out)?);
    }
    c.args([
        "configure",
        if o.action == Action::Start {
            "start"
        } else {
            "apply"
        },
        "--yes",
        "--approved",
        &digest(p)?,
        "--tenant",
        &s.tenant,
        "--interface",
        &s.interface,
        "--uid",
        &s.uid.to_string(),
    ]);
    if let Some(set) = &o.set {
        c.arg("--set").arg(set.canonicalize()?);
    } else {
        for e in &p.engines {
            c.arg("--package").arg(e.package.as_ref().unwrap());
        }
    }
    if let Some(images) = &o.offline_images {
        c.arg("--offline-images").arg(images.canonicalize()?);
    }
    if s.generate_socb_key {
        c.arg("--generate-socb-key");
    }
    if let Some(k) = &s.socb_public_key {
        c.arg("--socb-public-key").arg(k);
    }
    for (flag, val) in [
        ("--origin", &s.origin),
        ("--exchange-url", &s.exchange_url),
        ("--appliance-id", &s.appliance_id),
    ] {
        if let Some(v) = val {
            c.args([flag, v]);
        }
    }
    if let Some(file) = &s.device_session_file {
        c.arg("--device-session-file").arg(file);
    }
    crate::checked(&mut c)
}
pub fn run(cli: &Cli, opts: &Options) -> Result<()> {
    let mut o = opts.clone();
    let mut p = selection(cli, &o)?;
    if o.action == Action::Plan {
        return if o.json {
            crate::print_json(&p)
        } else {
            show(&p);
            Ok(())
        };
    }
    if !o.yes {
        if o.set.is_some() {
            ensure!(
                p.engines.iter().all(|e| e.release.is_some()),
                "{}",
                p.blockers.join("\n")
            );
        }
        show(&p);
        for e in &p.engines {
            if e.candidates.len() != 1 {
                for (index, path) in e.candidates.iter().enumerate() {
                    let record = if path.join("build-record.json").is_file() {
                        "build-record.json"
                    } else {
                        "release-record.json"
                    };
                    let metadata = package::read_json(&path.join(record))?;
                    println!(
                        "  {}. {}  {}",
                        index + 1,
                        metadata["version"].as_str().unwrap_or("unknown version"),
                        path.display()
                    );
                }
                let prompt = if e.candidates.is_empty() {
                    format!("Path to a prepared {} package (Enter to return)", e.id)
                } else {
                    format!("Select the prepared {} package by number or path", e.id)
                };
                let path = input(&prompt, "")?;
                if path.is_empty() {
                    if e.candidates.is_empty() {
                        anyhow::bail!("No {} package selected. In the console, run `build {} --version {}`, then retry this command.", e.id, e.id, crate::update::CURRENT);
                    }
                    anyhow::bail!("No {} package selected. Retry and choose one of the listed package numbers or directories.", e.id);
                }
                let choice = match path.parse::<usize>() {
                    Ok(number) => e
                        .candidates
                        .get(
                            number
                                .checked_sub(1)
                                .context("Select a listed package number")?,
                        )
                        .context("Select a listed package number")?
                        .clone(),
                    Err(_) => PathBuf::from(path).canonicalize()?,
                };
                ensure!(
                    choice
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&format!("{}-", e.id))),
                    "Expected a package for {}",
                    e.id
                );
                o.packages.push(choice);
            }
        }
        o.interface = Some(input("Capture interface", &p.settings.interface)?);
        o.tenant = Some(input("Tenant", &p.settings.tenant)?);
        if p.settings.uid == 0 {
            o.uid = Some(input("Operator UID", "")?.parse()?);
        }
        let profile = if p.settings.origin.is_some() {
            "web".into()
        } else {
            input("Manager profile (local/web)", "local")?
        };
        ensure!(
            matches!(profile.as_str(), "local" | "web"),
            "Select local or web"
        );
        if p.settings.origin.is_none() && profile == "web" {
            let default_origin = p
                .address
                .map(|address| format!("https://{address}:3001"))
                .unwrap_or_default();
            o.origin = Some(input("HTTPS web origin", &default_origin)?);
            o.exchange_url = Some(input("HTTPS session exchange URL", "")?);
            o.appliance_id = Some(input("Appliance ID", "")?);
            o.device_session_file = Some(input("Root-owned device session file", "")?.into());
        }
        if !p.settings.generate_socb_key && p.settings.socb_public_key.is_none() {
            let key = input(
                "SOCB public key path (or type generate for a new local key)",
                "",
            )?;
            if key == "generate" {
                o.generate_socb_key = true;
            } else if !key.is_empty() {
                o.socb_public_key = Some(key.into());
            }
        }
        p = selection(cli, &o)?;
        show(&p);
    }
    ensure!(
        p.blockers.is_empty() && p.required_inputs.is_empty(),
        "{}",
        [p.blockers, p.required_inputs].concat().join("\n")
    );
    if !o.yes
        && !matches!(
            acquire::ask("Apply this plan? [y/N]")?
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "y" | "yes"
        )
    {
        println!("Configuration cancelled.");
        return Ok(());
    }
    if unsafe { libc::geteuid() } != 0 {
        return elevate(cli, &p, &o);
    }
    if let Some(ref hash) = o.approved {
        ensure!(
            hash == &digest(&p)?,
            "The host or selected packages changed. Review the plan again."
        );
    }
    install::apply(cli, &p, &o)?;
    println!("Kafka UI: http://127.0.0.1:{}", p.ports["kafka_ui"]);
    Ok(())
}
fn start_services() -> Result<()> {
    service::client("start","all").context("Engine startup failed. Check systemctl --failed and the journal of the failing unit. For Cartograph ingest, inspect http://127.0.0.1:9465/ready for the Kafka offset sampling reason.")
}
pub fn start(cli: &Cli) -> Result<()> {
    if Path::new(COMPLETE).exists()
        || (read_settings()?.is_none()
            && catalog::ENGINES
                .iter()
                .filter(|e| !e.docker() || Path::new(e.prerequisites[0]).exists())
                .all(|e| {
                    e.prerequisites.iter().all(|f| match fs::metadata(f) {
                        Ok(m) => m.is_file(),
                        Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
                    }) && system_state(e.unit, "LoadState") == "loaded"
                }))
    {
        if unsafe { libc::geteuid() } == 0 {
            if let Some(s) = read_settings()? {
                install::start_installed(&s)?;
            } else {
                service::client("start", "all")?;
            }
            return Ok(());
        }
        return console::native(&["start".into(), "all".into()], true);
    }
    run(
        cli,
        &Options {
            action: Action::Start,
            ..Options::default()
        },
    )
}
pub fn shared() -> Result<bool> {
    if !host::destination(Path::new("/"), COMPLETE)?.try_exists()? {
        return Ok(false);
    }
    let s = read_settings()?.context("Missing shared-host settings")?;
    install::verify_redis(&s)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
