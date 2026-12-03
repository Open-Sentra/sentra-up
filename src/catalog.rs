use anyhow::{bail, Result};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Asset {
    pub src: &'static str,
    pub dest: &'static str,
    pub mode: u32,
}
macro_rules! asset {
    ($src:literal, $dest:literal) => {
        Asset {
            src: $src,
            dest: $dest,
            mode: 0o644,
        }
    };
    ($src:literal, $dest:literal, $mode:literal) => {
        Asset {
            src: $src,
            dest: $dest,
            mode: $mode,
        }
    };
}
#[derive(Debug, Serialize)]
pub struct Engine {
    pub id: &'static str,
    pub repo: &'static str,
    pub project: &'static str,
    pub package: &'static str,
    pub binary: &'static str,
    pub executable: &'static str,
    pub unit: &'static str,
    pub assets: &'static [Asset],
    pub sysusers: &'static str,
    pub tmpfiles: &'static str,
    pub upstream_tmp: &'static [&'static str],
    pub policy_units: &'static [&'static str],
    pub prerequisites: &'static [&'static str],
}

const CONTROL_PLANE_ASSETS: &[Asset] = &[
    asset!(
        "deploy/systemd/sentra-manager-api.service",
        "/etc/systemd/system/sentra-manager-api.service"
    ),
    asset!(
        "deploy/systemd/sentra-manager-api.local-cli.conf",
        "/etc/systemd/system/sentra-manager-api.service.d/50-local-cli.conf"
    ),
    asset!(
        "deploy/systemd/sentra-manager-cli.tmpfiles",
        "/usr/lib/tmpfiles.d/sentra-manager-cli.conf"
    ),
    asset!(
        "config/templates/sentra-manager.local-cli.toml",
        "/usr/share/sentra-up/examples/manager-local-cli.toml"
    ),
];

const CARTOGRAPH_ASSETS: &[Asset] = &[
    asset!(
        "deploy/systemd/sentra-cartograph.target",
        "/etc/systemd/system/sentra-cartograph.target"
    ),
    asset!(
        "deploy/systemd/sentra-cartograph-serve.service",
        "/etc/systemd/system/sentra-cartograph-serve.service"
    ),
    asset!(
        "deploy/systemd/sentra-cartograph-ingest.service",
        "/etc/systemd/system/sentra-cartograph-ingest.service"
    ),
    asset!(
        "deploy/systemd/sentra-cartograph-worker.service",
        "/etc/systemd/system/sentra-cartograph-worker.service"
    ),
    asset!(
        "deploy/sysusers.d/sentra-cartograph.conf",
        "/usr/lib/sysusers.d/sentra-cartograph.conf"
    ),
    asset!(
        "deploy/tmpfiles.d/sentra-cartograph.conf",
        "/usr/lib/tmpfiles.d/sentra-cartograph.conf"
    ),
    asset!(
        "config/cartograph.production.toml",
        "/usr/share/sentra-up/examples/cartograph.toml"
    ),
];

const PHYSICS_ASSETS: &[Asset] = &[
    asset!(
        "deploy/systemd/sentra-physics.service",
        "/etc/systemd/system/sentra-physics.service"
    ),
    asset!(
        "deploy/systemd/sentra-redis.service",
        "/etc/systemd/system/sentra-redis.service"
    ),
    asset!("deploy/systemd/sentra-redis.conf", "/etc/sentra/redis.conf"),
    asset!(
        "deploy/systemd/sentra-redis-preflight",
        "/opt/sentra/bin/sentra-redis-preflight",
        0o755
    ),
    asset!(
        "deploy/systemd/sentra-redis.tmpfiles.conf",
        "/usr/lib/tmpfiles.d/sentra-redis.conf"
    ),
    asset!(
        "deploy/systemd/physics.env.example",
        "/usr/share/sentra-up/examples/physics.env"
    ),
    asset!("config/topology.toml", "/opt/sentra/config/topology.toml"),
    asset!("config/llm.toml", "/opt/sentra/config/llm.toml"),
    asset!(
        "config/mitre-attack/manifest.json",
        "/opt/sentra/config/mitre-attack/manifest.json"
    ),
    asset!(
        "config/mitre-attack/mapping.json",
        "/opt/sentra/config/mitre-attack/mapping.json"
    ),
    asset!(
        "config/mitre-attack/mittre_attack.json",
        "/opt/sentra/config/mitre-attack/mittre_attack.json"
    ),
];

