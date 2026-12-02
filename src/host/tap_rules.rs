use super::{destination, fingerprint, receipt, sysusers_path, Receipt};
use crate::{catalog::Engine, package::hash};
use anyhow::{ensure, Result};
use serde::Serialize;
use std::{fs, os::unix::fs::MetadataExt, path::Path};

const STANDARD: &str = "/opt/sentra-tap/rules";
const PACKAGED: &str = "/opt/sentra-tap/rules/sentra-up";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) enum TapRules {
    #[default]
    #[serde(rename = "/opt/sentra-tap/rules")]
    Standard,
    #[serde(rename = "/opt/sentra-tap/rules/sentra-up")]
    Packaged,
}

impl TapRules {
    pub(crate) fn dir(self) -> &'static str {
        match self {
            Self::Standard => STANDARD,
            Self::Packaged => PACKAGED,
        }
    }

    pub(crate) fn file(self, name: &str) -> String {
        format!("{}/{name}", self.dir())
    }

    // A private receipt can be unreadable in an operator preview. Defer that
    // decision explicitly instead of guessing from the incoming rule bytes.
    pub(crate) fn preview(root: &Path, pkg: &Path, tap: &Engine) -> Result<Option<Self>> {
        if destination(root, &sysusers_path(tap))?.is_file() {
            Ok(None)
        } else {
            Self::discover(root, pkg, tap).map(Some)
        }
    }

    pub(crate) fn resolve(root: &Path, pkg: &Path, tap: &Engine) -> Result<Self> {
        match fs::read(destination(root, &receipt(tap))?) {
            Ok(bytes) => Self::recorded(&serde_json::from_slice(&bytes)?, tap),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Self::discover(root, pkg, tap)
            }
            Err(err) => Err(err.into()),
        }
    }

    fn discover(root: &Path, pkg: &Path, tap: &Engine) -> Result<Self> {
        let managed = destination(root, PACKAGED)?;
        let mut separate = managed.try_exists()?;
        if separate {
            ensure!(
                managed.is_dir(),
                "Expected a TAP rule directory at {PACKAGED}"
            );
        }
        let rules = tap
            .assets
            .iter()
            .filter_map(|a| a.src.strip_prefix("config/rules/").map(|name| (a, name)));
        for (asset, _) in rules.clone() {
            let dst = destination(root, asset.dest)?;
            if !separate && dst.try_exists()? {
                let meta = fs::symlink_metadata(&dst)?;
                ensure!(
                    meta.is_file() && meta.nlink() == 1,
                    "Expected a regular TAP rule file at {}",
                    dst.display()
                );
                let src = pkg.join(tap.project).join(asset.src);
                separate = meta.mode() & 0o7777 != asset.mode
                    || meta.len() != fs::metadata(&src)?.len()
                    || hash(&dst)? != hash(&src)?;
            }
        }
        if separate {
            for (asset, name) in rules {
                let dst = destination(root, &Self::Packaged.file(name))?;
                if dst.try_exists()? {
                    fingerprint(
                        root,
                        &dst,
                        asset.mode,
                        &hash(&pkg.join(tap.project).join(asset.src))?,
                    )?;
                }
            }
            return Ok(Self::Packaged);
        }
        Ok(Self::Standard)
    }

    pub(super) fn recorded(receipt: &Receipt, tap: &Engine) -> Result<Self> {
        for layout in [Self::Standard, Self::Packaged] {
            if tap
                .assets
                .iter()
                .filter_map(|a| a.src.strip_prefix("config/rules/"))
                .all(|name| receipt.files.contains_key(&layout.file(name)))
            {
                return Ok(layout);
            }
        }
        anyhow::bail!("The installed TAP receipt has an incomplete rule inventory")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, host};
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn conflicting_standard_rules_and_interrupted_packaged_install() -> Result<()> {
        let image = tempfile::tempdir()?;
        let package = tempfile::tempdir()?;
        let root = image.path();
        let tap = catalog::engine("tap")?;
        let choose = || TapRules::discover(root, package.path(), tap);
        let rules = package.path().join(tap.project).join("config/rules");
        fs::create_dir_all(&rules)?;
        for name in ["local.rules", "sentra.rules", "example.rules"] {
            fs::write(rules.join(name), b"package rules")?;
            fs::set_permissions(rules.join(name), fs::Permissions::from_mode(0o644))?;
        }
        assert_eq!(choose()?, TapRules::Standard);
        let original = host::path(root, STANDARD);
        fs::create_dir_all(&original)?;
        let local = original.join("local.rules");
        fs::copy(rules.join("local.rules"), &local)?;
        assert_eq!(choose()?, TapRules::Standard);
        fs::write(&local, b"private rules")?;
        assert_eq!(choose()?, TapRules::Packaged);
        let packaged = host::path(root, PACKAGED);
        fs::create_dir(&packaged)?;
        let managed = packaged.join("local.rules");
        fs::copy(rules.join("local.rules"), &managed)?;
        assert_eq!(choose()?, TapRules::Packaged);
        assert_eq!(fs::read(&local)?, b"private rules");
        fs::remove_file(&local)?;
        assert_eq!(choose()?, TapRules::Packaged);
        fs::write(&managed, b"changed rules")?;
        assert!(choose().is_err());
        fs::remove_file(&managed)?;
        symlink(rules.join("local.rules"), &managed)?;
        assert!(choose().is_err());
        Ok(())
    }
}
