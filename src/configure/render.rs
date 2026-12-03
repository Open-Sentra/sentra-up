use super::*;
use crate::catalog::Engine;
use serde_json::Value as T;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

pub(super) fn check_web(s: &Settings) -> Result<()> {
    let Some(origin) = &s.origin else {
        ensure!(
            s.exchange_url.is_none() && s.device_session_file.is_none() && s.appliance_id.is_none(),
            "Web credentials require --origin."
        );
        return Ok(());
    };
    for (raw, origin_only) in [
        (origin.as_str(), true),
        (
            s.exchange_url
                .as_deref()
                .context("Supply the HTTPS session exchange URL.")?,
            false,
        ),
    ] {
        let url = url::Url::parse(raw)?;
        ensure!(
            url.scheme() == "https"
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none(),
            "Supply an HTTPS URL without embedded credentials."
        );
        ensure!(
            !origin_only || url.origin().ascii_serialization() == raw,
            "Web origin must be a canonical HTTPS origin without a path."
        );
    }
    ensure!(
        s.appliance_id.as_deref().is_some_and(ident),
        "Supply the actual appliance ID."
    );
    let f = s
        .device_session_file
        .as_ref()
        .context("Select the device session file.")?;
    ensure!(
        f.starts_with("/run/secrets/sentra-manager")
            && f.parent() == Some(Path::new("/run/secrets/sentra-manager"))
            && f.file_name().and_then(|v| v.to_str()).is_some_and(ident),
        "Select a session file under /run/secrets/sentra-manager."
    );
    if unsafe { libc::geteuid() } == 0 {
        let m = fs::symlink_metadata(f)?;
        ensure!(
            f.canonicalize()? == *f
                && m.is_file()
                && m.uid() == 0
                && m.permissions().mode() & 0o777 == 0o600,
            "Device session must be a root-owned regular 0600 file."
        );
    }
    Ok(())
}
pub(super) fn source_file(
    pkg: &Path,
    root: &Path,
    e: &Engine,
    rel: &str,
    uid: u32,
) -> Result<String> {
    let file = pkg.join(e.project).join(rel);
    if file.is_file() {
        ensure!(
            file.canonicalize()? == file && fs::metadata(&file)?.len() < 4 << 20,
            "Invalid packaged input {rel}"
        );
        return Ok(fs::read_to_string(file)?);
    }
    ensure!(
        package::supplemental(e).contains(&rel),
        "Missing required package file {rel}"
    );
    let commit = if pkg.join("build-record.json").exists() {
        package::read_json(&pkg.join("build-record.json"))?["sources"][0]["commit"].clone()
    } else {
        package::read_json(&pkg.join("release-record.json"))?["commit"].clone()
    };
    let sha = commit.as_str().context("Missing source commit")?;
    ensure!(
        sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid source commit"
    );
    let repo = catalog::checkout(root, e);
    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        ensure!(
            uid != 0,
            "Select a non-root operator UID for source lookup."
        );
        let user = output(Command::new("/usr/bin/id").args(["-nu", &uid.to_string()]))?;
        let mut c = Command::new("/usr/sbin/runuser");
        c.args(["-u", &user, "--", "/usr/bin/git"]);
        c
    } else {
        Command::new("/usr/bin/git")
    };
    output(
        cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
            .arg("-C")
            .arg(&repo)
            .args(["cat-file", "blob", &format!("{sha}:{rel}")]),
    )
    .with_context(|| format!("Need {rel} from {} commit {sha}", e.project))
}
type Files = BTreeMap<String, String>;
pub(crate) const WEB_CONFIG: &str = "/etc/sentra-web/host.env";
pub(super) fn web_config(s: &Settings) -> Result<String> {
    ensure!(
        s.uid > 0 && super::ident(&s.tenant),
        "Web requires a valid Manager tenant and operator UID"
    );
    let mut config = format!("WEB_UID={}\nWEB_TENANT={}\n", s.uid, s.tenant);
    if let Some(origin) = &s.origin {
        config.push_str(&format!(
            "WEB_MANAGER_BROWSER_PORT=8090\nWEB_MANAGER_BROWSER_ORIGIN={origin}\n"
        ));
    }
    super::validate_web_env(config.as_bytes())?;
    Ok(config)
}
pub(super) const LOCAL_MANAGER: &str = "/etc/sentra/manager-local-cli.toml";

fn add_manager_sources(config: &mut T) -> Result<()> {
    let integrations = config
        .as_object_mut()
        .context("Manager config must be a table")?
        .entry("integrations")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("Manager integrations must be a table")?;
    for (engine, field, value) in [
        ("tap", "base_url", "http://127.0.0.1:9090"),
        ("physics", "base_url", "http://127.0.0.1:8082"),
        ("physics", "health_url", "http://127.0.0.1:8083"),
    ] {
        integrations
            .entry(engine)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .with_context(|| format!("Invalid {engine} integration"))?
            .entry(field)
            .or_insert_with(|| value.into());
    }
    Ok(())
}