const TAP_ASSETS: &[Asset] = &[
    asset!(
        "deployment/systemd/sentra-tap.service",
        "/etc/systemd/system/sentra-tap.service"
    ),
    asset!(
        "config/sentra-tap.prod-afpacket.toml",
        "/usr/share/sentra-up/examples/sentra-tap.toml"
    ),
    asset!(
        "deployment/sentra-tap.direct.env",
        "/usr/share/sentra-up/examples/sentra-tap.direct.env"
    ),
    asset!(
        "config/rules/local.rules",
        "/opt/sentra-tap/rules/local.rules"
    ),
    asset!(
        "config/rules/sentra.rules",
        "/opt/sentra-tap/rules/sentra.rules"
    ),
    asset!(
        "config/rules/example.rules",
        "/opt/sentra-tap/rules/example.rules"
    ),
];

pub const WEB_OPS_PREFIX: &str = "backend/deploy/ops/";
const WEB_ASSETS: &[Asset] = &[
    asset!(
        "backend/deploy/ops/ops-probe",
        "/usr/share/sentra-web/bin/ops-probe",
        0o755
    ),
    asset!(
        "backend/deploy/ops/sentra-web-probe.service",
        "/etc/systemd/system/sentra-web-probe.service"
    ),
    asset!(
        "backend/deploy/ops/sentra-web-probe.timer",
        "/etc/systemd/system/sentra-web-probe.timer"
    ),
    asset!(
        "backend/deploy/ops/sentra-web-rehearse.service",
        "/etc/systemd/system/sentra-web-rehearse.service"
    ),
    asset!(
        "backend/deploy/ops/sentra-web-rehearse.timer",
        "/etc/systemd/system/sentra-web-rehearse.timer"
    ),
    asset!(
        "backend/deploy/ops/sentra-web-snapshot.service",
        "/etc/systemd/system/sentra-web-snapshot.service"
    ),
    asset!(
        "backend/deploy/ops/sentra-web-snapshot.timer",
        "/etc/systemd/system/sentra-web-snapshot.timer"
    ),
    asset!(
        "backend/deploy/adopt-state",
        "/usr/share/sentra-web/bin/adopt-state",
        0o755
    ),
    asset!(
        "backend/deploy/sentra-web.service",
        "/etc/systemd/system/sentra-web.service"
    ),
    asset!("backend/compose.yaml", "/usr/share/sentra-web/compose.yaml"),
    asset!(
        "backend/database/init-roles.sh",
        "/usr/share/sentra-web/database/init-roles.sh",
        0o755
    ),
    asset!(
        "target/sentra-web/images.env",
        "/usr/share/sentra-web/images/images.env"
    ),
    asset!(
        "target/sentra-web/images.tar",
        "/usr/share/sentra-web/images/images.tar"
    ),
];

impl Engine {
    pub fn docker(&self) -> bool {
        self.id == "web"
    }

    pub fn lockfile(&self) -> &'static str {
        if self.docker() {
            "backend/composer.lock"
        } else {
            "Cargo.lock"
        }
    }
}

