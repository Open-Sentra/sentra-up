//! Privileged provisioning for the shared-host profile.
use super::*;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    process::Stdio,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};

const ROLES: [&str; 4] = ["serve", "ingest", "worker", "indexer"];
const REDIS_DROP: &str = "/etc/systemd/system/sentra-redis.service.d/60-sentra-up-shared.conf";
const POLICY_UNIT: &str = "/etc/systemd/system/sentra-loopback-policy.service";
const INFRA_UNIT: &str = "/etc/systemd/system/sentra-up-infra.service";
const ORDER: &str = "[Unit]\nRequires=sentra-up-infra.service\nAfter=sentra-up-infra.service\n";

fn put(name: &str, data: &[u8], mode: u32, gid: u32) -> Result<()> {
    put_reviewed(name, data, mode, gid, None)
}

fn put_reviewed(
    name: &str,
    data: &[u8],
    mode: u32,
    gid: u32,
    previous: Option<&[u8]>,
) -> Result<()> {
    let path = host::destination(Path::new("/"), name)?;
    let mut replace = false;
    if path.try_exists()? {
        let m = fs::symlink_metadata(&path)?;
        ensure!(
            m.is_file() && m.nlink() == 1 && m.gid() == gid && m.mode() & 0o7777 == mode,
            "Existing file differs from the reviewed configuration: {name}"
        );
        let existing = fs::read(&path)?;
        if existing == data {
            return Ok(());
        }
        ensure!(
            previous == Some(existing.as_slice()),
            "Existing file differs from the reviewed configuration: {name}"
        );
        replace = true;
    }
    let parent = path.parent().context("Missing destination directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    std::os::unix::fs::fchown(tmp.as_file(), None, Some(gid))?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(&path)?;
    } else {
        tmp.persist_noclobber(&path)?;
    }
    File::open(parent)?.sync_all()?;
    Ok(())
}
fn id(account: &str, flag: &str) -> Result<u32> {
    Ok(output(Command::new("/usr/bin/id").args([flag, account]))?.parse()?)
}
pub(super) fn user(uid: u32) -> Result<String> {
    output(Command::new("/usr/bin/id").args(["-nu", &uid.to_string()]))
}
pub(super) fn as_user(name: &str, program: &str) -> Command {
    let mut c = Command::new("/usr/sbin/runuser");
    c.args(["-u", name, "--", program]);
    c
}
fn stdin_cmd(c: &mut Command, data: &[u8]) -> Result<()> {
    let mut child = c.stdin(Stdio::piped()).spawn()?;
    let written = child
        .stdin
        .take()
        .context("Missing standard input")?
        .write_all(data);
    let status = child.wait()?;
    ensure!(status.success(), "{:?} failed ({status})", c.get_program());
    written?;
    Ok(())
}
pub(super) fn compose() -> Command {
    let mut c = Command::new("/usr/bin/docker");
    c.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", "/root")
        .current_dir("/")
        .args([
            "--host",
            "unix:///var/run/docker.sock",
            "compose",
            "--env-file",
            "/dev/null",
            "-f",
            COMPOSE,
        ]);
    c
}
fn state_bytes(name: &str, generate: impl FnOnce() -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let name = format!("{STATE}/{name}");
    let p = host::destination(Path::new("/"), &name)?;
    if p.try_exists()? {
        let m = fs::metadata(&p)?;
        ensure!(
            m.is_file() && m.nlink() == 1 && m.mode() & 0o777 == 0o600,
            "Unexpected secret file mode: {name}"
        );
        return Ok(fs::read(p)?);
    }
    let bytes = generate()?;
    put(&name, &bytes, 0o600, 0)?;
    Ok(bytes)
}
fn random(n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0; n];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow::anyhow!("System random source unavailable"))?;
    Ok(b)
}
fn password(name: &str) -> Result<String> {
    let value = String::from_utf8(state_bytes(name, || {
        Ok(random(32)?
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
            .into_bytes())
    })?)?;
    ensure!(
        value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid stored credential: {name}"
    );
    Ok(value)
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PublicKey {
    schema: String,
    key_id: String,
    algorithm: String,
    public_key_base64: String,
    roles: Vec<String>,
    not_before_unix_secs: i64,
    not_after_unix_secs: i64,
    revoked_at_unix_secs: Option<i64>,
}
fn validate_key(bytes: &[u8]) -> Result<PublicKey> {
    let k: PublicKey =
        serde_json::from_slice(bytes).context("Expected a public SOCB key document")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    ensure!(
        k.schema == "sentra_socb_trusted_key_v1"
            && ident(&k.key_id)
            && k.algorithm == "ed25519"
            && STANDARD.decode(&k.public_key_base64)?.len() == 32
            && k.roles.iter().all(|r| ident(r))
            && k.roles.iter().any(|r| r == "bundle_signer")
            && (k.not_before_unix_secs..k.not_after_unix_secs).contains(&now)
            && k.revoked_at_unix_secs.is_none_or(|r| r > now),
        "Invalid, revoked or expired SOCB bundle signing key"
    );
    Ok(k)
}
pub(super) fn imported_key(s: &Settings) -> Result<Option<Vec<u8>>> {
    let Some(path) = &s.socb_public_key else {
        return Ok(None);
    };
    ensure!(
        fs::symlink_metadata(path)?.is_file() && fs::metadata(path)?.len() <= 16384,
        "Expected a small regular public key document"
    );
    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        as_user(&user(s.uid)?, "/usr/bin/head")
    } else {
        Command::new("/usr/bin/head")
    };
    let data = output(cmd.args(["-c", "16385", "--"]).arg(path))?;
    Ok(Some(serde_json::to_vec_pretty(&validate_key(
        data.as_bytes(),
    )?)?))
}
fn generated_key() -> Result<Vec<u8>> {
    let pkcs8 = state_bytes("socb-signing-key.pk8", || {
        Ok(Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| anyhow::anyhow!("Could not generate signing key"))?
            .as_ref()
            .to_owned())
    })?;
    let key = Ed25519KeyPair::from_pkcs8(&pkcs8)
        .map_err(|_| anyhow::anyhow!("Invalid stored signing key"))?;
    let bytes = serde_json::to_vec_pretty(
        &json!({"schema":"sentra_socb_trusted_key_v1","key_id":"sentra-up-local","algorithm":"ed25519","public_key_base64":STANDARD.encode(key.public_key().as_ref()),"roles":["bundle_signer"],"not_before_unix_secs":0,"not_after_unix_secs":4102444800i64,"revoked_at_unix_secs":null}),
    )?;
    validate_key(&bytes)?;
    Ok(bytes)
}
fn redis_drop(s: &Settings) -> String {
    let port = ports(s.port_offset)["redis"];
    format!("[Service]\nUser=sentra-up-redis\nGroup=sentra-up-redis\nEnvironment=SENTRA_REDIS_PORT={port}\nStateDirectory=sentra-up-redis\nStateDirectoryMode=0700\nReadWritePaths=\nExecStart=\nExecStart=/usr/bin/redis-server /etc/sentra-up/redis.conf --supervised systemd\n")
}
pub(super) fn verify_redis(s: &Settings) -> Result<()> {
    for (path, data) in [
        (REDIS_DROP, redis_drop(s)),
        (
            POLICY_UNIT,
            include_str!("../../packaging/shared/policy.service").to_string(),
        ),
    ] {
        ensure!(
            fs::read(host::destination(Path::new("/"), path)?)? == data.as_bytes(),
            "Shared-host service file changed: {path}"
        );
    }
    let cfg = fs::read_to_string(host::destination(
        Path::new("/"),
        "/etc/sentra-up/redis.conf",
    )?)?;
    let unique = |key: &str, value: &str| {
        cfg.lines()
            .filter_map(|line| line.trim().split_once(' '))
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .eq([value])
    };
    ensure!(
        unique("port", &ports(s.port_offset)["redis"].to_string())
            && unique("bind", "127.0.0.1")
            && unique("dir", "/var/lib/sentra-up-redis")
            && system_state("sentra-redis.service", "User") == "sentra-up-redis",
        "Unexpected active configuration for the dedicated Sentra Redis"
    );
    Ok(())
}
fn nft_rules(p: &Preview) -> Result<String> {
    let ports = &p.ports;
    let mut rules=String::from("add table inet sentra_up_shared\nflush table inet sentra_up_shared\ntable inet sentra_up_shared {\n chain client_access {\n type filter hook output priority -150; policy accept;\n");
    for (ps, accounts) in [
        (
            vec![ports["redis"]],
            vec!["sentra-up-redis", "sentra-physics"],
        ),
        (
            vec![ports["broker"]],
            vec!["sentra-manager", "sentra-physics", "sentra-tap"],
        ),
        (vec![ports["controller"]], vec!["sentra-up-kafka"]),
        (
            vec![9051, 9090, 8082, 8083, 9091],
            vec!["sentra-manager", "sentra-physics", "sentra-tap"],
        ),
    ] {
        let uids = accounts
            .into_iter()
            .map(|u| id(u, "-u").map(|id| id.to_string()))
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        let ports = ps
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        rules.push_str(&format!(" ip daddr 127.0.0.1 tcp dport {{ {ports} }} meta skuid {{ {uids} }} accept\n ip daddr 127.0.0.1 tcp dport {{ {ports} }} reject with tcp reset\n"));
    }
    rules.push_str(" }\n}\n");
    Ok(rules)
}
fn unit(name: &str, contents: &str) -> Result<()> {
    put(
        &format!("/etc/systemd/system/{name}.d/60-sentra-up-shared.conf"),
        contents.as_bytes(),
        0o644,
        0,
    )
}
fn retry(label: &str, seconds: u64, mut test: impl FnMut() -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !test() {
        ensure!(Instant::now() < deadline, "Timed out waiting for {label}");
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}
fn quiet(c: &mut Command) -> bool {
    c.stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
fn http(label: &str, url: &str, account: Option<&str>, socket: Option<&str>) -> Result<()> {
    retry(label, 90, || {
        let mut c = account
            .map(|a| as_user(a, "/usr/bin/curl"))
            .unwrap_or_else(|| Command::new("/usr/bin/curl"));
        if let Some(path) = socket {
            c.args(["--unix-socket", path]);
        }
        quiet(c.args(["-q", "--noproxy", "*", "-fsS", "--max-time", "3", url]))
    })?;
    super::view::ready(label);
    Ok(())
}
pub(super) fn readiness(s: &Settings) -> Result<()> {
    if Path::new(render::WEB_CONFIG).is_file() {
        http("Sentra Web", &super::web_probe_url()?, None, None)?;
    }
    if s.origin.is_some() {
        http("Manager", "http://127.0.0.1:8090/ready", None, None)?;
    } else {
        http(
            "Manager",
            "http://localhost/ready",
            Some(&user(s.uid)?),
            Some("/run/sentra-manager-cli/manager.sock"),
        )?;
    }
    http(
        "Physics",
        "http://127.0.0.1:8083/health/ready",
        Some("sentra-physics"),
        None,
    )?;
    http(
        "TAP",
        "http://127.0.0.1:9090/ready",
        Some("sentra-manager"),
        None,
    )?;
    for port in 9464..=9466 {
        http(
            &format!("Cartograph {port}"),
            &format!("http://127.0.0.1:{port}/ready"),
            None,
            None,
        )?;
    }
    Ok(())
}
fn check_new_stack() -> Result<()> {
    ensure!(
        system_state("sentra-loopback-policy.service", "FragmentPath").is_empty()
            && system_state("sentra-up-infra.service", "FragmentPath").is_empty(),
        "A loopback policy or shared infrastructure unit already exists"
    );
    for account in ["sentra-up-kafka", "sentra-up-redis", "sentra-up-migrate"] {
        ensure!(
            id(account, "-u").is_err(),
            "An unmanaged account already exists: {account}"
        );
    }
    for path in [
        "/var/lib/sentra-up-kafka",
        COMPOSE,
        REDIS_DROP,
        "/var/lib/sentra-up-redis",
    ] {
        ensure!(
            fs::symlink_metadata(path).is_err(),
            "Existing unmanaged path: {path}"
        );
    }
    for args in [
        &[
            "ps",
            "-aq",
            "--filter",
            "label=com.docker.compose.project=sentra-up-shared",
        ][..],
        &[
            "volume",
            "ls",
            "-q",
            "--filter",
            "name=^sentra-up-shared_pgdata$",
        ],
        &[
            "network",
            "ls",
            "-q",
            "--filter",
            "name=^sentra-up-shared_default$",
        ],
    ] {
        let mut c = Command::new("/usr/bin/docker");
        c.env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/bin")
            .args(["--host", "unix:///var/run/docker.sock"])
            .args(args);
        ensure!(
            output(&mut c)?.is_empty(),
            "Docker resources for sentra-up-shared already exist"
        );
    }
    ensure!(
        !quiet(Command::new("/usr/sbin/nft").args(["list", "table", "inet", "sentra_up_shared"])),
        "The Sentra shared nftables table already exists"
    );
    Ok(())
}
fn configuration_lock() -> Result<File> {
    let root = Path::new("/");
    let state = host::destination(root, STATE)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(host::destination(root, &format!("{STATE}/configure.lock"))?)?;
    lock.lock()?;
    Ok(lock)
}

pub(super) fn start_installed(s: &Settings) -> Result<()> {
    let _configure_lock = configuration_lock()?;
    start_services()?;
    let root = Path::new("/");
    let _install_lock = host::lock(root)?;
    readiness(s)?;
    let mut pins = BTreeMap::new();
    for e in catalog::ENGINES {
        if let Some(i) = release_set::installed(root, e.id)? {
            if let (Some(version), Some(record_sha256)) = (i.version, i.record_sha256) {
                ensure!(
                    crate::remove_package::installed(e)?.as_ref() == Some(&i.release),
                    "Installed inventory changed; run configure start"
                );
                pins.insert(
                    e.id.into(),
                    release_set::Pin {
                        release: i.release,
                        version,
                        record_sha256,
                    },
                );
            }
        }
    }
    if catalog::ENGINES
        .iter()
        .filter(|e| !e.docker() || Path::new(&host::receipt(e)).exists())
        .all(|e| pins.contains_key(e.id))
    {
        release_set::write(
            &host::destination(root, release_set::LAST_READY)?,
            &ReleaseSet::new(pins),
            true,
        )?;
    } else {
        println!("Run configure start once to record package hashes for this older installation.");
    }
    Ok(())
}

fn install_physics_extensions(dir: &Path) -> Result<()> {
    let suffix = format!(
        "{}/{}",
        crate::offline::DUCKDB,
        crate::offline::duckdb_platform()
    );
    let public = format!("/usr/local/share/sentra-up/duckdb/{suffix}");
    let cache = format!("/data/sentra/.duckdb/extensions/{suffix}");
    let account = "sentra-physics";
    crate::checked(as_user(account, "/usr/bin/mkdir").args(["-p", &cache]))?;
    for (name, digest) in crate::offline::physics_extensions() {
        let bytes = package::read_regular(&dir.join(name), 128 << 20)?;
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "DuckDB extension changed: {name}"
        );
        let source = format!("{public}/{name}");
        put(&source, &bytes, 0o644, 0)?;
        let dest = format!("{cache}/{name}");
        // Resolve and modify the engine-owned cache only as the engine account.
        if as_user(account, "/usr/bin/test")
            .args(["-f", &dest])
            .status()?
            .success()
        {
            crate::checked(as_user(account, "/usr/bin/cmp").args(["--silent", &source, &dest]))
                .with_context(|| format!("Existing Physics extension differs: {dest}"))?;
        } else {
            crate::checked(as_user(account, "/usr/bin/ln").args(["-sT", &source, &dest]))?;
        }
    }
    Ok(())
}

pub(super) fn apply(cli: &Cli, p: &Preview, options: &Options) -> Result<()> {
    let root = Path::new("/");
    // The controller installs group-readable configs even with a private login umask.
    unsafe {
        libc::umask(0o022);
    }
    let _configure_lock = configuration_lock()?;
    let state = host::destination(root, STATE)?;
    let s = &p.settings;
    if let (Some(origin), Some(exchange)) = (&s.origin, &s.exchange_url) {
        for (url, authority) in [(origin, false), (exchange, true)] {
            let code = output(Command::new("/usr/bin/curl").args([
                "-q",
                "--silent",
                "--show-error",
                "--output",
                "/dev/null",
                "--write-out",
                "%{response_code}",
                "--proto",
                "=https",
                "--max-time",
                "12",
                "--",
                url,
            ]))?
            .parse::<u16>()?;
            ensure!(
                (200..400).contains(&code)
                    || (authority && matches!(code, 400 | 401 | 403 | 405 | 422)),
                "HTTPS endpoint returned {code}: {url}"
            );
        }
    }
    let public = imported_key(s)?;
    ensure!(
        public
            .as_ref()
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            == p.public_key_sha256,
        "Selected trust key changed"
    );
    let scratch = TempDir::new_in(&state)?;
    let install_lock = host::lock(root)?;
    let mut pkgs = BTreeMap::new();
    let mut verified = Vec::new();
    let mut package_locks = Vec::new();
    for e in &p.engines {
        let source = e.package.as_ref().context("Missing artifact")?;
        package_locks.push(package::hold_directory(source)?);
        let path = package::snapshot(source, scratch.path())?;
        let v = package::verify(&path)?;
        ensure!(
            v.engine.id == e.id
                && !v.legacy
                && Some(&v.id) == e.release.as_ref()
                && Some(record_hash(&path)?) == e.record_sha256,
            "Package selection changed for {}",
            e.id
        );
        pkgs.insert(e.id.clone(), path);
        verified.push(v);
    }
    let rules = host::TapRules::resolve(root, &pkgs["tap"], catalog::engine("tap")?)?;
    ensure!(
        p.tap_rule_directory
            .is_none_or(|expected| rules == expected),
        "The TAP rule directory changed. Review the plan again."
    );
    println!("TAP rule directory: {}", rules.dir());
    let pins = verified
        .iter()
        .map(|v| {
            Ok((
                v.engine.id.to_owned(),
                release_set::pin(&pkgs[v.engine.id], v)?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let installs = verified
        .iter()
        .map(|v| host::prepare_engine(root, &pkgs[v.engine.id], v, Some(rules)))
        .collect::<Result<Vec<_>>>()?;
    let configs = render::settings(p, &pkgs, &acquire::source_dir(cli)?, rules)?;
    if read_settings()?.is_none() {
        check_new_stack()?;
    }
    let mut previous_configs = BTreeMap::new();
    for (path, data) in &configs {
        if Path::new(path).try_exists()? {
            let existing = fs::read(path)?;
            if path == render::LOCAL_MANAGER
                && existing != data.as_bytes()
                && render::previous_manager_profile(&existing, data)?
            {
                previous_configs.insert(path.clone(), existing);
                continue;
            }
            if path == "/etc/sentra/cartograph.toml"
                && data
                    .lines()
                    .any(|line| line == "infrastructure_projection_enabled = true")
                && existing
                    == data
                        .replace(
                            "infrastructure_projection_enabled = true",
                            "infrastructure_projection_enabled = false",
                        )
                        .as_bytes()
            {
                previous_configs.insert(path.clone(), existing);
                continue;
            }
            ensure!(
                existing == data.as_bytes(),
                "Existing configuration differs: {path}"
            );
        }
    }
    let compose_template = crate::offline::compose(&s.offline_images)?;
    let mut online = s.clone();
    online.offline_images.clear();
    put_reviewed(
        SETTINGS,
        &serde_json::to_vec_pretty(s)?,
        0o644,
        0,
        Some(&serde_json::to_vec_pretty(&online)?),
    )?;
    super::view::phase("Installing verified engine artifacts and shared-host configuration.");
    let public = match public {
        Some(k) => k,
        None => generated_key()?,
    };
    stdin_cmd(Command::new("/usr/bin/systemd-sysusers").arg("-"),b"u sentra-up-kafka - \"Sentra Kafka\"\nu sentra-up-redis - \"Sentra Redis\"\nu sentra-up-migrate - \"Sentra migration\"\n")?;
    for install in installs {
        install.install(root, None)?;
    }
    if let Some(images) = &options.offline_images {
        install_physics_extensions(images.parent().context("Missing offline kit directory")?)?;
    }
    let cart = id("sentra-cartograph", "-g")?;
    let migrate = id("sentra-up-migrate", "-g")?;
    for (name, data) in configs {
        let (mode, gid) = if name.starts_with("/etc/sentra-up/migration") {
            (0o640, migrate)
        } else if name == render::WEB_CONFIG || name.starts_with("/etc/sentra-up/") {
            (0o644, 0)
        } else {
            let group = if name.contains("manager") {
                "sentra-manager"
            } else if name.contains("physics") {
                "sentra-physics"
            } else if name.contains("tap") {
                "sentra-tap"
            } else {
                "sentra-cartograph"
            };
            (0o640, id(group, "-g")?)
        };
        let previous = previous_configs.get(&name).map(Vec::as_slice);
        put_reviewed(&name, data.as_bytes(), mode, gid, previous)?;
    }
    put(
        "/etc/sentra/cartograph/trusted-context-keys/sentra-up.json",
        &public,
        0o640,
        cart,
    )?;
    crate::checked(Command::new("/usr/sbin/usermod").args([
        "-aG",
        "sentra-manager-cli",
        &user(s.uid)?,
    ]))?;
    let roles = write_infrastructure(p, cart, migrate, &compose_template)?;
    install_units(p)?;
    provision_data(p, &roles)?;
    put(COMPLETE, b"sentra-up shared host v1\n", 0o644, 0)?;
    // The service takes its own shared install lock during start. Keep the
    // configure lock until this selection has completed its readiness checks.
    drop(install_lock);
    if options.action == Action::Start {
        start_services()?;
        readiness(s)?;
        let path = host::destination(root, release_set::LAST_READY)?;
        release_set::write(&path, &ReleaseSet::new(pins), true)?;
    }
    Ok(())
}

fn write_infrastructure(
    p: &Preview,
    cart: u32,
    migrate: u32,
    compose_template: &str,
) -> Result<String> {
    let kafka_uid = id("sentra-up-kafka", "-u")?;
    let kafka_gid = id("sentra-up-kafka", "-g")?;
    let kafka_dir = Path::new("/var/lib/sentra-up-kafka");
    if !kafka_dir.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(kafka_dir)?;
        std::os::unix::fs::chown(kafka_dir, Some(kafka_uid), Some(kafka_gid))?;
    }
    let m = fs::symlink_metadata(kafka_dir)?;
    ensure!(
        m.is_dir() && m.uid() == kafka_uid && m.mode() & 0o077 == 0,
        "Unexpected Kafka data directory owner or mode"
    );
    let admin = password("kafka-admin")?;
    let ui = password("kafka-ui")?;
    let kafka = password("kafka-cartograph")?;
    let owner = password("postgres-owner")?;
    let cluster = URL_SAFE_NO_PAD.encode(state_bytes("cluster-id", || random(16))?);
    let render = |text: &str| {
        let mut data = text.to_string();
        for (k, v) in [("KAFKA_UID", kafka_uid), ("KAFKA_GID", kafka_gid)] {
            data = data.replace(&format!("@{k}@"), &v.to_string());
        }
        for (key, port) in [
            ("PG", "postgres"),
            ("UI", "kafka_ui"),
            ("BROKER", "broker"),
            ("CONTROLLER", "controller"),
            ("AUTH", "authenticated_broker"),
        ] {
            data = data.replace(&format!("@{key}@"), &p.ports[port].to_string());
        }
        data.replace("@CLUSTER@", &cluster)
            .replace("@ADMIN_PASSWORD@", &admin)
            .replace("@CART_PASSWORD@", &kafka)
            .replace("@UI_PASSWORD@", &ui)
    };
    put(
        "/usr/local/libexec/sentra-up-wait-infra",
        render(include_str!("../../packaging/shared/wait-infra")).as_bytes(),
        0o755,
        0,
    )?;
    put_reviewed(
        COMPOSE,
        render(compose_template).as_bytes(),
        0o600,
        0,
        Some(render(include_str!("../../packaging/shared/compose.yaml")).as_bytes()),
    )?;
    put(
        "/etc/sentra-up/broker.properties",
        render(include_str!("../../packaging/shared/broker.properties")).as_bytes(),
        0o640,
        kafka_gid,
    )?;
    put("/etc/sentra-up/admin.properties",format!("security.protocol=SASL_PLAINTEXT\nsasl.mechanism=PLAIN\nsasl.jaas.config=org.apache.kafka.common.security.plain.PlainLoginModule required username=\"admin\" password=\"{admin}\";\nrequest.timeout.ms=5000\ndefault.api.timeout.ms=8000\n").as_bytes(),0o640,kafka_gid)?;
    put(
        "/etc/sentra-up/postgres-password",
        owner.as_bytes(),
        0o600,
        0,
    )?;
    put(
        "/etc/sentra/secrets/cartograph_kafka_user",
        b"cartograph",
        0o640,
        cart,
    )?;
    put(
        "/etc/sentra/secrets/cartograph_kafka_password",
        kafka.as_bytes(),
        0o640,
        cart,
    )?;
    let db_url = |role: &str, password: &str| {
        format!(
            "postgresql://{role}:{password}@127.0.0.1:{}/cartograph?sslmode=disable",
            p.ports["postgres"]
        )
    };
    put(
        "/etc/sentra-up/migration/database-url",
        db_url("postgres", &owner).as_bytes(),
        0o640,
        migrate,
    )?;
    let mut roles = String::new();
    for role in ROLES {
        let name = format!("sentra_cartograph_{role}");
        let pass = password(&name)?;
        roles.push_str(&format!("DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname='{name}') THEN CREATE ROLE {name} LOGIN NOSUPERUSER NOINHERIT NOCREATEDB NOCREATEROLE NOBYPASSRLS PASSWORD '{pass}'; END IF; END $$;\n"));
        put(
            &format!("/etc/sentra/secrets/cartograph_database_{role}_url"),
            db_url(&name, &pass).as_bytes(),
            0o640,
            cart,
        )?;
    }
    Ok(roles)
}

fn install_units(p: &Preview) -> Result<()> {
    let s = &p.settings;
    put(
        "/etc/sentra-up/loopback.nft",
        nft_rules(p)?.as_bytes(),
        0o644,
        0,
    )?;
    put(
        "/usr/local/libexec/sentra-up-policy-monitor",
        include_bytes!("../../packaging/shared/policy-monitor"),
        0o755,
        0,
    )?;
    put(
        POLICY_UNIT,
        include_bytes!("../../packaging/shared/policy.service"),
        0o644,
        0,
    )?;
    put(
        INFRA_UNIT,
        include_bytes!("../../packaging/shared/infra.service"),
        0o644,
        0,
    )?;
    put(REDIS_DROP, redis_drop(s).as_bytes(), 0o644, 0)?;
    for unit_name in [
        "sentra-manager-api.service",
        "sentra-physics.service",
        "sentra-tap.service",
        "sentra-cartograph-serve.service",
        "sentra-cartograph-ingest.service",
        "sentra-cartograph-worker.service",
    ] {
        let mut data = ORDER.to_owned();
        if unit_name == "sentra-manager-api.service" {
            data.push_str("[Service]\nSupplementaryGroups=sentra-cartograph\n");
            if let Some(f) = &s.device_session_file {
                data.push_str(&format!("RuntimeDirectory=sentra-up-manager\nRuntimeDirectoryMode=0700\nLoadCredential=device-session:{}\nExecStartPre=\nExecStartPre=/usr/bin/install -m 0600 %d/device-session /run/sentra-up-manager/device-session\nExecStartPre=/usr/local/bin/sentra-manager-api --config /etc/sentra/sentra-manager.toml --check-config\nExecStart=\nExecStart=/usr/local/bin/sentra-manager-api --config /etc/sentra/sentra-manager.toml\n",f.display()));
            }
        }
        unit(unit_name, &data)?;
    }
    crate::checked(crate::systemctl().arg("daemon-reload"))?;
    crate::checked(crate::systemctl().args(["enable", "--now", "sentra-up-infra.service"]))?;
    Ok(())
}

fn provision_data(p: &Preview, roles: &str) -> Result<()> {
    let psql = || {
        let mut c = compose();
        c.args([
            "exec",
            "-T",
            "--user",
            "postgres",
            "postgres",
            "psql",
            "-Xq",
            "-U",
            "postgres",
            "-d",
            "cartograph",
            "-v",
            "ON_ERROR_STOP=1",
        ]);
        c
    };
    super::view::phase("Preparing PostgreSQL, Cartograph schema and runtime roles.");
    retry("PostgreSQL", 100, || quiet(psql().args(["-c", "SELECT 1"])))?;
    stdin_cmd(&mut psql(), roles.as_bytes())?;
    for action in ["plan", "apply", "status"] {
        crate::checked(
            as_user("sentra-up-migrate", "/usr/bin/sentra-cartograph")
                .args([
                    "migrate",
                    action,
                    "--config",
                    "/etc/sentra-up/migration/cartograph.toml",
                    "--output",
                    "json",
                ])
                .stdout(Stdio::null()),
        )?;
    }
    crate::checked(
        psql()
            .args([
                "--single-transaction",
                "-f",
                "/srv/grants/runtime-role-grants-v18-split.sql",
            ])
            .stdout(Stdio::null()),
    )?;
    super::view::phase("Preparing Kafka topics and service permissions.");
    let topics = fs::read("/etc/sentra-up/topics")?;
    stdin_cmd(
        compose().args([
            "exec",
            "-T",
            "kafka",
            "/bin/bash",
            "-ec",
            include_str!("../../packaging/shared/provision-kafka"),
            "kafka-provision",
            &format!("127.0.0.1:{}", p.ports["authenticated_broker"]),
        ]),
        &topics,
    )?;
    http(
        "Kafka UI",
        &format!("http://127.0.0.1:{}/actuator/health", p.ports["kafka_ui"]),
        None,
        None,
    )?;
    let clusters = format!("http://127.0.0.1:{}/api/clusters", p.ports["kafka_ui"]);
    retry("Kafka UI broker connection", 90, || {
        output(Command::new("/usr/bin/curl").args([
            "-q",
            "--noproxy",
            "*",
            "-fsS",
            "--max-time",
            "3",
            &clusters,
        ]))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row["name"] == "Sentra" && row["status"] == "ONLINE" && row["readOnly"] == true
            })
        })
    })?;
    Ok(())
}