/// Recognize only the previous local profile with omitted engine addresses.
pub(super) fn previous_manager_profile(existing: &[u8], desired: &str) -> Result<bool> {
    let mut prior: T = toml::from_str(std::str::from_utf8(existing)?)?;
    add_manager_sources(&mut prior)?;
    Ok(prior == toml::from_str::<T>(desired)?)
}

pub(super) fn settings(
    p: &Preview,
    pkgs: &BTreeMap<String, PathBuf>,
    root: &Path,
    rules: host::TapRules,
) -> Result<Files> {
    let s = &p.settings;
    let mut out = Files::new();
    if pkgs.contains_key("web") {
        out.insert(WEB_CONFIG.into(), web_config(s)?);
    }
    let read =
        |id: &str, name: &str| source_file(&pkgs[id], root, catalog::engine(id)?, name, s.uid);
    let doc = |id: &str, name: &str| -> Result<T> { Ok(toml::from_str(&read(id, name)?)?) };
    let toml = |v: &T| -> Result<String> { Ok(toml::to_string_pretty(v)?) };
    let mut m = doc(
        "control-plane",
        "config/templates/sentra-manager.local-cli.toml",
    )?;
    let person = m["auth"]["local_cli_principals"]
        .as_array_mut()
        .context("Manager principal template")?
        .first_mut()
        .context("Missing local operator principal")?;
    person["uid"] = (s.uid as i64).into();
    person["tenant_id"] = s.tenant.clone().into();
    m["integrations"]["kafka"]["bootstrap_servers"] =
        vec![format!("127.0.0.1:{}", p.ports["broker"])].into();
    m["integrations"]["cartograph"]["uds_path"] = "/run/sentra/cartograph/cartograph.sock".into();
    add_manager_sources(&mut m)?;
    out.insert(LOCAL_MANAGER.into(), toml(&m)?);
    if let Some(origin) = &s.origin {
        let mut m = doc("control-plane", "config/sentra-manager.toml")?;
        m["integrations"]["intel"]["required"] = false.into();
        m["auth"]["public_origin"] = origin.clone().into();
        m["auth"]["session_exchange_url"] = s.exchange_url.clone().unwrap().into();
        m["auth"]["appliance_id"] = s.appliance_id.clone().unwrap().into();
        m["auth"]["allow_insecure_private_http"] = false.into();
        m["auth"]["device_session_file"] = "/run/sentra-up-manager/device-session".into();
        m["security"]["cors"]["allowed_origins"] = vec![origin.clone()].into();
        m["store"]["sqlite_path"] = "/var/lib/sentra-manager/manager.sqlite3".into();
        m["audit"]["jsonl_path"] = "/var/lib/sentra-manager/audit/events.jsonl".into();
        m["replay"]["upload_staging_dir"] = "/var/lib/sentra-manager/replay/uploads".into();
        m["external_siem"]["secret_dir"] = "/var/lib/sentra-manager/secrets".into();
        m["integrations"]["cartograph"]["uds_path"] =
            "/run/sentra/cartograph/cartograph.sock".into();
        m["integrations"]["kafka"]["bootstrap_servers"] =
            vec![format!("127.0.0.1:{}", p.ports["broker"])].into();
        out.insert("/etc/sentra/sentra-manager.toml".into(), toml(&m)?);
    }
    let broker = format!("127.0.0.1:{}", p.ports["broker"]);
    let mut t = doc("tap", "config/sentra-tap.local-afpacket.toml")?;
    t["capture"]["interface"] = s.interface.clone().into();
    t["identity"]["tenant_id"] = s.tenant.clone().into();
    t["runtime"]["state_dir"] = "/var/lib/sentra-tap".into();
    t["signatures"]["rules_files"] =
        vec![rules.file("sentra.rules"), rules.file("local.rules")].into();
    t["output"]["kafka"]["brokers"] = broker.clone().into();
    t["output"]["kafka"]["topic"] = "sentra.features.v1".into();
    t["output"]["infrastructure_kafka"]["brokers"] = vec![broker.clone()].into();
    out.insert("/etc/sentra-tap/sentra-tap.toml".into(), toml(&t)?);
    let redis = read("physics", "deploy/systemd/sentra-redis.conf")?;
    let mut conf = String::new();
    for line in redis.lines() {
        let rendered = match line.split_whitespace().next() {
            Some("dir") => "dir /var/lib/sentra-up-redis".into(),
            Some("bind") => "bind 127.0.0.1".into(),
            Some("port") => format!("port {}", p.ports["redis"]),
            _ => line.to_owned(),
        };
        conf.push_str(&rendered);
        conf.push('\n');
    }
    out.insert("/etc/sentra-up/redis.conf".into(), conf);
    let physics = read("physics", "deploy/systemd/physics.env.example")?;
    let mut values = BTreeMap::from([
        ("TENANT_ID", s.tenant.clone()),
        (
            "REDIS_URL",
            format!("redis://127.0.0.1:{}", p.ports["redis"]),
        ),
        ("SENTRA_REDIS_PORT", p.ports["redis"].to_string()),
        ("KAFKA_BROKERS", broker),
        (
            "KAFKA_CONSUMER_GROUP",
            format!("sentra-physics-{}-live", s.tenant),
        ),
        (
            "KAFKA_REPLAY_CONSUMER_GROUP",
            format!("sentra-physics-{}-replay", s.tenant),
        ),
        ("FEATURE_INGRESS_PROFILE", "direct".into()),
        ("KAFKA_INPUT_TOPIC", "sentra.features.v1".into()),
        ("GRPC_INGRESS_ENABLED", "false".into()),
    ]);
    let mut env = String::new();
    for line in physics.lines() {
        if let Some(v) = line
            .split_once('=')
            .and_then(|(k, _)| values.remove(k).map(|v| (k, v)))
        {
            env.push_str(&format!("{}={}\n", v.0, v.1));
        } else {
            env.push_str(line);
            env.push('\n');
        }
    }
    for (k, v) in values {
        env.push_str(&format!("{k}={v}\n"));
    }
    out.insert("/etc/sentra/physics.env".into(), env);
    let mut c = doc("cartograph", "config/cartograph.production.toml")?;
    c["kafka"]["brokers"] = vec![format!("127.0.0.1:{}", p.ports["authenticated_broker"])].into();
    c["kafka"]["security_protocol"] = "sasl_plaintext".into();
    c["kafka"]["sasl_username_file"] = "/etc/sentra/secrets/cartograph_kafka_user".into();
    c["kafka"]["sasl_password_file"] = "/etc/sentra/secrets/cartograph_kafka_password".into();
    if let Some(scopes) = c["context"]
        .get_mut("projection_scopes")
        .and_then(T::as_array_mut)
    {
        for scope in scopes {
            scope["tenant_id"] = s.tenant.clone().into();
        }
    }
    let mut runtime_cartograph = c.clone();
    if pkgs.get("web").is_some_and(|pkg| {
        pkg.join("sentra-web/backend/deploy/ops/ops-probe")
            .is_file()
    }) {
        runtime_cartograph["context"]["infrastructure_projection_enabled"] = true.into();
    }
    out.insert(
        "/etc/sentra/cartograph.toml".into(),
        toml(&runtime_cartograph)?,
    );
    c["database"]["url_file"] = "/etc/sentra-up/migration/database-url".into();
    // Migrations need database-owner access only.
    c["kafka"]["security_protocol"] = "plaintext".into();
    for key in ["sasl_username_file", "sasl_password_file"] {
        c["kafka"]
            .as_object_mut()
            .context("Kafka settings")?
            .remove(key);
    }
    out.insert("/etc/sentra-up/migration/cartograph.toml".into(), toml(&c)?);
    let manifest = doc("cartograph", "deploy/kafka/topics-v1.toml")?;
    let mut topics = BTreeMap::new();
    for t in manifest["topics"].as_array().context("Topic manifest")? {
        let name = t["name"].as_str().context("Topic name")?;
        ensure!(ident(name), "Invalid topic {name}");
        let n = t["partitions"].as_i64().context("Topic partitions")?;
        ensure!((1..=256).contains(&n), "Invalid partitions");
        let cleanup = t["cleanup_policy"]
            .as_str()
            .context("Topic cleanup policy")?;
        ensure!(
            matches!(cleanup, "delete" | "compact,delete" | "compact"),
            "Unsupported cleanup policy"
        );
        let retention = t["retention_ms"].as_u64().context("Topic retention")?;
        let size = t["max_message_bytes"]
            .as_u64()
            .context("Topic message limit")?;
        topics.insert(
            name.to_string(),
            format!("{n} {cleanup} {retention} {size}"),
        );
    }
    for n in ["sentra.alarms.physics", "sentra.alarms.physics.replay"] {
        topics
            .entry(n.into())
            .or_insert_with(|| "12 delete 2592000000 8388608".into());
    }
    out.insert(
        "/etc/sentra-up/topics".into(),
        topics
            .into_iter()
            .map(|(n, c)| format!("{n} {c}\n"))
            .collect(),
    );
    for rel in package::supplemental(catalog::engine("cartograph")?) {
        if rel.ends_with(".sql") {
            out.insert(
                format!("/etc/sentra-up/grants/{}", rel.rsplit('/').next().unwrap()),
                read("cartograph", rel)?,
            );
        }
    }
    Ok(out)
}