// Kafka decouples the stream consumers. Start Physics and TAP before waiting for
// Cartograph ingest to observe partition offsets and send its readiness notification.
pub static ENGINES: &[Engine] = &[
    Engine {
        id: "control-plane",
        repo: "sentra-control-plane",
        project: "sentra-control-plane",
        package: "sentra-manager-api-bin",
        binary: "sentra-manager-api",
        executable: "/usr/local/bin/sentra-manager-api",
        unit: "sentra-manager-api.service",
        assets: CONTROL_PLANE_ASSETS,
        sysusers: "u sentra-manager - \"Sentra Manager\" /var/lib/sentra-manager\ng sentra-manager-cli -\ng sentra-cartograph -\n",
        tmpfiles: "d /etc/sentra 0755 root root -\n",
        upstream_tmp: &["sentra-manager-cli"],
        policy_units: &[],
        prerequisites: &[
            "/etc/sentra/manager-local-cli.toml",
        ],
    },
    Engine {
        id: "physics",
        repo: "sentra-pyhsics",
        project: "sentra-physics",
        package: "sp-server",
        binary: "sp-server",
        executable: "/opt/sentra/bin/sp-server",
        unit: "sentra-physics.service",
        assets: PHYSICS_ASSETS,
        sysusers: "g sentra-manager -\nu sentra-physics - \"Sentra Physics\" /data/sentra\nm sentra-physics sentra-manager\n",
        tmpfiles: "d /data/sentra 0700 sentra-physics sentra-physics -\nd /data/sentra/tenants 0700 sentra-physics sentra-physics -\nd /var/log/sentra 0700 sentra-physics sentra-physics -\n",
        upstream_tmp: &["sentra-redis"],
        policy_units: &["sentra-physics", "sentra-redis"],
        prerequisites: &[
            "/etc/sentra/physics.env",
            "/usr/bin/redis-server",
            "/usr/bin/redis-cli",
        ],
    },
    Engine {
        id: "tap",
        repo: "sentra-tap",
        project: "sentra-tap",
        package: "sentra-tap",
        binary: "sentra-tap",
        executable: "/opt/sentra-tap/bin/sentra-tap",
        unit: "sentra-tap.service",
        assets: TAP_ASSETS,
        sysusers: "u sentra-tap - \"Sentra TAP\" /nonexistent\n",
        tmpfiles: "d /etc/sentra-tap 0750 root sentra-tap -\nd /etc/sentra-tap/evidence 0750 root sentra-tap -\nd /opt/sentra-tap/feeds 0750 root sentra-tap -\nd /opt/sentra-tap/plugins 0750 root sentra-tap -\n",
        upstream_tmp: &[],
        policy_units: &["sentra-tap"],
        prerequisites: &[
            "/etc/sentra-tap/sentra-tap.toml",
        ],
    },
    Engine {
        id: "cartograph",
        repo: "sentra-cartograph",
        project: "sentra-cartograph",
        package: "sentra-cartograph",
        binary: "sentra-cartograph",
        executable: "/usr/bin/sentra-cartograph",
        unit: "sentra-cartograph.target",
        assets: CARTOGRAPH_ASSETS,
        sysusers: "",
        tmpfiles: "",
        upstream_tmp: &["sentra-cartograph"],
        policy_units: &[],
        prerequisites: &[
            "/etc/sentra/cartograph.toml",
            "/etc/sentra/secrets/cartograph_database_serve_url",
            "/etc/sentra/secrets/cartograph_database_ingest_url",
            "/etc/sentra/secrets/cartograph_database_worker_url",
        ],
    },
    Engine {
        id: "web", repo: "sentra-web", project: "sentra-web", package: "sentra-web",
        binary: "stack", executable: "/usr/share/sentra-web/bin/stack", unit: "sentra-web.service",
        assets: WEB_ASSETS, sysusers: "", tmpfiles: "d /var/lib/sentra-web 0700 root root -\n",
        upstream_tmp: &[], policy_units: &[], prerequisites: &["/etc/sentra-web/host.env", "/usr/bin/docker"],
    },
];

