use crate::{catalog, host, package, Cli};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const LAST_READY: &str = "/etc/sentra-up/last-ready-set.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub release: String,
    pub version: String,
    pub record_sha256: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseSet {
    pub schema: u32,
    pub architecture: String,
    pub engines: BTreeMap<String, Pin>,
}

pub fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn pin(path: &Path, v: &package::Verified) -> Result<Pin> {
    ensure!(!v.legacy, "A native package is required");
    let record = if path.join("build-record.json").exists() {
        "build-record.json"
    } else {
        "release-record.json"
    };
    let record = path.join(record);
    Ok(Pin {
        release: v.id.clone(),
        version: package::read_json(&record)?["version"]
            .as_str()
            .context("Missing version")?
            .into(),
        record_sha256: package::hash(&record)?,
    })
}

pub fn output_root(cli: &Cli) -> Result<PathBuf> {
    match &cli.output_root {
        Some(p) => Ok(std::path::absolute(p)?),
        None => Ok(crate::acquire::source_dir(cli)?.join("sentra-up-output")),
    }
}

impl ReleaseSet {
    pub fn new(engines: BTreeMap<String, Pin>) -> Self {
        Self {
            schema: 1,
            architecture: std::env::consts::ARCH.into(),
            engines,
        }
    }
    pub fn read(path: &Path) -> Result<Self> {
        let set: Self = serde_json::from_value(
            package::read_json(path)
                .with_context(|| format!("Read release set {}", path.display()))?,
        )?;
        ensure!(
            set.schema == 1
                && set.architecture == std::env::consts::ARCH
                && set.engines.keys().all(|id| catalog::engine(id).is_ok()),
            "Invalid release set or incompatible architecture"
        );
        for engine in catalog::ENGINES {
            if engine.docker() && !set.engines.contains_key(engine.id) {
                continue;
            }
            let p = set
                .engines
                .get(engine.id)
                .context("Missing engine in release set")?;
            ensure!(
                p.release
                    .strip_prefix(&format!("{}-", engine.id))
                    .is_some_and(|s| s.len() == 32
                        && s.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
                    && digest(&p.record_sha256),
                "Invalid pin for {}",
                engine.id
            );
            catalog::valid_version(&p.version)?;
        }
        Ok(set)
    }
    pub fn verify(&self, pkg: &Path) -> Result<package::Verified> {
        let verified = package::verify(pkg)?;
        ensure!(
            self.engines.get(verified.engine.id) == Some(&pin(pkg, &verified)?)
                && verified.architecture(pkg)? == self.architecture,
            "Package differs from the release set: {}",
            pkg.display()
        );
        Ok(verified)
    }
}

// Publish generated inventory through one rename. Exports never overwrite an existing file.
pub fn write(path: &Path, data: &impl Serialize, replace: bool) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, data)?;
    writeln!(tmp)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct Installed {
    pub release: String,
    pub version: Option<String>,
    #[serde(default)]
    pub record_sha256: Option<String>,
}

fn public_path(root: &Path, id: &str) -> Result<PathBuf> {
    host::destination(
        root,
        &format!("/usr/local/share/sentra-up/installed/{id}.json"),
    )
}
pub fn installed(root: &Path, id: &str) -> Result<Option<Installed>> {
    match fs::read(public_path(root, id)?) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}
pub fn publish_installed(root: &Path, id: &str, release: &str, pin: Option<&Pin>) -> Result<()> {
    let path = public_path(root, id)?;
    if let Some(old) = installed(root, id)? {
        if old.release == release
            && pin.is_none_or(|p| {
                old.record_sha256.as_ref() == Some(&p.record_sha256)
                    && old.version.as_ref() == Some(&p.version)
            })
        {
            return Ok(());
        }
    }
    fs::create_dir_all(path.parent().unwrap())?;
    write(
        &path,
        &Installed {
            release: release.into(),
            version: pin.map(|p| p.version.clone()),
            record_sha256: pin.map(|p| p.record_sha256.clone()),
        },
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_incomplete_or_unusable_pins() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("set");
        let mut set = ReleaseSet::new(
            catalog::ENGINES
                .iter()
                .map(|e| {
                    (
                        e.id.into(),
                        Pin {
                            release: format!("{}-{}", e.id, "a".repeat(32)),
                            version: "1.0.0".into(),
                            record_sha256: "b".repeat(64),
                        },
                    )
                })
                .collect(),
        );
        write(&file, &set, false)?;
        assert!(ReleaseSet::read(&file).is_ok());
        set.engines.get_mut("tap").unwrap().release = "../another/package".into();
        write(&file, &set, true)?;
        assert!(ReleaseSet::read(&file).is_err());
        set.engines.remove("tap");
        write(&file, &set, true)?;
        assert!(ReleaseSet::read(&file).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod docker_profile_tests {
    use super::*;
    #[test]
    fn reads_native_and_compose_sets_and_requires_the_original_engines() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("profile.json");
        let mut set = ReleaseSet::new(
            catalog::ENGINES
                .iter()
                .map(|e| {
                    (
                        e.id.into(),
                        Pin {
                            release: format!("{}-{}", e.id, "a".repeat(32)),
                            version: "0.1.0".into(),
                            record_sha256: "b".repeat(64),
                        },
                    )
                })
                .collect(),
        );
        write(&file, &set, false)?;
        assert_eq!(ReleaseSet::read(&file)?.engines.len(), 5);
        set.engines.remove("web");
        write(&file, &set, true)?;
        assert_eq!(ReleaseSet::read(&file)?.engines.len(), 4);
        set.engines.remove("tap");
        write(&file, &set, true)?;
        assert!(ReleaseSet::read(&file).is_err());
        Ok(())
    }
}