pub const POLICY_ASSETS: &[Asset] = &[
    asset!(
        "deploy/iso/sentra-loopback-policy",
        "/usr/local/libexec/sentra-loopback-policy",
        0o755
    ),
    asset!(
        "deploy/systemd/sentra-loopback-policy.service",
        "/etc/systemd/system/sentra-loopback-policy.service",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-manager-api.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-manager-api.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-grpc-edge.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-grpc-edge.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-tap.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-tap.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-physics.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-physics.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-intel-api.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-intel-api.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/kafka.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/kafka.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/redis.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/redis.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/redis-server.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/redis-server.service.d/10-loopback-policy.conf",
        0o644
    ),
    asset!(
        "deploy/iso/systemd/sentra-redis.service.d/10-loopback-policy.conf",
        "/etc/systemd/system/sentra-redis.service.d/10-loopback-policy.conf",
        0o644
    ),
];

/// Existing workspaces may use the historic sentra-pyhsics spelling.
pub fn checkout(root: &std::path::Path, engine: &Engine) -> std::path::PathBuf {
    source_entry(root, engine).0
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Available,
    Missing,
    Unknown,
}

pub fn source_entry(root: &std::path::Path, engine: &Engine) -> (std::path::PathBuf, SourceState) {
    fn probe(path: &std::path::Path) -> SourceState {
        match std::fs::metadata(path.join(".git")) {
            Ok(m) if m.is_dir() || m.is_file() => SourceState::Available,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SourceState::Missing,
            _ => SourceState::Unknown,
        }
    }
    let path = root.join(engine.project);
    if engine.repo != engine.project {
        let legacy = root.join(engine.repo);
        let legacy_state = probe(&legacy);
        if legacy_state == SourceState::Available {
            return (legacy, legacy_state);
        }
        let state = probe(&path);
        if state == SourceState::Missing && legacy_state == SourceState::Unknown {
            return (legacy, legacy_state);
        }
        return (path, state);
    }
    let state = probe(&path);
    (path, state)
}

pub fn package_assets(e: &Engine) -> impl Iterator<Item = &Asset> {
    let extra = if e.id == "control-plane" {
        POLICY_ASSETS
    } else {
        &[]
    };
    e.assets.iter().chain(extra.iter())
}

pub fn engine(name: &str) -> Result<&'static Engine> {
    ENGINES.iter().find(|e| e.id == name).ok_or_else(|| {
        anyhow::anyhow!(
            "Unknown engine '{name}'. Available engines: {}.",
            ENGINES.iter().map(|e| e.id).collect::<Vec<_>>().join(", ")
        )
    })
}
pub fn selection(name: &str) -> Result<Vec<&'static Engine>> {
    if name == "all" {
        Ok(ENGINES.iter().collect())
    } else {
        Ok(vec![engine(name)?])
    }
}
pub fn argv(e: &Engine) -> Vec<&str> {
    let mut args = vec![
        "build",
        "--locked",
        "--release",
        "-p",
        e.package,
        "--bin",
        e.binary,
    ];
    if e.id == "tap" {
        args.push("--no-default-features");
    }
    args
}
pub fn valid_version(v: &str) -> Result<()> {
    semver::Version::parse(v)?;
    if v.len() > 64 {
        bail!("version is too long");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physics_checkout_uses_an_accessible_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let engine = engine("physics").unwrap();
        let legacy = root.join(engine.repo);
        let canonical = root.join(engine.project);
        assert_eq!(checkout(root, engine), canonical);
        std::fs::create_dir(&legacy).unwrap();
        std::os::unix::fs::symlink(".git", legacy.join(".git")).unwrap();
        assert!(source_entry(root, engine).1 == SourceState::Unknown);
        std::fs::create_dir_all(canonical.join(".git")).unwrap();
        assert_eq!(checkout(root, engine), canonical);
        std::fs::remove_file(legacy.join(".git")).unwrap();
        std::fs::write(legacy.join(".git"), "gitdir: ../worktree").unwrap();
        assert_eq!(checkout(root, engine), legacy);
    }
}
